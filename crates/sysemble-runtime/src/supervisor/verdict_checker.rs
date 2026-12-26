//! The checker machine as a sealed verdict uses it (MP2b contract): which
//! image, the room it takes, making one for a verdict, and what the evidence
//! says of it. What the machine is and how it is spoken to is
//! [`crate::target::peer::checker`].

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::json;
use sysemble_api::{ApiError, CheckDefinition, ErrorCode, InputFile, TargetDefinition};

use super::own_images::TakenOwnImage;
use super::targets::peer_network_port;
use super::Supervisor;
use crate::evidence::Staging;
use crate::home::HomeLayout;
use crate::target::peer::checker::image::{self, CheckerImage};
use crate::target::peer::checker::{self, payload, Checker, Patience};
use crate::target::peer::net::Config as LinkAddresses;
use crate::target::peer::{PeerDriver, PEER_DIR};

/// What a test or a development host says about checkers.
#[derive(Debug, Clone, Default)]
pub struct CheckerSettings {
    /// The directory of the image to use before any other.
    pub image_dir: Option<PathBuf>,
    pub patience: Patience,
}

/// What `machine.devices.network` of the evidence says of the card of a
/// judged machine that has one.
pub(super) const INTERNAL_LINK: &str = "virtio-net, internal link to the checker only";

/// The limitation of a verdict with a checker, instead of the two of one
/// without.
pub(super) const WITH_A_CHECKER: &str = "这次判定另起了一台检验机，它拿着 SSH 客户端；被测机是平级虚拟机，它唯一的网卡只接到检验机（见 checker/checker.json）";

/// A verdict's checker, and what it was made of.
pub(super) struct VerdictChecker {
    pub(super) checker: Arc<Checker>,
    image: CheckerImage,
}

impl Supervisor {
    /// The image of a verdict's checker (contract items 3 and 5), or that
    /// this host has none.
    pub(super) fn checker_image(&self) -> Result<CheckerImage, ApiError> {
        self.checker_image_here()
            .map_err(|error| self.image_missing(error))
    }

    /// The same, for one who only looks (`doctor`).
    pub(super) fn checker_image_here(&self) -> Result<CheckerImage, ApiError> {
        let settings = &self.config.checker;
        self.own_image(&image::KIND, settings.image_dir.as_deref())
            .map_err(|reasons| {
                ApiError::new(
                    ErrorCode::SysembleHostUnsupported,
                    format!(
                        "this check goes into a peer target, and a sealed verdict does that from a checker machine whose image (`{}`) is not on this host: {reasons}",
                        image::KIND.reference()
                    ),
                )
                .with_next(format!(
                    "build it with engine/vm/checker/build-checker.sh and put it under $SYSEMBLE_HOME/images/{}/, or self-test the check with `check run`",
                    image::KIND.dir_name()
                ))
            })
    }

    /// Take the image into the artifact store, and see that it is the one
    /// its manifest names.
    pub(super) fn take_checker_image(
        &self,
        keep_going: &dyn Fn() -> bool,
    ) -> Result<TakenOwnImage, ApiError> {
        self.take_own_image(&image::KIND, self.checker_image()?, keep_going)
    }

    /// Put the disk of a verdict's checker in place under `runner_dir`, with
    /// what this verdict needs at its end. The random string that goes with
    /// it is returned; it is nowhere else.
    pub(super) fn provision_checker(
        &self,
        runner_dir: &Path,
        taken: &TakenOwnImage,
        check: &CheckDefinition,
        target: &TargetDefinition,
        inputs: &[InputFile],
        keep_going: &dyn Fn() -> bool,
    ) -> Result<String, ApiError> {
        let nonce = crate::target::launch::Instance::generate().to_string();
        let store = self.artifacts();
        let payload = checker::payload_of(&nonce, check, target, &|path| {
            inputs
                .iter()
                .find(|input| input.path == path)
                .map(|input| payload::Source {
                    path: store.path_of(&input.sha256),
                    sha256: input.sha256.clone(),
                })
        })
        .map_err(ApiError::internal)?;
        let dir = checker::dir_in(runner_dir).join(PEER_DIR);
        super::verdicts::make_private_dir(&dir)?;
        super::verdicts::place_verdict_disk(
            &taken.file,
            taken.bytes,
            taken.on_disk,
            &dir,
            keep_going,
            self.config.peer_verdict_force_copy,
            None,
        )?;
        checker::provision(&dir, &payload).map_err(|error| {
            ApiError::internal(format!(
                "what the checker needs could not be put on its disk: {error}"
            ))
        })?;
        Ok(nonce)
    }

    /// Start the checker of a verdict, which may look at `ports` of the
    /// machine being judged and at no others. One that does not start is there all
    /// the same, and says so when it is used (contract item 13).
    pub(super) fn start_checker(
        &self,
        runner_dir: &Path,
        job: &str,
        nonce: &str,
        taken: TakenOwnImage,
        ports: BTreeSet<u16>,
    ) -> VerdictChecker {
        let driver = PeerDriver::new(
            &checker::dir_in(runner_dir),
            None,
            &super::peers::checker_label(job),
            Arc::clone(&self.peers),
            self.peer_host(),
        )
        .with_socket_stem(HomeLayout::new(&self.config.home).peer_socket_stem())
        .preloaded();
        VerdictChecker {
            checker: Checker::start_naming(driver, nonce, self.config.checker.patience, ports),
            image: taken.image,
        }
    }
}

impl VerdictChecker {
    /// `checker/checker.json` and `checker/console.log` (contract item 17).
    /// Called once the checker has been stopped.
    pub(super) fn write_record(
        &self,
        staging: &Staging,
        target: &TargetDefinition,
    ) -> std::io::Result<()> {
        let manifest = &self.image.manifest;
        let net = LinkAddresses::default();
        let side = |port: u16| {
            json!({
                "gateway": net.gateway.to_string(),
                "address": net.guest.to_string(),
                "port": port,
            })
        };
        let summary = self.checker.summary();
        let mut record = json!({
            "version": 1,
            "image": {
                "name": manifest.name,
                "version": manifest.version,
                "sha256": manifest.disk.sha256,
            },
            "protocol": checker::PROTOCOL,
            "cpus": checker::CPUS,
            "memory_mb": checker::MEMORY_MB,
            // Two networks of one machine each, with the runtime between.
            "link": {
                "checker": side(checker::LINK_PORT),
                "target": side(peer_network_port(target).unwrap_or_default()),
                "used": summary.link,
            },
            "requests": summary.requests,
            "answered_after_ms": summary.answered_after_ms,
            "boots": summary.boots,
            "broken": summary.broken,
        });
        // Only for a check that names ports: any other record stays as it was.
        if let Some(ports) = &summary.ports {
            record["link"]["ports"] = json!(ports);
        }
        let mut text = serde_json::to_vec_pretty(&record)?;
        text.push(b'\n');
        staging.write("checker/checker.json", &text)?;
        staging.write("checker/console.log", &self.checker.noise())
    }
}
