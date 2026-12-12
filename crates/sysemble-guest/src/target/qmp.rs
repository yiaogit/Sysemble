//! Minimal JSON-lines client for the emulator management socket.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::{json, Value};

use crate::target::error::Failure;

pub struct Qmp {
    stream: UnixStream,
    reader: BufReader<UnixStream>,
}

impl Qmp {
    /// Connect and complete the capabilities handshake. Events are skipped.
    pub fn open(path: &Path, timeout: Duration) -> Result<Qmp, Failure> {
        let deadline = Instant::now() + timeout;
        let stream = loop {
            match UnixStream::connect(path) {
                Ok(stream) => break stream,
                Err(error) => {
                    if Instant::now() >= deadline {
                        return Err(Failure::not_ready(format!(
                            "cannot connect to the management socket: {error}"
                        )));
                    }
                    std::thread::sleep(Duration::from_millis(20));
                }
            }
        };
        stream
            .set_read_timeout(Some(timeout))
            .map_err(|error| Failure::internal(format!("cannot set the QMP timeout: {error}")))?;
        stream
            .set_write_timeout(Some(timeout))
            .map_err(|error| Failure::internal(format!("cannot set the QMP timeout: {error}")))?;
        let reader_stream = stream
            .try_clone()
            .map_err(|error| Failure::internal(format!("cannot clone the QMP socket: {error}")))?;
        let mut qmp = Qmp {
            stream,
            reader: BufReader::new(reader_stream),
        };
        let greeting = qmp.read_value()?;
        if greeting.get("QMP").is_none() {
            return Err(Failure::not_ready(
                "the management socket did not send a greeting",
            ));
        }
        qmp.call("qmp_capabilities", None)
            .map_err(Failure::not_ready)?;
        Ok(qmp)
    }

    /// Send one command and return its `return` value. An `error` becomes a
    /// human-readable failure message.
    pub fn call(&mut self, execute: &str, arguments: Option<Value>) -> Result<Value, String> {
        let mut command = serde_json::Map::new();
        command.insert("execute".to_string(), Value::String(execute.to_string()));
        if let Some(arguments) = arguments {
            command.insert("arguments".to_string(), arguments);
        }
        let line = serde_json::to_string(&Value::Object(command))
            .map_err(|error| format!("cannot encode the QMP command: {error}"))?;
        self.stream
            .write_all(line.as_bytes())
            .and_then(|_| self.stream.write_all(b"\n"))
            .and_then(|_| self.stream.flush())
            .map_err(|error| format!("cannot write to the management socket: {error}"))?;
        loop {
            let value = self.read_value().map_err(|failure| failure.message)?;
            if value.get("event").is_some() {
                continue;
            }
            if let Some(error) = value.get("error") {
                let description = error
                    .get("desc")
                    .and_then(Value::as_str)
                    .or_else(|| error.get("class").and_then(Value::as_str))
                    .unwrap_or("the emulator rejected the command");
                return Err(description.to_string());
            }
            if let Some(result) = value.get("return") {
                return Ok(result.clone());
            }
            return Err("the management interface answered with an unexpected frame".to_string());
        }
    }

    fn read_value(&mut self) -> Result<Value, Failure> {
        let mut line = String::new();
        let read = self.reader.read_line(&mut line).map_err(|error| {
            Failure::not_ready(format!("cannot read the management socket: {error}"))
        })?;
        if read == 0 {
            return Err(Failure::not_ready(
                "the management interface closed the connection",
            ));
        }
        serde_json::from_str(line.trim()).map_err(|error| {
            Failure::not_ready(format!(
                "the management interface sent invalid JSON: {error}"
            ))
        })
    }

    pub fn screendump(&mut self, file: &Path) -> Result<(), String> {
        self.call(
            "screendump",
            Some(json!({"filename": file.to_string_lossy(), "format": "png"})),
        )
        .map(|_| ())
    }

    pub fn pmemsave(&mut self, address: u64, size: u64, file: &Path) -> Result<(), String> {
        self.call(
            "pmemsave",
            Some(json!({
                "val": address,
                "size": size,
                "filename": file.to_string_lossy()
            })),
        )
        .map(|_| ())
    }

    /// Events for the input devices, as the emulator names them. No device
    /// is named: naming one made the emulator exit (seen with a real one).
    pub fn input_send_event(&mut self, events: &[Value]) -> Result<(), String> {
        self.call("input-send-event", Some(json!({"events": events})))
            .map(|_| ())
    }

    pub fn send_key(&mut self, keys: &[String]) -> Result<(), String> {
        let keys: Vec<Value> = keys
            .iter()
            .map(|key| json!({"type": "qcode", "data": key}))
            .collect();
        self.call("send-key", Some(json!({"keys": keys})))
            .map(|_| ())
    }
}
