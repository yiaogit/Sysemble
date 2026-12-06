//! The M3 runtime controls: link conditions, disk write errors, balloon,
//! clock offset and the extra status fields (design 0008 §8.5).

use std::fs;
use std::path::Path;
use std::time::Duration;

use serde::Deserialize;
use serde_json::{json, Value};

use crate::net;
use crate::target::error::Failure;
use crate::target::launch::{self, ExtraDisk, Launch, MainDisk};
use crate::target::lock;
use crate::target::qmp::Qmp;
use crate::target::state;
use crate::target::util;

const QMP_LOCK: Duration = Duration::from_secs(5);
const QMP_TIMEOUT: Duration = Duration::from_secs(2);
const LINK_LOCK: Duration = Duration::from_secs(2);
const CLOCK_LIMIT_MS: i64 = 3_155_760_000_000;

#[derive(Debug, Clone)]
pub enum LinkAction {
    Set(String),
    Clear,
    Unplug,
    Plug,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BalloonAction {
    Set(u64),
    Query,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkParams {
    #[serde(default)]
    delay_ms: u64,
    #[serde(default)]
    jitter_ms: u64,
    #[serde(default)]
    loss_pct: f64,
    #[serde(default)]
    direction: Option<String>,
}

pub fn link(
    state_dir: &Path,
    instance: &str,
    nic: u64,
    action: &LinkAction,
) -> Result<Value, Failure> {
    let state = state::requiring(state_dir, instance)?;
    if !state::running(&state) {
        return Err(Failure::not_running("the target is not running"));
    }
    let launch = read_launch(state_dir)?;
    if launch.version != 2 {
        return Err(Failure::unsupported(
            "this target has no named network interfaces",
        ));
    }
    let index = (nic as usize).checked_sub(1).unwrap_or(usize::MAX);
    let device = launch
        .nics
        .get(index)
        .ok_or_else(|| Failure::invalid(format!("no network interface {nic}")))?;
    let tap = device.tap.clone();
    let ifb = net::ifb_name(&tap, nic as usize);
    match action {
        LinkAction::Set(text) => {
            let params: LinkParams = serde_json::from_str(text)
                .map_err(|error| Failure::invalid(format!("invalid link conditions: {error}")))?;
            let (netem, directions) = link_params(&params)?;
            let _lock = lock::lock(&state_dir.join("link.lock"), LINK_LOCK, "link conditions")?;
            clear_conditions(&tap, &ifb);
            if directions.0 {
                add_netem(&tap, &netem).map_err(Failure::internal)?;
            }
            if directions.1 {
                net::run_ip(["link", "add", &ifb, "type", "ifb"]).map_err(Failure::internal)?;
                net::run_ip(["link", "set", &ifb, "up"]).map_err(Failure::internal)?;
                net::run_tc(["qdisc", "add", "dev", &tap, "handle", "ffff:", "ingress"])
                    .map_err(Failure::internal)?;
                net::run_tc([
                    "filter", "add", "dev", &tap, "parent", "ffff:", "matchall", "action",
                    "mirred", "egress", "redirect", "dev", &ifb,
                ])
                .map_err(Failure::internal)?;
                add_netem(&ifb, &netem).map_err(Failure::internal)?;
            }
            link_answer(state_dir, &launch, nic, &tap, &ifb)
        }
        LinkAction::Clear => {
            let _lock = lock::lock(&state_dir.join("link.lock"), LINK_LOCK, "link conditions")?;
            clear_conditions(&tap, &ifb);
            link_answer(state_dir, &launch, nic, &tap, &ifb)
        }
        LinkAction::Unplug | LinkAction::Plug => {
            let up = matches!(action, LinkAction::Plug);
            {
                let _qmp_lock = lock::lock(
                    &state_dir.join("qmp.lock"),
                    QMP_LOCK,
                    "the management interface",
                )?;
                let mut qmp = Qmp::open(&state::qmp_socket(state_dir), QMP_TIMEOUT)?;
                qmp.call(
                    "set_link",
                    Some(json!({"name": format!("nic{nic}"), "up": up})),
                )
                .map_err(Failure::internal)?;
            }
            let mut links = read_links(state_dir);
            links.insert(nic, !up);
            write_links(state_dir, &links)?;
            link_answer(state_dir, &launch, nic, &tap, &ifb)
        }
    }
}

fn add_netem(device: &str, netem: &[String]) -> Result<String, String> {
    let mut args = vec![
        "qdisc".to_string(),
        "add".to_string(),
        "dev".to_string(),
        device.to_string(),
        "root".to_string(),
        "netem".to_string(),
    ];
    args.extend(netem.iter().cloned());
    net::run_tc(args)
}

fn link_params(params: &LinkParams) -> Result<(Vec<String>, (bool, bool)), Failure> {
    if params.delay_ms > 10_000 {
        return Err(Failure::invalid("delay_ms must be between 0 and 10000"));
    }
    if params.jitter_ms > params.delay_ms {
        return Err(Failure::invalid("jitter_ms must not exceed delay_ms"));
    }
    if !(0.0..=100.0).contains(&params.loss_pct) {
        return Err(Failure::invalid(
            "loss_pct must be between 0 and 100 with at most one decimal",
        ));
    }
    let scaled = params.loss_pct * 10.0;
    let tenths = scaled.round();
    if (scaled - tenths).abs() >= 1e-6 {
        return Err(Failure::invalid(
            "loss_pct must be between 0 and 100 with at most one decimal",
        ));
    }
    let tenths = tenths as u64;
    let direction = params.direction.as_deref().unwrap_or("both");
    let directions = match direction {
        "to" => (true, false),
        "from" => (false, true),
        "both" => (true, true),
        _ => return Err(Failure::invalid("direction must be to, from or both")),
    };
    let mut netem = Vec::new();
    if params.delay_ms > 0 {
        netem.push("delay".to_string());
        netem.push(format!("{}ms", params.delay_ms));
        if params.jitter_ms > 0 {
            netem.push(format!("{}ms", params.jitter_ms));
        }
    }
    if tenths > 0 {
        let loss = if tenths.is_multiple_of(10) {
            format!("{}", tenths / 10)
        } else {
            format!("{}.{}", tenths / 10, tenths % 10)
        };
        netem.push("loss".to_string());
        netem.push(format!("{loss}%"));
    }
    Ok((netem, directions))
}

fn clear_conditions(tap: &str, ifb: &str) {
    let _ = net::run_tc(["qdisc", "del", "dev", tap, "root"]);
    let _ = net::run_tc(["qdisc", "del", "dev", tap, "ingress"]);
    let _ = net::run_tc(["qdisc", "del", "dev", ifb, "root"]);
    let _ = net::run_tc(["qdisc", "del", "dev", ifb, "ingress"]);
    let _ = net::run_ip(["link", "del", ifb]);
}

fn link_answer(
    state_dir: &Path,
    launch: &Launch,
    nic: u64,
    tap: &str,
    ifb: &str,
) -> Result<Value, Failure> {
    let _ = launch;
    let mut qdisc = Vec::new();
    if let Ok(text) = net::run_tc(["qdisc", "show", "dev", tap]) {
        qdisc.extend(
            text.lines()
                .filter(|line| !line.is_empty())
                .map(str::to_string),
        );
    }
    if let Ok(text) = net::run_tc(["qdisc", "show", "dev", ifb]) {
        qdisc.extend(
            text.lines()
                .filter(|line| !line.is_empty())
                .map(str::to_string),
        );
    }
    let unplugged = read_links(state_dir).get(&nic).copied().unwrap_or(false);
    Ok(json!({"nic": nic, "unplugged": unplugged, "qdisc": qdisc}))
}

pub fn disk_error(state_dir: &Path, instance: &str, disk: u64, on: bool) -> Result<Value, Failure> {
    let state = state::requiring(state_dir, instance)?;
    if !state::running(&state) {
        return Err(Failure::not_running("the target is not running"));
    }
    let launch = read_launch(state_dir)?;
    if launch.version != 2 {
        return Err(Failure::unsupported(
            "this target has no writable block nodes",
        ));
    }
    if !writable_disk(&launch, disk) {
        return Err(Failure::invalid(format!("disk {disk} is not writable")));
    }
    let node = format!("d{disk}");
    let error_node = format!("d{disk}-err");
    let fmt_node = format!("d{disk}-fmt");
    let _qmp_lock = lock::lock(
        &state_dir.join("qmp.lock"),
        QMP_LOCK,
        "the management interface",
    )?;
    let mut qmp = Qmp::open(&state::qmp_socket(state_dir), QMP_TIMEOUT)?;
    let nodes = qmp
        .call("query-named-block-nodes", None)
        .map_err(|error| Failure::internal(format!("cannot query block nodes: {error}")))?;
    let present = node_present(&nodes, &error_node);
    if on && !present {
        qmp.call(
            "blockdev-add",
            Some(json!({
                "driver": "blkdebug",
                "node-name": error_node,
                "image": fmt_node,
                "inject-error": [{"event": "pwritev", "iotype": "write", "errno": 5}],
            })),
        )
        .map_err(|error| Failure::internal(format!("cannot add the write fault: {error}")))?;
        qmp.call(
            "blockdev-reopen",
            Some(json!({"options": [{"driver": "raw", "node-name": node, "file": error_node}]})),
        )
        .map_err(|error| Failure::internal(format!("cannot attach the write fault: {error}")))?;
    } else if !on && present {
        qmp.call(
            "blockdev-reopen",
            Some(json!({"options": [{"driver": "raw", "node-name": node, "file": fmt_node}]})),
        )
        .map_err(|error| Failure::internal(format!("cannot detach the write fault: {error}")))?;
        qmp.call("blockdev-del", Some(json!({"node-name": error_node})))
            .map_err(|error| {
                Failure::internal(format!("cannot remove the write fault: {error}"))
            })?;
    }
    let nodes = qmp
        .call("query-named-block-nodes", None)
        .map_err(|error| Failure::internal(format!("cannot query block nodes: {error}")))?;
    Ok(json!({"disk": disk, "on": node_present(&nodes, &error_node)}))
}

fn writable_disk(launch: &Launch, disk: u64) -> bool {
    if disk == 0 {
        return matches!(launch.main, MainDisk::Disk { .. });
    }
    launch
        .disks
        .get(disk as usize - 1)
        .map(|item| matches!(item, ExtraDisk::Blank { .. }))
        .unwrap_or(false)
}

fn node_present(nodes: &Value, name: &str) -> bool {
    nodes.as_array().is_some_and(|array| {
        array
            .iter()
            .any(|node| node.get("node-name").and_then(Value::as_str) == Some(name))
    })
}

pub fn balloon(state_dir: &Path, instance: &str, action: BalloonAction) -> Result<Value, Failure> {
    let state = state::requiring(state_dir, instance)?;
    if !state::running(&state) {
        return Err(Failure::not_running("the target is not running"));
    }
    let launch = read_launch(state_dir)?;
    if launch.version != 2 {
        return Err(Failure::unsupported("this target has no balloon"));
    }
    let _qmp_lock = lock::lock(
        &state_dir.join("qmp.lock"),
        QMP_LOCK,
        "the management interface",
    )?;
    let mut qmp = Qmp::open(&state::qmp_socket(state_dir), QMP_TIMEOUT)?;
    if let BalloonAction::Set(mb) = action {
        qmp.call(
            "balloon",
            Some(json!({"value": mb.saturating_mul(1024 * 1024)})),
        )
        .map_err(|error| Failure::internal(format!("cannot set the balloon: {error}")))?;
    }
    let actual = qmp
        .call("query-balloon", None)
        .map_err(|error| Failure::internal(format!("cannot query the balloon: {error}")))?
        .get("actual")
        .and_then(Value::as_u64)
        .ok_or_else(|| Failure::internal("the balloon query has no actual size"))?;
    Ok(json!({"actual_mb": actual / (1024 * 1024)}))
}

pub fn clock(state_dir: &Path, instance: &str, offset_ms: i64) -> Result<Value, Failure> {
    if offset_ms.unsigned_abs() > CLOCK_LIMIT_MS as u64 {
        return Err(Failure::invalid(
            "the clock offset must be within 100 years",
        ));
    }
    let _lock = lock::lock(
        &lock::state_lock_path(state_dir),
        Duration::from_secs(2),
        "the target state directory",
    )?;
    let state = state::requiring(state_dir, instance)?;
    if state::running(&state) {
        return Err(Failure::running("the target is running; stop it first"));
    }
    let path = state::launch_path(state_dir);
    let bytes = fs::read(&path)
        .map_err(|_| Failure::internal("the target state has no readable launch.json"))?;
    let launch = launch::parse(bytes.clone())?;
    if launch.version != 2 {
        return Err(Failure::unsupported("this target has no movable clock"));
    }
    let mut value: Value = serde_json::from_slice(&bytes)
        .map_err(|_| Failure::internal("launch.json is not valid JSON"))?;
    value["clock_offset_ms"] = json!(offset_ms);
    util::atomic_write(
        &path,
        &serde_json::to_vec(&value).map_err(|_| Failure::internal("cannot encode launch.json"))?,
    )
    .map_err(|error| Failure::internal(format!("cannot write launch.json: {error}")))?;
    Ok(json!({"clock_offset_ms": offset_ms}))
}

pub fn status_extras(state_dir: &Path, launch: &Launch, running: bool) -> Value {
    if launch.version != 2 {
        return Value::Null;
    }
    if !running {
        return json!({
            "paused_reason": null,
            "balloon_mb": null,
            "disk_errors": [],
            "links": [],
        });
    }
    let mut extras = json!({
        "paused_reason": null,
        "balloon_mb": null,
        "disk_errors": [],
        "links": [],
    });
    let lock = lock::lock(
        &state_dir.join("qmp.lock"),
        QMP_LOCK,
        "the management interface",
    );
    if let Ok(_guard) = lock {
        if let Ok(mut qmp) = Qmp::open(&state::qmp_socket(state_dir), QMP_TIMEOUT) {
            if let Ok(status) = qmp.call("query-status", None) {
                let raw = status.get("status").and_then(Value::as_str).unwrap_or("");
                if raw == "io-error" {
                    extras["state"] = json!("paused");
                    extras["paused_reason"] = json!("io_error");
                } else if !raw.is_empty() && raw != "running" {
                    extras["message"] = json!(raw);
                }
            }
            if let Ok(balloon) = qmp.call("query-balloon", None) {
                if let Some(actual) = balloon.get("actual").and_then(Value::as_u64) {
                    extras["balloon_mb"] = json!(actual / (1024 * 1024));
                }
            }
            if let Ok(nodes) = qmp.call("query-named-block-nodes", None) {
                let mut errors: Vec<u64> = nodes
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|node| {
                        node.get("node-name")
                            .and_then(Value::as_str)
                            .and_then(|name| name.strip_prefix('d'))
                            .and_then(|rest| rest.strip_suffix("-err"))
                            .and_then(|number| number.parse::<u64>().ok())
                    })
                    .collect();
                errors.sort_unstable();
                extras["disk_errors"] = json!(errors);
            }
        }
    }
    extras["links"] = links_status(state_dir, launch);
    extras
}

fn links_status(state_dir: &Path, launch: &Launch) -> Value {
    let unplugged = read_links(state_dir);
    let mut links = Vec::new();
    for (index, nic) in launch.nics.iter().enumerate() {
        let number = index as u64 + 1;
        let ifb = net::ifb_name(&nic.tap, index + 1);
        let conditions = net::run_tc(["qdisc", "show", "dev", &nic.tap])
            .map(|text| text.lines().any(|line| line.contains("netem")))
            .unwrap_or(false)
            || net::run_tc(["qdisc", "show", "dev", &ifb])
                .map(|text| text.lines().any(|line| line.contains("netem")))
                .unwrap_or(false);
        links.push(json!({
            "nic": number,
            "unplugged": unplugged.get(&number).copied().unwrap_or(false),
            "conditions": conditions,
        }));
    }
    json!(links)
}

fn read_launch(state_dir: &Path) -> Result<Launch, Failure> {
    let bytes = fs::read(state::launch_path(state_dir))
        .map_err(|_| Failure::internal("the target state has no readable launch.json"))?;
    launch::parse(bytes)
}

fn read_links(state_dir: &Path) -> std::collections::BTreeMap<u64, bool> {
    let mut result = std::collections::BTreeMap::new();
    let Ok(bytes) = fs::read(state_dir.join("links.json")) else {
        return result;
    };
    let Ok(value) = serde_json::from_slice::<Value>(&bytes) else {
        return result;
    };
    if let Some(array) = value.as_array() {
        for item in array {
            if let (Some(nic), Some(unplugged)) = (
                item.get("nic").and_then(Value::as_u64),
                item.get("unplugged").and_then(Value::as_bool),
            ) {
                result.insert(nic, unplugged);
            }
        }
    }
    result
}

fn write_links(
    state_dir: &Path,
    links: &std::collections::BTreeMap<u64, bool>,
) -> Result<(), Failure> {
    let values: Vec<Value> = links
        .iter()
        .map(|(nic, unplugged)| json!({"nic": nic, "unplugged": unplugged}))
        .collect();
    let bytes = serde_json::to_vec(&Value::Array(values))
        .map_err(|_| Failure::internal("cannot encode links.json"))?;
    util::atomic_write(&state_dir.join("links.json"), &bytes)
        .map_err(|error| Failure::internal(format!("cannot write links.json: {error}")))
}
