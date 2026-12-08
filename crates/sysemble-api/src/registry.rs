//! The method registry: one entry per method in contract K4.
//!
//! This table is the single index used by the runtime's dispatcher, the JSON
//! export (`spec/api/v1.json`), the generated skill guide and the tests. Adding
//! a method means adding types in [`crate::methods`], an entry here, and a
//! handler in the runtime; a registry-wide test fails if any of the three is
//! missing.
//!
//! The table also carries the two flags the runtime derives from one
//! "read-only" set (control exemption and operation-log recording), the params
//! field that names the target workspace, and enough command-line metadata for
//! the thin client to generate its parser and help without a second list.

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CliValueKind {
    /// A bare flag with no value.
    Bool,
    /// A string value.
    String,
    /// An integer value.
    Integer,
    /// A host path.
    Path,
    /// One value out of [`CliArg::choices`].
    Enum,
    /// Repeated `KEY=VALUE` pairs collected into an object.
    Map,
    /// A repeated list of strings.
    Strings,
    /// A script path, or `-` for standard input; the client reads the content
    /// into `field` and records the source in `origin`.
    FileOrStdin,
}

/// One command-line argument in the method registry.
///
/// `option: None` means a positional argument. `trailing` marks arguments that
/// must appear after `--`. `key_value` marks repeated `KEY=VALUE` arguments.
/// The runtime sees only the typed params object; this struct is for the thin
/// client and for the exported contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
pub struct CliArg {
    /// Parameter field filled by this argument.
    pub field: &'static str,
    /// Long option such as `--name`; `None` for a positional argument.
    pub option: Option<&'static str>,
    /// Value name shown in help, e.g. `N` or `K=V`.
    pub value_name: Option<&'static str>,
    /// How the client parses the value.
    pub kind: CliValueKind,
    /// Whether the argument is required on the command line.
    pub required: bool,
    /// Whether the argument may be repeated.
    pub repeatable: bool,
    /// Whether the argument belongs after `--`.
    pub trailing: bool,
    /// Whether the argument is a repeated `KEY=VALUE` pair.
    pub key_value: bool,
    /// Default for help text only. The client must not send a value the user
    /// did not give; the runtime applies the built-in default.
    pub default: Option<&'static str>,
    /// Allowed values for [`CliValueKind::Enum`].
    pub choices: &'static [&'static str],
    /// One-line help text.
    pub help: &'static str,
}

const ENV_POSITIONAL: CliArg = CliArg {
    field: "env",
    option: None,
    value_name: Some("N"),
    kind: CliValueKind::String,
    required: false,
    repeatable: false,
    trailing: false,
    key_value: false,
    default: None,
    choices: &[],
    help: "工位名；省略时如果本会话只有一个工位就用它",
};

const JOB_POSITIONAL: CliArg = CliArg {
    field: "job",
    option: None,
    value_name: Some("JOB"),
    kind: CliValueKind::String,
    required: true,
    repeatable: false,
    trailing: false,
    key_value: false,
    default: None,
    choices: &[],
    help: "任务号：j 加 10 个小写字母或数字",
};

const CHECKPOINT_REQUIRED: CliArg = CliArg {
    field: "checkpoint",
    option: None,
    value_name: Some("编号"),
    kind: CliValueKind::String,
    required: true,
    repeatable: false,
    trailing: false,
    key_value: false,
    default: None,
    choices: &[],
    help: "检查点编号：c 加递增整数",
};

const SCRIPT_POSITIONAL: CliArg = CliArg {
    field: "script",
    option: None,
    value_name: Some("脚本文件|-"),
    kind: CliValueKind::FileOrStdin,
    required: true,
    repeatable: false,
    trailing: false,
    key_value: false,
    default: None,
    choices: &[],
    help: "读取该文件（- 表示标准输入）作为 script 内容，并把来源写进 origin",
};

const ARGV_TRAILING: CliArg = CliArg {
    field: "argv",
    option: None,
    value_name: Some("ARG"),
    kind: CliValueKind::Strings,
    required: true,
    repeatable: true,
    trailing: true,
    key_value: false,
    default: None,
    choices: &[],
    help: "写在 -- 之后的命令和参数",
};

const CLI_NONE: &[CliArg] = &[];

const CLI_EVIDENCE_LIST: &[CliArg] = &[
    CliArg {
        field: "workspace",
        option: Some("--workspace"),
        value_name: Some("W"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "只看这个工位发起的判定",
    },
    CliArg {
        field: "verdict",
        option: Some("--verdict"),
        value_name: Some("V"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "只看 pass、fail 或 inconclusive",
    },
    CliArg {
        field: "image",
        option: Some("--image"),
        value_name: Some("H"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "镜像摘要前缀（至少 12 位十六进制）",
    },
    CliArg {
        field: "check",
        option: Some("--check"),
        value_name: Some("H"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "检验定义摘要前缀（至少 12 位十六进制）",
    },
    CliArg {
        field: "job",
        option: Some("--job"),
        value_name: Some("J"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "只看这个任务",
    },
    CliArg {
        field: "since",
        option: Some("--since"),
        value_name: Some("T"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "登记时间之后（含）",
    },
    CliArg {
        field: "until",
        option: Some("--until"),
        value_name: Some("T"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "登记时间之前（含）",
    },
    CliArg {
        field: "limit",
        option: Some("--limit"),
        value_name: Some("K"),
        kind: CliValueKind::Integer,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "最多返回多少条（1–1000）；给了别的筛选条件而不给它时取最近 100 条；什么条件都不给时列出全部",
    },
];

const CLI_EVIDENCE_GET: &[CliArg] = &[CliArg {
    field: "id",
    option: None,
    value_name: Some("证据编号"),
    kind: CliValueKind::String,
    required: true,
    repeatable: false,
    trailing: false,
    key_value: false,
    default: None,
    choices: &[],
    help: "证据的编号，例如 e7",
}];

const CLI_EVIDENCE_VERIFY: &[CliArg] = &[CliArg {
    field: "id",
    option: None,
    value_name: Some("证据编号"),
    kind: CliValueKind::String,
    required: false,
    repeatable: false,
    trailing: false,
    key_value: false,
    default: None,
    choices: &[],
    help: "只核对这一条；省略时核对全部",
}];
const CLI_ENV_POSITIONAL_ONLY: &[CliArg] = &[ENV_POSITIONAL];

const CLI_ENV_UP: &[CliArg] = &[
    CliArg {
        field: "name",
        option: Some("--name"),
        value_name: Some("N"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "工位名；省略时取仓库目录名规范化后的结果",
    },
    CliArg {
        field: "repo",
        option: Some("--repo"),
        value_name: Some("DIR"),
        kind: CliValueKind::Path,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "挂载进工位的仓库目录（宿主路径）",
    },
    CliArg {
        field: "file",
        option: Some("--file"),
        value_name: Some("env.yaml"),
        kind: CliValueKind::Path,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "可选的 env.yaml 路径",
    },
    CliArg {
        field: "cpus",
        option: Some("--cpus"),
        value_name: Some("N"),
        kind: CliValueKind::Integer,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: Some("4"),
        choices: &[],
        help: "vCPU 数，1–8",
    },
    CliArg {
        field: "memory_mb",
        option: Some("--memory-mb"),
        value_name: Some("MB"),
        kind: CliValueKind::Integer,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: Some("4096"),
        choices: &[],
        help: "内存，单位 MiB，2048–16384",
    },
    CliArg {
        field: "repo_mode",
        option: Some("--repo-mode"),
        value_name: Some("MODE"),
        kind: CliValueKind::Enum,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: Some("rw"),
        choices: &["rw", "ro", "none"],
        help: "仓库通道：读写、只读或不挂载",
    },
    CliArg {
        field: "network",
        option: Some("--network"),
        value_name: Some("MODE"),
        kind: CliValueKind::Enum,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: Some("on"),
        choices: &["on", "off"],
        help: "网络通道：可出网或断网",
    },
    CliArg {
        field: "from",
        option: Some("--from"),
        value_name: Some("工位:检查点"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "从一个节点另起一台（例如 dev:c4）；必须同时给 --name，不能与 --file 同用",
    },
];

const CLI_ENV_LIST: &[CliArg] = &[CliArg {
    field: "all",
    option: Some("--all"),
    value_name: None,
    kind: CliValueKind::Bool,
    required: false,
    repeatable: false,
    trailing: false,
    key_value: false,
    default: Some("false"),
    choices: &[],
    help: "把已归档的工位也列出来",
}];

const CLI_ENV_EXEC: &[CliArg] = &[
    ENV_POSITIONAL,
    CliArg {
        field: "timeout_s",
        option: Some("--timeout"),
        value_name: Some("秒"),
        kind: CliValueKind::Integer,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "超时秒数；到点由运行时计时",
    },
    CliArg {
        field: "env_vars",
        option: Some("--env"),
        value_name: Some("K=V"),
        kind: CliValueKind::Map,
        required: false,
        repeatable: true,
        trailing: false,
        key_value: true,
        default: None,
        choices: &[],
        help: "额外环境变量，可重复；键必须是合法环境变量名",
    },
    CliArg {
        field: "detach",
        option: Some("--detach"),
        value_name: None,
        kind: CliValueKind::Bool,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: Some("false"),
        choices: &[],
        help: "创建后台任务并立刻返回任务号",
    },
    ARGV_TRAILING,
];

const CLI_ENV_RUN: &[CliArg] = &[ENV_POSITIONAL, SCRIPT_POSITIONAL];

const CLI_ENV_CHECKPOINT: &[CliArg] = &[
    ENV_POSITIONAL,
    CliArg {
        field: "label",
        option: Some("--label"),
        value_name: Some("L"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "检查点的说明文字",
    },
    CliArg {
        field: "stage",
        option: Some("--stage"),
        value_name: Some("环节名"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "环节名；给了它，这个检查点就是一个里程碑",
    },
];

const CLI_ENV_RESTORE: &[CliArg] = &[ENV_POSITIONAL, CHECKPOINT_REQUIRED];

const CLI_ENV_DIFF: &[CliArg] = &[
    ENV_POSITIONAL,
    CliArg {
        field: "from",
        option: Some("--from"),
        value_name: Some("编号"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "作为比较基准的检查点；省略时先做临时检查点",
    },
    CliArg {
        field: "full",
        option: Some("--full"),
        value_name: None,
        kind: CliValueKind::Bool,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: Some("false"),
        choices: &[],
        help: "全量计算文件摘要",
    },
];

const CLI_ENV_FINISH: &[CliArg] = &[CliArg {
    field: "keep",
    option: Some("--keep"),
    value_name: Some("N"),
    kind: CliValueKind::Strings,
    required: false,
    repeatable: true,
    trailing: false,
    key_value: false,
    default: None,
    choices: &[],
    help: "要保留的工位名，可重复",
}];

const CLI_JOB_STATUS: &[CliArg] = &[JOB_POSITIONAL];

const CLI_JOB_LOGS: &[CliArg] = &[
    JOB_POSITIONAL,
    CliArg {
        field: "tail",
        option: Some("--tail"),
        value_name: Some("行数"),
        kind: CliValueKind::Integer,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "每路输出保留的最后行数",
    },
];

const CLI_JOB_WAIT: &[CliArg] = &[
    JOB_POSITIONAL,
    CliArg {
        field: "timeout_s",
        option: Some("--timeout"),
        value_name: Some("秒"),
        kind: CliValueKind::Integer,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: Some("60"),
        choices: &[],
        help: "最多等多少秒；超时不取消任务",
    },
];

const CLI_JOB_CANCEL: &[CliArg] = &[JOB_POSITIONAL];

const CLI_HISTORY_QUERY: &[CliArg] = &[
    CliArg {
        field: "env",
        option: Some("--env"),
        value_name: Some("N"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "只看某个工位的记录",
    },
    CliArg {
        field: "method",
        option: Some("--method"),
        value_name: Some("M"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "只看某个方法的记录，例如 env.exec",
    },
    CliArg {
        field: "since",
        option: Some("--since"),
        value_name: Some("T"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "UTC 时间戳、日期或相对时长（90s、15m、2h、7d）",
    },
    CliArg {
        field: "until",
        option: Some("--until"),
        value_name: Some("T"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "UTC 时间戳、日期或相对时长；含这一刻",
    },
    CliArg {
        field: "result",
        option: Some("--result"),
        value_name: Some("R"),
        kind: CliValueKind::Enum,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &["ok", "error"],
        help: "只看成功（ok）或不是成功（error）的记录",
    },
    CliArg {
        field: "limit",
        option: Some("--limit"),
        value_name: Some("K"),
        kind: CliValueKind::Integer,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: Some("100"),
        choices: &[],
        help: "最多返回多少条（1–1000，默认 100）",
    },
];

/// `--name` of every `target.*` command (contract N4).
const TARGET_NAME: CliArg = CliArg {
    field: "name",
    option: Some("--name"),
    value_name: Some("被测机"),
    kind: CliValueKind::String,
    required: false,
    repeatable: false,
    trailing: false,
    key_value: false,
    default: None,
    choices: &[],
    help: "被测机名；工位里只有一台时可以不给（带 --file 新建时不给就是 main）",
};

const CLI_TARGET_QUERY: &[CliArg] = &[ENV_POSITIONAL, TARGET_NAME];

const CLI_TARGET_LIST: &[CliArg] = &[ENV_POSITIONAL];

const NET_POSITIONAL: CliArg = CliArg {
    field: "net",
    option: None,
    value_name: Some("网"),
    kind: CliValueKind::String,
    required: true,
    repeatable: false,
    trailing: false,
    key_value: false,
    default: None,
    choices: &[],
    help: "网络名；规则同工位名",
};

const SUBNET_REQUIRED: CliArg = CliArg {
    field: "subnet",
    option: Some("--subnet"),
    value_name: Some("CIDR"),
    kind: CliValueKind::String,
    required: true,
    repeatable: false,
    trailing: false,
    key_value: false,
    default: None,
    choices: &[],
    help: "IPv4 子网，前缀 16 到 29，例如 10.80.0.0/24",
};

const CLI_NET_CREATE: &[CliArg] = &[
    ENV_POSITIONAL,
    NET_POSITIONAL,
    SUBNET_REQUIRED,
    CliArg {
        field: "attach",
        option: Some("--attach"),
        value_name: None,
        kind: CliValueKind::Bool,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: Some("false"),
        choices: &[],
        help: "让工位自己接入这个网络，拿子网最高的地址",
    },
];

const CLI_NET_RM: &[CliArg] = &[ENV_POSITIONAL, NET_POSITIONAL];

const CLI_NET_LIST: &[CliArg] = &[ENV_POSITIONAL];

const CLI_REVIEW_REQUEST: &[CliArg] = &[
    ENV_POSITIONAL,
    CliArg {
        field: "node",
        option: Some("--node"),
        value_name: Some("C"),
        kind: CliValueKind::String,
        required: true,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "请人确认的检查点（c3）",
    },
    CliArg {
        field: "note",
        option: Some("--note"),
        value_name: Some("TEXT"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "给人看的一句话（至多 2000 字符）",
    },
];

const CLI_REVIEW_WHICH: &[CliArg] = &[
    ENV_POSITIONAL,
    CliArg {
        field: "review",
        option: Some("--review"),
        value_name: Some("R"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "确认事项的编号（r1）；与 --node 二选一",
    },
    CliArg {
        field: "node",
        option: Some("--node"),
        value_name: Some("C"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "工位上的节点（c3）；与 --review 二选一",
    },
];

const CLI_BASELINE_SHOW: &[CliArg] = &[CliArg {
    field: "name",
    option: None,
    value_name: Some("名字"),
    kind: CliValueKind::String,
    required: true,
    repeatable: false,
    trailing: false,
    key_value: false,
    default: None,
    choices: &[],
    help: "基线的名字（baseline list 列出的）",
}];

const CLI_BASELINE_RESULT: &[CliArg] = &[JOB_POSITIONAL];

const CLI_BASELINE_WAIVE: &[CliArg] = &[
    JOB_POSITIONAL,
    CliArg {
        field: "deviation",
        option: Some("--deviation"),
        value_name: Some("检验名:步骤"),
        kind: CliValueKind::String,
        required: true,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "偏离的编号（baseline result 列出的）",
    },
    CliArg {
        field: "reason",
        option: Some("--reason"),
        value_name: Some("TEXT"),
        kind: CliValueKind::String,
        required: true,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "为什么这条偏离可以不算（给人看，至多 2000 字符）",
    },
];

const CLI_CREDENTIAL_WHICH: &[CliArg] = &[
    ENV_POSITIONAL,
    CliArg {
        field: "name",
        option: Some("--name"),
        value_name: Some("NAME"),
        kind: CliValueKind::String,
        required: true,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "凭据的名字（credential list 列出的）",
    },
];

const CLI_REVIEW_LIST: &[CliArg] = &[
    CliArg {
        field: "state",
        option: Some("--state"),
        value_name: Some("STATE"),
        kind: CliValueKind::Enum,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: Some("waiting"),
        choices: &["waiting", "decided", "all"],
        help: "还没决定的、已有决定的、或者全部",
    },
    CliArg {
        field: "env",
        option: Some("--env"),
        value_name: Some("N"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "只列这台工位的",
    },
];

const CLI_APPROVAL_LIST: &[CliArg] = &[
    CliArg {
        field: "state",
        option: Some("--state"),
        value_name: Some("STATE"),
        kind: CliValueKind::Enum,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: Some("waiting"),
        choices: &["waiting", "decided", "all"],
        help: "还在等的、已有结果的、或者全部",
    },
    CliArg {
        field: "env",
        option: Some("--env"),
        value_name: Some("N"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "只列这台工位的",
    },
    CliArg {
        field: "limit",
        option: Some("--limit"),
        value_name: Some("K"),
        kind: CliValueKind::Integer,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: Some("50"),
        choices: &[],
        help: "最多列多少条（1–500）",
    },
];

const CLI_TARGET_LINK: &[CliArg] = &[
    ENV_POSITIONAL,
    TARGET_NAME,
    CliArg {
        field: "net",
        option: Some("--net"),
        value_name: Some("网"),
        kind: CliValueKind::String,
        required: true,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "被测机接的网络名",
    },
    CliArg {
        field: "delay_ms",
        option: Some("--delay"),
        value_name: Some("毫秒"),
        kind: CliValueKind::Integer,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "延迟，0–10000 毫秒",
    },
    CliArg {
        field: "jitter_ms",
        option: Some("--jitter"),
        value_name: Some("毫秒"),
        kind: CliValueKind::Integer,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "抖动，不得大于延迟",
    },
    CliArg {
        field: "loss_pct",
        option: Some("--loss"),
        value_name: Some("百分比"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "丢包百分比，0–100，最多一位小数",
    },
    CliArg {
        field: "direction",
        option: Some("--direction"),
        value_name: Some("方向"),
        kind: CliValueKind::Enum,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &["to", "from", "both"],
        help: "条件作用方向；默认 both",
    },
    CliArg {
        field: "clear",
        option: Some("--clear"),
        value_name: None,
        kind: CliValueKind::Bool,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: Some("false"),
        choices: &[],
        help: "撤掉这个接口的全部链路条件",
    },
    CliArg {
        field: "unplug",
        option: Some("--unplug"),
        value_name: None,
        kind: CliValueKind::Bool,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: Some("false"),
        choices: &[],
        help: "拔掉这块网卡的链路",
    },
    CliArg {
        field: "plug",
        option: Some("--plug"),
        value_name: None,
        kind: CliValueKind::Bool,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: Some("false"),
        choices: &[],
        help: "插回这块网卡",
    },
];

const CLI_TARGET_FAULT: &[CliArg] = &[
    ENV_POSITIONAL,
    TARGET_NAME,
    CliArg {
        field: "disk_error",
        option: Some("--disk-error"),
        value_name: Some("序号"),
        kind: CliValueKind::Integer,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "让这块盘的写入失败：0 是主盘，k 是第 k 块空盘；组合见 target fault 总说明",
    },
    CliArg {
        field: "memory_mb",
        option: Some("--memory-mb"),
        value_name: Some("MiB"),
        kind: CliValueKind::Integer,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "把气球收到这么多 MiB",
    },
    CliArg {
        field: "clock_to",
        option: Some("--clock-to"),
        value_name: Some("UTC 时间"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "下次启动时硬件时钟读到这个 RFC 3339 时间",
    },
    CliArg {
        field: "clock_by_s",
        option: Some("--clock-by"),
        value_name: Some("秒"),
        kind: CliValueKind::Integer,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "在现有偏移上加这么多秒，可以是负的",
    },
    CliArg {
        field: "clear",
        option: Some("--clear"),
        value_name: None,
        kind: CliValueKind::Bool,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: Some("false"),
        choices: &[],
        help: "单独给：放回全部内存；与 --disk-error 同给：撤掉那块盘的写错误",
    },
    CliArg {
        field: "timeout",
        option: Some("--timeout"),
        value_name: Some("秒"),
        kind: CliValueKind::Integer,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: Some("120"),
        choices: &[],
        help: "气球到位的时限，1–3600 秒",
    },
];

const CLI_TARGET_UP: &[CliArg] = &[
    ENV_POSITIONAL,
    TARGET_NAME,
    CliArg {
        field: "file",
        option: Some("--file"),
        value_name: Some("target.yaml"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "被测机定义，路径相对于工位的 /work；给了就新建，不给就把已停止的那一台再启动一次",
    },
];

const CLI_TARGET_DOWN: &[CliArg] = &[
    ENV_POSITIONAL,
    TARGET_NAME,
    CliArg {
        field: "keep",
        option: Some("--keep"),
        value_name: None,
        kind: CliValueKind::Bool,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: Some("false"),
        choices: &[],
        help: "只停掉，覆盖层、保存点、帧与日志都留着",
    },
];

const CLI_TARGET_SERIAL: &[CliArg] = &[
    ENV_POSITIONAL,
    TARGET_NAME,
    CliArg {
        field: "since",
        option: Some("--since"),
        value_name: Some("偏移"),
        kind: CliValueKind::Integer,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "从这个偏移开始（上一次返回的 offset）",
    },
    CliArg {
        field: "tail",
        option: Some("--tail"),
        value_name: Some("行数"),
        kind: CliValueKind::Integer,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "只要最后这么多行（1 到 10000）",
    },
];

const CLI_TARGET_WAIT: &[CliArg] = &[
    ENV_POSITIONAL,
    TARGET_NAME,
    CliArg {
        field: "serial",
        option: Some("--serial"),
        value_name: Some("文字"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "等串口日志里出现这段文字（从这次启动的开头算起，已经出现过的立即成立）",
    },
    CliArg {
        field: "text",
        option: Some("--text"),
        value_name: Some("文字"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "等画面上出现这段文字",
    },
    CliArg {
        field: "stage",
        option: Some("--stage"),
        value_name: Some("阶段"),
        kind: CliValueKind::Enum,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[
            "firmware",
            "bootloader",
            "kernel",
            "initrd",
            "init",
            "login",
        ],
        help: "等到达这个启动阶段",
    },
    CliArg {
        field: "timeout_s",
        option: Some("--timeout"),
        value_name: Some("秒"),
        kind: CliValueKind::Integer,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "最多等多久（1 到 3600）；不给：等文字 60 秒，等阶段取定义里的 boot_timeout_s",
    },
];

const CLI_TARGET_FRAME: &[CliArg] = &[
    ENV_POSITIONAL,
    TARGET_NAME,
    CliArg {
        field: "region",
        option: Some("--region"),
        value_name: Some("x,y,宽,高"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "只取一块，单位是帧的像素；不给就是整帧",
    },
    CliArg {
        field: "scale",
        option: Some("--scale"),
        value_name: Some("倍数"),
        kind: CliValueKind::Integer,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: Some("1"),
        choices: &[],
        help: "整数倍放大（最近邻），1 到 4；先裁剪，再放大",
    },
];

const CLI_TARGET_INPUT: &[CliArg] = &[
    ENV_POSITIONAL,
    TARGET_NAME,
    CliArg {
        field: "text",
        option: Some("--type"),
        value_name: Some("文字"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "要键入的文字；\\n、\\r、\\t、\\\\ 换成对应的字符",
    },
    CliArg {
        field: "keys",
        option: Some("--key"),
        value_name: Some("键名"),
        kind: CliValueKind::Strings,
        required: false,
        repeatable: true,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "要按的键，可重复，按顺序；例如 enter、esc、ctrl-alt-del、f2",
    },
    CliArg {
        field: "to",
        option: Some("--to"),
        value_name: Some("去向"),
        kind: CliValueKind::Enum,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: Some("keyboard"),
        choices: &["keyboard", "serial"],
        help: "送到模拟键盘还是串口；送到串口时只支持 --type",
    },
];

const CLI_TARGET_EXEC: &[CliArg] = &[
    ENV_POSITIONAL,
    TARGET_NAME,
    CliArg {
        field: "timeout_s",
        option: Some("--timeout"),
        value_name: Some("秒"),
        kind: CliValueKind::Integer,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "超时秒数，1 到 3600，默认 60",
    },
    ARGV_TRAILING,
];

const TARGET_CHECKPOINT_REQUIRED: CliArg = CliArg {
    field: "checkpoint",
    option: None,
    value_name: Some("保存点"),
    kind: CliValueKind::String,
    required: true,
    repeatable: false,
    trailing: false,
    key_value: false,
    default: None,
    choices: &[],
    help: "保存点编号：t 加递增整数",
};

const CLI_TARGET_RESTORE: &[CliArg] = &[ENV_POSITIONAL, TARGET_NAME, TARGET_CHECKPOINT_REQUIRED];

const CLI_TARGET_DIFF: &[CliArg] = &[
    ENV_POSITIONAL,
    TARGET_NAME,
    CliArg {
        field: "from",
        option: Some("--from"),
        value_name: Some("保存点"),
        kind: CliValueKind::String,
        required: true,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "较早的一边",
    },
    CliArg {
        field: "to",
        option: Some("--to"),
        value_name: Some("保存点"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "较晚的一边；省略时是现在盘上的内容",
    },
];

const CLI_CHECK_RUN: &[CliArg] = &[
    ENV_POSITIONAL,
    CliArg {
        field: "file",
        option: Some("--file"),
        value_name: Some("check.yaml"),
        kind: CliValueKind::String,
        required: true,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "检验定义，路径相对于工位的 /work",
    },
    CliArg {
        field: "repeat",
        option: Some("--repeat"),
        value_name: Some("次数"),
        kind: CliValueKind::Integer,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "把整份定义从头执行多少次（1 到 100），覆盖定义里的 repeat",
    },
];

const CLI_VERIFY_RUN: &[CliArg] = &[
    CLI_CHECK_RUN[0],
    CLI_CHECK_RUN[1],
    CLI_CHECK_RUN[2],
    CliArg {
        field: "baseline",
        option: Some("--baseline"),
        value_name: Some("名字"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "随 App 发的基线；判定完这份检验之后逐份判定它的检验（只认名字）",
    },
];

const CLI_BISECT_RUN: &[CliArg] = &[
    ENV_POSITIONAL,
    CliArg {
        field: "good",
        option: Some("--good"),
        value_name: Some("提交"),
        kind: CliValueKind::String,
        required: true,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "好的提交（工位里的 git 认得的写法）",
    },
    CliArg {
        field: "bad",
        option: Some("--bad"),
        value_name: Some("提交"),
        kind: CliValueKind::String,
        required: true,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "坏的提交；必须是好的那个的后代",
    },
    CliArg {
        field: "build",
        option: Some("--build"),
        value_name: Some("命令"),
        kind: CliValueKind::String,
        required: true,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "每一步构建的命令，在源码目录里用 sh -c 执行",
    },
    CliArg {
        field: "file",
        option: Some("--file"),
        value_name: Some("check.yaml"),
        kind: CliValueKind::String,
        required: true,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "检验定义，路径相对于工位的 /work",
    },
    CliArg {
        field: "repeat",
        option: Some("--repeat"),
        value_name: Some("次数"),
        kind: CliValueKind::Integer,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "每一步判定重复多少次（1 到 100）",
    },
    CliArg {
        field: "build_timeout",
        option: Some("--build-timeout"),
        value_name: Some("秒"),
        kind: CliValueKind::Integer,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "一次构建的时限秒数（1 到 86400，默认 3600）",
    },
];

const CLI_TARGET_COPY: &[CliArg] = &[
    ENV_POSITIONAL,
    TARGET_NAME,
    CliArg {
        field: "to",
        option: Some("--to"),
        value_name: Some("路径"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "送进去：被测机里的绝对路径",
    },
    CliArg {
        field: "src",
        option: Some("--src"),
        value_name: Some("路径"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "送进去：工位 /work 下的路径",
    },
    CliArg {
        field: "from",
        option: Some("--from"),
        value_name: Some("路径"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "取出来：被测机里的绝对路径",
    },
    CliArg {
        field: "dst",
        option: Some("--dst"),
        value_name: Some("路径"),
        kind: CliValueKind::String,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "取出来：工位 /work 下的路径",
    },
    CliArg {
        field: "timeout_s",
        option: Some("--timeout"),
        value_name: Some("秒"),
        kind: CliValueKind::Integer,
        required: false,
        repeatable: false,
        trailing: false,
        key_value: false,
        default: None,
        choices: &[],
        help: "超时秒数，1 到 3600，默认 60",
    },
];

const CLI_GC: &[CliArg] = &[CliArg {
    field: "dry_run",
    option: Some("--dry-run"),
    value_name: None,
    kind: CliValueKind::Bool,
    required: false,
    repeatable: false,
    trailing: false,
    key_value: false,
    default: Some("false"),
    choices: &[],
    help: "只列出会删什么，不真的删",
}];

/// One method's metadata.
use schemars::{gen::SchemaSettings, JsonSchema};
use serde_json::{Map, Value};

use crate::error::ErrorCode;
use crate::methods::*;

/// One method's metadata.
pub struct MethodSpec {
    /// Wire method name, e.g. `env.checkpoint`.
    pub name: &'static str,
    /// Command-line path, e.g. `env checkpoint`. `None` means the method is
    /// only reachable from the app's own interface.
    pub cli: Option<&'static str>,
    /// One-sentence summary (used by the guide).
    pub summary: &'static str,
    /// Longer description (used by the export and guide).
    pub description: &'static str,
    /// Whether the method emits events before its final result.
    pub streaming: bool,
    /// Whether the method returns a job id immediately (contract K4).
    pub long_running: bool,
    /// The single read-only set from revised K4: read-only methods are not
    /// blocked by the control hook and are not written to the operation log.
    pub read_only: bool,
    /// Params field that names the workspace this method targets, if any.
    pub target_param: Option<&'static str>,
    /// Whether the caller's actor must be `user`.
    pub requires_user: bool,
    /// Method-specific error codes. `SYSEMBLE_NOT_READY` and (for non-exempt
    /// methods) `SYSEMBLE_USER_IN_CONTROL` are added by
    /// [`possible_errors`].
    pub errors: &'static [ErrorCode],
    /// JSON Schema of the params object, with documented defaults injected.
    pub params_schema: fn() -> Value,
    /// Extra checks that the generated schema cannot express.
    pub params_semantic_check: fn(&Value) -> Vec<String>,
    /// A small valid params object, used by the registry-wide dispatch test.
    pub example_params: fn() -> Value,
    /// JSON Schema of the result object.
    pub result_schema: fn() -> Value,
    /// Command-line arguments, for the thin client's parser and help.
    pub cli_args: &'static [CliArg],
}

impl MethodSpec {
    /// Every error the method may return, in table order, including the two
    /// computed codes.
    pub fn possible_errors(&self) -> Vec<ErrorCode> {
        possible_errors(self)
    }
}

/// Registry-wide errors: `SYSEMBLE_NOT_READY` applies to everything except
/// `hello`; `SYSEMBLE_USER_IN_CONTROL` applies to every non-read-only method.
pub fn possible_errors(spec: &MethodSpec) -> Vec<ErrorCode> {
    let mut codes = spec.errors.to_vec();
    if spec.name != "hello" {
        codes.push(ErrorCode::SysembleNotReady);
    }
    if !spec.read_only {
        codes.push(ErrorCode::SysembleUserInControl);
    }
    let mut unique = Vec::with_capacity(codes.len());
    for code in codes {
        if !unique.contains(&code) {
            unique.push(code);
        }
    }
    unique
}

/// Look up a method by its wire name.
pub fn find(name: &str) -> Option<&'static MethodSpec> {
    METHODS.iter().find(|spec| spec.name == name)
}

fn no_checks(_params: &Value) -> Vec<String> {
    Vec::new()
}

pub(crate) fn schema_of<T: JsonSchema>() -> Value {
    let settings = SchemaSettings::draft07().with(|settings| settings.inline_subschemas = true);
    let root = settings.into_generator().into_root_schema_for::<T>();
    let mut value = serde_json::to_value(root).expect("generated JSON Schema serializes");
    normalize_numbers(&mut value);
    if let Some(object) = value.as_object_mut() {
        // Descriptive only; dropping them keeps the export stable and small.
        object.remove("$schema");
        object.remove("title");
        if object
            .get("definitions")
            .is_some_and(|defs| defs == &Value::Object(Map::new()))
        {
            object.remove("definitions");
        }
    }
    value
}

/// `schemars` writes numeric bounds as floats (`8.0`). Whole numbers are
/// rewritten as JSON integers so the export, the guide and hand-written
/// examples agree on their spelling.
fn normalize_numbers(value: &mut Value) {
    match value {
        Value::Number(number) => {
            if number.is_f64() {
                if let Some(float) = number.as_f64() {
                    if float.fract() == 0.0 && float >= i64::MIN as f64 && float <= i64::MAX as f64
                    {
                        *number = serde_json::Number::from(float as i64);
                    }
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                normalize_numbers(item);
            }
        }
        Value::Object(object) => {
            for item in object.values_mut() {
                normalize_numbers(item);
            }
        }
        _ => {}
    }
}

fn params_schema<T: MethodParams>() -> Value {
    let mut schema = schema_of::<T>();
    inject_defaults(&mut schema, &T::defaults());
    schema
}

fn inject_defaults(schema: &mut Value, defaults: &Value) {
    let (Some(schema), Some(defaults)) = (schema.as_object_mut(), defaults.as_object()) else {
        return;
    };
    let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) else {
        return;
    };
    for (name, value) in defaults {
        if let Some(property) = properties.get_mut(name).and_then(Value::as_object_mut) {
            property.insert("default".to_string(), value.clone());
        }
    }
}

fn result_schema<T: JsonSchema>() -> Value {
    schema_of::<T>()
}

fn example_params<T: MethodParams>() -> Value {
    T::example()
}

fn semantic_checks<T: MethodParams>(params: &Value) -> Vec<String> {
    T::semantic_checks(params)
}

/// Every M1 method, in contract K4 order.
pub static METHODS: &[MethodSpec] = &[

    MethodSpec {
        name: "hello",
        cli: None,
        summary: "握手：返回协议版本、运行时版本和是否就绪。",
        description: "任何连接的第一条请求都可以用它探测运行时；未就绪时它是唯一仍被处理的方法。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: None,
        requires_user: false,
        errors: &[ErrorCode::SysembleInternal],
        params_schema: params_schema::<HelloParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<HelloParams>,
        result_schema: result_schema::<HelloResult>,
        cli_args: CLI_NONE,
    },
    MethodSpec {
        name: "env.up",
        cli: Some("env up"),
        summary: "创建并启动一个工位（幂等）；带 --from 时从一个节点另起一台。",
        description: "同名工位已存在时直接返回它当前的信息，不重复创建。不给名字时由运行时按仓库目录名推导。带 `--from <工位>:<检查点>` 时永远是新建：新工位的磁盘是那个检查点的写时复制克隆，必须给 `--name`，名字已被占用就拒绝，其余参数省略时取来源工位的。耗时操作，返回任务号；命令行 `--wait` 通过 job.wait 等待。",
        streaming: false,
        long_running: true,
        read_only: false,
        target_param: Some("name"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBudgetExceeded,
            ErrorCode::SysembleHostUnsupported,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleIntegrity,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<EnvUpParams>,
        params_semantic_check: semantic_checks::<EnvUpParams>,
        example_params: example_params::<EnvUpParams>,
        result_schema: result_schema::<EnvUpResult>,
        cli_args: CLI_ENV_UP,
    },
    MethodSpec {
        name: "env.list",
        cli: Some("env list"),
        summary: "列出本机的工位。",
        description: "每项给出名字、状态、地址、控制权、创建者会话和内存。已归档的工位默认不列，`--all` 才列。只读；不记操作记录。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: None,
        requires_user: false,
        errors: &[ErrorCode::SysembleInternal],
        params_schema: params_schema::<EnvListParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<EnvListParams>,
        result_schema: result_schema::<EnvListResult>,
        cli_args: CLI_ENV_LIST,
    },
    MethodSpec {
        name: "env.status",
        cli: Some("env status"),
        summary: "查看一个工位的详细状态。",
        description: "M0 的 `env.json`/`state.json` 字段，加上 K2 的地址、通道、创建者会话、创建时间和控制权。只读；不记操作记录。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<EnvStatusParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<EnvStatusParams>,
        result_schema: result_schema::<EnvStatusResult>,
        cli_args: CLI_ENV_POSITIONAL_ONLY,
    },
    MethodSpec {
        name: "env.inspect",
        cli: Some("env inspect"),
        summary: "对工位做一次结构化观察。",
        description: "一次远采集：系统与架构、运行时长、失败的单元、监听端口、磁盘与内存、被测机及其启动阶段、最近一次断言结果。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<EnvInspectParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<EnvInspectParams>,
        result_schema: result_schema::<EnvInspectResult>,
        cli_args: CLI_ENV_POSITIONAL_ONLY,
    },
    MethodSpec {
        name: "env.exec",
        cli: Some("env exec"),
        summary: "在工位里执行一条命令，流式返回两路输出。",
        description: "stdout 和 stderr 分成两种事件，最后一条结果给出远端退出码和耗时。不转发标准输入；`detach` 时创建任务并返回任务号。",
        streaming: true,
        long_running: false,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<EnvExecParams>,
        params_semantic_check: semantic_checks::<EnvExecParams>,
        example_params: example_params::<EnvExecParams>,
        result_schema: result_schema::<EnvExecResult>,
        cli_args: CLI_ENV_EXEC,
    },
    MethodSpec {
        name: "env.run",
        cli: Some("env run"),
        summary: "把一段脚本送进工位执行，按步返回结果。",
        description: "脚本用 `#@step <名字>` 标记分步；每步给出退出码、截断后的两路输出和耗时；某步失败即停。不发明新的脚本语言。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<EnvRunParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<EnvRunParams>,
        result_schema: result_schema::<EnvRunResult>,
        cli_args: CLI_ENV_RUN,
    },
    MethodSpec {
        name: "env.checkpoint",
        cli: Some("env checkpoint"),
        summary: "给工位做一个检查点。",
        description: "冻结文件系统、暂停虚拟机、克隆磁盘、恢复运行、解冻；返回编号、耗时和父检查点。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleIntegrity,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<EnvCheckpointParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<EnvCheckpointParams>,
        result_schema: result_schema::<EnvCheckpointResult>,
        cli_args: CLI_ENV_CHECKPOINT,
    },
    MethodSpec {
        name: "env.checkpoints",
        cli: Some("env checkpoint list"),
        summary: "列出一个工位的检查点树。",
        description: "返回按创建时间排列的扁平列表；每项带 `parent`，调用方据此画出树。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<EnvCheckpointsParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<EnvCheckpointsParams>,
        result_schema: result_schema::<EnvCheckpointsResult>,
        cli_args: CLI_ENV_POSITIONAL_ONLY,
    },
    MethodSpec {
        name: "env.restore",
        cli: Some("env restore"),
        summary: "把一个工位恢复到某个检查点。",
        description: "会重启工位；内存状态不保留，恢复后进程和运行中的服务都不会继续。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleIntegrity,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<EnvRestoreParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<EnvRestoreParams>,
        result_schema: result_schema::<EnvRestoreResult>,
        cli_args: CLI_ENV_RESTORE,
    },
    MethodSpec {
        name: "env.reset",
        cli: Some("env reset"),
        summary: "把工位恢复到创建时的状态。",
        description: "删除磁盘、从基础镜像重新克隆；保留 workspace.json，检查点保留。等同于恢复到一个创建时的隐含检查点。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleIntegrity,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<EnvResetParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<EnvResetParams>,
        result_schema: result_schema::<EnvResetResult>,
        cli_args: CLI_ENV_POSITIONAL_ONLY,
    },
    MethodSpec {
        name: "env.diff",
        cli: Some("env diff"),
        summary: "比较两个检查点之间的变化。",
        description: "在封闭检验机里比较文件、软件包、服务和账户；不带宽时先做临时检查点。耗时操作，返回任务号，差异内容在任务结果里。",
        streaming: false,
        long_running: true,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleBudgetExceeded,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleIntegrity,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<EnvDiffParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<EnvDiffParams>,
        result_schema: result_schema::<EnvDiffResult>,
        cli_args: CLI_ENV_DIFF,
    },
    MethodSpec {
        name: "env.down",
        cli: Some("env down"),
        summary: "正常停止一个工位（幂等）。",
        description: "已停止时直接返回当前状态；磁盘和检查点保留。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<EnvDownParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<EnvDownParams>,
        result_schema: result_schema::<EnvDownResult>,
        cli_args: CLI_ENV_POSITIONAL_ONLY,
    },
    MethodSpec {
        name: "env.rm",
        cli: Some("env rm"),
        summary: "删除一个工位；它的检查点还被引用时只归档。",
        description: "在运行的先停再删。它的检查点被证据引用、或是别的工位的来源时，只删活盘和运行状态，检查点与记录保留，工位变为已归档（不占预算，`env list --all` 才列，不能再启动）；回执里 `archived` 为真并列出保留的检查点。没有任何引用时整体删除。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<EnvRmParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<EnvRmParams>,
        result_schema: result_schema::<EnvRmResult>,
        cli_args: CLI_ENV_POSITIONAL_ONLY,
    },
    MethodSpec {
        name: "env.finish",
        cli: Some("env finish"),
        summary: "收尾：关掉本会话创建的、不在 --keep 里的工位。",
        description: "返回每个工位的处理结果（保留、停止、删除或失败）。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: None,
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<EnvFinishParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<EnvFinishParams>,
        result_schema: result_schema::<EnvFinishResult>,
        cli_args: CLI_ENV_FINISH,
    },
    MethodSpec {
        name: "env.takeover",
        cli: None,
        summary: "人接管一个工位（硬停）。",
        description: "只能由 `actor: user` 调用（App 界面）；接管后来自 agent 的非只读请求一律返回 SYSEMBLE_USER_IN_CONTROL。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: Some("env"),
        requires_user: true,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<EnvTakeoverParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<EnvTakeoverParams>,
        result_schema: result_schema::<EnvTakeoverResult>,
        cli_args: CLI_NONE,
    },
    MethodSpec {
        name: "env.handback",
        cli: None,
        summary: "人把工位交还给 agent。",
        description: "只能由 `actor: user` 调用（App 界面）。交还后控制权回到 agent。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: Some("env"),
        requires_user: true,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<EnvHandbackParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<EnvHandbackParams>,
        result_schema: result_schema::<EnvHandbackResult>,
        cli_args: CLI_NONE,
    },
    MethodSpec {
        name: "target.list",
        cli: Some("target list"),
        summary: "列出一台工位里的全部被测机。",
        description: "每台的名字、状态、内存、接的网络与谁建的。工位 ready 时逐台问驱动；工位停着时用记录里最后看到的状态。只读；用户接管期间照常回答。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<TargetListParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<TargetListParams>,
        result_schema: result_schema::<TargetListResult>,
        cli_args: CLI_TARGET_LIST,
    },
    MethodSpec {
        name: "target.link",
        cli: Some("target link"),
        summary: "设置一个具名网卡上的链路条件、拔线或插回。",
        description: "`--delay`、`--jitter`、`--loss` 至少给一个，没给的取 0；`--clear`、`--unplug`、`--plug` 与条件互斥。条件替换该接口原有条件；回执是接口现在的样子。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleTargetExited,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<TargetLinkParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<TargetLinkParams>,
        result_schema: result_schema::<TargetLinkResult>,
        cli_args: CLI_TARGET_LINK,
    },
    MethodSpec {
        name: "target.fault",
        cli: Some("target fault"),
        summary: "对被测机制造存储写错误、内存压力或拨表。",
        description: "只接受这六种组合：`--disk-error <序号>`；`--disk-error <序号> --clear`；`--memory-mb <MiB> [--timeout <秒>]`；`--clear [--timeout <秒>]`（放回内存）；`--clock-to <时间>`；`--clock-by <秒>`。其余组合为 `SYSEMBLE_INVALID_ARGUMENT`。磁盘和内存故障要求被测机在运行；拨表只在其停止时可行。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleTargetExited,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<TargetFaultParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<TargetFaultParams>,
        result_schema: result_schema::<TargetFaultResult>,
        cli_args: CLI_TARGET_FAULT,
    },
    MethodSpec {
        name: "net.create",
        cli: Some("net create"),
        summary: "在一台工位里建一个具名网络。",
        description: "网络名守工位名规则，子网为 IPv4 CIDR（前缀 16–29）。带 `--attach` 时工位自己拿子网最高的地址，并且会先检查工位已有路由；写登记后调用驱动建网桥与探针，失败则撤掉登记。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleBudgetExceeded,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<NetCreateParams>,
        params_semantic_check: semantic_checks::<NetCreateParams>,
        example_params: example_params::<NetCreateParams>,
        result_schema: result_schema::<NetCreateResult>,
        cli_args: CLI_NET_CREATE,
    },
    MethodSpec {
        name: "net.rm",
        cli: Some("net rm"),
        summary: "删掉一台工位里的一个具名网络。",
        description: "还有被测机的定义接着它时拒绝并列出；工位 ready 时先拆网桥与 tap，停着时只删登记。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<NetRmParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<NetRmParams>,
        result_schema: result_schema::<NetRmResult>,
        cli_args: CLI_NET_RM,
    },
    MethodSpec {
        name: "net.list",
        cli: Some("net list"),
        summary: "列出一台工位里的具名网络。",
        description: "名字、子网、工位地址（接入了才有）、谁建的、接着哪些被测机。只读；工位停着、已归档也照常回答。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<NetListParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<NetListParams>,
        result_schema: result_schema::<NetListResult>,
        cli_args: CLI_NET_LIST,
    },
    MethodSpec {
        name: "gate.get",
        cli: Some("gate get"),
        summary: "看审批的规则：哪些闸门开着、等多久。",
        description: "五个闸门各是否开着（`waiver`、`release` 恒为开）、等批准的时限、规则从哪来（`ok`、`defaults`、`changed_outside`：在 App 之外被改过时一律按全开）。只读。规则只能在 App 里改（M4 契约 Q4）。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: None,
        requires_user: false,
        errors: &[ErrorCode::SysembleInternal, ErrorCode::SysembleNotReady],
        params_schema: params_schema::<GateGetParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<GateGetParams>,
        result_schema: result_schema::<GateState>,
        cli_args: CLI_NONE,
    },
    MethodSpec {
        name: "gate.set",
        cli: None,
        summary: "改审批的规则（只能由用户在 App 里做）。",
        description: "参数就是整份规则；改松（关掉一个闸门或把时限改长）要 `auth: device_owner`。从套接字来一律拒绝（M4 契约 Q3、Q4）。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: None,
        requires_user: true,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleInternal,
            ErrorCode::SysembleNotReady,
        ],
        params_schema: params_schema::<GateSetParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<GateSetParams>,
        result_schema: result_schema::<GateState>,
        cli_args: CLI_NONE,
    },
    MethodSpec {
        name: "approval.list",
        cli: Some("approval list"),
        summary: "列出等批准的事项（以及有了结果的）。",
        description: "每项：任务号、闸门、原来的方法、工位、一句话、请求与过期的时刻、状态（`waiting`、`approved`、`denied`、`expired`、`withdrawn`）、决定的时刻与说明。新的在前。只读。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: None,
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleInternal,
            ErrorCode::SysembleNotReady,
        ],
        params_schema: params_schema::<ApprovalListParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<ApprovalListParams>,
        result_schema: result_schema::<ApprovalListResult>,
        cli_args: CLI_APPROVAL_LIST,
    },
    MethodSpec {
        name: "approval.decide",
        cli: None,
        summary: "批准或拒绝一个等批准的请求（只能由用户在 App 里做）。",
        description: "批准：任务按留下的参数执行原来的方法，执行前把检查重做一遍。拒绝：任务失败，`SYSEMBLE_APPROVAL_DENIED`，带人写的说明。`waiver`、`release` 的批准要 `auth: device_owner`。从套接字来一律拒绝（M4 契约 Q3、Q4）。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: None,
        requires_user: true,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleInternal,
            ErrorCode::SysembleNotReady,
        ],
        params_schema: params_schema::<ApprovalDecideParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<ApprovalDecideParams>,
        result_schema: result_schema::<ApprovalDecideResult>,
        cli_args: CLI_NONE,
    },
    MethodSpec {
        name: "review.request",
        cli: Some("review request"),
        summary: "请人确认工位上的一个节点（不挡住 agent）。",
        description: "立即返回一个确认事项的编号；同一个节点还有没决定的事项时返回那一项，决定过的节点可以再请求。人在 App 里确认或驳回；结果在 `env.tree` 的节点上与 `summary` 里（M4 契约 Q5）。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleInternal,
            ErrorCode::SysembleNotReady,
        ],
        params_schema: params_schema::<ReviewRequestParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<ReviewRequestParams>,
        result_schema: result_schema::<ReviewRequestResult>,
        cli_args: CLI_REVIEW_REQUEST,
    },
    MethodSpec {
        name: "review.list",
        cli: Some("review list"),
        summary: "列出请人确认的事项。",
        description: "每项：编号、工位、节点、请求的时刻、agent 说的话、状态（`waiting`、`confirmed`、`rejected`）、决定的时刻、人写的说明。新的在前。只读。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: None,
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleInternal,
            ErrorCode::SysembleNotReady,
        ],
        params_schema: params_schema::<ReviewListParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<ReviewListParams>,
        result_schema: result_schema::<ReviewListResult>,
        cli_args: CLI_REVIEW_LIST,
    },
    MethodSpec {
        name: "review.decide",
        cli: None,
        summary: "确认或驳回一个节点（只能由用户在 App 里做）。",
        description: "节点记下决定、时间与人写的说明；判定与确认是两个独立的标记。可以再决定，最后一次为准。从套接字来一律拒绝（M4 契约 Q3、Q5）。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: None,
        requires_user: true,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleInternal,
            ErrorCode::SysembleNotReady,
        ],
        params_schema: params_schema::<ReviewDecideParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<ReviewDecideParams>,
        result_schema: result_schema::<ReviewDecideResult>,
        cli_args: CLI_NONE,
    },
    MethodSpec {
        name: "review.pack",
        cli: Some("review pack"),
        summary: "一个节点的审查包：与上一个被确认的节点比，中间做了什么、两边的判定、规则命中了哪些。",
        description: "比较这个节点与同一条线上最近一个被确认的节点（没有就是线的起点）：两者之间的操作记录（不含命令输出）、两边的判定与原因、同名检验定义的摘要与断言步数、八条规则各自的命中。只写命中了什么；一条都没命中时写明“不代表没有问题”。引自被审查对象的文字都标明来源。只读，不算磁盘的变化（那是 `review.diff`）（M4 契约 Q6、修订 2）。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleInternal,
            ErrorCode::SysembleNotReady,
        ],
        params_schema: params_schema::<ReviewPackParams>,
        params_semantic_check: semantic_checks::<ReviewPackParams>,
        example_params: example_params::<ReviewPackParams>,
        result_schema: result_schema::<ReviewPackResult>,
        cli_args: CLI_REVIEW_WHICH,
    },
    MethodSpec {
        name: "review.diff",
        cli: Some("review diff"),
        summary: "审查包，再加上两个节点之间工位磁盘的变化。",
        description: "与 `review.pack` 相同的审查包，外加 `diff`：两个节点的磁盘在封闭检验机里比较的结果（与 `env.diff` 同一种）。占检验机的名额，判定或比较正在进行时返回 `SYSEMBLE_BUSY`。耗时操作，返回任务号，审查包在任务结果里（M4 契约 Q6、修订 2）。",
        streaming: false,
        long_running: true,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleInternal,
            ErrorCode::SysembleNotReady,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleCancelled,
        ],
        params_schema: params_schema::<ReviewDiffParams>,
        params_semantic_check: semantic_checks::<ReviewDiffParams>,
        example_params: example_params::<ReviewDiffParams>,
        result_schema: result_schema::<ReviewDiffResult>,
        cli_args: CLI_REVIEW_WHICH,
    },
    MethodSpec {
        name: "baseline.list",
        cli: Some("baseline list"),
        summary: "列出随 App 发的基线。",
        description: "每份：名字、一句说明、检验的名字。只读。基线只能按名字引用（M4 契约 Q8）。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: None,
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleInternal,
            ErrorCode::SysembleNotReady,
        ],
        params_schema: params_schema::<BaselineListParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<BaselineListParams>,
        result_schema: result_schema::<BaselineListResult>,
        cli_args: CLI_NONE,
    },
    MethodSpec {
        name: "baseline.show",
        cli: Some("baseline show"),
        summary: "读出一份基线：每份检验的原文与摘要。",
        description: "基线里的检验是 `check/v2`，只是 `targets` 写被测机的名字；判定时用你那份检验里同名被测机的定义。只读（M4 契约 Q8）。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: None,
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleInternal,
            ErrorCode::SysembleNotReady,
        ],
        params_schema: params_schema::<BaselineShowParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<BaselineShowParams>,
        result_schema: result_schema::<BaselineShowResult>,
        cli_args: CLI_BASELINE_SHOW,
    },
    MethodSpec {
        name: "baseline.result",
        cli: Some("baseline result"),
        summary: "一次带基线的判定现在的总结果（合上了已批准的豁免）。",
        description: "自己那份检验 `pass` 且没有未豁免的偏离才是 `pass`；自己的检验 `fail`、或有未豁免的、判为 `fail` 的偏离是 `fail`；其余 `inconclusive`。任务的结果写定之后不变，豁免另记，每次读时合起来算，所以这里与任务结果可以不同。只读（M4 契约 Q8）。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: None,
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleInternal,
            ErrorCode::SysembleNotReady,
        ],
        params_schema: params_schema::<BaselineResultParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<BaselineResultParams>,
        result_schema: result_schema::<BaselineResultResult>,
        cli_args: CLI_BASELINE_RESULT,
    },
    MethodSpec {
        name: "baseline.waive",
        cli: Some("baseline waive"),
        summary: "请人豁免一条偏离（只对这一次判定有效）。",
        description: "总是返回 `SYSEMBLE_APPROVAL_REQUIRED`（闸门 `waiver`，不能关，批准要设备主人验证），`details.job` 是等批准的任务；用 `job wait` 等。批准之后这条偏离在 `baseline.result` 里记为已豁免，带你写的理由与人写的说明。同一条偏离已有一个等批准的豁免时返回 `SYSEMBLE_INVALID_ARGUMENT`，`details.job` 是那一个（M4 契约 Q8）。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: None,
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleApprovalRequired,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleInternal,
            ErrorCode::SysembleNotReady,
        ],
        params_schema: params_schema::<BaselineWaiveParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<BaselineWaiveParams>,
        result_schema: result_schema::<BaselineWaiveResult>,
        cli_args: CLI_BASELINE_WAIVE,
    },
    MethodSpec {
        name: "credential.list",
        cli: Some("credential list"),
        summary: "列出登记过的凭据（不含值）。",
        description: "每项给出名字、种类（`ssh` 或 `token`）、允许用于的主机名、此刻挂在哪些工位上、登记的时刻；从不给值。凭据只能由用户在 App 里登记（M4 契约 Q7）。只读；不记操作记录。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: None,
        requires_user: false,
        errors: &[ErrorCode::SysembleInternal, ErrorCode::SysembleNotReady],
        params_schema: params_schema::<CredentialListParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<CredentialListParams>,
        result_schema: result_schema::<CredentialListResult>,
        cli_args: CLI_NONE,
    },
    MethodSpec {
        name: "credential.add",
        cli: None,
        summary: "登记一项凭据（只能由用户在 App 里做）。",
        description: "值存进系统钥匙串，不写进任何文件；要 `auth: device_owner`。操作记录里这一行的 `params_sha256` 按去掉 `value` 之后的参数算（M4 契约 Q7 第 1 条）。从套接字来一律拒绝。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: None,
        requires_user: true,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleInternal,
            ErrorCode::SysembleNotReady,
        ],
        params_schema: params_schema::<CredentialAddParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<CredentialAddParams>,
        result_schema: result_schema::<CredentialAddResult>,
        cli_args: CLI_NONE,
    },
    MethodSpec {
        name: "credential.rm",
        cli: None,
        summary: "删掉一项凭据（只能由用户在 App 里做）。",
        description: "先从每台挂着它的工位上摘下，再从钥匙串与登记里删去；回答写明从哪些工位摘下。从套接字来一律拒绝（M4 契约 Q7 第 3 条）。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: None,
        requires_user: true,
        errors: &[
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleInternal,
            ErrorCode::SysembleNotReady,
        ],
        params_schema: params_schema::<CredentialRmParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<CredentialRmParams>,
        result_schema: result_schema::<CredentialRmResult>,
        cli_args: CLI_NONE,
    },
    MethodSpec {
        name: "credential.attach",
        cli: Some("credential attach"),
        summary: "把一项凭据挂到一台在运行的工位上。",
        description: "`ssh` 的私钥不进工位：工位里的 SSH 客户端经转发进来的密钥代理签名（运行时起的命令带着 `SSH_AUTH_SOCK`）。`token` 只在 `git` 访问它的主机名时、经凭据助手给那一次 `git`，不写进工位的磁盘。挂着的 `token` 的值在工具交出去与写下的文字里一律换成 `[credential:<名字>]`。闸门 `credential` 开着（默认）时返回 `SYSEMBLE_APPROVAL_REQUIRED`，`details.job` 是等批准的任务。工位停机、恢复、重置、删除时自动摘下（M4 契约 Q7）。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleNotReady,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleApprovalRequired,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<CredentialAttachParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<CredentialAttachParams>,
        result_schema: result_schema::<CredentialAttachResult>,
        cli_args: CLI_CREDENTIAL_WHICH,
    },
    MethodSpec {
        name: "credential.detach",
        cli: Some("credential detach"),
        summary: "从一台工位上摘下一项凭据。",
        description: "摘下之后工位里再也用不到它；这台工位上这一种一项都不剩时，那条通道整个拆掉。没挂着时返回 `SYSEMBLE_INVALID_ARGUMENT`。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleInternal,
            ErrorCode::SysembleNotReady,
        ],
        params_schema: params_schema::<CredentialDetachParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<CredentialDetachParams>,
        result_schema: result_schema::<CredentialAttachResult>,
        cli_args: CLI_CREDENTIAL_WHICH,
    },
    MethodSpec {
        name: "job.list",
        cli: Some("job list"),
        summary: "列出后台任务。",
        description: "每项给出任务号、种类、状态、所属工位和创建时间。只读；不记操作记录。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: None,
        requires_user: false,
        errors: &[ErrorCode::SysembleInternal],
        params_schema: params_schema::<JobListParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<JobListParams>,
        result_schema: result_schema::<JobListResult>,
        cli_args: CLI_NONE,
    },
    MethodSpec {
        name: "job.status",
        cli: Some("job status"),
        summary: "查看一个后台任务的状态。",
        description: "包括起止时间、退出码、任务结果和日志位置。只读；不记操作记录。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: None,
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<JobStatusParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<JobStatusParams>,
        result_schema: result_schema::<JobStatusResult>,
        cli_args: CLI_JOB_STATUS,
    },
    MethodSpec {
        name: "job.logs",
        cli: Some("job logs"),
        summary: "读取一个后台任务的两路日志尾部。",
        description: "`tail` 指定每路保留的最后多少行；结果分别给出 stdout 和 stderr，以及各自截掉的字节数。只读；不记操作记录。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: None,
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<JobLogsParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<JobLogsParams>,
        result_schema: result_schema::<JobLogsResult>,
        cli_args: CLI_JOB_LOGS,
    },
    MethodSpec {
        name: "job.wait",
        cli: Some("job wait"),
        summary: "等待一个后台任务结束，最多等 timeout_s 秒。",
        description: "任务已结束时立即返回；仍在运行时最多等到超时并返回 SYSEMBLE_TIMEOUT；超时不取消任务。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: None,
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<JobWaitParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<JobWaitParams>,
        result_schema: result_schema::<JobWaitResult>,
        cli_args: CLI_JOB_WAIT,
    },
    MethodSpec {
        name: "job.cancel",
        cli: Some("job cancel"),
        summary: "取消一个后台任务。",
        description: "停止承载任务的系统服务单元。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: None,
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<JobCancelParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<JobCancelParams>,
        result_schema: result_schema::<JobCancelResult>,
        cli_args: CLI_JOB_CANCEL,
    },
    MethodSpec {
        name: "history.query",
        cli: Some("history"),
        summary: "查询操作记录。",
        description: "按工位、方法、时间筛选；默认返回最近 100 条（上限 1000），按时间升序。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: None,
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<HistoryQueryParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<HistoryQueryParams>,
        result_schema: result_schema::<HistoryQueryResult>,
        cli_args: CLI_HISTORY_QUERY,
    },
    MethodSpec {
        name: "history.verify",
        cli: Some("history verify"),
        summary: "核对整条操作记录链。",
        description: "逐行重算摘要并检查 prev 衔接（含跨月文件）；报告第一处断点的文件、行号和原因。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: None,
        requires_user: false,
        errors: &[ErrorCode::SysembleInternal],
        params_schema: params_schema::<HistoryVerifyParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<HistoryVerifyParams>,
        result_schema: result_schema::<HistoryVerifyResult>,
        cli_args: CLI_NONE,
    },
    MethodSpec {
        name: "env.tree",
        cli: Some("env tree"),
        summary: "一台工位所在的整棵树：节点、它们的来历与判定。",
        description: "节点就是检查点。同一台工位里，节点的父节点是打点时它所在的那个检查点；从节点另起的工位挂在来源节点下面。每个节点带种类、环节名、创建时间、仓库提交号、以它为来源的判定，以及哪些工位当前在这个节点上。已归档的工位照常回答。命令行的文本输出只画每条分支最近的几个节点并写明省略了多少，`--json` 给全量。只读；不记操作记录。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<EnvTreeParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<EnvTreeParams>,
        result_schema: result_schema::<EnvTreeResult>,
        cli_args: CLI_ENV_POSITIONAL_ONLY,
    },
    MethodSpec {
        name: "summary",
        cli: Some("summary"),
        summary: "给 agent 的一次性文字概况。",
        description: "纯文字，不超过 40 行：占着预算的工位与预算的占用、每台工位当前所在的节点与它经过的最近一个里程碑、正在运行的任务、最近一次不是 pass 的判定（哪一步、原因、串口最后几行）。不含建议。只读；不记操作记录。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: None,
        requires_user: false,
        errors: &[ErrorCode::SysembleInternal],
        params_schema: params_schema::<SummaryParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<SummaryParams>,
        result_schema: result_schema::<SummaryResult>,
        cli_args: CLI_NONE,
    },
    MethodSpec {
        name: "target.up",
        cli: Some("target up"),
        summary: "在一台工位里起一台被测机（自测用）。",
        description: "同一台工位里同时只有一台被测机。带 `file`：按这份定义新建一台（`file` 是工位 `/work` 下的路径）；已经有一台——在运行或停着——时返回 `SYSEMBLE_BUSY`，先 `target.down`。不带：把已停止的那一台在原来的盘上再启动一次。模拟器跑在工位里，纯软件模拟，定义之外的东西不影响被测系统看到的机器。模拟器起不来时返回 `SYSEMBLE_TARGET_EXITED` 并附它标准错误的最后 20 行：新建的什么都不留，再次启动的回到调用之前的样子。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleTargetExited,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<TargetUpParams>,
        params_semantic_check: semantic_checks::<TargetUpParams>,
        example_params: example_params::<TargetUpParams>,
        result_schema: result_schema::<TargetUpResult>,
        cli_args: CLI_TARGET_UP,
    },
    MethodSpec {
        name: "target.status",
        cli: Some("target status"),
        summary: "被测机在运行还是已停止，到了哪个启动阶段。",
        description: "`running` 或 `stopped`（附退出码与时间）、这次启动已到的阶段（按阶段的先后）、显示模式、最后一帧的时间、通道、保存点。每次都当场去问，不凭上次记的。阶段是有人看的时候才认出来的：每一条带着依据的来源（`serial`、`textbuf` 是精确的，`ocr` 是近似的）、命中的规则与那一行、宿主注意到它的时刻；没有列出的阶段是没有观察到，不是没有经过。这个方法只看串口输出与文本模式的画面，不为阶段做文字识别：只有靠识别才看得出的阶段（图形画面、串口又不说话）不会因为问了状态而出现，要它们用 `target.wait` 等阶段或 `target.ui`。被测系统自己重启（模拟器没有退出）时阶段不回退。没有被测机时返回 `SYSEMBLE_NOT_FOUND`。只读；不记操作记录。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<TargetQueryParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<TargetQueryParams>,
        result_schema: result_schema::<TargetStatusResult>,
        cli_args: CLI_TARGET_QUERY,
    },
    MethodSpec {
        name: "target.down",
        cli: Some("target down"),
        summary: "停掉被测机；默认连同它的盘、保存点、帧与日志一起清掉。",
        description: "停掉的做法与断电相同：立即结束模拟器，不通知被测系统。要干净关机，先在被测机里自己关机，等 `target.status` 变为 `stopped`。`keep` 只停掉，其余保留，之后可以不带 `file` 地 `target.up` 再启动。没有被测机时照样成功。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<TargetDownParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<TargetDownParams>,
        result_schema: result_schema::<TargetDownResult>,
        cli_args: CLI_TARGET_DOWN,
    },
    MethodSpec {
        name: "target.serial",
        cli: Some("target serial"),
        summary: "被测机这次启动的串口日志。",
        description: "返回的文字已经去掉终端控制序列；原始字节另存。`since` 是原始日志里的字节偏移（上一次返回的 `offset`），超过末尾时返回空内容与当前的偏移；`tail` 只要最后那么多行。被测机停着时照常回答（最近一次启动的日志）。只读；不记操作记录。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<TargetSerialParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<TargetSerialParams>,
        result_schema: result_schema::<TargetSerialResult>,
        cli_args: CLI_TARGET_SERIAL,
    },
    MethodSpec {
        name: "target.wait",
        cli: Some("target wait"),
        summary: "等到串口或画面上出现一段文字，或者到达一个启动阶段。",
        description: "`serial`、`text`、`stage` 恰好给一个。等启动阶段：至少到了那个阶段就成立（它被跳过而更后面的阶段已经到了也算），已经到了的立即成立，回执里是实际观察到的阶段与它的依据；被测系统自己重启时阶段不回退，要等重启之后的登录提示用 `serial`。等串口文字：在这次启动的串口日志里找（去掉控制序列之后，从开头算起），已经出现过的立即成立。等画面文字：文本模式逐行找、空格原样；图形模式靠文字识别，先把连续的空白压成一个再找，结果是近似的。都区分大小写。命中时返回那一行与来源。到时限返回 `SYSEMBLE_TIMEOUT`，消息里带上已到的阶段、串口最后 20 行、当前画面的文字与它的来源。被测机停了返回 `SYSEMBLE_TARGET_EXITED`（串口里已经有要等的文字时仍算命中；等阶段没有这个例外）。只读；不记操作记录。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleTargetExited,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<TargetWaitParams>,
        params_semantic_check: semantic_checks::<TargetWaitParams>,
        example_params: example_params::<TargetWaitParams>,
        result_schema: result_schema::<TargetWaitResult>,
        cli_args: CLI_TARGET_WAIT,
    },
    MethodSpec {
        name: "target.ui",
        cli: Some("target ui"),
        summary: "被测机当前画面上的文字。",
        description: "文本模式：文本缓冲里的 25 行原文（`source` 为 `textbuf`），保留行内的空格，去掉行尾空白。图形模式：文字识别到的每一行（`source` 为 `ocr`，近似），带它在画面九格里的位置与一个只在画面变化前有效的编号；识别失败时照样成功，`lines` 为空、原因在 `note`。最多 60 行，省掉的行数在 `omitted_lines`。都带这一帧的摘要、尺寸与时间。用 UEFI 启动的系统画面是图形；要精确读屏，定义里写 `firmware: bios`。只读；不记操作记录。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleTargetExited,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<TargetQueryParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<TargetQueryParams>,
        result_schema: result_schema::<TargetUiResult>,
        cli_args: CLI_TARGET_QUERY,
    },
    MethodSpec {
        name: "target.frame",
        cli: Some("target frame"),
        summary: "被测机当前画面的图片（PNG）。",
        description: "可以只取一块（`region`），可以整数倍放大（`scale`，最近邻）：先裁剪，再放大，结果图的像素 (i, j) 等于那一块的像素 (i ÷ 倍数, j ÷ 倍数)。两者都不给时返回模拟器给出的那张图原样。结果图任何一边不超过 8192 像素。图片以 base64 放在结果里；命令行的 `--out` 把它写成文件，是在调用方一侧做的。运行时的状态不因取哪一块而变。只读；不记操作记录。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleTargetExited,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<TargetFrameParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<TargetFrameParams>,
        result_schema: result_schema::<TargetFrameResult>,
        cli_args: CLI_TARGET_FRAME,
    },
    MethodSpec {
        name: "target.input",
        cli: Some("target input"),
        summary: "向被测机键入文字或按键。",
        description: "`text` 与 `keys` 恰好给一个。默认送到模拟键盘：文字按美式键盘逐字符换成按键（可见的 ASCII 字符、制表符、行尾；别的字符拒绝，一个键也不发），键名如 `enter`、`esc`、`ctrl-alt-del`、`f2`。`to` 为 `serial` 时把文字的字节原样写进串口（只支持 `text`）。一次最多 4096 个字符或 256 个键。回执里的 `sent` 是发出了多少，不表示被测系统收到并处理了。被测机没有显示设备时不能送到键盘。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleTargetExited,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<TargetInputParams>,
        params_semantic_check: semantic_checks::<TargetInputParams>,
        example_params: example_params::<TargetInputParams>,
        result_schema: result_schema::<TargetInputResult>,
        cli_args: CLI_TARGET_INPUT,
    },
    MethodSpec {
        name: "target.exec",
        cli: Some("target exec"),
        summary: "在被测机里执行一条命令。",
        description: "命令只有一项时原样交给被测机的登录 shell；多项时逐项按 POSIX 单引号规则加引号后用空格连起来。拼出来超过 65536 字节返回 `SYSEMBLE_INVALID_ARGUMENT`。命令返回非 0 不是接口错误：回执照给，`exit_code` 是命令的退出码。退出码 255 有两种来历：命令自己返回 255，或在被测机里被信号结束。超时后命令在被测机里可能还在跑。命令把后台进程留在标准输出或标准错误上不放（`sleep 100 &` 而不重定向）时，要等到时限才返回：留后台进程就把它的输出重定向走。返回的两路文字各保留最后 64 KiB，`*_dropped_bytes` 是前面丢掉的字节数。执行期间同一台被测机的其它方法照常回答，几条命令可以同时在跑；执行到一半被测机被停掉、拿掉、停了又起或换成另一台，都答 `SYSEMBLE_TARGET_EXITED`，消息写明是哪一种。命令原文会进操作记录，不要把秘密写在命令里。只用 SSH 通道；串口上不能执行命令。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleTargetExited,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<TargetExecParams>,
        params_semantic_check: semantic_checks::<TargetExecParams>,
        example_params: example_params::<TargetExecParams>,
        result_schema: result_schema::<TargetExecResult>,
        cli_args: CLI_TARGET_EXEC,
    },
    MethodSpec {
        name: "target.copy",
        cli: Some("target copy"),
        summary: "把文件送进被测机，或从被测机取出来。",
        description: "恰好给一对：`to` 与 `src` 送进去（`src` 相对于工位的 `/work`），或 `from` 与 `dst` 取出来（`dst` 相对于工位的 `/work`）。送进去不是原子的：中途失败会在被测机里留下半截文件，原内容已经没了；取出来先写临时文件再改名。工位这一头的文件在工位里读写，不超过 64 MiB，`src` 必须是普通文件，`dst` 所在的目录必须已经在。`NOT_FOUND` 有五种来历（没有被测机、工位里没有 `src`、工位里没有 `dst` 的目录、被测机里读不成、被测机里写不成），靠消息分清：消息开头写明是 `in the workspace` 还是 `in the target`；只有“没有被测机”的 `next` 指向 `target up`。只用 SSH 通道。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleTargetExited,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<TargetCopyParams>,
        params_semantic_check: semantic_checks::<TargetCopyParams>,
        example_params: example_params::<TargetCopyParams>,
        result_schema: result_schema::<TargetCopyResult>,
        cli_args: CLI_TARGET_COPY,
    },
    MethodSpec {
        name: "target.checkpoint",
        cli: Some("target checkpoint"),
        summary: "给停着的被测机打一个保存点。",
        description: "把被测机会变的那几样（主盘之上的覆盖层、定义里的空盘、固件的变量区）整份复制一份，编号 `t1`、`t2`…。只在 `stopped` 时可用：在运行时返回 `SYSEMBLE_BUSY`，先 `target.down` 带 `keep`。耗时与占用的空间同这些文件的大小成正比；工位里放不下时返回 `SYSEMBLE_BUDGET_EXCEEDED`。没有会变的盘的被测机（光盘主盘、`bios`、没有空盘）返回 `SYSEMBLE_INVALID_ARGUMENT`。保存点不能单独删，随 `target.down`（不带 `keep`）一起清掉；现有哪几个看 `target.status` 的 `checkpoints`。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleBudgetExceeded,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<TargetQueryParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<TargetQueryParams>,
        result_schema: result_schema::<TargetCheckpointResult>,
        cli_args: CLI_TARGET_QUERY,
    },
    MethodSpec {
        name: "target.restore",
        cli: Some("target restore"),
        summary: "把被测机的盘换回某个保存点。",
        description: "只换盘：启动次数与以前的串口日志接着原来的，别的保存点都还在。现在盘上的内容会丢掉，想留就先打一个保存点。要么整套换成保存时的内容，要么什么都没换：保存点的内容与当初记下的不符时返回 `SYSEMBLE_INTEGRITY`，现在的盘不动。只在 `stopped` 时可用：在运行时返回 `SYSEMBLE_BUSY`，先 `target.down` 带 `keep`。保存点不存在时返回 `SYSEMBLE_NOT_FOUND`，消息里列出现有的。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleBudgetExceeded,
            ErrorCode::SysembleIntegrity,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<TargetRestoreParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<TargetRestoreParams>,
        result_schema: result_schema::<TargetRestoreResult>,
        cli_args: CLI_TARGET_RESTORE,
    },
    MethodSpec {
        name: "target.diff",
        cli: Some("target diff"),
        summary: "比较被测机的两个状态。",
        description: "从保存点 `from` 到保存点 `to`；不给 `to` 就是到现在盘上的内容。比的是被测系统下次启动时会看到的样子（文件系统的日志回放之后）。按分区比：两边编号与起始位置相同的分区算一对，文件系统是 ext4、xfs、vfat 的交给与 `env.diff` 相同的比较程序，其余的记在 `skipped` 里并写明原因。在工位里算，不起检验机；结果是给你自己看的，不是证据。耗时操作，返回任务号，差异内容在任务结果里；取消要等工位里的这一次比较返回才生效。只在 `stopped` 时可用：在运行时返回 `SYSEMBLE_BUSY`，先 `target.down` 带 `keep`。",
        streaming: false,
        long_running: true,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleBudgetExceeded,
            ErrorCode::SysembleIntegrity,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<TargetDiffParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<TargetDiffParams>,
        result_schema: result_schema::<TargetDiffResult>,
        cli_args: CLI_TARGET_DIFF,
    },
    MethodSpec {
        name: "check.run",
        cli: Some("check run"),
        summary: "自测：在工位里按检验定义一步一步执行，给出通过、不通过或没有结论。",
        description: "检验定义（`check/v1`）有六种步骤：启动（boot）、等待（wait）、输入（input）、送取文件（copy）、故障（fault）、断言（assert）。结果只有三种：`pass`、`fail`、`inconclusive`（带原因）；一个断言都没有的定义不会是 `pass`。每次执行都从定义指的被测机定义新建一台被测机；结束后它留在最后的样子，可以接着用 `target.*` 去看，下一次自测把它换掉。工位里已有一台不是自测留下的被测机时返回 `SYSEMBLE_BUSY`，先 `target.down`。定义不合法、引用的文件不在，当场拒绝，不开始。耗时操作，返回任务号，结果在任务结果里；任务的退出码是 0（`pass`）、1（`fail`）、2（`inconclusive`）。取消在正在做的那一步做完时生效，已经做完的步骤的结果仍在任务结果里。这是自测：被测机在工位里，你够得着它，结果的保护级别是 `self_test`，不产生证据。",
        streaming: false,
        long_running: true,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleCancelled,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<CheckRunParams>,
        params_semantic_check: semantic_checks::<CheckRunParams>,
        example_params: example_params::<CheckRunParams>,
        result_schema: result_schema::<CheckRunStarted>,
        cli_args: CLI_CHECK_RUN,
    },
    MethodSpec {
        name: "verify.run",
        cli: Some("verify"),
        summary: "判定：在一台你进不去的虚拟机里执行同一份检验定义，留下进链的证据。",
        description: "与 `check.run` 执行的是同一份检验定义、同一套规则，区别在被测机在哪：这里它在工具自己起的一台封闭的检验机里，agent 没有任何办法进去或改动它。开始时，定义点名的文件（主盘镜像、现成的盘、私钥、要送进去的文件）由运行时从工位的共享目录里取出一份、算出摘要；之后检验的、证据里记的都是这一份，工位里的文件再怎么变与这一次判定无关。这些文件必须是普通文件、不在符号链接后面、只有一个名字（不是硬链接）；主盘与现成的盘各不超过 64 GiB。不要求工位在运行；工位在运行时会先给它打一个自动保存点，证据的来源指向它。检验机的内存是被测机的 `memory_mb` 加 1024 MiB（不少于 2048），放不进预算返回 `SYSEMBLE_BUDGET_EXCEEDED`；同一时间只有一次判定，检验机也不与 `env.diff` 同时用，否则返回 `SYSEMBLE_BUSY`。耗时操作，返回任务号；任务的结果与 `check.run` 的形状相同，保护级别是 `sealed`，`evidence` 是证据的编号；任务的退出码是 0（`pass`）、1（`fail`）、2（`inconclusive`）。检验机起来之前失败（取文件超过 600 秒、文件又不见了、检验机没起来、这时被取消）的任务以那个错误结束，没有证据；起来之后无论怎样结束——含被取消——都写证据并登记。证据用 `evidence.get` 看、`evidence.verify` 核对。带 `baseline`（随 App 发的基线，只认名字，不存在返回 `SYSEMBLE_NOT_FOUND`）时，不论自己的检验结果如何，再逐份判定基线里的检验，每份各有证据；任务结果的 `verdict` 仍是自己那份检验的，另加 `baseline`：每份基线检验的判定与证据编号、偏离的列表（`<基线检验名>:<步骤序号>`）。总的结果与豁免看 `baseline.result`（M4 契约 Q8）。",
        streaming: false,
        long_running: true,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleBudgetExceeded,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleCancelled,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<VerifyRunParams>,
        params_semantic_check: semantic_checks::<VerifyRunParams>,
        example_params: example_params::<VerifyRunParams>,
        result_schema: result_schema::<CheckRunStarted>,
        cli_args: CLI_VERIFY_RUN,
    },
    MethodSpec {
        name: "bisect.run",
        cli: Some("bisect"),
        summary: "二分：沿第一父提交找一个最早让判定失败的提交。",
        description: "在每个候选提交上先干净检出、再在工位里构建、然后在封闭检验机里判定；找到最早失败的提交，或两端不成立时报告端点的问题。每一步都留下证据。耗时操作，返回任务号。",
        streaming: false,
        long_running: true,
        read_only: false,
        target_param: Some("env"),
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleProtected,
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleBudgetExceeded,
            ErrorCode::SysembleGuestUnreachable,
            ErrorCode::SysembleUserInControl,
            ErrorCode::SysembleTimeout,
            ErrorCode::SysembleCancelled,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<BisectRunParams>,
        params_semantic_check: semantic_checks::<BisectRunParams>,
        example_params: example_params::<BisectRunParams>,
        result_schema: result_schema::<CheckRunStarted>,
        cli_args: CLI_BISECT_RUN,
    },
    MethodSpec {
        name: "evidence.list",
        cli: Some("evidence list"),
        summary: "列出登记过的证据。",
        description: "每一次封闭判定留下一条证据，登记在操作记录的链上。这里按登记的先后列出：编号、时间、工位、整体判定与原因、任务号。只认登记过的；证据目录下没有登记的东西不是证据。某一条登记在而它的目录不在了、或清单读不了，照样列出，`problem` 写明是哪一种（这时别的几项来自链上那一行）。只读；不记操作记录。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: None,
        requires_user: false,
        errors: &[ErrorCode::SysembleInternal],
        params_schema: params_schema::<EvidenceListParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<EvidenceListParams>,
        result_schema: result_schema::<EvidenceListResult>,
        cli_args: CLI_EVIDENCE_LIST,
    },
    MethodSpec {
        name: "evidence.get",
        cli: Some("evidence show"),
        summary: "一条证据：清单、文件列表、登记的摘要、目录在哪。",
        description: "清单里有：检验了什么（每个输入文件的角色、路径、摘要、大小，两份定义的摘要，基础镜像、运行时与模拟器的版本）、在什么环境里（`simulated`）、保护级别（`sealed`）、从哪来（工位与判定前的自动保存点）、每一次执行每一步的结果、整体判定、限制、上一条证据。`files` 是证据目录下每个文件的相对路径、大小与摘要（现算的）；`digest` 是链上登记的那个目录摘要；`dir` 是目录在宿主上的绝对路径——帧、串口日志、每一步的输出都在那里，直接读。它不替你核对摘要，那是 `evidence.verify`。编号没有登记返回 `SYSEMBLE_NOT_FOUND`；登记了而目录不在或清单读不了返回 `SYSEMBLE_INTEGRITY`。只读；不记操作记录。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: None,
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleIntegrity,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<EvidenceGetParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<EvidenceGetParams>,
        result_schema: result_schema::<EvidenceGetResult>,
        cli_args: CLI_EVIDENCE_GET,
    },
    MethodSpec {
        name: "evidence.verify",
        cli: Some("evidence verify"),
        summary: "核对证据目录与链上登记的摘要是否一致。",
        description: "对一条（给了编号）或全部登记过的证据：重新计算目录的摘要，与登记时写进操作记录的那个比较。一致的编号列在 `checked` 里。有任何一条不一致、或登记在而目录不在，返回 `SYSEMBLE_INTEGRITY`，消息里写明是哪一条、哪一种；操作记录本身读不通（不知道登记了哪些）也返回 `SYSEMBLE_INTEGRITY`。一条登记都没有时成功，`checked` 为空。它核对的是证据与链上那一行；链本身有没有被改过用 `history.verify` 看。只读；不记操作记录。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: None,
        requires_user: false,
        errors: &[
            ErrorCode::SysembleInvalidArgument,
            ErrorCode::SysembleNotFound,
            ErrorCode::SysembleIntegrity,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<EvidenceVerifyParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<EvidenceVerifyParams>,
        result_schema: result_schema::<EvidenceVerifyResult>,
        cli_args: CLI_EVIDENCE_VERIFY,
    },
    MethodSpec {
        name: "gc",
        cli: Some("gc"),
        summary: "回收不再需要的残留、日志、检查点和产物。",
        description: "`dry_run` 只列出会删什么。证据和操作记录不自动删。",
        streaming: false,
        long_running: false,
        read_only: false,
        target_param: None,
        requires_user: false,
        errors: &[
            ErrorCode::SysembleBusy,
            ErrorCode::SysembleInternal,
        ],
        params_schema: params_schema::<GcParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<GcParams>,
        result_schema: result_schema::<GcResult>,
        cli_args: CLI_GC,
    },
    MethodSpec {
        name: "doctor",
        cli: Some("doctor"),
        summary: "自检：返回运行时这一半的检查结果。",
        description: "本地部分由命令行自己跑；运行时在的话再问它要另一半。",
        streaming: false,
        long_running: false,
        read_only: true,
        target_param: None,
        requires_user: false,
        errors: &[ErrorCode::SysembleInternal],
        params_schema: params_schema::<DoctorParams>,
        params_semantic_check: no_checks,
        example_params: example_params::<DoctorParams>,
        result_schema: result_schema::<DoctorResult>,
        cli_args: CLI_NONE,
    },
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_names_are_unique_and_findable() {
        let mut names: Vec<&str> = METHODS.iter().map(|spec| spec.name).collect();
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count);
        for spec in METHODS {
            assert!(find(spec.name).is_some(), "{} is not findable", spec.name);
        }
        // Contract K4 has 26 methods; M2 has added `env.tree`, `summary`,
        // thirteen `target.*`, `check.run`, `verify.run` and three
        // `evidence.*` (contract L5) so far, and now `bisect.run` (N13).
        // The other M2 methods are registered together with their handlers.
        // M4 (contract Q13) adds them as they are implemented: `gate.get`,
        // `gate.set`, `approval.list`, `approval.decide`, `review.request`,
        // `review.list`, `review.decide`, `review.pack`, `review.diff`,
        // `baseline.list`, `baseline.show`, `baseline.result`,
        // `baseline.waive`, and the five `credential.*` so far.
        assert_eq!(count, 71);
    }

    #[test]
    fn every_method_has_an_example_that_validates() {
        for spec in METHODS {
            let example = (spec.example_params)();
            let problems = crate::validate::check_params(spec, &example);
            assert!(
                problems.is_empty(),
                "{} example {example} is invalid: {problems:?}",
                spec.name
            );
        }
    }

    #[test]
    fn cli_paths_are_unique() {
        let mut paths: Vec<&str> = METHODS.iter().filter_map(|spec| spec.cli).collect();
        let count = paths.len();
        paths.sort_unstable();
        paths.dedup();
        assert_eq!(paths.len(), count);
    }

    #[test]
    fn computed_errors_follow_control_rules() {
        for spec in METHODS {
            let errors = possible_errors(spec);
            assert_eq!(
                errors.contains(&ErrorCode::SysembleUserInControl),
                !spec.read_only,
                "{}: USER_IN_CONTROL must follow read_only",
                spec.name
            );
            assert_eq!(
                errors.contains(&ErrorCode::SysembleNotReady),
                spec.name != "hello"
            );
        }
        assert!(find("env.takeover").unwrap().requires_user);
    }

    /// Pins revised K4's read-only set. Tests 12 and 14 themselves are driven
    /// by the registry; this test only protects the set from silent drift.
    #[test]
    fn read_only_methods_are_the_revised_contract_set() {
        let mut actual: Vec<&str> = METHODS
            .iter()
            .filter(|spec| spec.read_only)
            .map(|spec| spec.name)
            .collect();
        actual.sort_unstable();
        let mut expected = vec![
            "doctor",
            "env.checkpoints",
            "env.inspect",
            "env.list",
            "env.status",
            "env.tree",
            "evidence.get",
            "evidence.list",
            "evidence.verify",
            "hello",
            "history.query",
            "history.verify",
            "job.list",
            "job.logs",
            "job.status",
            "job.wait",
            "summary",
            "net.list",
            "gate.get",
            "approval.list",
            "review.list",
            "review.pack",
            "baseline.list",
            "baseline.show",
            "credential.list",
            "baseline.result",
            "target.list",
            "target.frame",
            "target.serial",
            "target.status",
            "target.ui",
            "target.wait",
        ];
        expected.sort_unstable();
        assert_eq!(actual, expected);
    }

    #[test]
    fn cli_metadata_matches_the_params_schemas() {
        for spec in METHODS {
            let schema = (spec.params_schema)();
            let properties = schema
                .get("properties")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let mut seen = Vec::new();
            for arg in spec.cli_args {
                assert!(
                    properties.contains_key(arg.field),
                    "{}: cli arg field `{}` is not a params field",
                    spec.name,
                    arg.field
                );
                assert!(
                    !seen.contains(&arg.field),
                    "{}: duplicate cli arg field",
                    spec.name
                );
                seen.push(arg.field);
                assert!(
                    arg.option.is_none_or(|option| option.starts_with("--")),
                    "{}: option must start with --",
                    spec.name
                );
                if arg.kind == CliValueKind::Bool {
                    assert!(
                        arg.value_name.is_none(),
                        "{}: flags take no value",
                        spec.name
                    );
                } else {
                    assert!(
                        arg.value_name.is_some(),
                        "{}: value name is required",
                        spec.name
                    );
                }
                if arg.kind == CliValueKind::Enum {
                    assert!(!arg.choices.is_empty(), "{}: enum needs choices", spec.name);
                }
                if arg.key_value {
                    assert_eq!(arg.kind, CliValueKind::Map);
                    assert!(arg.repeatable);
                }
                if arg.trailing {
                    assert!(
                        arg.repeatable,
                        "{}: trailing args are repeatable",
                        spec.name
                    );
                }
            }
            if spec.cli.is_some() {
                for field in properties.keys() {
                    // env.run's origin is derived from the script argument.
                    if field == "origin" {
                        continue;
                    }
                    assert!(
                        spec.cli_args.iter().any(|arg| arg.field == field),
                        "{}: params field `{field}` has no cli arg",
                        spec.name
                    );
                }
            }
        }
    }

    #[test]
    fn every_method_with_a_cli_path_has_a_full_path() {
        for spec in METHODS {
            if let Some(cli) = spec.cli {
                assert!(!cli.is_empty());
                assert!(!cli.ends_with(' '));
                assert!(!cli.starts_with("sysemble "));
            }
        }
    }
}
