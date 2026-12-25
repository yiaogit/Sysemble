//! The least of a monitor client that the trials need, with the signatures of
//! the helper's `qmp` module.
use std::io::{self, BufRead, BufReader, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::time::Duration;

use serde_json::{json, Value};

pub struct Qmp {
    reader: BufReader<UnixStream>,
}

impl Qmp {
    pub fn open(socket: OwnedFd, timeout: Duration) -> io::Result<Self> {
        let stream = UnixStream::from(socket);
        stream.set_read_timeout(Some(timeout))?;
        let mut qmp = Self {
            reader: BufReader::new(stream),
        };
        qmp.line()?;
        qmp.execute("qmp_capabilities", None, timeout)
            .map_err(io::Error::other)?;
        Ok(qmp)
    }

    fn line(&mut self) -> io::Result<Value> {
        let mut line = String::new();
        if self.reader.read_line(&mut line)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        serde_json::from_str(&line).map_err(io::Error::other)
    }

    pub fn execute(
        &mut self,
        command: &str,
        arguments: Option<Value>,
        _timeout: Duration,
    ) -> Result<Value, String> {
        let mut request = json!({ "execute": command });
        if let Some(arguments) = arguments {
            request["arguments"] = arguments;
        }
        self.reader
            .get_mut()
            .write_all(format!("{request}\n").as_bytes())
            .map_err(|error| error.to_string())?;
        loop {
            let mut answer = self.line().map_err(|error| error.to_string())?;
            if let Some(value) = answer.get_mut("return") {
                return Ok(value.take());
            }
            if let Some(error) = answer.get("error") {
                return Err(error.to_string());
            }
        }
    }

    pub fn human(&mut self, line: &str, timeout: Duration) -> Result<String, String> {
        let arguments = json!({ "command-line": line });
        self.execute("human-monitor-command", Some(arguments), timeout)
            .map(|value| value.as_str().unwrap_or_default().to_owned())
    }
}
