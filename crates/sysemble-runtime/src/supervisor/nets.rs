//! The `net.*` methods (M3 contract N5, N8).

use sysemble_api::{
    ApiError, ErrorCode, Ipv4Subnet, MadeBy, NetCreateParams, NetCreateResult, NetListParams,
    NetListResult, NetRmParams, NetRmResult, NetworkInfo,
};

use super::Supervisor;
use crate::exec::{ExecRequest, WorkspaceAccess};
use crate::target::driver::{DriverErrorKind, NetUp};
use crate::target::roster::NetworkEntry;
use crate::target::store::MadeBy as StoreMadeBy;

fn made_by(value: StoreMadeBy) -> MadeBy {
    match value {
        StoreMadeBy::Agent => MadeBy::Agent,
        StoreMadeBy::Check => MadeBy::Check,
    }
}

fn env_of(info: &NetworkEntry, users: Vec<String>) -> NetworkInfo {
    NetworkInfo {
        net: info.name.clone(),
        subnet: info.subnet.clone(),
        workspace_address: info
            .attach
            .then(|| info.subnet().map(|s| s.workspace_address().to_string()))
            .flatten(),
        made_by: made_by(info.made_by),
        targets: users,
    }
}

impl Supervisor {
    /// The routes the workspace itself has, for `net.create --attach`. The
    /// command runs in the workspace as its login user; no privileges.
    fn workspace_routes(&self, access: &WorkspaceAccess) -> Result<Vec<Ipv4Subnet>, ApiError> {
        let request = ExecRequest {
            argv: vec![
                "ip".into(),
                "-4".into(),
                "-o".into(),
                "route".into(),
                "show".into(),
            ],
            env: Default::default(),
            timeout: Some(std::time::Duration::from_secs(10)),
        };
        let answer = self
            .config
            .executor
            .capture(access, &request)
            .map_err(|error| {
                ApiError::invalid(format!(
                    "cannot read the workspace's routes; refusing --attach: {error}"
                ))
            })?;
        let text = String::from_utf8_lossy(&answer.stdout);
        let mut routes = Vec::new();
        for line in text.lines() {
            let Some(destination) = line.split_whitespace().next() else {
                continue;
            };
            if destination == "default" {
                continue;
            }
            let cidr = if destination.contains('/') {
                destination.to_string()
            } else {
                format!("{destination}/32")
            };
            if let Ok(subnet) = Ipv4Subnet::parse(&cidr) {
                routes.push(subnet);
            }
        }
        if routes.is_empty() && text.trim().is_empty() {
            return Err(ApiError::invalid(
                "cannot read the workspace's routes; refusing --attach",
            ));
        }
        Ok(routes)
    }

    pub fn net_create(
        &self,
        params: &NetCreateParams,
        session: &str,
    ) -> Result<NetCreateResult, ApiError> {
        let name = self.resolve_for_operation(params.env.as_deref(), session)?;
        let (_record, access) = self.ready_access(&name)?;
        let _reservation = self.reserve_shared(&name, "net.create")?;
        let _call = self.begin_target_call(&name)?;
        let roster = self.roster(&name)?;
        let mut book = roster.networks().map_err(|error| {
            ApiError::internal(format!(
                "the networks of workspace `{name}` cannot be read: {error}"
            ))
        })?;
        if let Some(problem) = book.refusal(&params.net, &params.subnet) {
            return Err(ApiError::invalid(problem));
        }
        let subnet = Ipv4Subnet::parse(&params.subnet).map_err(ApiError::invalid)?;
        if params.attach {
            for route in self.workspace_routes(&access)? {
                if route.overlaps(subnet) {
                    return Err(ApiError::invalid(format!(
                        "subnet `{}` overlaps a route of the workspace (`{route}`); --attach would disturb it",
                        params.subnet
                    )));
                }
            }
        }
        let Some(id) = book.free_id() else {
            return Err(ApiError::new(
                ErrorCode::SysembleBudgetExceeded,
                format!(
                    "workspace `{name}` has no room for network `{}`: it has four",
                    params.net
                ),
            )
            .with_next("remove one with `sysemble net rm`"));
        };
        let entry = NetworkEntry {
            name: params.net.clone(),
            subnet: params.subnet.clone(),
            id,
            attach: params.attach,
            made_by: StoreMadeBy::Agent,
        };
        book.networks.push(entry.clone());
        roster.save_networks(&book).map_err(|error| {
            ApiError::internal(format!(
                "the networks of workspace `{name}` cannot be written: {error}"
            ))
        })?;
        let driver = self.target_driver(&name, "main", &access)?;
        let made = driver.net_up(&NetUp {
            id,
            subnet,
            attach: params.attach,
        });
        if let Err(error) = made {
            book.networks.retain(|other| other.name != params.net);
            let _ = roster.save_networks(&book);
            let _ = driver.net_down(id);
            return Err(match error.kind {
                DriverErrorKind::Invalid => ApiError::invalid(format!(
                    "network `{}` cannot be made in workspace `{name}`: {}",
                    params.net, error.message
                )),
                _ => crate::target::service::common(error),
            });
        }
        let users = roster.users_of(&params.net).unwrap_or_default();
        Ok(NetCreateResult {
            network: env_of(&entry, users),
        })
    }

    pub fn net_rm(&self, params: &NetRmParams, session: &str) -> Result<NetRmResult, ApiError> {
        let name = self.resolve_for_operation(params.env.as_deref(), session)?;
        let record = self.records().get(&name).cloned().ok_or_else(|| {
            ApiError::new(ErrorCode::SysembleNotFound, format!("workspace `{name}`"))
        })?;
        let _reservation = self.reserve_shared(&name, "net.rm")?;
        let _call = self.begin_target_call(&name)?;
        let roster = self.roster(&name)?;
        let users = roster.users_of(&params.net).map_err(|error| {
            ApiError::internal(format!(
                "the targets of workspace `{name}` cannot be listed: {error}"
            ))
        })?;
        if !users.is_empty() {
            return Err(ApiError::new(
                ErrorCode::SysembleBusy,
                format!(
                    "network `{}` is still used by: {}",
                    params.net,
                    users.join(", ")
                ),
            )
            .with_next("stop and remove those targets first"));
        }
        match record.state.as_str() {
            "creating" | "starting" | "stopping" | "checkpointing" | "restoring" => {
                return Err(ApiError::new(
                    ErrorCode::SysembleBusy,
                    format!("workspace `{name}` is {}", record.state),
                )
                .with_next("wait for it to become ready or stopped, then retry"));
            }
            _ => {}
        }
        let mut book = roster.networks().map_err(|error| {
            ApiError::internal(format!(
                "the networks of workspace `{name}` cannot be read: {error}"
            ))
        })?;
        if book.get(&params.net).is_none() {
            return Err(ApiError::new(
                ErrorCode::SysembleNotFound,
                format!("workspace `{name}` has no network `{}`", params.net),
            ));
        }
        let mut torn_down = false;
        if record.state == "ready" {
            let (_record, access) = self.ready_access(&name)?;
            let driver = self.target_driver(&name, "main", &access)?;
            let Some(entry) = book.get(&params.net) else {
                unreachable!()
            };
            match driver.net_down(entry.id) {
                Ok(()) => torn_down = true,
                Err(error) if error.kind == DriverErrorKind::Running => {
                    return Err(ApiError::new(
                        ErrorCode::SysembleBusy,
                        format!(
                            "network `{}` still has a running target: {}",
                            params.net, error.message
                        ),
                    ));
                }
                Err(error) => return Err(crate::target::service::common(error)),
            }
        }
        book.networks.retain(|entry| entry.name != params.net);
        roster.save_networks(&book).map_err(|error| {
            ApiError::internal(format!(
                "the networks of workspace `{name}` cannot be written: {error}"
            ))
        })?;
        Ok(NetRmResult { torn_down })
    }

    pub fn net_list(
        &self,
        params: &NetListParams,
        session: &str,
    ) -> Result<NetListResult, ApiError> {
        let name = self.resolve_existing(params.env.as_deref(), session)?;
        let roster = self.roster(&name)?;
        let book = roster.networks().map_err(|error| {
            ApiError::internal(format!(
                "the networks of workspace `{name}` cannot be read: {error}"
            ))
        })?;
        let mut networks = Vec::new();
        for entry in &book.networks {
            let users = roster.users_of(&entry.name).unwrap_or_default();
            networks.push(env_of(entry, users));
        }
        networks.sort_by(|a, b| a.net.cmp(&b.net));
        Ok(NetListResult { networks })
    }
}
