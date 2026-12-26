//! What the window does: between the helper's line, the machine's display and
//! the window on the desktop, which [`desk`](super::desk) draws.
//!
//! Everything here is on the main thread. Two others only wait: one for the
//! helper's next line, one for the next change of the picture.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::rc::Rc;
use std::sync::{mpsc, Arc};
use std::time::Duration;

use sysemble_api::Lang;

use super::desk::{self, Desk, Event, Words};
use super::keys;
use super::line::{language, Order, Said};
use super::typing::{self, Run};
use super::view;
use crate::host::display::{Display, Packet, Touch, WAIT_MAX};
use crate::host::rfb::{Rect, BUTTON_LEFT, BUTTON_MIDDLE, BUTTON_RIGHT};

/// How long another size of the machine's picture has to last to be told.
const SETTLED: Duration = Duration::from_millis(500);
/// How often the progress of typing is shown, in steps of it.
const PROGRESS_STEPS: u32 = 10;

thread_local! {
    static WINDOW: RefCell<Option<Rc<Window>>> = const { RefCell::new(None) };
}

/// Until the window is closed; the exit code.
pub fn run(line: UnixStream, picture: UnixStream) -> i32 {
    if let Err(error) = desk::reach() {
        eprintln!("the desktop of this session cannot be reached: {error}");
        return 1;
    }
    let started = Display::over(picture).and_then(|display| Ok((display, line.try_clone()?)));
    let (display, words) = match started {
        Ok(started) => started,
        Err(error) => {
            eprintln!("the machine's picture did not come: {error}");
            return 1;
        }
    };
    let display = Arc::new(display);
    let window = Window::new(Arc::clone(&display), line);
    WINDOW.with(|place| place.replace(Some(Rc::clone(&window))));
    std::thread::spawn(move || listen(words));
    std::thread::spawn(move || watch(&display));
    desk::stay();
    WINDOW.with(|place| place.replace(None));
    window.code.get()
}

/// Do something with the window from another thread, on the main one.
fn there(action: impl FnOnce(&Rc<Window>) + Send + 'static) {
    desk::there(move || {
        let window = WINDOW.with(|place| place.borrow().clone());
        if let Some(window) = window {
            action(&window);
        }
    });
}

fn listen(line: UnixStream) {
    for words in BufReader::new(line).lines() {
        let Ok(words) = words else { break };
        match serde_json::from_str::<Order>(&words) {
            Ok(order) => there(move |window| window.obey(order)),
            Err(error) => eprintln!("not understood: {error}"),
        }
    }
    // Without a helper there is no machine.
    there(|window| window.leave(0));
}

/// Hand over every change of the picture; the next one is asked for when the
/// last one is in the window.
fn watch(display: &Display) {
    let mut known = None;
    loop {
        let (done, taken) = mpsc::sync_channel::<()>(1);
        match display.poll(known, WAIT_MAX) {
            Packet::Same { serial } => {
                known = Some(serial);
                continue;
            }
            Packet::Piece {
                serial,
                width,
                height,
                rect,
                rgba,
                ..
            } => {
                known = Some(serial);
                there(move |window| {
                    window.take_in((width, height), rect, &rgba);
                    let _ = done.send(());
                });
            }
            Packet::Closed { reason } => {
                return there(move |window| {
                    eprintln!("the machine's picture ended: {reason}");
                    window.leave(1);
                });
            }
        }
        if taken.recv().is_err() {
            return;
        }
    }
}

struct Window {
    desk: Desk,
    display: Arc<Display>,
    line: UnixStream,
    code: Cell<i32>,
    state: RefCell<State>,
}

struct State {
    title: String,
    lang: Lang,
    /// Full screen once it has come up.
    fill_at_first: Option<bool>,
    shown: bool,
    full: bool,
    leaving: bool,
    running: bool,
    /// The size of the picture once there is one, and what the helper was told
    /// last.
    size: Option<(u16, u16)>,
    told: Option<(u16, u16)>,
    /// The user's keys that are down, by the display's numbers.
    down: HashSet<u16>,
    /// The machine's keys that are down for the user, in their order.
    held: Vec<u32>,
    buttons: u8,
    /// Where the machine's pointer was put last.
    at: Option<(u32, u32)>,
    /// The part of a line that a smooth wheel has turned so far.
    wheel: f64,
    typing: Option<Run>,
    /// A run is known by its number: a step of an old one does nothing.
    turn: u32,
    /// The run was stopped by a key of the shortcut that starts one; what is
    /// left of the shortcut must not start another.
    stopped_by_shortcut: bool,
    /// The text that the user is asked about.
    asked: Option<typing::Text>,
}

impl Window {
    fn new(display: Arc<Display>, line: UnixStream) -> Rc<Self> {
        let window = Rc::new(Self {
            desk: Desk::new(display.size()),
            display,
            line,
            code: Cell::new(0),
            state: RefCell::new(State {
                title: String::new(),
                lang: Lang::Zh,
                fill_at_first: None,
                shown: false,
                full: false,
                leaving: false,
                running: true,
                size: None,
                told: None,
                down: HashSet::new(),
                held: Vec::new(),
                buttons: 0,
                at: None,
                wheel: 0.0,
                typing: None,
                turn: 0,
                stopped_by_shortcut: false,
                asked: None,
            }),
        });
        // The window lives as long as the process: a circle does no harm.
        window.desk.hand_on(window.events());
        window
    }

    fn events(self: &Rc<Self>) -> Rc<dyn Fn(Event)> {
        let window = Rc::clone(self);
        Rc::new(move |event| window.happened(event))
    }

    fn happened(self: &Rc<Self>, event: Event) {
        match event {
            Event::CameUp => self.came_up(),
            Event::Full(on) => self.is_full(on),
            Event::Close => {
                self.stop_typing();
                self.say(Said::Leave);
                self.leave(0);
            }
            Event::LostFocus => {
                self.let_go();
                self.state.borrow_mut().down.clear();
            }
            Event::Key { key, down: true } => self.pressed(key),
            Event::Key { key, down: false } => self.released(key),
            Event::Pointer { at, button } => self.point(at, button),
            Event::Wheel { at, lines } => self.turn_wheel(at, lines),
            Event::TypeButton => self.choose_typing(false),
            Event::FillButton => self.switch_full(),
            Event::Answered(yes) => self.answered(yes),
        }
    }

    // ---- the helper --------------------------------------------------------

    /// A helper that has gone is noticed elsewhere.
    fn say(&self, what: Said) {
        let _ = (&self.line).write_all(what.line().as_bytes());
    }

    fn obey(self: &Rc<Self>, order: Order) {
        match order {
            Order::Show {
                title,
                lang,
                fullscreen,
            } => {
                let shown = {
                    let mut state = self.state.borrow_mut();
                    state.title = title;
                    state.lang = language(&lang);
                    state.fill_at_first = fullscreen;
                    state.shown
                };
                self.write_words();
                if shown {
                    self.desk.come_forward();
                    self.say(Said::Shown);
                    self.fill_as_told();
                } else {
                    self.desk.come_up();
                }
            }
            Order::Machine { running } => {
                self.state.borrow_mut().running = running;
                if !running {
                    self.stop_typing();
                }
            }
            Order::Close => {
                self.stop_typing();
                self.leave(0);
            }
        }
    }

    fn leave(&self, code: i32) {
        let already = std::mem::replace(&mut self.state.borrow_mut().leaving, true);
        if !already {
            self.code.set(code);
            desk::leave();
        }
    }

    /// It is on the screen: only now is it open.
    fn came_up(self: &Rc<Self>) {
        if std::mem::replace(&mut self.state.borrow_mut().shown, true) {
            return;
        }
        self.say(Said::Shown);
        self.fill_as_told();
    }

    fn fill_as_told(&self) {
        let (wanted, full) = {
            let mut state = self.state.borrow_mut();
            (state.fill_at_first.take(), state.full)
        };
        if let Some(on) = wanted.filter(|on| *on != full) {
            self.desk.fill(on);
        }
    }

    // ---- the window --------------------------------------------------------

    fn switch_full(&self) {
        let full = self.state.borrow().full;
        self.desk.fill(!full);
    }

    /// What the desktop made of it, whoever wanted it.
    fn is_full(&self, full: bool) {
        let shown = {
            let mut state = self.state.borrow_mut();
            if state.full == full {
                return;
            }
            state.full = full;
            state.shown
        };
        self.write_words();
        if shown {
            self.say(Said::Fullscreen(full));
        }
    }

    fn write_words(&self) {
        let state = self.state.borrow();
        let title = view::title(&state.title, state.lang);
        let words = view::buttons(state.lang);
        let progress = state.typing.as_ref().map(|run| run.progress(state.lang));
        self.desk.write(&Words {
            title: &title,
            strip: progress.as_ref().unwrap_or(&title),
            type_button: words.type_text,
            type_hint: words.type_keys,
            fill_button: if state.full { words.leave } else { words.fill },
            fill_hint: words.fill_keys,
        });
    }

    // ---- the picture -------------------------------------------------------

    fn take_in(self: &Rc<Self>, size: (u16, u16), rect: Rect, rgba: &[u8]) {
        self.desk.show(size, rect, rgba);
        if self.state.borrow_mut().size.replace(size) != Some(size) {
            let window = Rc::clone(self);
            desk::later(SETTLED, move || window.tell_size(size));
        }
    }

    fn tell_size(&self, size: (u16, u16)) {
        let mut state = self.state.borrow_mut();
        if state.size != Some(size) || state.told == Some(size) {
            return;
        }
        state.told = Some(size);
        drop(state);
        self.say(Said::Size(size.0, size.1));
    }

    // ---- the pointer -------------------------------------------------------

    /// The pointer is somewhere, perhaps with a button that went down or up.
    fn point(&self, at: (f64, f64), button: Option<(u32, bool)>) {
        let place = self.desk.place();
        let mut state = self.state.borrow_mut();
        let before = state.buttons;
        if let Some((number, down)) = button {
            let bit = match number {
                1 => BUTTON_LEFT,
                2 => BUTTON_MIDDLE,
                3 => BUTTON_RIGHT,
                _ => return,
            };
            if !down {
                state.buttons &= !bit;
            } else if place.pixel(at, before != 0).is_some() {
                state.buttons |= bit;
            }
        }
        let Some((x, y)) = place.pixel(at, before != 0) else {
            return;
        };
        if state.at.replace((x, y)) == Some((x, y)) && state.buttons == before {
            return;
        }
        let buttons = state.buttons;
        drop(state);
        self.touch(Touch::Pointer { x, y, buttons });
    }

    fn turn_wheel(&self, at: (f64, f64), lines: f64) {
        let Some((x, y)) = self.desk.place().pixel(at, false) else {
            return;
        };
        let whole = {
            let mut state = self.state.borrow_mut();
            // The other way: what was left of this one counts no more.
            if state.wheel * lines < 0.0 {
                state.wheel = 0.0;
            }
            state.wheel += lines;
            let whole = state.wheel.trunc();
            state.wheel -= whole;
            whole as i32
        };
        if whole != 0 {
            self.touch(Touch::Wheel { x, y, lines: whole });
        }
    }

    /// A display that has closed is noticed by who reads it.
    fn touch(&self, touch: Touch) {
        let _ = self.display.touch(&[touch]);
    }

    // ---- the keyboard ------------------------------------------------------

    fn pressed(self: &Rc<Self>, key: u16) {
        let again = !self.state.borrow_mut().down.insert(key);
        let Some(position) = keys::position(key) else {
            return;
        };
        if again {
            // It repeats in the machine as long as the machine has it down.
            let state = self.state.borrow();
            let repeats = state.typing.is_none() && state.held.contains(&position);
            drop(state);
            if repeats {
                self.press(position, true);
            }
            return;
        }
        let shortcut = [keys::CONTROL, keys::ALT]
            .iter()
            .all(|pair| self.is_down(pair));
        let of_the_shortcut = [keys::CONTROL, keys::ALT]
            .iter()
            .any(|pair| pair.contains(&position));
        let stopped = self.stop_typing();
        {
            let mut state = self.state.borrow_mut();
            if stopped {
                state.stopped_by_shortcut = of_the_shortcut;
            } else if !of_the_shortcut && !shortcut {
                state.stopped_by_shortcut = false;
            }
        }
        match position {
            keys::F if shortcut => {
                self.let_go();
                self.switch_full();
            }
            keys::V if shortcut => {
                self.let_go();
                if !stopped {
                    self.choose_typing(true);
                }
            }
            _ => {
                self.state.borrow_mut().held.push(position);
                self.press(position, true);
            }
        }
    }

    fn released(&self, key: u16) {
        let Some(position) = keys::position(key) else {
            self.state.borrow_mut().down.remove(&key);
            return;
        };
        let had = {
            let mut state = self.state.borrow_mut();
            state.down.remove(&key);
            let before = state.held.len();
            state.held.retain(|held| *held != position);
            before != state.held.len()
        };
        // The machine was told already, or never had it.
        if had {
            self.press(position, false);
        }
    }

    fn is_down(&self, pair: &[u32; 2]) -> bool {
        let state = self.state.borrow();
        let positions = state.down.iter().filter_map(|key| keys::position(*key));
        positions.into_iter().any(|key| pair.contains(&key))
    }

    fn press(&self, position: u32, down: bool) {
        let _ = self.display.press(position, down);
    }

    /// Everything the machine has down for the user comes up.
    fn let_go(&self) {
        let (held, buttons, at) = {
            let mut state = self.state.borrow_mut();
            let held = std::mem::take(&mut state.held);
            (held, std::mem::take(&mut state.buttons), state.at)
        };
        for position in held.into_iter().rev() {
            self.press(position, false);
        }
        if let Some((x, y)) = at.filter(|_| buttons != 0) {
            self.touch(Touch::Pointer { x, y, buttons: 0 });
        }
    }

    // ---- typing ------------------------------------------------------------

    fn choose_typing(self: &Rc<Self>, by_shortcut: bool) {
        if self.stop_typing() {
            return;
        }
        {
            let mut state = self.state.borrow_mut();
            let rest_of_a_stop = std::mem::take(&mut state.stopped_by_shortcut);
            if (by_shortcut && rest_of_a_stop) || self.desk.has_sheet() {
                return;
            }
        }
        // It would take them for a part of the text.
        self.let_go();
        // Waits for whoever has the clipboard; this window goes on meanwhile.
        let text = self.desk.clipboard();
        let (lang, running, leaving) = {
            let state = self.state.borrow();
            (state.lang, state.running, state.leaving)
        };
        if leaving {
            return;
        }
        let text = match running {
            true => typing::check(text.as_deref()),
            false => Err(typing::Refusal::NotRunning),
        };
        match text {
            Err(why) => self.refuse(why, lang),
            Ok(text) if text.needs_a_yes() => {
                self.desk.ask(&typing::question(&text, lang), self.events());
                self.state.borrow_mut().asked = Some(text);
            }
            Ok(text) => self.start_typing(Run::new(&text)),
        }
    }

    fn refuse(self: &Rc<Self>, why: typing::Refusal, lang: Lang) {
        self.desk.ask(&typing::refusal(why, lang), self.events());
    }

    /// The user has read what was put before them, and perhaps said yes.
    fn answered(self: &Rc<Self>, yes: bool) {
        self.desk.take_sheet_away();
        let asked = self.state.borrow_mut().asked.take();
        if let Some(text) = asked.filter(|_| yes) {
            self.start_typing(Run::new(&text));
        }
    }

    fn start_typing(self: &Rc<Self>, run: Run) {
        if !self.state.borrow().running {
            let lang = self.state.borrow().lang;
            return self.refuse(typing::Refusal::NotRunning, lang);
        }
        let turn = {
            let mut state = self.state.borrow_mut();
            state.typing = Some(run);
            state.turn += 1;
            state.turn
        };
        self.write_words();
        self.next_step(turn, 1);
    }

    /// One key after another, each a while after the last: never two at once,
    /// however late the clock is.
    fn next_step(self: &Rc<Self>, turn: u32, number: u32) {
        let window = Rc::clone(self);
        desk::later(typing::PACE, move || {
            let step = {
                let mut state = window.state.borrow_mut();
                if state.turn != turn {
                    return;
                }
                let Some(run) = &mut state.typing else { return };
                run.step()
            };
            match step {
                Some((key, down)) => {
                    window.press(key, down);
                    if number.is_multiple_of(PROGRESS_STEPS) {
                        window.write_words();
                    }
                    window.next_step(turn, number.wrapping_add(1));
                }
                None => {
                    let run = window.state.borrow_mut().typing.take();
                    window.write_words();
                    window.say(Said::Typed(run.map_or(0, |run| run.sent())));
                }
            }
        });
    }

    /// Break it off, if there is a run. The question whether to begin one goes
    /// away too, but that was no run.
    fn stop_typing(&self) -> bool {
        let run = {
            let mut state = self.state.borrow_mut();
            state.asked = None;
            state.typing.take()
        };
        self.desk.take_sheet_away();
        let Some(run) = run else { return false };
        for key in run.held() {
            self.press(key, false);
        }
        self.write_words();
        self.say(Said::TypeCancelled(run.sent()));
        true
    }
}
