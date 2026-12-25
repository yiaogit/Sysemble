//! `connect <socket>`: join stdin and stdout to the machine's SSH socket. `ssh`
//! runs it as its ProxyCommand.

use std::path::Path;

use crate::error::HelperError;

pub fn run(_socket: &Path) -> Result<i32, HelperError> {
    Err(HelperError::environment("connect is not written yet"))
}
