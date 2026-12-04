// Interface text in Chinese and English, plus time formatting.
//
// The language follows the system unless the user picked one in Settings.
// Every sentence the main window shows lives here so the two languages stay
// side by side; `{name}` placeholders are filled by `t(key, vars)`.
(() => {
  "use strict";

  const zh = {
    "nav.label": "主导航",
    "nav.inbox": "待处理",
    "nav.stations": "工位",
    "nav.log": "记录",
    "nav.settings": "设置与诊断",
    "nav.palette": "搜索或执行…",
    "nav.health.ok": "正常",
    "nav.health.bad": "需处理",
    "nav.health.starting": "启动中",

    "summary.starting": "正在启动…",
    "summary.preparing": "正在准备…",
    "summary.running": "{n} 台工位在运行",
    "summary.none": "没有工位在运行",
    "summary.preview": "预览模式",

    "inbox.title": "待处理",
    "inbox.count": "{n} 件事需要你处理",
    "inbox.empty.title": "没有需要你处理的事",
    "inbox.idle.none": "还没有工位。agent 需要时会自己创建。",
    "inbox.idle.stopped": "所有工位都停着。",
    "inbox.idle.agent": "agent 正在使用 {names}。",
    "inbox.idle.jobs": "{n} 个任务正在运行。",
    "inbox.dismiss": "知道了",
    "inbox.more": "显示其余 {n} 条",
    "stale.note": "读不到最新的状态，正在重试。下面显示的是上一次读到的内容。",
    "stale.first": "还读不到状态，正在重试。",
    "list.sep": "、",
    "inbox.view": "查看",
    "inbox.runtime.title": "运行时出了问题",
    "inbox.components.title": "缺少 {n} 个必要的组件",
    "inbox.components.sub": "工位暂时无法启动。打开诊断看缺的是哪一个。",
    "inbox.image.title": "基础镜像没有装好",
    "inbox.cli.title": "入口命令没有装好",
    "inbox.cli.sub": "agent 暂时调用不到 Sysemble。",
    "inbox.diagnose": "查看诊断",
    "inbox.failed.title": "{name} 出了问题",
    "inbox.failed.sub": "这台工位处于故障状态，agent 无法使用。",
    "inbox.unreadable.title": "读不到 {name} 的状态",
    "inbox.control.title": "你在控制 {name}",
    "inbox.control.sub": "交还之前，agent 新发起的改动会被拒绝。",
    "inbox.control.since": "从 {when}开始。",
    "inbox.job.failed": "{name} 上的任务失败了",
    "inbox.job.interrupted": "{name} 上的任务被中断了",
    "inbox.job.noenv": "一个任务失败了",
    "inbox.warning.title": "运行时提醒",

    "setup.title": "正在准备 Sysemble",
    "setup.sub": "不需要你做任何事。",
    "setup.phase": "正在准备基础镜像 · {percent}%",
    "setup.path.text": "入口命令装好了，但所在的目录不在你的搜索路径里。想在终端里直接用，把这一行加进 shell 配置：",
    "copy": "复制",
    "copied": "已复制",

    "stations.title": "工位",
    "stations.empty.title": "还没有工位",
    "stations.empty.sub": "agent 需要时会自己创建，你不需要在这里做任何事。",
    "state.creating": "正在创建",
    "state.starting": "正在启动",
    "state.ready": "运行中",
    "state.stopping": "正在停止",
    "state.stopped": "已停止",
    "state.failed": "出了问题",
    "state.archived": "已归档",
    "state.checkpointing": "正在创建检查点",
    "state.paused": "已暂停",
    "owner.agent": "agent 在控制",
    "owner.user": "你在控制",
    "owner.agent_to_user": "正在交给你",
    "action.takeover": "接管",
    "action.handback": "交还",
    "action.down": "停止",
    "action.down.confirm": "确认停止",
    "action.cancel": "取消",
    "action.working": "请稍候…",
    "cost.takeover": "接管后，agent 新发起的改动会被拒绝；已经在运行的命令会继续跑完。",
    "cost.handback": "交还后，agent 可以继续使用这台工位。",
    "cost.stopped": "agent 需要时会重新启动它。磁盘上的内容都在。",
    "cost.failed": "可以停止它；agent 下次需要时会重新启动。",
    "cost.busy": "这一步完成后才能操作。",
    "cost.down": "停止会结束工位里正在运行的进程，磁盘上的内容保留。",
    "station.doing": "正在做什么",
    "station.doing.none": "没有正在运行的任务。",
    "station.doing.user": "由你控制。交还之前，agent 不能在这台工位上做新的改动。",
    "station.doing.job": "{kind} · {when}开始",
    "station.jobs": "最近的任务",
    "station.history": "最近的操作",
    "station.history.all": "查看全部记录",
    "station.details": "详情",
    "detail.address": "地址",
    "detail.memory": "内存",
    "detail.cpus": "处理器",
    "detail.session": "会话",
    "detail.id": "编号",
    "detail.image": "镜像",
    "detail.created": "创建于",
    "job.queued": "排队中",
    "job.running": "运行中",
    "job.succeeded": "完成",
    "job.failed": "失败",
    "job.cancelled": "已取消",
    "job.interrupted": "被中断",
    "job.line": "{kind}{state}",
    "job.kind.command": "后台命令",
    "job.kind.other": "后台任务",

    "log.title": "记录",
    "log.all": "全部",
    "log.empty": "还没有记录。",
    "log.more": "显示更早的记录",
    "log.failed": "失败",
    "log.refused": "没有执行",
    "log.refused.user": "没有执行 · 你在控制",
    "log.detail.method": "方法",
    "log.detail.result": "结果",
    "log.detail.duration": "耗时",
    "log.detail.seq": "序号",
    "who.agent": "agent ",
    "who.user": "你",
    "who.system": "系统",
    "op.env.up": "{who}启动了 {target}",
    "op.env.down": "{who}停止了 {target}",
    "op.env.exec": "{who}在 {target} 上执行了命令",
    "op.env.run": "{who}在 {target} 上启动了任务",
    "op.env.checkpoint": "{who}为 {target} 创建了检查点",
    "op.env.restore": "{who}把 {target} 恢复到了检查点",
    "op.env.reset": "{who}重置了 {target}",
    "op.env.rm": "{who}删除了 {target}",
    "op.env.takeover": "{who}接管了 {target}",
    "op.env.handback": "{who}交还了 {target}",
    "op.env.finish": "{who}结束了在 {target} 上的工作",
    "op.env.diff": "{who}查看了 {target} 的改动",
    "op.job.cancel": "{who}取消了一个任务",
    "op.gc": "{who}清理了不再使用的数据",
    "op.other": "{who}执行了 {method} {target}",
    "op.env.up.tried": "{who}想启动 {target}",
    "op.env.down.tried": "{who}想停止 {target}",
    "op.env.exec.tried": "{who}想在 {target} 上执行命令",
    "op.env.run.tried": "{who}想在 {target} 上启动任务",
    "op.env.checkpoint.tried": "{who}想为 {target} 创建检查点",
    "op.env.restore.tried": "{who}想把 {target} 恢复到检查点",
    "op.env.reset.tried": "{who}想重置 {target}",
    "op.env.rm.tried": "{who}想删除 {target}",
    "op.env.takeover.tried": "{who}想接管 {target}",
    "op.env.handback.tried": "{who}想交还 {target}",
    "op.env.finish.tried": "{who}想结束在 {target} 上的工作",
    "op.env.diff.tried": "{who}想查看 {target} 的改动",
    "op.job.cancel.tried": "{who}想取消一个任务",
    "op.gc.tried": "{who}想清理不再使用的数据",
    "op.other.tried": "{who}想执行 {method} {target}",

    "settings.title": "设置与诊断",
    "health.ok.title": "一切正常",
    "health.ok.sub": "运行时、基础镜像、入口命令都已就绪。",
    "health.bad.title": "有 {n} 项需要处理",
    "health.bad.sub": "打开逐项看具体是哪一项。",
    "health.starting.title": "正在启动",
    "health.starting.sub": "运行时正在恢复上次的工位。",
    "health.toggle.open": "查看逐项",
    "health.toggle.close": "收起",
    "check.runtime": "运行时",
    "check.helper": "虚拟机助手",
    "check.base_image": "基础镜像文件",
    "check.guest_tool": "工位内的工具",
    "check.image": "基础镜像",
    "check.cli": "入口命令",
    "check.skill": "agent 指南",
    "check.skill.named": "agent 指南（{id}）",
    "check.ok": "就绪",
    "check.missing": "没有找到",
    "check.installing": "正在安装 {percent}%",
    "check.failed": "没有装好",
    "check.user_owned": "已有你自己的文件，没有改动",
    "check.missing_parent": "没有安装对应的 agent，已跳过",
    "settings.version": "版本",
    "settings.language": "语言",
    "settings.appearance": "外观",
    "settings.system": "跟随系统",
    "settings.light": "浅色",
    "settings.dark": "深色",
    "settings.details": "详情",
    "settings.socket": "接口地址",
    "settings.home": "数据目录",
    "settings.builder": "参考构建",
    "settings.builder.sub": "从规格文件构建一份参考系统镜像。平时用不到。",
    "settings.open": "打开",

    "builder.title": "参考构建",
    "builder.back": "返回设置",
    "builder.step1": "选规格文件",
    "builder.step2": "检查",
    "builder.step3": "构建",
    "builder.spec": "规格文件",
    "builder.out": "输出目录",
    "builder.load": "读取",
    "builder.validate": "检查",
    "builder.plan": "估算",
    "builder.dry": "试运行",
    "builder.build": "构建",
    "builder.cancel": "取消",
    "builder.layers": "这份规格声明了什么",
    "builder.raw": "原始规格",
    "builder.planhead": "估算",
    "builder.diff": "声明 → 实际",
    "builder.log": "构建输出",
    "builder.engine.install": "安装构建引擎",

    "quit.title.one": "还有 1 台工位在运行",
    "quit.title.many": "还有 {n} 台工位在运行",
    "quit.title.jobs": "还有任务在运行",
    "quit.body": "退出会停止它们，agent 正在做的事会中断。磁盘上的内容都保留，下次可以接着用。",
    "quit.jobs": "{n} 个任务正在运行",
    "quit.keep": "继续运行",
    "quit.stop": "停止并退出",
    "quit.stopping.title": "正在停止工位…",
    "quit.stopping.body": "正在关闭每台虚拟机，完成后应用退出。",

    "palette.placeholder": "输入要做的事…",
    "palette.empty": "没有匹配的操作",
    "palette.go": "前往 {name}",
    "palette.takeover": "接管 {name}",
    "palette.handback": "交还 {name}",
    "palette.down": "停止 {name}",
    "palette.quit": "退出 Sysemble",

    "toast.close": "关闭",
    "toast.failed.takeover": "没能接管 {name}",
    "toast.failed.handback": "没能交还 {name}",
    "toast.failed.down": "没能停止 {name}",
    "toast.failed.cancel": "没能取消任务",
    "toast.failed.generic": "操作没有成功",
    "toast.done.takeover": "已接管 {name}",
    "toast.done.handback": "已交还 {name}",
    "toast.done.down": "{name} 已停止",
    "toast.done.cancel": "任务已取消",
    "hint.SYSEMBLE_BUSY": "这台工位正忙，稍后再试。",
    "hint.SYSEMBLE_NOT_FOUND": "它已经不在了，列表会自动更新。",
    "hint.SYSEMBLE_USER_IN_CONTROL": "这台工位现在由你控制。",
    "hint.default": "稍后再试；如果一直不行，打开设置与诊断看看。",
    "preview.note": "这是浏览器预览，没有连接运行时。启动应用才能看到真实的工位。",

    "time.now": "刚刚",
    "time.minutes": "{n} 分钟前",
    "time.hours": "{n} 小时前",
    "time.yesterday": "昨天 {time}",
    "unit.mib": "{n} MiB",
  };

  const en = {
    "nav.label": "Main",
    "nav.inbox": "To do",
    "nav.stations": "Workspaces",
    "nav.log": "History",
    "nav.settings": "Settings",
    "nav.palette": "Search or run…",
    "nav.health.ok": "OK",
    "nav.health.bad": "Check",
    "nav.health.starting": "Starting",

    "summary.starting": "Starting…",
    "summary.preparing": "Getting ready…",
    "summary.running": "{n} running",
    "summary.none": "Nothing running",
    "summary.preview": "Preview",

    "inbox.title": "To do",
    "inbox.count": "{n} need your attention",
    "inbox.empty.title": "Nothing needs you",
    "inbox.idle.none": "No workspaces yet. The agent creates them when it needs one.",
    "inbox.idle.stopped": "All workspaces are stopped.",
    "inbox.idle.agent": "The agent is using {names}.",
    "inbox.idle.jobs": "{n} job(s) running.",
    "inbox.dismiss": "Dismiss",
    "inbox.more": "Show {n} more",
    "stale.note": "Cannot read the latest state; retrying. What you see below is the last state read.",
    "stale.first": "Cannot read the state yet; retrying.",
    "list.sep": ", ",
    "inbox.view": "View",
    "inbox.runtime.title": "The runtime has a problem",
    "inbox.components.title": "{n} required component(s) missing",
    "inbox.components.sub": "Workspaces cannot start. Open health to see which one.",
    "inbox.image.title": "The base image is not installed",
    "inbox.cli.title": "The command-line entry is not installed",
    "inbox.cli.sub": "The agent cannot reach Sysemble yet.",
    "inbox.diagnose": "Open health",
    "inbox.failed.title": "{name} has a problem",
    "inbox.failed.sub": "This workspace is in a failed state; the agent cannot use it.",
    "inbox.unreadable.title": "Cannot read the state of {name}",
    "inbox.control.title": "You are in control of {name}",
    "inbox.control.sub": "Until you hand it back, new changes from the agent are rejected.",
    "inbox.control.since": "Since {when}.",
    "inbox.job.failed": "A job on {name} failed",
    "inbox.job.interrupted": "A job on {name} was interrupted",
    "inbox.job.noenv": "A job failed",
    "inbox.warning.title": "Runtime notice",

    "setup.title": "Getting Sysemble ready",
    "setup.sub": "Nothing for you to do.",
    "setup.phase": "Preparing the base image · {percent}%",
    "setup.path.text": "The command-line entry is installed, but its folder is not on your PATH. To use it in a terminal, add this line to your shell profile:",
    "copy": "Copy",
    "copied": "Copied",

    "stations.title": "Workspaces",
    "stations.empty.title": "No workspaces yet",
    "stations.empty.sub": "The agent creates them when it needs one. Nothing for you to do here.",
    "state.creating": "Creating",
    "state.starting": "Starting",
    "state.ready": "Running",
    "state.stopping": "Stopping",
    "state.stopped": "Stopped",
    "state.failed": "Has a problem",
    "state.archived": "Archived",
    "state.checkpointing": "Saving a checkpoint",
    "state.paused": "Paused",
    "owner.agent": "agent in control",
    "owner.user": "you are in control",
    "owner.agent_to_user": "handing over to you",
    "action.takeover": "Take over",
    "action.handback": "Hand back",
    "action.down": "Stop",
    "action.down.confirm": "Confirm stop",
    "action.cancel": "Cancel",
    "action.working": "Working…",
    "cost.takeover": "After you take over, new changes from the agent are rejected; commands already running finish.",
    "cost.handback": "After you hand back, the agent can use this workspace again.",
    "cost.stopped": "The agent starts it again when needed. Everything on disk is kept.",
    "cost.failed": "You can stop it; the agent starts it again when needed.",
    "cost.busy": "Available when this step finishes.",
    "cost.down": "Stopping ends the processes running inside; everything on disk is kept.",
    "station.doing": "What it is doing",
    "station.doing.none": "No jobs running.",
    "station.doing.user": "Under your control. The agent cannot make new changes here until you hand back.",
    "station.doing.job": "{kind} · started {when}",
    "station.jobs": "Recent jobs",
    "station.history": "Recent activity",
    "station.history.all": "See all history",
    "station.details": "Details",
    "detail.address": "Address",
    "detail.memory": "Memory",
    "detail.cpus": "CPUs",
    "detail.session": "Session",
    "detail.id": "ID",
    "detail.image": "Image",
    "detail.created": "Created",
    "job.queued": "queued",
    "job.running": "running",
    "job.succeeded": "finished",
    "job.failed": "failed",
    "job.cancelled": "cancelled",
    "job.interrupted": "interrupted",
    "job.line": "{kind} {state}",
    "job.kind.command": "Background command",
    "job.kind.other": "Background job",

    "log.title": "History",
    "log.all": "All",
    "log.empty": "Nothing recorded yet.",
    "log.more": "Show earlier entries",
    "log.failed": "failed",
    "log.refused": "not carried out",
    "log.refused.user": "not carried out · you are in control",
    "log.detail.method": "Method",
    "log.detail.result": "Result",
    "log.detail.duration": "Duration",
    "log.detail.seq": "Sequence",
    "who.agent": "The agent",
    "who.user": "You",
    "who.system": "The system",
    "op.env.up": "{who} started {target}",
    "op.env.down": "{who} stopped {target}",
    "op.env.exec": "{who} ran a command on {target}",
    "op.env.run": "{who} started a job on {target}",
    "op.env.checkpoint": "{who} saved a checkpoint of {target}",
    "op.env.restore": "{who} restored {target} to a checkpoint",
    "op.env.reset": "{who} reset {target}",
    "op.env.rm": "{who} removed {target}",
    "op.env.takeover": "{who} took over {target}",
    "op.env.handback": "{who} handed back {target}",
    "op.env.finish": "{who} finished work on {target}",
    "op.env.diff": "{who} looked at the changes on {target}",
    "op.job.cancel": "{who} cancelled a job",
    "op.gc": "{who} cleaned up unused data",
    "op.other": "{who} ran {method} {target}",
    "op.env.up.tried": "{who} tried to start {target}",
    "op.env.down.tried": "{who} tried to stop {target}",
    "op.env.exec.tried": "{who} tried to run a command on {target}",
    "op.env.run.tried": "{who} tried to start a job on {target}",
    "op.env.checkpoint.tried": "{who} tried to save a checkpoint of {target}",
    "op.env.restore.tried": "{who} tried to restore {target} to a checkpoint",
    "op.env.reset.tried": "{who} tried to reset {target}",
    "op.env.rm.tried": "{who} tried to remove {target}",
    "op.env.takeover.tried": "{who} tried to take over {target}",
    "op.env.handback.tried": "{who} tried to hand back {target}",
    "op.env.finish.tried": "{who} tried to finish work on {target}",
    "op.env.diff.tried": "{who} tried to look at the changes on {target}",
    "op.job.cancel.tried": "{who} tried to cancel a job",
    "op.gc.tried": "{who} tried to clean up unused data",
    "op.other.tried": "{who} tried to run {method} {target}",

    "settings.title": "Settings & health",
    "health.ok.title": "Everything is fine",
    "health.ok.sub": "The runtime, base image and command-line entry are ready.",
    "health.bad.title": "{n} item(s) need attention",
    "health.bad.sub": "Open the list to see which.",
    "health.starting.title": "Starting",
    "health.starting.sub": "The runtime is restoring the previous workspaces.",
    "health.toggle.open": "Show each item",
    "health.toggle.close": "Hide",
    "check.runtime": "Runtime",
    "check.helper": "Virtual machine helper",
    "check.base_image": "Base image file",
    "check.guest_tool": "In-workspace tool",
    "check.image": "Base image",
    "check.cli": "Command-line entry",
    "check.skill": "Agent guide",
    "check.skill.named": "Agent guide ({id})",
    "check.ok": "ready",
    "check.missing": "not found",
    "check.installing": "installing {percent}%",
    "check.failed": "not installed",
    "check.user_owned": "your own file is there; left untouched",
    "check.missing_parent": "that agent is not installed; skipped",
    "settings.version": "Version",
    "settings.language": "Language",
    "settings.appearance": "Appearance",
    "settings.system": "Follow system",
    "settings.light": "Light",
    "settings.dark": "Dark",
    "settings.details": "Details",
    "settings.socket": "Interface address",
    "settings.home": "Data folder",
    "settings.builder": "Reference build",
    "settings.builder.sub": "Build a reference system image from a spec file. Rarely needed.",
    "settings.open": "Open",

    "builder.title": "Reference build",
    "builder.back": "Back to settings",
    "builder.step1": "Choose a spec",
    "builder.step2": "Check",
    "builder.step3": "Build",
    "builder.spec": "Spec file",
    "builder.out": "Output folder",
    "builder.load": "Load",
    "builder.validate": "Check",
    "builder.plan": "Estimate",
    "builder.dry": "Dry run",
    "builder.build": "Build",
    "builder.cancel": "Cancel",
    "builder.layers": "What this spec declares",
    "builder.raw": "Raw spec",
    "builder.planhead": "Estimate",
    "builder.diff": "Declared → resolved",
    "builder.log": "Build output",
    "builder.engine.install": "Install build engine",

    "quit.title.one": "1 workspace is still running",
    "quit.title.many": "{n} workspaces are still running",
    "quit.title.jobs": "Jobs are still running",
    "quit.body": "Quitting stops them and interrupts what the agent is doing. Everything on disk is kept for next time.",
    "quit.jobs": "{n} job(s) running",
    "quit.keep": "Keep running",
    "quit.stop": "Stop and quit",
    "quit.stopping.title": "Stopping workspaces…",
    "quit.stopping.body": "Shutting each virtual machine down; the app exits when done.",

    "palette.placeholder": "Type what you want to do…",
    "palette.empty": "No matching action",
    "palette.go": "Go to {name}",
    "palette.takeover": "Take over {name}",
    "palette.handback": "Hand back {name}",
    "palette.down": "Stop {name}",
    "palette.quit": "Quit Sysemble",

    "toast.close": "Close",
    "toast.failed.takeover": "Could not take over {name}",
    "toast.failed.handback": "Could not hand back {name}",
    "toast.failed.down": "Could not stop {name}",
    "toast.failed.cancel": "Could not cancel the job",
    "toast.failed.generic": "That did not work",
    "toast.done.takeover": "You are in control of {name}",
    "toast.done.handback": "{name} handed back",
    "toast.done.down": "{name} stopped",
    "toast.done.cancel": "Job cancelled",
    "hint.SYSEMBLE_BUSY": "This workspace is busy. Try again in a moment.",
    "hint.SYSEMBLE_NOT_FOUND": "It is gone already; the list updates on its own.",
    "hint.SYSEMBLE_USER_IN_CONTROL": "This workspace is under your control right now.",
    "hint.default": "Try again in a moment; if it keeps failing, open Settings & health.",
    "preview.note": "Browser preview: not connected to the runtime. Launch the app to see real workspaces.",

    "time.now": "just now",
    "time.minutes": "{n} min ago",
    "time.hours": "{n} h ago",
    "time.yesterday": "yesterday {time}",
    "unit.mib": "{n} MiB",
  };

  const DICTS = { zh, en };
  const STORE_KEY = "sysemble.lang";

  function stored(key) {
    try {
      return window.localStorage.getItem(key);
    } catch {
      return null;
    }
  }

  function store(key, value) {
    try {
      window.localStorage.setItem(key, value);
    } catch {
      // Storage can be unavailable; the choice then lasts for this window only.
    }
  }

  let choice = stored(STORE_KEY) || "system";
  const forced = new URLSearchParams(window.location.search).get("lang");
  if (forced === "zh" || forced === "en") choice = forced;

  function lang() {
    if (choice === "zh" || choice === "en") return choice;
    const system = String(window.navigator.language || "en").toLowerCase();
    return system.startsWith("zh") ? "zh" : "en";
  }

  function t(key, vars) {
    const dict = DICTS[lang()];
    let text = Object.prototype.hasOwnProperty.call(dict, key) ? dict[key] : en[key];
    if (text === undefined) return key;
    if (vars) {
      text = text.replace(/\{(\w+)\}/g, (whole, name) =>
        Object.prototype.hasOwnProperty.call(vars, name) ? String(vars[name]) : whole,
      );
    }
    return text;
  }

  function has(key) {
    return Object.prototype.hasOwnProperty.call(en, key);
  }

  // Fill static markup: data-i18n sets the text, data-i18n-<attr> an attribute.
  function apply(root) {
    const scope = root || document;
    document.documentElement.lang = lang() === "zh" ? "zh-CN" : "en";
    for (const node of scope.querySelectorAll("[data-i18n]")) {
      node.textContent = t(node.dataset.i18n);
    }
    for (const attr of ["placeholder", "aria-label", "title"]) {
      for (const node of scope.querySelectorAll(`[data-i18n-${attr}]`)) {
        node.setAttribute(attr, t(node.getAttribute(`data-i18n-${attr}`)));
      }
    }
  }

  function clock(date) {
    return date.toLocaleTimeString(lang() === "zh" ? "zh-CN" : "en-GB", {
      hour: "2-digit",
      minute: "2-digit",
      hour12: false,
    });
  }

  // "just now", "12 min ago", "3 h ago", "yesterday 18:20", then a date.
  function relative(value, now) {
    const date = new Date(value);
    if (!value || Number.isNaN(date.getTime())) return "";
    const current = now || new Date();
    const seconds = Math.max(0, (current.getTime() - date.getTime()) / 1000);
    if (seconds < 60) return t("time.now");
    if (seconds < 3600) return t("time.minutes", { n: Math.floor(seconds / 60) });
    const startOfToday = new Date(current);
    startOfToday.setHours(0, 0, 0, 0);
    if (date >= startOfToday) return t("time.hours", { n: Math.floor(seconds / 3600) });
    const startOfYesterday = new Date(startOfToday.getTime() - 86400000);
    if (date >= startOfYesterday) return t("time.yesterday", { time: clock(date) });
    const day = date.toLocaleDateString(lang() === "zh" ? "zh-CN" : "en-GB", {
      month: "short",
      day: "numeric",
    });
    return `${day} ${clock(date)}`;
  }

  window.I18N = {
    t,
    has,
    lang,
    apply,
    relative,
    clock,
    choice: () => choice,
    setChoice(value) {
      choice = value === "zh" || value === "en" ? value : "system";
      store(STORE_KEY, choice);
    },
    stored,
    store,
  };
})();
