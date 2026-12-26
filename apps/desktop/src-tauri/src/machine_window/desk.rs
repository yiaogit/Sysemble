//! The window as the desktop has it, and the only place that knows GTK: a
//! strip that says whose screen this is, with two buttons, and the machine's
//! picture below it. The strip is always there: some desktops give a window no
//! title.
//!
//! It draws pictures, goes in and out of full screen and hands on what the
//! user and the desktop do ([`Event`]); what that means is decided in
//! [`window`](super::window). Everything but [`there`] is for the main thread.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gtk::cairo::{Context, Filter, Format, ImageSurface};
use gtk::glib::{self, Propagation};
use gtk::prelude::*;
use gtk::{gdk, pango};

use super::typing::Sheet;
use super::view::{self, Place};
use crate::host::rfb::Rect;

/// What the user and the desktop do.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Event {
    /// It is on the screen.
    CameUp,
    /// The desktop has put it in or out of full screen, whoever wanted it.
    Full(bool),
    /// The user closes it.
    Close,
    /// The keyboard goes to another window.
    LostFocus,
    /// A key by the number that the desktop has for its place.
    Key {
        key: u16,
        down: bool,
    },
    /// The pointer over the picture's room, perhaps with a button (1, 2, 3 from
    /// the left) that went down or up.
    Pointer {
        at: (f64, f64),
        button: Option<(u32, bool)>,
    },
    /// The wheel, in lines; a smooth one turns parts of them.
    Wheel {
        at: (f64, f64),
        lines: f64,
    },
    /// The two buttons.
    TypeButton,
    FillButton,
    /// The user has read a sheet, and said yes or not.
    Answered(bool),
}

/// Everything that is written on the window.
#[derive(Debug)]
pub struct Words<'a> {
    pub title: &'a str,
    pub strip: &'a str,
    pub type_button: &'a str,
    pub type_hint: &'a str,
    pub fill_button: &'a str,
    pub fill_hint: &'a str,
}

pub struct Desk {
    top: gtk::Window,
    strip: gtk::Box,
    words: gtk::Label,
    type_button: gtk::Button,
    fill_button: gtk::Button,
    area: gtk::DrawingArea,
    picture: Rc<RefCell<Picture>>,
    sheet: RefCell<Option<gtk::MessageDialog>>,
}

struct Picture {
    size: (u16, u16),
    surface: Option<ImageSurface>,
}

/// Reach the desktop of this session; an error in its own words.
pub fn reach() -> Result<(), String> {
    // Its windows belong to the app in a dock or a list of windows.
    glib::set_prgname(Some("tech.sysemble.desktop"));
    gtk::init().map_err(|error| error.to_string())
}

/// Hand on what happens until [`leave`].
pub fn stay() {
    gtk::main();
}

pub fn leave() {
    gtk::main_quit();
}

/// Do something on the main thread, from any other.
pub fn there(action: impl FnOnce() + Send + 'static) {
    glib::MainContext::default().invoke(action);
}

/// Do something on the main thread after a while.
pub fn later(pause: Duration, action: impl FnOnce() + 'static) {
    glib::timeout_add_local_once(pause, action);
}

impl Desk {
    /// Not on the screen yet. `size` is the machine's picture.
    pub fn new(size: (u16, u16)) -> Self {
        let top = gtk::Window::new(gtk::WindowType::Toplevel);
        let words = gtk::Label::new(None);
        words.set_ellipsize(pango::EllipsizeMode::End);
        words.set_xalign(0.0);
        words.set_margin_start(8);
        let button = || {
            let button = gtk::Button::new();
            // The keyboard is the machine's.
            button.set_can_focus(false);
            button.set_focus_on_click(false);
            button.set_relief(gtk::ReliefStyle::None);
            button
        };
        let (type_button, fill_button) = (button(), button());
        let strip = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        strip.pack_start(&words, true, true, 0);
        strip.pack_start(&type_button, false, false, 0);
        strip.pack_start(&fill_button, false, false, 0);
        let area = gtk::DrawingArea::new();
        area.set_can_focus(true);
        // A desktop that lays windows out itself gives them any size, and cuts
        // off what does not fit: the picture must be able to get small.
        area.set_size_request(i32::from(size.0) / 8, i32::from(size.1) / 8);
        area.add_events(
            gdk::EventMask::BUTTON_PRESS_MASK
                | gdk::EventMask::BUTTON_RELEASE_MASK
                | gdk::EventMask::POINTER_MOTION_MASK
                | gdk::EventMask::SCROLL_MASK
                | gdk::EventMask::SMOOTH_SCROLL_MASK,
        );
        let all = gtk::Box::new(gtk::Orientation::Vertical, 0);
        all.pack_start(&strip, false, false, 0);
        all.pack_start(&area, true, true, 0);
        top.add(&all);
        let picture = Rc::new(RefCell::new(Picture {
            size,
            surface: None,
        }));
        let drawn = Rc::clone(&picture);
        area.connect_draw(move |area, cairo| {
            draw(area, cairo, &drawn.borrow());
            Propagation::Stop
        });
        Self {
            top,
            strip,
            words,
            type_button,
            fill_button,
            area,
            picture,
            sheet: RefCell::new(None),
        }
    }

    /// Hand every event to `tell` from now on, as long as the process lives.
    pub fn hand_on(&self, tell: Rc<dyn Fn(Event)>) {
        let on = || Rc::clone(&tell);
        let tell = on();
        self.top.connect_delete_event(move |_, _| {
            tell(Event::Close);
            Propagation::Stop
        });
        let tell = on();
        self.top.connect_map_event(move |_, _| {
            tell(Event::CameUp);
            Propagation::Proceed
        });
        let tell = on();
        self.top.connect_window_state_event(move |_, event| {
            let state = event.new_window_state();
            tell(Event::Full(state.contains(gdk::WindowState::FULLSCREEN)));
            Propagation::Proceed
        });
        let tell = on();
        self.top.connect_focus_out_event(move |_, _| {
            tell(Event::LostFocus);
            Propagation::Proceed
        });
        let tell = on();
        self.top.connect_key_press_event(move |_, event| {
            let key = event.hardware_keycode();
            tell(Event::Key { key, down: true });
            Propagation::Stop
        });
        let tell = on();
        self.top.connect_key_release_event(move |_, event| {
            let key = event.hardware_keycode();
            tell(Event::Key { key, down: false });
            Propagation::Stop
        });
        let tell = on();
        self.type_button
            .connect_clicked(move |_| tell(Event::TypeButton));
        let tell = on();
        self.fill_button
            .connect_clicked(move |_| tell(Event::FillButton));
        let tell = on();
        self.area.connect_motion_notify_event(move |_, event| {
            let at = event.position();
            tell(Event::Pointer { at, button: None });
            Propagation::Stop
        });
        let tell = on();
        self.area.connect_button_press_event(move |area, event| {
            area.grab_focus();
            // A second and a third click come once more, as such.
            if event.event_type() == gdk::EventType::ButtonPress {
                let (at, button) = (event.position(), Some((event.button(), true)));
                tell(Event::Pointer { at, button });
            }
            Propagation::Stop
        });
        let tell = on();
        self.area.connect_button_release_event(move |_, event| {
            let (at, button) = (event.position(), Some((event.button(), false)));
            tell(Event::Pointer { at, button });
            Propagation::Stop
        });
        let tell = on();
        self.area.connect_scroll_event(move |_, event| {
            let lines = match event.direction() {
                gdk::ScrollDirection::Up => -1.0,
                gdk::ScrollDirection::Down => 1.0,
                gdk::ScrollDirection::Smooth => event.delta().1,
                _ => 0.0,
            };
            let at = event.position();
            tell(Event::Wheel { at, lines });
            Propagation::Stop
        });
    }

    /// Put it on the screen, as large as the screen has room for.
    pub fn come_up(&self) {
        let screen = gdk::Display::default()
            .and_then(|display| display.primary_monitor().or_else(|| display.monitor(0)))
            .map_or((1280, 800), |monitor| {
                let area = monitor.workarea();
                (area.width(), area.height())
            });
        self.strip.show_all();
        let strip = self.strip.preferred_height().1;
        // The desktop may put a title of its own above it.
        let (width, height) = view::first_size(self.picture.borrow().size, screen, strip + 40);
        self.top.set_default_size(width, height + strip);
        self.top.show_all();
        self.area.grab_focus();
        self.top.present();
    }

    /// Before the user once more, as far as the desktop allows.
    pub fn come_forward(&self) {
        self.top.deiconify();
        self.top.present();
    }

    /// Ask for full screen or not; [`Event::Full`] says what became of it.
    pub fn fill(&self, on: bool) {
        if on {
            self.top.fullscreen();
        } else {
            self.top.unfullscreen();
        }
    }

    pub fn write(&self, words: &Words<'_>) {
        self.top.set_title(words.title);
        self.words.set_text(words.strip);
        self.type_button.set_label(words.type_button);
        self.type_button.set_tooltip_text(Some(words.type_hint));
        self.fill_button.set_label(words.fill_button);
        self.fill_button.set_tooltip_text(Some(words.fill_hint));
    }

    /// A piece of the picture, which is this large now; four bytes a pixel:
    /// red, green, blue and one that does not count.
    pub fn show(&self, size: (u16, u16), rect: Rect, rgba: &[u8]) {
        let mut picture = self.picture.borrow_mut();
        let another = picture.surface.is_none() || picture.size != size;
        if another {
            let (width, height) = (i32::from(size.0), i32::from(size.1));
            picture.surface = ImageSurface::create(Format::Rgb24, width, height).ok();
            picture.size = size;
        }
        if let Some(surface) = &mut picture.surface {
            copy(surface, rect, rgba);
        }
        drop(picture);
        if another {
            return self.area.queue_draw();
        }
        let (left, top, width, height) =
            self.place().shows(rect.x, rect.y, rect.width, rect.height);
        self.area.queue_draw_area(left, top, width, height);
    }

    /// Where the picture is in its room.
    pub fn place(&self) -> Place {
        place(&self.area, self.picture.borrow().size)
    }

    /// Put something before the user; [`Event::Answered`] is the answer.
    pub fn ask(&self, sheet: &Sheet, tell: Rc<dyn Fn(Event)>) {
        self.take_sheet_away();
        let dialog = gtk::MessageDialog::new(
            Some(&self.top),
            gtk::DialogFlags::MODAL | gtk::DialogFlags::DESTROY_WITH_PARENT,
            match sheet.yes {
                Some(_) => gtk::MessageType::Question,
                None => gtk::MessageType::Info,
            },
            gtk::ButtonsType::None,
            &sheet.message,
        );
        dialog.set_secondary_text(Some(&sheet.detail));
        dialog.add_button(sheet.no, gtk::ResponseType::Cancel);
        if let Some(words) = sheet.yes {
            dialog.add_button(words, gtk::ResponseType::Accept);
            dialog.set_default_response(gtk::ResponseType::Accept);
        }
        dialog.connect_response(move |_, answer| {
            tell(Event::Answered(answer == gtk::ResponseType::Accept));
        });
        dialog.show_all();
        self.sheet.replace(Some(dialog));
    }

    pub fn has_sheet(&self) -> bool {
        self.sheet.borrow().is_some()
    }

    pub fn take_sheet_away(&self) {
        let sheet = self.sheet.take();
        if let Some(sheet) = sheet {
            // SAFETY: nobody keeps the dialog after this.
            unsafe { sheet.destroy() };
        }
    }

    /// What the user has copied as text. A file that was copied comes with its
    /// name as text; that is not what the user copied. Waits for whoever has
    /// the clipboard; events are handed on meanwhile.
    pub fn clipboard(&self) -> Option<String> {
        let clipboard = gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD);
        let files = clipboard
            .wait_for_targets()
            .unwrap_or_default()
            .iter()
            .any(|kind| {
                matches!(
                    kind.name().as_str(),
                    "text/uri-list"
                        | "x-special/gnome-copied-files"
                        | "application/vnd.portal.files"
                )
            });
        if files {
            return None;
        }
        clipboard.wait_for_text().map(String::from)
    }
}

fn place(area: &gtk::DrawingArea, size: (u16, u16)) -> Place {
    Place::new((area.allocated_width(), area.allocated_height()), size)
}

fn draw(area: &gtk::DrawingArea, cairo: &Context, picture: &Picture) {
    cairo.set_source_rgb(0.0, 0.0, 0.0);
    let _ = cairo.paint();
    let Some(surface) = &picture.surface else {
        return;
    };
    let place = place(area, picture.size);
    cairo.translate(place.left, place.top);
    cairo.scale(place.scale, place.scale);
    if cairo.set_source_surface(surface, 0.0, 0.0).is_err() {
        return;
    }
    // Pixels that come out whole stay sharp.
    let points = place.scale * f64::from(area.scale_factor());
    let filter = match points >= 1.0 && points.fract() == 0.0 {
        true => Filter::Nearest,
        false => Filter::Good,
    };
    cairo.source().set_filter(filter);
    let _ = cairo.paint();
}

/// A piece of the picture into its place, line by line, as cairo has its
/// pixels on this processor: blue first.
fn copy(surface: &mut ImageSurface, rect: Rect, rgba: &[u8]) {
    let Ok(stride) = usize::try_from(surface.stride()) else {
        return;
    };
    let row = usize::from(rect.width) * 4;
    if row == 0 || rgba.len() < row * usize::from(rect.height) {
        return;
    }
    if let Ok(mut data) = surface.data() {
        for (number, line) in rgba.chunks_exact(row).enumerate() {
            let at = (usize::from(rect.y) + number) * stride + usize::from(rect.x) * 4;
            let Some(place) = data.get_mut(at..at + row) else {
                continue;
            };
            let pixels = line.as_chunks::<4>().0;
            for (to, from) in place.as_chunks_mut::<4>().0.iter_mut().zip(pixels) {
                *to = [from[2], from[1], from[0], from[3]];
            }
        }
    }
}
