//! Head/tail-capped job logs (contract K8: 256 KiB head + 1 MiB tail).

use std::collections::VecDeque;

pub const HEAD_BYTES: usize = 256 * 1024;
pub const TAIL_BYTES: usize = 1024 * 1024;

/// The text `tail_lines` of a log's bytes show, the same way the in-memory
/// capture renders it.
pub fn view_bytes(bytes: &[u8], tail_lines: Option<u32>) -> String {
    let text = String::from_utf8_lossy(bytes);
    let Some(lines) = tail_lines else {
        return text.into_owned();
    };
    let all: Vec<&str> = text.lines().collect();
    let start = all.len().saturating_sub(lines as usize);
    all[start..].join("\n")
}

#[derive(Debug, Default)]
pub struct CappedLog {
    head: Vec<u8>,
    tail: VecDeque<u8>,
    total: u64,
}

impl CappedLog {
    pub fn append(&mut self, bytes: &[u8]) {
        self.total = self.total.saturating_add(bytes.len() as u64);
        let mut rest = bytes;
        if self.head.len() < HEAD_BYTES {
            let take = (HEAD_BYTES - self.head.len()).min(rest.len());
            self.head.extend_from_slice(&rest[..take]);
            rest = &rest[take..];
        }
        for byte in rest {
            self.tail.push_back(*byte);
        }
        while self.tail.len() > TAIL_BYTES {
            self.tail.pop_front();
        }
    }

    pub fn bytes(&self) -> Vec<u8> {
        let mut bytes = self.head.clone();
        bytes.extend(self.tail.iter().copied());
        bytes
    }

    pub fn dropped(&self) -> u64 {
        self.total.saturating_sub(self.bytes().len() as u64)
    }

    pub fn view(&self, tail_lines: Option<u32>) -> (String, u64) {
        let bytes = self.bytes();
        let dropped = self.dropped();
        (view_bytes(&bytes, tail_lines), dropped)
    }
}

#[derive(Debug, Default)]
pub struct CapturedLogs {
    pub stdout: CappedLog,
    pub stderr: CappedLog,
}

impl CapturedLogs {
    pub fn append(&mut self, stdout: bool, bytes: &[u8]) {
        if stdout {
            self.stdout.append(bytes);
        } else {
            self.stderr.append(bytes);
        }
    }

    pub fn stdout_bytes(&self) -> Vec<u8> {
        self.stdout.bytes()
    }
    pub fn stderr_bytes(&self) -> Vec<u8> {
        self.stderr.bytes()
    }
    pub fn stdout_view(&self, tail: Option<u32>) -> (String, u64) {
        self.stdout.view(tail)
    }
    pub fn stderr_view(&self, tail: Option<u32>) -> (String, u64) {
        self.stderr.view(tail)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_head_and_tail_within_the_contract_limits() {
        let mut log = CappedLog::default();
        log.append(&vec![b'h'; HEAD_BYTES]);
        log.append(&vec![b'm'; 200 * 1024]);
        log.append(&vec![b't'; TAIL_BYTES]);
        let bytes = log.bytes();
        assert_eq!(bytes.len(), HEAD_BYTES + TAIL_BYTES);
        assert!(bytes.starts_with(b"h"));
        assert!(bytes.ends_with(b"t"));
        assert!(log.dropped() > 0);
        let (tail, _) = log.view(Some(1));
        assert!(tail.ends_with('t'));
    }
}
