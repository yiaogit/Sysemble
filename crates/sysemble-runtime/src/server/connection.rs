//! One connection: peer-user check, one bounded request line, dispatch, final
//! frame.

use std::io::{BufRead, BufReader, Read};
use std::os::unix::net::UnixStream;
use std::sync::Arc;

use serde_json::Value;
use sysemble_api::{ApiError, ErrorFrame, ResultFrame, REQUEST_LINE_MAX_BYTES};

use super::dispatch;
use super::event::{write_json_line, EventSink};
use super::peer;
use super::Runtime;

enum ReadError {
    TooLong,
    Io,
}

pub(crate) fn handle(runtime: Arc<Runtime>, stream: UnixStream) {
    let own_uid = peer::current_uid();
    let peer_uid = match peer::peer_uid(&stream) {
        Ok(uid) => uid,
        Err(_) => return,
    };
    if !peer::peer_allowed(peer_uid, own_uid) {
        // Different user: drop the connection without a reply (contract K3).
        return;
    }

    let mut writer = match stream.try_clone() {
        Ok(writer) => writer,
        Err(_) => return,
    };
    let reader_stream = match stream.try_clone() {
        Ok(reader) => reader,
        Err(_) => return,
    };
    let mut reader = BufReader::new(reader_stream);

    let line = match read_request_line(&mut reader) {
        Ok(Some(line)) => line,
        Ok(None) => return,
        Err(ReadError::TooLong) => {
            let error = ApiError::invalid(format!(
                "request line exceeds {REQUEST_LINE_MAX_BYTES} bytes; send one JSON object per line"
            ));
            let frame = ErrorFrame::new(None, error.into_body());
            let _ = write_json_line(&mut writer, &frame);
            return;
        }
        Err(ReadError::Io) => return,
    };

    if line.is_empty() {
        let error = ApiError::invalid("empty request line");
        let frame = ErrorFrame::new(None, error.into_body());
        let _ = write_json_line(&mut writer, &frame);
        return;
    }

    let raw: Value = match serde_json::from_slice(&line) {
        Ok(value) => value,
        Err(error) => {
            let error = ApiError::invalid(format!("invalid JSON: {error}"));
            let frame = ErrorFrame::new(None, error.into_body());
            let _ = write_json_line(&mut writer, &frame);
            return;
        }
    };
    let id_hint = raw.get("id").and_then(Value::as_str).map(str::to_string);

    let events = match writer.try_clone() {
        Ok(event_writer) => EventSink::new(id_hint.clone().unwrap_or_default(), event_writer)
            .with_masker(runtime.masker()),
        Err(_) => return,
    };
    let ending = events.clone();
    let (id, outcome) = dispatch::dispatch(runtime.as_ref(), raw, events);
    // What the masking held back of the output goes out before the answer.
    ending.finish();
    drop(ending);
    match outcome {
        Ok(result) => {
            let frame = ResultFrame::new(id.unwrap_or_default(), result);
            let _ = write_json_line(&mut writer, &frame);
        }
        Err(error) => {
            let frame = ErrorFrame::new(id, error.into_body());
            let _ = write_json_line(&mut writer, &frame);
        }
    }
}

fn read_request_line(reader: &mut BufReader<UnixStream>) -> Result<Option<Vec<u8>>, ReadError> {
    let mut buffer = Vec::new();
    let mut limited = reader.take(REQUEST_LINE_MAX_BYTES as u64 + 1);
    limited
        .read_until(b'\n', &mut buffer)
        .map_err(|_| ReadError::Io)?;
    if buffer.is_empty() {
        return Ok(None);
    }
    if buffer.len() > REQUEST_LINE_MAX_BYTES {
        return Err(ReadError::TooLong);
    }
    while matches!(buffer.last(), Some(b'\n') | Some(b'\r')) {
        buffer.pop();
    }
    Ok(Some(buffer))
}
