//! Installing a system from a disc into a new local image, local images, and
//! growing disks (design 0031). Everything here is the user's own: no method
//! has a command-line entry and none is answered on the socket.

use super::env::window_param_problems;
use super::*;
use crate::{Actor, THIS_COMPUTER};
use serde::Deserialize;

/// The largest main disk of an installation or a local image, in GiB: what a
/// peer target takes.
pub const INSTALL_DISK_GB_MAX: u64 = 64;

/// The largest main disk of a workspace, in GiB.
pub const ENV_DISK_GB_MAX: u64 = 1024;

/// The most disks beside the main one: of an installation, and of a peer
/// target.
pub const EXTRA_DISKS_MAX: usize = 4;

/// What an installation gets when the request does not say.
pub const INSTALL_CPUS_DEFAULT: u32 = 2;
pub const INSTALL_MEMORY_MB_DEFAULT: u64 = 4096;

/// What a definition's `image` starts with when it names a local image.
pub const LOCAL_IMAGE_PREFIX: &str = "local:";

/// The name of the local image `image` refers to; `None` when it is a path.
/// The name may still be one no image can have.
pub fn local_image_name(image: &str) -> Option<&str> {
    image.strip_prefix(LOCAL_IMAGE_PREFIX)
}

// ---------------------------------------------------------------------------
// Parameters
// ---------------------------------------------------------------------------

/// Parameters of `install.start`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstallStartParams {
    /// 安装的名字，也是装完之后本机镜像的名字；规则同工位名。
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub name: String,
    /// 安装盘（ISO 文件）在宿主上的绝对路径。
    pub iso: String,
    /// 新盘的大小，单位 GiB。
    #[schemars(range(min = 1, max = 64))]
    pub disk_gb: u64,
    /// 处理器个数，默认 2。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 8))]
    pub cpus: Option<u32>,
    /// 内存，单位 MiB，默认 4096；计入宿主的内存预算。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 512))]
    pub memory_mb: Option<u64>,
}

impl MethodParams for InstallStartParams {
    fn example() -> Value {
        json!({"name": "deb", "iso": "/Users/me/Downloads/debian.iso", "disk_gb": 20})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        absolute_path_problem(params, "iso")
    }
}

/// Parameters of `install.list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstallListParams {
    /// 只看这一个。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub name: Option<String>,
}

impl MethodParams for InstallListParams {
    fn example() -> Value {
        json!({})
    }
}

/// Parameters of `install.window`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstallWindowParams {
    /// 安装的名字。
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub name: String,
    /// `open`：打开窗口，已经开着就提到最前；`close`：收起窗口。
    pub action: WindowAction,
    /// 进入（`true`）或退出（`false`）全屏；只能和 `open` 一起给。不给时，新开的窗口不全屏，开着的窗口不变。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fullscreen: Option<bool>,
}

impl MethodParams for InstallWindowParams {
    fn example() -> Value {
        json!({"name": "deb", "action": "open"})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        window_param_problems(params)
    }
}

/// Parameters of `install.stop`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstallStopParams {
    /// 安装的名字。
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub name: String,
    /// `true`：直接断电。不给或 `false`：按一下电源键，等它自己关机；没关就拒绝，不会改成断电。
    #[serde(default)]
    pub force: bool,
}

impl MethodParams for InstallStopParams {
    fn example() -> Value {
        json!({"name": "deb"})
    }

    fn defaults() -> Value {
        json!({"force": false})
    }
}

/// Parameters of `install.resume`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstallResumeParams {
    /// 安装的名字。
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub name: String,
    /// `true`：挂着安装盘起；`false`：弹出安装盘再起。
    pub disc: bool,
}

impl MethodParams for InstallResumeParams {
    fn example() -> Value {
        json!({"name": "deb", "disc": false})
    }
}

/// Parameters of `install.attach`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstallAttachParams {
    /// 安装的名字。
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub name: String,
    /// 加一块这么大的空盘，单位 GiB。与 `image` 只能给一个。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 64))]
    pub size_gb: Option<u64>,
    /// 当作 U 盘挂上的盘镜像文件（裸盘或 ISO）在宿主上的绝对路径。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// 与 `image` 一起必填。`false` 时客户机写的内容直接写进那个文件。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub readonly: Option<bool>,
}

impl MethodParams for InstallAttachParams {
    fn example() -> Value {
        json!({"name": "deb", "size_gb": 8})
    }

    fn semantic_checks(params: &Value) -> Vec<String> {
        let given = |name: &str| params.get(name).is_some_and(|value| !value.is_null());
        let mut problems = Vec::new();
        if given("size_gb") == given("image") {
            problems.push(
                "/params: write exactly one of `size_gb` (an empty disk) and `image` (an existing image)"
                    .to_string(),
            );
        }
        if given("image") != given("readonly") {
            problems.push(
                "/params/readonly: goes with `image`, and has to be given with it".to_string(),
            );
        }
        problems.extend(absolute_path_problem(params, "image"));
        problems
    }
}

/// Parameters of `install.detach`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstallDetachParams {
    /// 安装的名字。
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub name: String,
    /// 安装的状态里那块盘的编号（`id`）。
    #[schemars(regex(pattern = "^d[0-9]{1,6}$"))]
    pub disk: String,
}

impl MethodParams for InstallDetachParams {
    fn example() -> Value {
        json!({"name": "deb", "disk": "d1"})
    }
}

/// Parameters of `install.grow` and `image.grow`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstallGrowParams {
    /// 安装或本机镜像的名字。
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub name: String,
    /// 主盘的新大小，单位 GiB；要比现在大。
    #[schemars(range(min = 1, max = 64))]
    pub disk_gb: u64,
}

impl MethodParams for InstallGrowParams {
    fn example() -> Value {
        json!({"name": "deb", "disk_gb": 40})
    }
}

/// Parameters of `image.grow`: those of `install.grow`.
pub type ImageGrowParams = InstallGrowParams;

/// Parameters of the methods that take a name and nothing else:
/// `install.finish`, `install.abandon` and `image.rm`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstallNameParams {
    /// 安装或本机镜像的名字。
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub name: String,
}

impl MethodParams for InstallNameParams {
    fn example() -> Value {
        json!({"name": "deb"})
    }
}

/// Parameters of `image.list`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImageListParams {}

impl MethodParams for ImageListParams {
    fn example() -> Value {
        json!({})
    }
}

/// Parameters of `env.grow`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvGrowParams {
    /// 工位名。
    #[schemars(regex(pattern = "^[a-z][a-z0-9-]{0,31}$"))]
    pub env: String,
    /// 主盘的新大小，单位 GiB；要比现在大。
    #[schemars(range(min = 1, max = 1024))]
    pub disk_gb: u64,
}

impl MethodParams for EnvGrowParams {
    fn example() -> Value {
        json!({"env": "dev", "disk_gb": 64})
    }
}

fn absolute_path_problem(params: &Value, field: &str) -> Vec<String> {
    match params.get(field).and_then(Value::as_str) {
        Some(path) if !path.starts_with('/') || path.contains('\0') => {
            vec![format!(
                "/params/{field}: must be an absolute path on {THIS_COMPUTER}"
            )]
        }
        _ => Vec::new(),
    }
}

// ---------------------------------------------------------------------------
// Results
// ---------------------------------------------------------------------------

/// What an installation is doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InstallState {
    Running,
    Stopped,
    /// Being made into a local image.
    Finishing,
}

/// The network of an installation. Only `none` today: a network card for the
/// time of the installation is a later package's (design 0031 §8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InstallNetwork {
    #[default]
    None,
}

/// The installer disc of an installation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstallDisc {
    pub path: String,
    /// 路径的最后一段。
    pub file: String,
    pub bytes: u64,
    pub sha256: String,
    /// 这次（停着时：下次）启动是否挂着它。
    pub attached: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InstallDiskKind {
    /// An empty disk the runtime made.
    Blank,
    /// A disk image of the user's, attached as removable storage.
    Removable,
}

/// A disk beside the main one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstallDisk {
    pub id: String,
    pub kind: InstallDiskKind,
    pub bytes: u64,
    /// 只有 `removable` 有：那个文件的路径。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub readonly: bool,
}

/// How far the digest of a disk or a disc has come.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstallProgress {
    pub done_bytes: u64,
    pub total_bytes: u64,
}

/// An installation: the result of every `install.*` method that leaves one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstallStatus {
    pub name: String,
    pub state: InstallState,
    pub created_at: String,
    pub cpus: u32,
    pub memory_mb: u64,
    /// 主盘的长度。
    pub disk_bytes: u64,
    pub disc: InstallDisc,
    pub disks: Vec<InstallDisk>,
    pub network: InstallNetwork,
    /// 起过几次。
    pub boots: u32,
    pub started_at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stopped_at: Option<String>,
    pub window: TargetWindowStatus,
    /// 只在 `finishing` 时有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<InstallProgress>,
}

/// What an installation that has only just been asked for is at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InstallPhase {
    /// The disc is read through for its digest.
    ReadingDisc,
    /// The disc has been read; the disk is made and the machine started.
    Starting,
}

/// The installer disc of an installation that is only beginning: it has no
/// digest yet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstallBeginningDisc {
    pub path: String,
    /// 路径的最后一段。
    pub file: String,
    pub bytes: u64,
}

/// An `install.start` that has not come to an installation yet: there is
/// nothing on the disk, and should it fail nothing is left.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstallBeginning {
    pub name: String,
    pub phase: InstallPhase,
    /// 什么时候要求开始的。
    pub since: String,
    pub cpus: u32,
    pub memory_mb: u64,
    /// 主盘将有的长度。
    pub disk_bytes: u64,
    pub disc: InstallBeginningDisc,
    /// 安装盘读到哪里。
    pub progress: InstallProgress,
}

/// An installation of which nothing can be told because one of its files
/// cannot be read. It can still be abandoned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstallUnreadable {
    pub name: String,
    /// 读不出来的那个文件的绝对路径。
    pub file: String,
    /// 为什么读不出来。
    pub why: String,
}

/// Result of `install.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstallListResult {
    pub installs: Vec<InstallStatus>,
    /// 刚要求开始、还在读安装盘或正在启动的；没有就不写。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beginning: Vec<InstallBeginning>,
    /// 记录读不出来的；没有就不写。只看一个时，读不出来是一个错误。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unreadable: Vec<InstallUnreadable>,
}

/// Result of `install.window`: the same shape as `env.window`'s.
pub type InstallWindowResult = EnvWindowResult;

/// Result of `install.abandon` and `image.rm`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct InstallRemovedResult {
    pub name: String,
    pub removed: bool,
}

/// The disc a local image was installed from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LocalImageIso {
    pub file: String,
    pub sha256: String,
}

/// A local image: the result of `install.finish` and `image.grow`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LocalImage {
    pub name: String,
    /// 定义里 `image` 该写的值。
    pub reference: String,
    pub bytes: u64,
    pub sha256: String,
    pub created_at: String,
    pub created_by: Actor,
    pub iso: LocalImageIso,
    /// 安装时用的处理器个数与内存。
    pub cpus: u32,
    pub memory_mb: u64,
    /// 只在正在扩容时有：现在的盘和扩容之后的盘各要读一遍，一共读到哪里。大小与摘要在做完之前还是原来的。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<InstallProgress>,
}

/// Result of `image.list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImageListResult {
    pub images: Vec<LocalImage>,
}

/// Result of `env.grow`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EnvGrowResult {
    pub env: String,
    pub disk_bytes_before: u64,
    pub disk_bytes: u64,
    /// 工位里还要做什么，以及恢复到更早的冻结点意味着什么。
    pub note: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::validate::check_params;

    const METHODS_OF_THE_USER: [&str; 14] = [
        "install.start",
        "install.list",
        "install.window",
        "install.stop",
        "install.resume",
        "install.attach",
        "install.detach",
        "install.grow",
        "install.finish",
        "install.abandon",
        "image.list",
        "image.rm",
        "image.grow",
        "env.grow",
    ];

    fn problems(method: &str, params: Value) -> Vec<String> {
        check_params(crate::find(method).expect(method), &params)
    }

    #[test]
    fn every_method_is_the_users_own_and_has_no_command_line_entry() {
        for method in METHODS_OF_THE_USER {
            let spec = crate::find(method).expect(method);
            assert!(spec.requires_user, "{method}");
            assert_eq!(spec.read_only, method.ends_with(".list"), "{method}");
            assert!(spec.cli.is_none() && spec.cli_args.is_empty(), "{method}");
        }
    }

    #[test]
    fn the_parameters_are_held_to_their_ranges() {
        let start = |change: Value| {
            let mut params = InstallStartParams::example();
            for (key, value) in change.as_object().unwrap() {
                params[key] = value.clone();
            }
            problems("install.start", params)
        };
        assert!(start(json!({})).is_empty());
        assert!(start(json!({"cpus": 8, "memory_mb": 512, "disk_gb": 64})).is_empty());
        for (change, word) in [
            (json!({"name": "Deb"}), "/params/name"),
            (json!({"name": "a/b"}), "/params/name"),
            (json!({"iso": "debian.iso"}), "/params/iso"),
            (json!({"iso": "~/debian.iso"}), "/params/iso"),
            (json!({"disk_gb": 0}), "/params/disk_gb"),
            (json!({"disk_gb": 65}), "/params/disk_gb"),
            (json!({"cpus": 9}), "/params/cpus"),
            (json!({"memory_mb": 511}), "/params/memory_mb"),
            // The place for a network is left in the design, not here.
            (json!({"network": "on"}), "/params/network"),
            (json!({"env": "dev"}), "/params/env"),
        ] {
            let found = start(change.clone());
            assert!(
                found.iter().any(|problem| problem.contains(word)),
                "{change}: {found:?}"
            );
        }
    }

    #[test]
    fn a_disk_to_attach_is_empty_or_an_image_said_to_be_writable_or_not() {
        let attach = |rest: Value| {
            let mut params = json!({"name": "deb"});
            for (key, value) in rest.as_object().unwrap() {
                params[key] = value.clone();
            }
            problems("install.attach", params)
        };
        for good in [
            json!({"size_gb": 8}),
            json!({"image": "/tmp/stick.img", "readonly": true}),
            json!({"image": "/tmp/stick.img", "readonly": false}),
        ] {
            assert!(attach(good.clone()).is_empty(), "{good}");
        }
        for bad in [
            json!({}),
            json!({"size_gb": 8, "image": "/tmp/stick.img", "readonly": true}),
            json!({"size_gb": 8, "readonly": true}),
            json!({"image": "/tmp/stick.img"}),
            json!({"image": "stick.img", "readonly": true}),
            json!({"size_gb": 65}),
        ] {
            assert!(!attach(bad.clone()).is_empty(), "{bad}");
        }
    }

    #[test]
    fn starting_again_says_whether_the_disc_is_in() {
        assert!(problems("install.resume", json!({"name": "deb"}))
            .iter()
            .any(|problem| problem.contains("`disc`")));
        assert!(problems(
            "install.window",
            json!({"name": "deb", "action": "close", "fullscreen": true})
        )
        .iter()
        .any(|problem| problem.contains("/params/fullscreen")));
    }

    #[test]
    fn a_local_image_is_named_with_a_prefix_no_path_is_taken_for() {
        assert_eq!(local_image_name("local:deb"), Some("deb"));
        assert_eq!(local_image_name("local/deb"), None);
        assert_eq!(local_image_name("out/local:deb"), None);
    }
}
