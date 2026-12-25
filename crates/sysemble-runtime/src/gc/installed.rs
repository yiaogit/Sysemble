//! What a person installed from a disc (design 0031): the local images in
//! `local-images/`, and the installations under way in `installs/`. `gc`
//! removes neither, and says what they take. An installation under way is
//! the user's own business, so only the user is told that there is one.

use std::fs;
use std::path::Path;

use super::carried::on_disk;
use super::{GcOptions, Plan};
use crate::i18n::fill;

/// The images, or the installations: their names, and what they take with
/// holes left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Installed {
    names: Vec<String>,
    on_disk: u64,
}

impl Installed {
    /// Those in `<home>/<dir>`, whether or not they can be read; `None` when
    /// there is none.
    fn look(home: &Path, dir: &str) -> Option<Self> {
        let mut found = Self {
            names: Vec::new(),
            on_disk: 0,
        };
        for entry in fs::read_dir(home.join(dir)).into_iter().flatten().flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            if sysemble_api::is_env_name(&name) {
                found.on_disk += on_disk(&entry.path());
                found.names.push(name);
            }
        }
        found.names.sort();
        (!found.names.is_empty()).then_some(found)
    }

    pub(crate) fn images(home: &Path) -> Option<Self> {
        Self::look(home, "local-images")
    }

    pub(crate) fn installations(home: &Path) -> Option<Self> {
        Self::look(home, "installs")
    }

    fn said(&self, sentence: &str) -> String {
        fill(
            sentence,
            &[
                ("count", &self.names.len()),
                ("names", &self.names.join(", ")),
                ("bytes", &self.on_disk),
            ],
        )
    }

    /// For `doctor`: how many `what`, and what becomes of them.
    pub(crate) fn doctor_line(&self, what: &str, until: &str) -> String {
        format!(
            "{} {what}, {} bytes on disk; kept until {until} ({})",
            self.names.len(),
            self.on_disk,
            self.names.join(", ")
        )
    }
}

pub(super) fn plan(home: &Path, options: &GcOptions, plan: &mut Plan) {
    if let Some(images) = Installed::images(home) {
        plan.skip(
            "local-images",
            images.said("保留：本机镜像 {count} 份（{names}），占用磁盘 {bytes} 字节；不自动回收。不要了，由用户在 App 里删"),
        );
    }
    if let Some(installs) = Installed::installations(home).filter(|_| options.for_the_user) {
        plan.skip(
            "installs",
            installs.said("保留：没有做完的安装 {count} 个（{names}），占用磁盘 {bytes} 字节；不自动回收。由用户在 App 里完成或放弃"),
        );
    }
}
