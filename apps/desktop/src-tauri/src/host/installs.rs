//! Machines a person installs from a disc, the local images that come of
//! them, and growing disks (design 0031).
//!
//! Every method here is the user's own: the runtime refuses it to whoever
//! asks on the socket, and the window is the one place it is asked from.

use serde_json::{json, Value};
use sysemble_api::{InstallListResult, InstallStatus};

use super::dashboard::UiError;
use super::{window_params, ActionResult, DesktopApp};

impl DesktopApp {
    /// The installations under way. Not through the page's reading path: that
    /// one takes only what an agent could read, too. The page asks for it on
    /// every turn, so only what goes wrong is traced.
    pub fn install_list(&self) -> ActionResult {
        self.listed("install.list")
    }

    /// Begin to install a system from the disc at `iso`. Without `cpus` and
    /// `memory_mb` the runtime takes its own. It answers when the disc has
    /// been read through and the machine runs.
    pub fn install_start(
        &self,
        name: &str,
        iso: &str,
        disk_gb: u64,
        cpus: Option<u32>,
        memory_mb: Option<u64>,
    ) -> ActionResult {
        let mut params = json!({ "name": name, "iso": iso, "disk_gb": disk_gb });
        if let Some(cpus) = cpus {
            params["cpus"] = json!(cpus);
        }
        if let Some(memory_mb) = memory_mb {
            params["memory_mb"] = json!(memory_mb);
        }
        self.action("install.start", params)
    }

    /// The window of an installation machine, as `target_window`.
    pub fn install_window(
        &self,
        name: &str,
        action: &str,
        fullscreen: Option<bool>,
    ) -> ActionResult {
        self.action(
            "install.window",
            window_params(json!({ "name": name, "action": action }), fullscreen),
        )
    }

    /// Press the power button and wait for the machine to end; `force` cuts
    /// its power instead. The one never becomes the other by itself.
    pub fn install_stop(&self, name: &str, force: bool) -> ActionResult {
        self.action("install.stop", json!({ "name": name, "force": force }))
    }

    /// Start a stopped installation machine again, with the disc or without.
    pub fn install_resume(&self, name: &str, disc: bool) -> ActionResult {
        self.action("install.resume", json!({ "name": name, "disc": disc }))
    }

    /// Add an empty disk of `size_gb`, or the stick image at `image`. What
    /// does not go together the runtime refuses.
    pub fn install_attach(
        &self,
        name: &str,
        size_gb: Option<u64>,
        image: Option<&str>,
        readonly: Option<bool>,
    ) -> ActionResult {
        let mut params = json!({ "name": name });
        if let Some(size_gb) = size_gb {
            params["size_gb"] = json!(size_gb);
        }
        if let Some(image) = image {
            params["image"] = json!(image);
        }
        if let Some(readonly) = readonly {
            params["readonly"] = json!(readonly);
        }
        self.action("install.attach", params)
    }

    /// Take a disk away: an empty one is deleted with what is on it, the
    /// file of a stick is left as it is.
    pub fn install_detach(&self, name: &str, disk: &str) -> ActionResult {
        self.action("install.detach", json!({ "name": name, "disk": disk }))
    }

    pub fn install_grow(&self, name: &str, disk_gb: u64) -> ActionResult {
        self.action("install.grow", json!({ "name": name, "disk_gb": disk_gb }))
    }

    /// Shut the machine down and make its disk a local image. It answers
    /// when the image is there; `install_list` tells how far it is.
    pub fn install_finish(&self, name: &str) -> ActionResult {
        self.action("install.finish", json!({ "name": name }))
    }

    pub fn install_abandon(&self, name: &str) -> ActionResult {
        self.action("install.abandon", json!({ "name": name }))
    }

    /// The local images: what installations have come to. As `install_list`.
    pub fn image_list(&self) -> ActionResult {
        self.listed("image.list")
    }

    pub fn image_rm(&self, name: &str) -> ActionResult {
        self.action("image.rm", json!({ "name": name }))
    }

    pub fn image_grow(&self, name: &str, disk_gb: u64) -> ActionResult {
        self.action("image.grow", json!({ "name": name, "disk_gb": disk_gb }))
    }

    /// Grow the main disk of a stopped workspace.
    pub fn env_grow(&self, env: &str, disk_gb: u64) -> ActionResult {
        self.action("env.grow", json!({ "env": env, "disk_gb": disk_gb }))
    }

    fn listed(&self, method: &str) -> ActionResult {
        match self.call(method, json!({})) {
            Ok(data) => ActionResult::ok(data),
            Err(error) => {
                self.trace(&format!("{method} -> {}", error.code.as_str()));
                ActionResult::err(UiError::from_api(method, error))
            }
        }
    }

    /// The installations, for the question before quitting.
    pub(super) fn list_installs(&self) -> (Vec<InstallStatus>, Option<UiError>) {
        const METHOD: &str = "install.list";
        let read = |value: Value| {
            serde_json::from_value::<InstallListResult>(value)
                .map(|result| result.installs)
                .map_err(|error| {
                    UiError::internal(METHOD, format!("unexpected result shape: {error}"))
                })
        };
        match self
            .call(METHOD, json!({}))
            .map_err(|error| UiError::from_api(METHOD, error))
            .and_then(read)
        {
            Ok(installs) => (installs, None),
            Err(error) => (Vec::new(), Some(error)),
        }
    }
}
