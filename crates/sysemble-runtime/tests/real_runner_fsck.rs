//! Real-machine helper for M1-9c disk cleanliness checks. `#[ignore]`d: it
//! starts a real validation machine and must be run explicitly with env vars.
//!
//! M19_CHECK_HOME     temporary SYSEMBLE_HOME for the runner (created empty)
//! M19_IMAGE_ROOT     directory containing `0.4.1/` (or the configured ref)
//! M19_CHECKPOINT_DISK checkpoint disk image
//! M19_LIVE_COPY      `cp -c` copy of a running workspace disk
//!
//! It attaches both read-only as /dev/vdb and /dev/vdc and runs `e2fsck -fn`.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use sysemble_runtime::runner::{Runner, RunnerSpec};
use sysemble_runtime::server::event::EventSink;
use sysemble_runtime::supervisor::{BudgetLimits, HostNetwork, Supervisor, SupervisorConfig};

#[test]
#[ignore]
fn real_runner_e2fsck_checkpoint_and_live_copy() {
    let home = PathBuf::from(std::env::var("M19_CHECK_HOME").expect("M19_CHECK_HOME"));
    let image_root = PathBuf::from(std::env::var("M19_IMAGE_ROOT").expect("M19_IMAGE_ROOT"));
    let checkpoint =
        PathBuf::from(std::env::var("M19_CHECKPOINT_DISK").expect("M19_CHECKPOINT_DISK"));
    let live = PathBuf::from(std::env::var("M19_LIVE_COPY").expect("M19_LIVE_COPY"));
    let helper = PathBuf::from(std::env::var("M19_HELPER").expect("M19_HELPER"));
    let guest_tool = PathBuf::from(std::env::var("M19_GUEST_TOOL").expect("M19_GUEST_TOOL"));
    let mut config = SupervisorConfig::new(&home);
    config.helper_program = helper;
    config.image_root = image_root;
    config.guest_tool = Some(guest_tool);
    config.network = HostNetwork::from_env();
    config.limits = BudgetLimits {
        max_count: 10,
        max_memory_mb: 16_384,
    };
    let supervisor = Arc::new(Supervisor::new(config).expect("supervisor"));
    let runner = Runner::start(&supervisor, RunnerSpec::new(vec![checkpoint, live]))
        .expect("start validation machine");
    let events = EventSink::discard("m19-fsck");
    for (name, dev) in [("checkpoint", "/dev/vdb"), ("live-copy", "/dev/vdc")] {
        let output = runner
            .run(
                &[
                    "sudo".to_string(),
                    "/sbin/e2fsck".to_string(),
                    "-fn".to_string(),
                    dev.to_string(),
                ],
                Duration::from_secs(60),
                &events,
            )
            .expect("run e2fsck");
        println!(
            "=== {name} {dev} exit={} stdout={} stderr={}",
            output.exit_code, output.stdout, output.stderr
        );
        assert_eq!(output.exit_code, 0, "{name} e2fsck exit");
    }
    runner.destroy();
    std::fs::remove_dir_all(&home).ok();
}
