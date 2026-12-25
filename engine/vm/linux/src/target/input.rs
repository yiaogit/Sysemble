//! `keys`, `pointer` and `serial` as steps in time: what QEMU is told, and how
//! long after the step before. The commands, the checks, the pace and the
//! wording are the macOS helper's (`Target.swift`).

use std::time::Duration;

use serde_json::{json, Map, Value};

/// Between two keys of one press, as a hand would.
const STEP: Duration = Duration::from_millis(30);
/// A console drops or doubles what comes in one burst.
const SERIAL_BYTES: usize = 8;
const SERIAL_PAUSE: Duration = Duration::from_millis(8);
/// The largest coordinate of QEMU's absolute pointer, plus one.
const RANGE: i64 = 0x8000;
const LINES_MAX: u64 = 200;

#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    /// The events of one `input-send-event`.
    Input(Vec<Value>),
    Serial(Vec<u8>),
    Nothing,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub after: Duration,
    pub act: Act,
}

fn step(after: Duration, act: Act) -> Step {
    Step { after, act }
}

/// Steps, and what the reply says once the last one is done.
#[derive(Debug, PartialEq)]
pub struct Plan {
    pub steps: Vec<Step>,
    pub answer: Map<String, Value>,
}

/// The runtime names keys by the codes of a Mac's US keyboard
/// (`target/peer/keymap.rs`); QEMU has names for them.
const KEYS: [(i64, &str); 74] = [
    (0, "a"),
    (1, "s"),
    (2, "d"),
    (3, "f"),
    (4, "h"),
    (5, "g"),
    (6, "z"),
    (7, "x"),
    (8, "c"),
    (9, "v"),
    (11, "b"),
    (12, "q"),
    (13, "w"),
    (14, "e"),
    (15, "r"),
    (16, "y"),
    (17, "t"),
    (18, "1"),
    (19, "2"),
    (20, "3"),
    (21, "4"),
    (22, "6"),
    (23, "5"),
    (24, "equal"),
    (25, "9"),
    (26, "7"),
    (27, "minus"),
    (28, "8"),
    (29, "0"),
    (30, "bracket_right"),
    (31, "o"),
    (32, "u"),
    (33, "bracket_left"),
    (34, "i"),
    (35, "p"),
    (36, "ret"),
    (37, "l"),
    (38, "j"),
    (39, "apostrophe"),
    (40, "k"),
    (41, "semicolon"),
    (42, "backslash"),
    (43, "comma"),
    (44, "slash"),
    (45, "n"),
    (46, "m"),
    (47, "dot"),
    (48, "tab"),
    (49, "spc"),
    (50, "grave_accent"),
    (51, "backspace"),
    (53, "esc"),
    (96, "f5"),
    (97, "f6"),
    (98, "f7"),
    (99, "f3"),
    (100, "f8"),
    (101, "f9"),
    (103, "f11"),
    (109, "f10"),
    (111, "f12"),
    (114, "insert"),
    (115, "home"),
    (116, "pgup"),
    (117, "delete"),
    (118, "f4"),
    (119, "end"),
    (120, "f2"),
    (121, "pgdn"),
    (122, "f1"),
    (123, "left"),
    (124, "right"),
    (125, "down"),
    (126, "up"),
];

fn qemu_key(code: i64) -> Option<&'static str> {
    KEYS.iter()
        .find(|(known, _)| *known == code)
        .map(|(_, name)| *name)
}

fn modifier(name: &str) -> Option<&'static str> {
    match name {
        "shift" => Some("shift"),
        "control" => Some("ctrl"),
        "option" => Some("alt"),
        _ => None,
    }
}

fn key(name: &str, down: bool) -> Act {
    Act::Input(vec![json!({
        "type": "key",
        "data": {"down": down, "key": {"type": "qcode", "data": name}},
    })])
}

fn list<'v>(command: &'v Value, field: &str) -> Option<&'v Vec<Value>> {
    command[field].as_array()
}

fn milliseconds(command: &Value, field: &str, default: u64) -> Duration {
    Duration::from_millis(
        command[field]
            .as_i64()
            .map_or(default, |ms| ms.max(0) as u64),
    )
}

/// `keys`: every press down and up again, its modifiers around it. The error
/// is what was wrong with the command.
pub fn keys(command: &Value) -> Result<Plan, String> {
    let presses = list(command, "presses").ok_or("keys needs an array \"presses\"")?;
    let hold = milliseconds(command, "hold_ms", 50);
    let gap = milliseconds(command, "gap_ms", 50);
    let mut steps = Vec::new();
    for press in presses {
        let mut modifiers = Vec::new();
        for name in list(press, "mods").into_iter().flatten() {
            let name = name.as_str().unwrap_or_default();
            modifiers.push(modifier(name).ok_or_else(|| format!("no modifier {name}"))?);
        }
        let mut names = Vec::new();
        for one in list(press, "keys").into_iter().flatten() {
            let code = one["code"]
                .as_i64()
                .filter(|code| (0..=127).contains(code))
                .ok_or("a key without a code from 0 to 127")?;
            names.push(qemu_key(code).ok_or_else(|| format!("no key with the code {code}"))?);
        }
        steps.extend(modifiers.iter().map(|name| step(STEP, key(name, true))));
        for (index, name) in names.iter().enumerate() {
            let first = index == 0 && modifiers.is_empty();
            let after = if first { Duration::ZERO } else { STEP };
            steps.push(step(after, key(name, true)));
        }
        for (index, name) in names.iter().rev().enumerate() {
            steps.push(step(if index == 0 { hold } else { STEP }, key(name, false)));
        }
        let released = modifiers.iter().rev();
        steps.extend(released.map(|name| step(STEP, key(name, false))));
        steps.push(step(gap, Act::Nothing));
    }
    let mut answer = Map::new();
    answer.insert("sent".into(), json!(presses.len()));
    Ok(Plan { steps, answer })
}

/// The middle of a pixel, in the units of the absolute pointer.
fn scaled(pixel: i64, size: u32) -> i64 {
    (2 * pixel + 1) * RANGE / (2 * i64::from(size))
}

fn move_to(x: i64, y: i64, (width, height): (u32, u32)) -> Act {
    let axis =
        |axis: &str, value: i64| json!({"type": "abs", "data": {"axis": axis, "value": value}});
    Act::Input(vec![
        axis("x", scaled(x, width)),
        axis("y", scaled(y, height)),
    ])
}

fn button(name: &str, down: bool) -> Value {
    json!({"type": "btn", "data": {"button": name, "down": down}})
}

/// `pointer`: every action is checked before anything is sent.
pub fn pointer(command: &Value, size: (u32, u32)) -> Result<Plan, String> {
    let actions = list(command, "actions").ok_or("pointer needs an array \"actions\"")?;
    let gap = milliseconds(command, "gap_ms", 10);
    let (width, height) = size;
    let mut steps = Vec::new();
    for action in actions {
        let kind = action["action"].as_str().unwrap_or_default();
        let place = (action["x"].as_i64(), action["y"].as_i64());
        if let (Some(x), Some(y)) = place {
            if !(0..i64::from(width)).contains(&x) || !(0..i64::from(height)).contains(&y) {
                return Err(format!(
                    "({x},{y}) is outside the {width}x{height} screen; nothing was sent"
                ));
            }
        }
        let (x, y) = (place.0.unwrap_or(0), place.1.unwrap_or(0));
        let pressed = action["button"].as_str().unwrap_or_default();
        if matches!(kind, "press" | "release" | "click")
            && !matches!(pressed, "left" | "right" | "middle")
        {
            return Err(format!("a {kind} without a button"));
        }
        let press = |down| step(gap, Act::Input(vec![button(pressed, down)]));
        match kind {
            "move" => steps.push(step(gap, move_to(x, y, size))),
            "press" => steps.push(press(true)),
            "release" => steps.push(press(false)),
            "click" => {
                steps.push(step(gap, move_to(x, y, size)));
                steps.push(press(true));
                steps.push(press(false));
            }
            "scroll" => {
                let lines = action["lines"].as_i64().unwrap_or(0);
                let wheel = if lines > 0 { "wheel-down" } else { "wheel-up" };
                // One turn of QEMU's wheel is a press and a release.
                let turn = vec![button(wheel, true), button(wheel, false)];
                for _ in 0..lines.unsigned_abs().min(LINES_MAX) {
                    steps.push(step(gap, Act::Input(turn.clone())));
                }
            }
            _ => return Err(format!("no pointer action {kind}")),
        }
    }
    let mut answer = Map::new();
    answer.insert("sent".into(), json!(actions.len()));
    answer.insert("width".into(), json!(width));
    answer.insert("height".into(), json!(height));
    Ok(Plan { steps, answer })
}

/// `serial`: the bytes, a few at a time.
pub fn serial(command: &Value) -> Result<Plan, String> {
    let bytes = command["data"]
        .as_str()
        .and_then(base64)
        .ok_or("serial needs base64 in \"data\"")?;
    let steps = bytes
        .chunks(SERIAL_BYTES)
        .map(|some| step(SERIAL_PAUSE, Act::Serial(some.to_vec())))
        .collect();
    let mut answer = Map::new();
    answer.insert("sent".into(), json!(bytes.len()));
    Ok(Plan { steps, answer })
}

/// Standard base64 with its padding; anything else is `None`.
fn base64(text: &str) -> Option<Vec<u8>> {
    let digit = |byte: u8| {
        Some(match byte {
            b'A'..=b'Z' => byte - b'A',
            b'a'..=b'z' => byte - b'a' + 26,
            b'0'..=b'9' => byte - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        })
    };
    if !text.len().is_multiple_of(4) {
        return None;
    }
    let body = text
        .strip_suffix("==")
        .or(text.strip_suffix('='))
        .unwrap_or(text);
    let mut bytes = Vec::with_capacity(text.len() / 4 * 3);
    let (mut bits, mut held) = (0u32, 0);
    for byte in body.bytes() {
        bits = bits << 6 | u32::from(digit(byte)?);
        held += 6;
        if held >= 8 {
            held -= 8;
            bytes.push((bits >> held) as u8);
        }
    }
    Some(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `+30 shift down` for a key, `+10 x=1 y=2` for the pointer.
    fn shown(plan: &Plan) -> Vec<String> {
        let one = |event: &Value| {
            let data = &event["data"];
            let down = if data["down"] == true { "down" } else { "up" };
            match event["type"].as_str() {
                Some("key") => format!("{} {down}", data["key"]["data"].as_str().expect("a key")),
                Some("btn") => format!("{} {down}", data["button"].as_str().expect("a button")),
                _ => format!(
                    "{}={}",
                    data["axis"].as_str().expect("an axis"),
                    data["value"]
                ),
            }
        };
        let act = |act: &Act| match act {
            Act::Input(events) => events.iter().map(one).collect::<Vec<_>>().join(" "),
            Act::Serial(bytes) => String::from_utf8_lossy(bytes).into_owned(),
            Act::Nothing => "-".into(),
        };
        plan.steps
            .iter()
            .map(|step| format!("+{} {}", step.after.as_millis(), act(&step.act)))
            .collect()
    }

    #[test]
    fn a_press_goes_down_and_up_at_the_macos_helpers_pace() {
        let plan = keys(&json!({"presses": [
            {"mods": [], "keys": [{"code": 0, "chars": "a", "plain": "a", "fn": false}]},
            {"mods": ["control", "option"], "keys": [{"code": 117}]},
        ], "hold_ms": 50, "gap_ms": 40}))
        .expect("a plan");
        assert_eq!(
            shown(&plan),
            [
                "+0 a down",
                "+50 a up",
                "+40 -",
                "+30 ctrl down",
                "+30 alt down",
                "+30 delete down",
                "+50 delete up",
                "+30 alt up",
                "+30 ctrl up",
                "+40 -",
            ]
        );
        assert_eq!(Value::Object(plan.answer), json!({"sent": 2}));
        let together = keys(&json!({"presses": [{"keys": [{"code": 0}, {"code": 11}]}]}));
        assert_eq!(
            shown(&together.expect("a plan")),
            ["+0 a down", "+30 b down", "+50 b up", "+30 a up", "+50 -"]
        );
    }

    #[test]
    fn every_key_has_one_name_and_no_two_share_it() {
        for list in [
            KEYS.map(|(code, _)| code.to_string()),
            KEYS.map(|(_, name)| name.to_string()),
        ] {
            let mut sorted = list.to_vec();
            sorted.sort();
            sorted.dedup();
            assert_eq!(sorted.len(), KEYS.len());
        }
        assert_eq!(qemu_key(36), Some("ret"));
        assert_eq!(qemu_key(10), None);
    }

    #[test]
    fn wrong_keys_are_refused_in_words() {
        for (command, why) in [
            (json!({}), "keys needs an array \"presses\""),
            (
                json!({"presses": [{"mods": ["hyper"]}]}),
                "no modifier hyper",
            ),
            (
                json!({"presses": [{"keys": [{"code": 128}]}]}),
                "a key without a code from 0 to 127",
            ),
            (
                json!({"presses": [{"keys": [{}]}]}),
                "a key without a code from 0 to 127",
            ),
            (
                json!({"presses": [{"keys": [{"code": 10}]}]}),
                "no key with the code 10",
            ),
        ] {
            assert_eq!(keys(&command), Err(why.to_owned()), "{command}");
        }
    }

    #[test]
    fn a_pixel_comes_back_as_itself() {
        for size in [640, 800, 1080, 1280, 1920] {
            for pixel in 0..i64::from(size) {
                let sent = scaled(pixel, size);
                assert!((0..RANGE).contains(&sent));
                assert_eq!(sent * i64::from(size) / RANGE, pixel, "{pixel} of {size}");
            }
        }
    }

    #[test]
    fn the_pointer_moves_presses_and_turns_its_wheel() {
        let plan = pointer(
            &json!({"actions": [
                {"action": "click", "x": 0, "y": 799, "button": "right"},
                {"action": "press", "button": "left"},
                {"action": "move", "x": 640, "y": 400},
                {"action": "release", "button": "left"},
                {"action": "scroll", "lines": 2},
                {"action": "scroll", "lines": -1},
            ]}),
            (1280, 800),
        )
        .expect("a plan");
        assert_eq!(
            shown(&plan),
            [
                "+10 x=12 y=32747",
                "+10 right down",
                "+10 right up",
                "+10 left down",
                "+10 x=16396 y=16404",
                "+10 left up",
                "+10 wheel-down down wheel-down up",
                "+10 wheel-down down wheel-down up",
                "+10 wheel-up down wheel-up up",
            ]
        );
        assert_eq!(
            Value::Object(plan.answer),
            json!({"sent": 6, "width": 1280, "height": 800})
        );
        let endless = pointer(
            &json!({"actions": [{"action": "scroll", "lines": i64::MIN}]}),
            (640, 480),
        );
        assert_eq!(endless.expect("a plan").steps.len(), 200);
    }

    #[test]
    fn one_wrong_action_and_nothing_is_sent() {
        for (action, why) in [
            (
                json!({"action": "move", "x": 1280, "y": 0}),
                "(1280,0) is outside the 1280x800 screen; nothing was sent",
            ),
            (
                json!({"action": "click", "x": 0, "y": -1, "button": "left"}),
                "(0,-1) is outside the 1280x800 screen; nothing was sent",
            ),
            (json!({"action": "press"}), "a press without a button"),
            (json!({"action": "wave"}), "no pointer action wave"),
        ] {
            let command = json!({"actions": [{"action": "move", "x": 1, "y": 1}, action]});
            assert_eq!(pointer(&command, (1280, 800)), Err(why.to_owned()));
        }
        assert!(pointer(&json!({}), (1, 1)).is_err());
    }

    #[test]
    fn serial_text_goes_in_small_pieces() {
        let plan = serial(&json!({"data": "cm9vdApwYXNzd29yZAo="})).expect("a plan");
        assert_eq!(shown(&plan), ["+8 root\npas", "+8 sword\n"]);
        assert_eq!(plan.answer["sent"], 14);
        for (text, bytes) in [
            ("", Some(vec![])),
            ("AA==", Some(vec![0])),
            ("//4=", Some(vec![255, 254])),
        ] {
            assert_eq!(base64(text), bytes, "{text}");
        }
        for wrong in ["A", "AAA", "A?==", "=", "===="] {
            assert_eq!(base64(wrong), None, "{wrong}");
        }
        assert!(serial(&json!({"data": 1})).is_err());
    }
}
