//! Credentials on workspaces (M4 contract Q7; design 0016 §3–§5).

use std::collections::BTreeMap;
use std::path::Path;

use sysemble_api::{
    ApiError, CredentialAddParams, CredentialAddResult, CredentialAttachParams,
    CredentialAttachResult, CredentialKind, CredentialListResult, CredentialRmResult, ErrorCode,
    Owner,
};

use super::Supervisor;

/// One change to the channels at a time: a heal before a command must not
/// carry back what a detach is taking down, nor two heals start two
/// carryings of one socket.
static CARRYING: std::sync::Mutex<()> = std::sync::Mutex::new(());
use crate::credential::channel::{Served, Which, AGENT_SOCKET, CREDENTIAL_SOCKET};
use crate::credential::store::{AddError, Entry};
use crate::exec::WorkspaceAccess;

/// What the checks before attaching found.
pub(crate) struct AttachPlan {
    pub env: String,
    pub entry: Entry,
    pub already: bool,
}

impl Supervisor {
    /// The masking of attached `token` values (Q7 item 4).
    pub fn masker(&self) -> std::sync::Arc<crate::credential::mask::Masker> {
        self.credentials.masker()
    }

    pub fn credential_list(&self) -> CredentialListResult {
        CredentialListResult {
            credentials: self.credentials.list(),
        }
    }

    /// `credential.add` (the user, in the app; Q7 item 1).
    pub fn credential_add(
        &self,
        params: &CredentialAddParams,
    ) -> Result<CredentialAddResult, ApiError> {
        if params.auth != Some(sysemble_api::Auth::DeviceOwner) {
            return Err(ApiError::invalid(
                "registering a credential needs the device owner's verification (auth: device_owner)",
            ));
        }
        if params.hosts.is_empty() || params.hosts.len() > sysemble_api::CREDENTIAL_HOSTS_MAX {
            return Err(ApiError::invalid(format!(
                "a credential is for 1 to {} hosts",
                sysemble_api::CREDENTIAL_HOSTS_MAX
            )));
        }
        if let Some(bad) = params
            .hosts
            .iter()
            .find(|host| !sysemble_api::host_is_valid(host))
        {
            return Err(ApiError::invalid(format!(
                "`{bad}` is not a host name (lower case, with an optional :port)"
            )));
        }
        if params.kind == CredentialKind::Ssh {
            crate::credential::store::check_ssh_key_unprotected(params.value.as_bytes())
                .map_err(ApiError::invalid)?;
        }
        let entry = self
            .credentials
            .add(
                &params.name,
                params.kind,
                &params.hosts,
                params.value.as_bytes(),
                &crate::oplog::now_timestamp(),
            )
            .map_err(|error| match error {
                AddError::Taken => ApiError::invalid(format!(
                    "a credential named `{}` exists already",
                    params.name
                )),
                AddError::Invalid(why) => ApiError::invalid(why),
                AddError::Vault(why) => ApiError::internal(format!("the keychain refused: {why}")),
                AddError::File(why) => ApiError::internal(why),
            })?;
        Ok(CredentialAddResult {
            name: entry.name,
            kind: entry.kind,
            hosts: entry.hosts,
        })
    }

    /// `credential.rm` (the user): off every workspace, then gone.
    pub fn credential_rm(&self, name: &str) -> Result<CredentialRmResult, ApiError> {
        if self.credentials.entry(name).is_none() {
            return Err(ApiError::new(
                ErrorCode::SysembleNotFound,
                format!("there is no credential named `{name}`"),
            ));
        }
        let carriers: Vec<String> = self
            .credentials
            .list()
            .into_iter()
            .find(|info| info.name == name)
            .map(|info| info.attached_to)
            .unwrap_or_default();
        for env in &carriers {
            // Off whatever happens: a workspace whose channels cannot be
            // brought in line loses all of them (`take_off`).
            self.take_off(env, name);
        }
        let detached_from = self
            .credentials
            .remove(name)
            .map_err(ApiError::internal)?
            .unwrap_or_default();
        let mut all: Vec<String> = carriers.into_iter().chain(detached_from).collect();
        all.sort();
        all.dedup();
        Ok(CredentialRmResult {
            name: name.to_string(),
            detached_from: all,
        })
    }

    /// Everything `credential.attach` checks before it would wait for
    /// approval or run (design 0017 §2 item 3): the same code runs again
    /// when it runs.
    pub(crate) fn attach_checks(
        &self,
        params: &CredentialAttachParams,
        session: &str,
    ) -> Result<AttachPlan, ApiError> {
        let env = self.resolve_existing(params.env.as_deref(), session)?;
        self.refuse_archived(&env)?;
        let state = self
            .records()
            .get(&env)
            .map(|record| record.state.clone())
            .unwrap_or_default();
        if state != "ready" {
            return Err(ApiError::new(
                ErrorCode::SysembleNotReady,
                format!("workspace `{env}` is not running (state {state})"),
            )
            .with_next(format!("sysemble env up {env}")));
        }
        if matches!(self.owner_of(&env), Some(Owner::User | Owner::AgentToUser)) {
            return Err(ApiError::new(
                ErrorCode::SysembleUserInControl,
                format!("workspace `{env}` is controlled by the user"),
            ));
        }
        let entry = self.credentials.entry(&params.name).ok_or_else(|| {
            ApiError::new(
                ErrorCode::SysembleNotFound,
                format!("there is no credential named `{}`", params.name),
            )
            .with_next("sysemble credential list")
        })?;
        let attached = self.credentials.attached_to(&env);
        let already = attached.contains(&entry.name);
        if !already && entry.kind == CredentialKind::Token {
            for other in attached
                .iter()
                .filter_map(|name| self.credentials.entry(name))
            {
                if other.kind == CredentialKind::Token {
                    if let Some(host) = other.hosts.iter().find(|host| entry.hosts.contains(host)) {
                        return Err(ApiError::invalid(format!(
                            "`{}` and `{}` are both for {host}; one workspace can carry only one token per host",
                            entry.name, other.name
                        )));
                    }
                }
            }
        }
        if !already
            && self
                .credentials
                .vault()
                .get(&entry.name)
                .ok()
                .flatten()
                .is_none()
        {
            return Err(ApiError::internal(format!(
                "the keychain has no value for `{}`",
                entry.name
            )));
        }
        Ok(AttachPlan {
            env,
            entry,
            already,
        })
    }

    /// `credential.attach`, after the gate (Q7 item 3).
    pub fn credential_attach(
        &self,
        params: &CredentialAttachParams,
        session: &str,
    ) -> Result<CredentialAttachResult, ApiError> {
        let plan = self.attach_checks(params, session)?;
        if !plan.already {
            let name = plan.entry.name.clone();
            self.carry(&plan.env, |names| {
                names.insert(name.clone());
            })?;
            self.credentials.mark_attached(&plan.env, &plan.entry.name);
        }
        Ok(CredentialAttachResult {
            env: plan.env,
            name: plan.entry.name,
            attached: true,
        })
    }

    /// `credential.detach` (not gated). While the user holds the workspace
    /// only the user may take one off (K4).
    pub fn credential_detach(
        &self,
        params: &CredentialAttachParams,
        session: &str,
        by_user: bool,
    ) -> Result<CredentialAttachResult, ApiError> {
        let env = self.resolve_existing(params.env.as_deref(), session)?;
        if !by_user && matches!(self.owner_of(&env), Some(Owner::User | Owner::AgentToUser)) {
            return Err(ApiError::new(
                ErrorCode::SysembleUserInControl,
                format!("workspace `{env}` is controlled by the user"),
            ));
        }
        if !self.credentials.attached_to(&env).contains(&params.name) {
            return Err(ApiError::invalid(format!(
                "`{}` is not attached to workspace `{env}`",
                params.name
            )));
        }
        // Taking it off cannot be refused: whatever fails in the workspace,
        // the host side goes.
        self.take_off(&env, &params.name);
        Ok(CredentialAttachResult {
            env,
            name: params.name.clone(),
            attached: false,
        })
    }

    /// Everything off a workspace that stops, is restored, reset, removed
    /// or archived (Q7 item 3). The guest side goes with the guest.
    pub(crate) fn credentials_off(&self, env: &str) {
        let _carrying = CARRYING.lock().unwrap_or_else(|p| p.into_inner());
        self.channels.clear(env);
        self.credentials.clear(env);
    }

    /// The environment the runtime adds to a command it starts in `env`
    /// (design 0016 §4, §5). Variables the caller set itself win.
    pub(crate) fn credential_env(
        &self,
        env: &str,
        given: &BTreeMap<String, String>,
    ) -> BTreeMap<String, String> {
        let mut added = BTreeMap::new();
        self.heal_channels(env);
        let (agent, server) = self.channels.sockets(env);
        if agent.is_none() && server.is_none() {
            return added;
        }
        let Some(access) = self.access_of(env) else {
            return added;
        };
        let dir = self.config.executor.socket_dir(&access);
        if agent.is_some() && !given.contains_key("SSH_AUTH_SOCK") {
            added.insert("SSH_AUTH_SOCK".to_string(), format!("{dir}/{AGENT_SOCKET}"));
        }
        let git_configured = given.keys().any(|key| key.starts_with("GIT_CONFIG_"));
        if server.is_some() && !git_configured {
            added.insert("GIT_CONFIG_COUNT".to_string(), "1".to_string());
            added.insert(
                "GIT_CONFIG_KEY_0".to_string(),
                "credential.helper".to_string(),
            );
            added.insert(
                "GIT_CONFIG_VALUE_0".to_string(),
                format!("{} credential", super::checkpoint::GUEST_TOOL),
            );
            added.insert(
                "SYSEMBLE_CREDENTIAL_SOCK".to_string(),
                format!("{dir}/{CREDENTIAL_SOCKET}"),
            );
        }
        added
    }

    fn access_of(&self, env: &str) -> Option<WorkspaceAccess> {
        let record = self.records().get(env).cloned()?;
        Some(self.access(&record))
    }

    /// Take `name` off `env` in a way that cannot be refused: when the
    /// channels cannot be brought in line with what is left, everything comes
    /// off that workspace rather than leaving the value served (a rollback
    /// would put back the very value being taken off).
    fn take_off(&self, env: &str, name: &str) {
        let mut left = self.credentials.attached_to(env);
        left.remove(name);
        match self.bring_channels(env, &left) {
            Ok(()) => {
                self.credentials.mark_detached(env, name);
            }
            Err(_) => self.credentials_off(env),
        }
    }

    /// Put `name` on `env`: bring both channels in line with the new set —
    /// start or change the key agent and the credential server, forward
    /// their sockets. On failure the channels are put back as they were.
    fn carry(
        &self,
        env: &str,
        change: impl FnOnce(&mut std::collections::BTreeSet<String>),
    ) -> Result<(), ApiError> {
        let before = self.credentials.attached_to(env);
        let mut after = before.clone();
        change(&mut after);
        match self.bring_channels(env, &after) {
            Ok(()) => Ok(()),
            Err(error) => {
                let _ = self.bring_channels(env, &before);
                Err(error)
            }
        }
    }

    /// Carry the host socket `local` of `which` into the workspace when it
    /// is not carried already — never yet, or its carrying ended (the
    /// workspace could not be reached for a while) — and end the carrying
    /// when there is nothing to carry.
    fn carry_socket(
        &self,
        env: &str,
        which: Which,
        local: Option<&Path>,
        access: Option<&WorkspaceAccess>,
    ) -> Result<(), ApiError> {
        let Some(access) = access else {
            return Ok(());
        };
        let dir = self.config.executor.socket_dir(access);
        let remote = match which {
            Which::Agent => format!("{dir}/{AGENT_SOCKET}"),
            Which::Server => format!("{dir}/{CREDENTIAL_SOCKET}"),
        };
        match local {
            Some(local) => {
                if self.channels.carried(env, which) {
                    return Ok(());
                }
                if which == Which::Server {
                    // `git` runs the helper there (design 0016 §5).
                    self.deliver_guest_tool(access)?;
                }
                let forward = self
                    .config
                    .executor
                    .forward_socket(access, &remote, local)
                    .map_err(|error| ApiError::internal(error.to_string()))?;
                self.channels.set_forward(env, which, Some(forward));
            }
            None => {
                if self.channels.set_forward(env, which, None) {
                    let _ = self
                        .config
                        .executor
                        .cancel_socket(access, &remote, Path::new(""));
                }
            }
        }
        Ok(())
    }

    /// Before a command starts in `env`: a channel whose carrying ended
    /// (the connection to the workspace dropped) is carried again. Best
    /// effort; the command runs either way.
    fn heal_channels(&self, env: &str) {
        let _carrying = CARRYING.lock().unwrap_or_else(|p| p.into_inner());
        let (agent, server) = self.channels.sockets(env);
        if agent.is_none() && server.is_none() {
            return;
        }
        let access = self.access_of(env);
        let _ = self.carry_socket(env, Which::Agent, agent.as_deref(), access.as_ref());
        let _ = self.carry_socket(env, Which::Server, server.as_deref(), access.as_ref());
    }

    fn bring_channels(
        &self,
        env: &str,
        names: &std::collections::BTreeSet<String>,
    ) -> Result<(), ApiError> {
        let _carrying = CARRYING.lock().unwrap_or_else(|p| p.into_inner());
        let vault = self.credentials.vault();
        let mut keys = Vec::new();
        let mut tokens = Vec::new();
        for name in names {
            let Some(entry) = self.credentials.entry(name) else {
                continue;
            };
            let value = vault
                .get(name)
                .map_err(ApiError::internal)?
                .ok_or_else(|| {
                    ApiError::internal(format!("the keychain has no value for `{name}`"))
                })?;
            match entry.kind {
                CredentialKind::Ssh => keys.push((name.clone(), value)),
                CredentialKind::Token => tokens.push(Served {
                    name: name.clone(),
                    hosts: entry.hosts.clone(),
                    value,
                }),
            }
        }
        let access = self.access_of(env);
        let agent = self
            .channels
            .set_keys(env, &keys)
            .map_err(ApiError::internal)?;
        self.carry_socket(env, Which::Agent, agent.as_deref(), access.as_ref())?;
        let server = self
            .channels
            .set_tokens(env, tokens)
            .map_err(ApiError::internal)?;
        self.carry_socket(env, Which::Server, server.as_deref(), access.as_ref())?;
        Ok(())
    }
}
