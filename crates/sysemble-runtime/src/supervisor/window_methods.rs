//! `env.window` and `target.window` (MV contract 2.1): what the two methods
//! do and answer, the refusals of the table in item 4, and what
//! `env.status` says of a workspace's window (2.2 item 8). Also how the
//! runtime itself closes the windows of a workspace, and what the gate
//! means for `target.input` and `env.handback` (2.5 items 23 to 26).
//!
//! Neither method goes through `with_target`. The order is fixed: the checks
//! that need no lock, the handover lock, the shared slot, the window's gate.
//! The first two are held until the helper's receipt is here. The table of
//! helpers (for a peer target: its machine) is held only while the command
//! is written, so the same helper goes on answering everything else.

use std::sync::{Arc, TryLockError};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use sysemble_api::{
    ApiError, EnvDisplay, EnvWindowParams, EnvWindowResult, ErrorCode, Lang, TargetWindowParams,
    TargetWindowResult, WindowAction as Asked, DEFAULT_TARGET_NAME,
};

use super::helper::{WindowAction, WindowCause};
use super::record::DisplayRecord;
use super::window::{
    BeginError, CloseReason, InputGuard, PinGuard, WindowGate, WindowKey, WindowRequest,
    WindowSeat, WindowState,
};
use super::window_receipts::{NoReceipt, WindowGone, WindowWaiter};
use super::{user_controls, Supervisor, WorkspaceRecord};
use crate::i18n::{fill, tr};
use crate::target::store::{TargetRecord, TargetStore};

/// How long a handback waits for the history of the windows it closed.
const HANDBACK_RECORDS_WAIT: Duration = Duration::from_secs(2);

/// What a request of the user's asks of a window.
struct WindowOrder {
    asked: Asked,
    fullscreen: Option<bool>,
    title: String,
    lang: Lang,
}

impl WindowOrder {
    fn request(&self) -> WindowRequest {
        match self.asked {
            Asked::Open => WindowRequest::Open(self.lang),
            Asked::Close => WindowRequest::Close,
        }
    }

    fn action(&self) -> WindowAction<'_> {
        match self.asked {
            Asked::Open => WindowAction::Open {
                fullscreen: self.fullscreen,
                title: &self.title,
                lang: self.lang,
            },
            Asked::Close => WindowAction::Close,
        }
    }
}

impl Supervisor {
    /// The place of a workspace's window; none without a display.
    pub(super) fn workspace_window(
        &self,
        name: &str,
        display: Option<DisplayRecord>,
    ) -> Option<WindowSeat> {
        display.map(|display| WindowSeat {
            ledger: Arc::clone(&self.windows),
            key: WindowKey::workspace(name),
            baseline: (display.width, display.height),
            program: self.config.window_program.clone(),
        })
    }

    /// `env.window`. Who may ask and the shape of the parameters are decided
    /// before this is reached (the dispatcher's checks, rows 0 to 2).
    /// `lang` is the language the request is answered in; the helper writes
    /// the window's title in it.
    pub fn env_window(
        &self,
        params: &EnvWindowParams,
        lang: Lang,
    ) -> Result<EnvWindowResult, ApiError> {
        let name = self.window_workspace(&params.env)?;
        if self
            .record(&name)
            .is_some_and(|record| record.display.is_none())
        {
            return Err(no_display());
        }
        self.window_allowed(&name)?;
        self.holding_for_window(&name, "env.window", || {
            let key = WindowKey::workspace(&name);
            let order = WindowOrder {
                asked: params.action,
                fullscreen: params.fullscreen,
                title: name.clone(),
                lang,
            };
            // A workspace has no input method: nothing to wait for.
            self.window_command(&key, order.request(), Duration::ZERO, |id| {
                self.helpers
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .get_mut(&name)
                    .ok_or(WindowGone)?
                    .send_window(id, order.action(), WindowCause::App)
            })
            .map(result_of)
        })
    }

    /// `target.window`; see [`env_window`](Self::env_window).
    pub fn target_window(
        &self,
        params: &TargetWindowParams,
        lang: Lang,
    ) -> Result<TargetWindowResult, ApiError> {
        let name = self.window_workspace(&params.env)?;
        let which = self
            .roster(&name)?
            .resolve(params.name.as_deref())?
            .unwrap_or_else(|| DEFAULT_TARGET_NAME.to_string());
        self.window_target(&name, &which)?;
        self.window_allowed(&name)?;
        self.holding_for_window(&name, "target.window", || {
            // Another call may have replaced or removed it meanwhile.
            let record = self.window_target(&name, &which)?;
            let driver = self.peer_driver(&name, &which, None);
            let key = WindowKey::target(&name, &which);
            let order = WindowOrder {
                asked: params.action,
                fullscreen: params.fullscreen,
                title: format!("{name} / {which}"),
                lang,
            };
            // Row 7 before row 8; the ledger looks again as it begins.
            self.refuse_on_suspended_target(&name, &which, "target.window")?;
            if params.action == Asked::Open && self.windows.gate(&key) == WindowGate::Pending {
                return Err(window_command_pending());
            }
            if !driver.is_running(&record.instance) {
                return Err(target_stopped());
            }
            let wait = self.config.window_input_wait;
            self.window_command(&key, order.request(), wait, |id| {
                driver.send_window(&record.instance, id, order.action(), WindowCause::App)
            })
            .map(result_of)
        })
    }

    /// Row 3 for a workspace. An archived one is refused as every method
    /// that changes something refuses it.
    fn window_workspace(&self, env: &str) -> Result<String, ApiError> {
        let name = self
            .resolve_existing(Some(env), "")
            .map_err(|_| no_such_workspace(env))?;
        self.refuse_archived(&name)?;
        Ok(name)
    }

    /// Rows 3 and 4b: the record of a peer target.
    fn window_target(&self, name: &str, which: &str) -> Result<TargetRecord, ApiError> {
        let record = self.roster(name)?.store(which).load().map_err(|error| {
            ApiError::internal(format!(
                "the record of target `{which}` in workspace `{name}` cannot be read: {error}"
            ))
        })?;
        let record = record.ok_or_else(|| no_such_target(name, which))?;
        if record.is_peer() {
            Ok(record)
        } else {
            Err(not_a_peer_target())
        }
    }

    /// Rows 5 and 6. Takes no lock beyond a look at the record.
    fn window_allowed(&self, name: &str) -> Result<(), ApiError> {
        if !user_controls(self.paths(name).read_ownership().owner()) {
            return Err(user_not_in_control());
        }
        self.refuse_while_suspended(name)?;
        if self
            .record(name)
            .is_none_or(|record| record.state != "ready")
        {
            return Err(workspace_not_running());
        }
        Ok(())
    }

    /// Run `act` with the handover lock and a shared slot of workspace
    /// `name`, after looking at rows 5 and 6 again. Neither is waited for.
    fn holding_for_window<T>(
        &self,
        name: &str,
        kind: &str,
        act: impl FnOnce() -> Result<T, ApiError>,
    ) -> Result<T, ApiError> {
        let lock = self.handover_lock(name);
        let _handover = match lock.try_lock() {
            Ok(guard) => guard,
            Err(TryLockError::Poisoned(poisoned)) => poisoned.into_inner(),
            Err(TryLockError::WouldBlock) => return Err(workspace_changing()),
        };
        let _shared = self
            .locks
            .try_shared(name, kind)
            .map_err(|_| workspace_changing())?;
        self.window_allowed(name)?;
        act()
    }

    /// One `window` command from the gate to its receipt. The caller holds
    /// whatever keeps the machine from being stopped; `send` writes the
    /// command under the `id` it is given and returns the waiter, holding
    /// nothing of the helper's any more. On a timeout the gate stays
    /// pending until the receipt comes after all or the helper ends.
    pub(super) fn window_command(
        &self,
        key: &WindowKey,
        request: WindowRequest,
        input_wait: Duration,
        send: impl FnOnce(u64) -> Result<WindowWaiter, WindowGone>,
    ) -> Result<WindowState, ApiError> {
        let waiter = self.begin_window_command(key, request, input_wait, send)?;
        window_outcome(waiter, self.config.window_timeout)
    }

    /// The first half of [`window_command`](Self::window_command): through
    /// the gate, and written to the helper.
    fn begin_window_command(
        &self,
        key: &WindowKey,
        request: WindowRequest,
        input_wait: Duration,
        send: impl FnOnce(u64) -> Result<WindowWaiter, WindowGone>,
    ) -> Result<WindowWaiter, ApiError> {
        let id = self
            .windows
            .begin(key, request, input_wait)
            .map_err(|error| match error {
                BeginError::NoHelper => helper_gone(),
                BeginError::Pending => window_command_pending(),
                BeginError::InputsInFlight => input_still_being_sent(),
            })?;
        send(id).map_err(|WindowGone| helper_gone())
    }

    /// Close every window of workspace `name` on the runtime's own account:
    /// its own and each of its peer targets' (MV contract 2.5 item 23).
    /// Machines without a window are not asked anything. This takes neither
    /// the handover lock nor a slot: the caller holds what keeps the
    /// machines from being opened a window or stopped meanwhile.
    pub(crate) fn close_windows(&self, name: &str, reason: CloseReason) -> Result<(), ApiError> {
        self.close_windows_of(
            &self.windows.machines(name),
            reason,
            self.config.window_input_wait,
        )
    }

    /// The same for one machine.
    pub(super) fn close_window_of(
        &self,
        key: &WindowKey,
        reason: CloseReason,
    ) -> Result<(), ApiError> {
        let mut keys = self.windows.machines(&key.env);
        keys.retain(|other| other == key);
        self.close_windows_of(&keys, reason, self.config.window_input_wait)
    }

    /// The same for a machine that is about to be stopped, whatever comes of
    /// it: with the machine the window goes too. `target`: only this one.
    pub(super) fn close_windows_to_stop(&self, name: &str, target: Option<&str>) {
        let mut keys = self.windows.machines(name);
        if target.is_some() {
            keys.retain(|key| key.target.as_deref() == target);
        }
        // Nothing holds a stop up but the receipts.
        if let Err(error) = self.close_windows_of(&keys, CloseReason::Stop, Duration::ZERO) {
            eprintln!(
                "sysemble-runtime: a window of workspace `{name}` was not closed before the stop: {}",
                error.message
            );
        }
    }

    /// Send every close first, then wait for the receipts, all within the
    /// time of one command. Each window is tried; the first failure is the
    /// answer.
    pub(super) fn close_windows_of(
        &self,
        keys: &[WindowKey],
        reason: CloseReason,
        input_wait: Duration,
    ) -> Result<(), ApiError> {
        let inputs_until = Instant::now() + input_wait;
        let sent: Vec<Result<WindowWaiter, ApiError>> = keys
            .iter()
            .map(|key| {
                self.begin_window_command(
                    key,
                    WindowRequest::CloseFor(reason),
                    inputs_until.saturating_duration_since(Instant::now()),
                    |id| self.send_close(key, id),
                )
            })
            .collect();
        let receipts_until = Instant::now() + self.config.window_timeout;
        let mut outcome = Ok(());
        for waiter in sent {
            let closed = waiter.and_then(|waiter| {
                window_outcome(
                    waiter,
                    receipts_until.saturating_duration_since(Instant::now()),
                )
            });
            outcome = outcome.and(closed.map(|_| ()));
        }
        outcome
    }

    fn send_close(&self, key: &WindowKey, id: u64) -> Result<WindowWaiter, WindowGone> {
        if let Some(name) = key.installation() {
            return self.send_install_window(name, id, WindowAction::Close, WindowCause::System);
        }
        let Some(target) = &key.target else {
            return self
                .helpers
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get_mut(&key.env)
                .ok_or(WindowGone)?
                .send_window(id, WindowAction::Close, WindowCause::System);
        };
        let record = TargetStore::new(&self.targets_root().join(&key.env), target)
            .load()
            .ok()
            .flatten()
            .ok_or(WindowGone)?;
        self.peer_driver(&key.env, target, None).send_window(
            &record.instance,
            id,
            WindowAction::Close,
            WindowCause::System,
        )
    }

    /// The window part of `env.handback` (MV contract 2.5 item 26). From
    /// here until the guard is dropped every gate of the workspace is held
    /// pending, so that no new input of the user's enters; input already
    /// being sent is waited for; then the windows are closed and the history
    /// of that is waited for, a while. What was not written in time is a
    /// warning.
    pub(super) fn close_windows_for_handback(
        &self,
        name: &str,
        warnings: &mut Vec<String>,
    ) -> Result<PinGuard, ApiError> {
        let keys = self.windows.machines(name);
        let pinned = self.windows.pin(keys.iter().cloned());
        let inputs_until = Instant::now() + self.config.window_input_wait;
        for key in &keys {
            let left = inputs_until.saturating_duration_since(Instant::now());
            if !self.windows.wait_inputs(key, left) {
                return Err(input_still_being_sent());
            }
        }
        self.close_windows_of(&keys, CloseReason::Handback, Duration::ZERO)?;
        let last = keys
            .iter()
            .map(|key| self.windows.last_record_of(key))
            .max()
            .unwrap_or(0);
        if !self.windows.wait_record(last, HANDBACK_RECORDS_WAIT) {
            warnings.push(tr("收起窗口的记录还没有写进历史，稍后写入").to_string());
        }
        Ok(pinned)
    }

    /// Whether keyboard or pointer input may go into target `which` beside
    /// its window (MV contract 2.5 item 26). Asked with the shared slot
    /// held; the input counts as being sent while the guard lives. Under the
    /// agent's control there is no window, and the gate is not looked at.
    pub(super) fn enter_target_input(
        &self,
        name: &str,
        which: &str,
    ) -> Result<Option<InputGuard>, ApiError> {
        if !user_controls(self.paths(name).read_ownership().owner()) {
            return Ok(None);
        }
        self.windows
            .enter_input(&WindowKey::target(name, which))
            .map(Some)
            .map_err(|_| input_beside_a_window())
    }

    /// `env.status.display`: the last window state of a workspace that is
    /// `ready`, and no window in every other state (the window is closed on
    /// each way out of `ready`). `answered`: whether the helper has just
    /// answered the status question.
    pub(super) fn display_status(
        &self,
        record: &WorkspaceRecord,
        answered: bool,
    ) -> Option<EnvDisplay> {
        let baseline = record.display?;
        let ready = record.state == "ready";
        let last = ready
            .then(|| self.windows.snapshot(&WindowKey::workspace(&record.name)))
            .flatten();
        let mut display = EnvDisplay {
            width: baseline.width,
            height: baseline.height,
            window_open: false,
            fullscreen: false,
            resizes: false,
            current_width: baseline.width,
            current_height: baseline.height,
            window_known: answered || !ready,
            window_as_of: String::new(),
        };
        match last {
            Some(last) => {
                display.window_open = last.state.open;
                display.fullscreen = last.state.fullscreen;
                display.resizes = last.state.resizes;
                display.current_width = last.state.width;
                display.current_height = last.state.height;
                display.window_as_of = last.as_of;
            }
            None => display.window_as_of = crate::oplog::now_timestamp(),
        }
        Some(display)
    }
}

impl Supervisor {
    /// `install.window` once the installation is there, runs and nothing
    /// else is being done to it (design 0031): the same command and the same
    /// receipt as `target.window`. Nobody types into it from elsewhere, so
    /// there is no input to wait for.
    pub(super) fn window_of_install(
        &self,
        params: &sysemble_api::InstallWindowParams,
        lang: Lang,
    ) -> Result<EnvWindowResult, ApiError> {
        let key = WindowKey::install(&params.name);
        let order = WindowOrder {
            asked: params.action,
            fullscreen: params.fullscreen,
            title: fill("安装：{name}", &[("name", &params.name)]),
            lang,
        };
        self.window_command(&key, order.request(), Duration::ZERO, |id| {
            self.send_install_window(&params.name, id, order.action(), WindowCause::App)
        })
        .map(result_of)
    }
}

/// The answer to a request: the state in the receipt of its command.
fn result_of(state: WindowState) -> EnvWindowResult {
    EnvWindowResult {
        open: state.open,
        fullscreen: state.fullscreen,
        resizes: state.resizes,
        width: state.width,
        height: state.height,
        warnings: Vec::new(),
    }
}

/// Wait for the receipt of a command that was sent, and read it.
fn window_outcome(waiter: WindowWaiter, timeout: Duration) -> Result<WindowState, ApiError> {
    let receipt = waiter.wait(timeout).map_err(|error| match error {
        NoReceipt::Gone => helper_gone(),
        NoReceipt::Timeout(_) => helper_silent(),
    })?;
    read_receipt(&receipt)
}

/// The window state in a receipt, or the row its failure belongs to (MV
/// contract 2.3 item 10).
fn read_receipt(receipt: &Value) -> Result<WindowState, ApiError> {
    if receipt.get("ok").and_then(Value::as_bool) == Some(true) {
        return receipt
            .get("window")
            .and_then(WindowState::read)
            .ok_or_else(|| helper_failed("a receipt without a window state"));
    }
    Err(match receipt.get("error").and_then(Value::as_str) {
        Some("no screen") => no_graphical_session(),
        Some("the machine has stopped") => helper_gone(),
        Some("a machine has no window on Linux") => no_window_on_linux(),
        Some(reason) => helper_failed(reason),
        None => helper_failed("a failure without a reason"),
    })
}

fn refused(code: ErrorCode, message: &str, next: &str) -> ApiError {
    ApiError::new(code, tr(message)).with_next(tr(next))
}

/// Row 3 for a workspace.
fn no_such_workspace(name: &str) -> ApiError {
    ApiError::new(
        ErrorCode::SysembleNotFound,
        fill("没有工位 `{name}`", &[("name", &name)]),
    )
    .with_next(tr("先看有哪些工位：sysemble env list"))
}

/// Row 3 for a target.
fn no_such_target(env: &str, name: &str) -> ApiError {
    ApiError::new(
        ErrorCode::SysembleNotFound,
        fill(
            "工位 `{env}` 里没有被测机 `{name}`",
            &[("env", &env), ("name", &name)],
        ),
    )
    .with_next(fill(
        "先看有哪些被测机：sysemble target list {env}",
        &[("env", &env)],
    ))
}

/// Row 4a: the workspace was started without a display.
fn no_display() -> ApiError {
    refused(
        ErrorCode::SysembleInvalidArgument,
        "这台工位没有显示器",
        "用带 display 的定义重新起",
    )
}

/// Row 4b: the target is not a peer.
fn not_a_peer_target() -> ApiError {
    refused(
        ErrorCode::SysembleInvalidArgument,
        "模拟的被测机没有原生窗口",
        "用工位页里的画面",
    )
    .with_details(json!({
        "backend": "emulated",
        "method": "target.window",
        "available": "never",
        "package": null,
    }))
}

/// Row 5: the user does not control the workspace.
fn user_not_in_control() -> ApiError {
    refused(
        ErrorCode::SysembleInvalidArgument,
        "控制权不在用户手里，不能操作窗口",
        "先接管",
    )
}

/// Row 6: the workspace is not running.
fn workspace_not_running() -> ApiError {
    refused(
        ErrorCode::SysembleBusy,
        "工位没在运行",
        "先启动工位，等它就绪后再试",
    )
}

/// Row 7, first case: the handover lock or the shared slot cannot be had.
/// A window command in progress holds the first one too, and as many
/// commands as may run at a time take up the second.
fn workspace_changing() -> ApiError {
    refused(
        ErrorCode::SysembleBusy,
        "工位正忙：正在交接、做检查点、恢复或停机，或者别的窗口命令、过多的命令还在执行",
        "等这个操作结束后再试",
    )
}

/// Row 7, second case: an `open` while the machine's previous window command
/// has no result yet. The way out is the same as after a timeout (row 10b).
fn window_command_pending() -> ApiError {
    refused(
        ErrorCode::SysembleBusy,
        "这台机器上一条窗口命令还没有结果",
        "等状态确定后再试；env.status 显示实际状态；辅助进程一直不回答时用 env down 停机",
    )
}

/// Before the command is sent: input is still on its way into the target
/// after the wait for it (MV contract 2.5 item 26).
fn input_still_being_sent() -> ApiError {
    refused(
        ErrorCode::SysembleBusy,
        "正在送给被测机的输入还没送完",
        "等这条输入送完后再试；它没有被取消",
    )
}

/// `target.input` while the target's window is open, or a command for it has
/// no result yet, or a handback is under way (MV contract 2.5 item 26).
fn input_beside_a_window() -> ApiError {
    refused(
        ErrorCode::SysembleBusy,
        "被测机的窗口开着，或者正在打开、收起，键盘与指点输入不能从这里送",
        "在窗口里操作，或先关窗口",
    )
}

/// Row 8: the workspace runs and the target has stopped.
fn target_stopped() -> ApiError {
    refused(
        ErrorCode::SysembleTargetExited,
        "被测机已停",
        "先重新启动被测机，再打开窗口",
    )
}

/// Row 9: the helper answered `no screen`.
pub(super) fn no_graphical_session() -> ApiError {
    refused(
        ErrorCode::SysembleHostUnsupported,
        "宿主没有图形会话，不能打开窗口",
        "在宿主上登录桌面后，从 App 里再试",
    )
}

/// The helper of a Linux host has no window to open.
fn no_window_on_linux() -> ApiError {
    refused(
        ErrorCode::SysembleHostUnsupported,
        "Linux 宿主上的机器还没有原生窗口",
        "看画面用 `target ui`，或 App 里这台机器的画面",
    )
}

/// Row 10a: there is no helper to ask, or the machine has just stopped.
fn helper_gone() -> ApiError {
    refused(
        ErrorCode::SysembleBusy,
        "这台机器的辅助进程不在，或机器刚停",
        "看过机器现在的状态、确认在运行后再试",
    )
}

/// Row 10b: no receipt within 10 seconds.
fn helper_silent() -> ApiError {
    refused(
        ErrorCode::SysembleBusy,
        "辅助进程 10 秒内没有回答这条窗口命令",
        "等状态确定后再试；env.status 显示实际状态；辅助进程一直不回答时用 env down 停机",
    )
}

/// Row 10c: the helper answered with another failure, `reason`.
fn helper_failed(reason: &str) -> ApiError {
    ApiError::new(
        ErrorCode::SysembleInternal,
        fill(
            "辅助进程没能完成这条窗口命令：{reason}",
            &[("reason", &reason)],
        ),
    )
    .with_next(tr("看窗口现在的状态，再决定要不要重试"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::answer_in;
    use sysemble_api::i18n::has_chinese;

    /// Check the code and the details of a refusal, and that both languages
    /// have a message and a next step of their own. Returns the Chinese one.
    fn check(build: impl Fn() -> ApiError, code: ErrorCode) -> ApiError {
        let chinese = {
            let _lang = answer_in(Lang::Zh);
            build()
        };
        let english = {
            let _lang = answer_in(Lang::En);
            build()
        };
        assert_eq!(chinese.code, code);
        assert_eq!(english.code, code);
        assert_eq!(chinese.details, english.details);
        let next = |error: &ApiError| error.next.clone().expect("a next step");
        assert!(has_chinese(&chinese.message), "{chinese:?}");
        assert!(has_chinese(&next(&chinese)), "{chinese:?}");
        for text in [&english.message, &next(&english)] {
            assert!(!text.is_empty() && !has_chinese(text), "{english:?}");
        }
        assert_ne!(chinese.message, english.message);
        assert_ne!(next(&chinese), next(&english));
        chinese
    }

    #[test]
    fn row_4a_a_workspace_without_a_display() {
        let error = check(no_display, ErrorCode::SysembleInvalidArgument);
        assert_eq!(error.message, "这台工位没有显示器");
        assert_eq!(error.next.as_deref(), Some("用带 display 的定义重新起"));
        assert_eq!(error.details, None);
    }

    #[test]
    fn row_4b_a_target_that_is_not_a_peer() {
        let error = check(not_a_peer_target, ErrorCode::SysembleInvalidArgument);
        assert_eq!(error.next.as_deref(), Some("用工位页里的画面"));
        assert_eq!(
            error.details,
            Some(json!({
                "backend": "emulated",
                "method": "target.window",
                "available": "never",
                "package": null
            }))
        );
    }

    #[test]
    fn row_5_the_user_does_not_control_the_workspace() {
        let error = check(user_not_in_control, ErrorCode::SysembleInvalidArgument);
        assert_eq!(error.next.as_deref(), Some("先接管"));
        assert_eq!(error.details, None);
    }

    #[test]
    fn row_6_the_workspace_is_not_running() {
        let error = check(workspace_not_running, ErrorCode::SysembleBusy);
        assert_eq!(error.details, None);
    }

    #[test]
    fn row_7_the_workspace_is_changing_or_a_command_is_pending() {
        let changing = check(workspace_changing, ErrorCode::SysembleBusy);
        let pending = check(window_command_pending, ErrorCode::SysembleBusy);
        assert_eq!(changing.details, None);
        assert_eq!(pending.details, None);
        assert_ne!(changing.message, pending.message);
        let input = check(input_still_being_sent, ErrorCode::SysembleBusy);
        assert_eq!(input.details, None);
        assert_ne!(input.message, pending.message);
        let beside = check(input_beside_a_window, ErrorCode::SysembleBusy);
        assert_eq!(beside.next.as_deref(), Some("在窗口里操作，或先关窗口"));
        assert_eq!(beside.details, None);
    }

    #[test]
    fn row_3_the_workspace_or_the_target_is_not_there() {
        let workspace = check(|| no_such_workspace("dev"), ErrorCode::SysembleNotFound);
        assert!(workspace.message.contains("`dev`"), "{workspace:?}");
        let target = check(|| no_such_target("dev", "t1"), ErrorCode::SysembleNotFound);
        assert!(target.message.contains("`t1`"), "{target:?}");
    }

    #[test]
    fn a_receipt_is_read_as_the_contract_maps_it() {
        let window = json!({"seq": 2, "open": true, "fullscreen": true, "resizes": false,
            "width": 1024, "height": 768});
        let state = read_receipt(&json!({"ok": true, "id": 1, "window": window})).unwrap();
        assert_eq!((state.open, state.fullscreen), (true, true));
        assert_eq!((state.width, state.height), (1024, 768));
        for (error, expected) in [
            ("no screen", no_graphical_session()),
            ("the machine has stopped", helper_gone()),
            ("a machine has no window on Linux", no_window_on_linux()),
            (
                "fullscreen did not settle",
                helper_failed("fullscreen did not settle"),
            ),
            (
                "this machine has no display",
                helper_failed("this machine has no display"),
            ),
            // Word for word: anything near it is another failure.
            ("no screen here", helper_failed("no screen here")),
        ] {
            let receipt = json!({"ok": false, "id": 1, "error": error, "window": window});
            assert_eq!(read_receipt(&receipt).unwrap_err(), expected, "{error}");
        }
        for receipt in [json!({"ok": true, "id": 1}), json!({"ok": false, "id": 1})] {
            let error = read_receipt(&receipt).unwrap_err();
            assert_eq!(error.code, ErrorCode::SysembleInternal, "{receipt}");
        }
    }

    #[test]
    fn row_8_the_target_has_stopped() {
        let error = check(target_stopped, ErrorCode::SysembleTargetExited);
        assert_eq!(error.details, None);
    }

    #[test]
    fn a_linux_host_has_no_windows_yet_and_says_so() {
        let error = check(no_window_on_linux, ErrorCode::SysembleHostUnsupported);
        assert_eq!(error.details, None);
    }

    #[test]
    fn row_9_the_host_has_no_graphical_session() {
        let error = check(no_graphical_session, ErrorCode::SysembleHostUnsupported);
        assert_eq!(error.details, None);
    }

    #[test]
    fn row_10a_the_helper_is_gone() {
        let error = check(helper_gone, ErrorCode::SysembleBusy);
        assert_eq!(error.details, None);
    }

    #[test]
    fn row_10b_the_helper_does_not_answer() {
        let error = check(helper_silent, ErrorCode::SysembleBusy);
        assert_eq!(
            error.next.as_deref(),
            Some("等状态确定后再试；env.status 显示实际状态；辅助进程一直不回答时用 env down 停机")
        );
        assert_eq!(error.details, None);
    }

    #[test]
    fn row_10c_the_helper_answers_with_another_failure() {
        let error = check(
            || helper_failed("view is gone"),
            ErrorCode::SysembleInternal,
        );
        assert!(error.message.contains("view is gone"), "{error:?}");
        assert_eq!(error.details, None);
    }
}
