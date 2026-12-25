//! The stdin control channel of `serve --control-stdin`: one JSON object per
//! line in, exactly one reply line per command out (`Control.swift`, and the
//! replies in `Serve.swift`).

/// One command, parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Pause,
    Resume,
    Stop,
    Status,
    /// `frame`: the picture of the display, which a Linux workspace does not
    /// have yet; it is parsed so that the refusal is the documented one.
    Frame {
        path: String,
        known: Option<String>,
    },
}
