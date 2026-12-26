//! Where the machine's picture is in its window, and the words around it (MV
//! contract 2.4). The window never changes the size of the machine's screen:
//! the picture is made larger or smaller, evenly, and stands in the middle.

use sysemble_api::Lang;

/// A picture of `picture` pixels in a room of `room` (both width and height).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub scale: f64,
    pub left: f64,
    pub top: f64,
    picture: (f64, f64),
}

impl Place {
    pub fn new(room: (i32, i32), picture: (u16, u16)) -> Self {
        let room = (f64::from(room.0.max(1)), f64::from(room.1.max(1)));
        let picture = (f64::from(picture.0.max(1)), f64::from(picture.1.max(1)));
        let scale = (room.0 / picture.0).min(room.1 / picture.1);
        Self {
            scale,
            left: ((room.0 - picture.0 * scale) / 2.0).floor(),
            top: ((room.1 - picture.1 * scale) / 2.0).floor(),
            picture,
        }
    }

    /// The machine's pixel at a point of the room. `None` beside the picture,
    /// unless it is `held`: a drag that leaves the picture ends at its edge.
    pub fn pixel(&self, at: (f64, f64), held: bool) -> Option<(u32, u32)> {
        let pixel = (
            ((at.0 - self.left) / self.scale).floor(),
            ((at.1 - self.top) / self.scale).floor(),
        );
        let last = (self.picture.0 - 1.0, self.picture.1 - 1.0);
        let inside = (0.0..=last.0).contains(&pixel.0) && (0.0..=last.1).contains(&pixel.1);
        (inside || held).then(|| {
            (
                pixel.0.clamp(0.0, last.0) as u32,
                pixel.1.clamp(0.0, last.1) as u32,
            )
        })
    }

    /// The part of the room that shows this piece of the picture, a little
    /// more than less: left, top, width and height.
    pub fn shows(&self, x: u16, y: u16, width: u16, height: u16) -> (i32, i32, i32, i32) {
        let edge = |from: f64, at: u16| from + f64::from(at) * self.scale;
        let left = edge(self.left, x).floor() - 1.0;
        let top = edge(self.top, y).floor() - 1.0;
        let right = edge(self.left, x.saturating_add(width)).ceil() + 1.0;
        let bottom = edge(self.top, y.saturating_add(height)).ceil() + 1.0;
        (
            left as i32,
            top as i32,
            (right - left) as i32,
            (bottom - top) as i32,
        )
    }
}

/// How large the picture is shown at first: as it is, or smaller when the
/// screen has no room for that, but never less than half.
pub fn first_size(picture: (u16, u16), screen: (i32, i32), around: i32) -> (i32, i32) {
    let wide = f64::from(screen.0) / f64::from(picture.0.max(1));
    let high = f64::from(screen.1 - around) / f64::from(picture.1.max(1));
    let scale = wide.min(high).clamp(0.5, 1.0);
    let part = |length: u16| (f64::from(length) * scale).round() as i32;
    (part(picture.0), part(picture.1))
}

pub fn title(name: &str, lang: Lang) -> String {
    match lang {
        Lang::Zh => format!("{name} — 客户机画面，输入会送进客户机"),
        Lang::En => format!("{name} — guest screen; input goes to the guest"),
    }
}

/// The words on the two buttons and what they say about themselves.
pub struct Buttons {
    pub fill: &'static str,
    pub leave: &'static str,
    pub fill_keys: &'static str,
    pub type_text: &'static str,
    pub type_keys: &'static str,
}

pub fn buttons(lang: Lang) -> Buttons {
    match lang {
        Lang::Zh => Buttons {
            fill: "全屏",
            leave: "退出全屏",
            fill_keys: "Ctrl+Alt+F",
            type_text: "敲入剪贴板",
            type_keys: "把剪贴板里的文字敲进去（Ctrl+Alt+V）",
        },
        Lang::En => Buttons {
            fill: "Full Screen",
            leave: "Exit Full Screen",
            fill_keys: "Ctrl+Alt+F",
            type_text: "Type Clipboard",
            type_keys: "Type the clipboard's text into the guest (Ctrl+Alt+V)",
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_fills_the_room_evenly_and_stands_in_the_middle() {
        let same = Place::new((1280, 800), (1280, 800));
        assert_eq!((same.scale, same.left, same.top), (1.0, 0.0, 0.0));
        let wide = Place::new((3000, 800), (1280, 800));
        assert_eq!((wide.scale, wide.left, wide.top), (1.0, 860.0, 0.0));
        let small = Place::new((640, 600), (1280, 800));
        assert_eq!((small.scale, small.left, small.top), (0.5, 0.0, 100.0));
        let nothing = Place::new((0, 0), (1280, 800));
        assert!(nothing.scale > 0.0 && nothing.pixel((0.0, 0.0), true).is_some());
    }

    #[test]
    fn a_point_is_the_pixel_that_is_under_it() {
        let place = Place::new((640, 600), (1280, 800));
        assert_eq!(place.pixel((0.0, 100.0), false), Some((0, 0)));
        assert_eq!(place.pixel((0.5, 100.5), false), Some((1, 1)));
        assert_eq!(place.pixel((639.9, 499.9), false), Some((1279, 799)));
        assert_eq!(place.pixel((639.9, 500.0), false), None);
        assert_eq!(place.pixel((639.9, 99.9), false), None);
        assert_eq!(place.pixel((-20.0, 550.0), true), Some((0, 799)));
        assert_eq!(place.pixel((900.0, 0.0), true), Some((1279, 0)));
        // Every pixel of the machine can be pointed at when there is room.
        let place = Place::new((1283, 801), (1280, 800));
        let mut seen: Vec<u32> = (0..1283)
            .filter_map(|x| Some(place.pixel((f64::from(x), 0.0), false)?.0))
            .collect();
        seen.dedup();
        assert_eq!(seen, (0..1280).collect::<Vec<_>>());
    }

    #[test]
    fn a_piece_is_shown_whole() {
        let place = Place::new((640, 600), (1280, 800));
        assert_eq!(place.shows(0, 0, 1280, 800), (-1, 99, 642, 402));
        let (left, top, width, height) = place.shows(3, 5, 1, 1);
        assert!(left <= 1 && top <= 102 && left + width >= 2 && top + height >= 103);
    }

    #[test]
    fn a_window_opens_as_large_as_the_screen_allows() {
        assert_eq!(first_size((1280, 800), (2560, 1440), 30), (1280, 800));
        assert_eq!(first_size((1920, 1080), (1920, 1080), 60), (1813, 1020));
        assert_eq!(first_size((1920, 1080), (800, 480), 30), (960, 540));
    }
}
