//! What is started when an interface goes up or down, as `ifup` reads it.

use std::collections::BTreeSet;

use super::hooks::{plain_lines, without_line_ends};
use super::shell::Variables;
use super::{directory, How, Reader};
use crate::text::shown;
use crate::tree::join;

impl Reader<'_> {
    /// `iface eth0 inet dhcp`: what `ifup` starts for this line, as far as it is
    /// there.
    fn for_an_interface(&mut self, by: &[u8], line: &[u8], programs: &[&[u8]], how: How) {
        let interface = line
            .split(u8::is_ascii_whitespace)
            .next()
            .unwrap_or_default();
        for program in programs {
            if self.program(program, &Variables::new()).is_some() {
                self.words(by, vec![program.to_vec(), interface.to_vec()], 0, how);
            }
        }
    }

    /// `/etc/network/interfaces` and the files it reads in.
    pub(super) fn interfaces(&mut self, how: How) {
        const MOST: usize = 10_000;
        let mut ahead = vec![b"/etc/network/interfaces".to_vec()];
        let mut seen = BTreeSet::new();
        while let Some(path) = ahead.pop() {
            if seen.len() > MOST {
                self.not_read(&path, "is one of too many files with interfaces to be read");
                break;
            }
            let is_file = self
                .tree
                .stat(&path)
                .is_some_and(|(_, meta)| meta.is_file());
            if !is_file || !seen.insert(path.clone()) {
                continue;
            }
            let Some(bytes) = self.says(&path) else {
                continue;
            };
            let text = without_line_ends(&bytes);
            for line in plain_lines(&text) {
                let end = line
                    .iter()
                    .position(u8::is_ascii_whitespace)
                    .unwrap_or(line.len());
                let (key, rest) = (&line[..end], line[end..].trim_ascii());
                match key {
                    b"up" | b"pre-up" | b"post-up" | b"down" | b"pre-down" | b"post-down"
                    | b"script" => self.line(&path, rest, how, &mut Variables::at_the_root(), 0),
                    b"source" | b"source-directory" => {
                        for pattern in rest.split(u8::is_ascii_whitespace) {
                            let mut pattern = match pattern.first() {
                                Some(b'/') => pattern.to_vec(),
                                _ => join(directory(&path), pattern),
                            };
                            if key == b"source-directory" {
                                pattern.extend(b"/*");
                            }
                            ahead.extend(self.glob(&pattern));
                        }
                    }
                    // It starts whichever client is there.
                    b"iface" if rest.ends_with(b"dhcp") => {
                        let clients = [&b"dhclient"[..], b"udhcpc", b"dhcpcd"];
                        self.for_an_interface(&path, rest, &clients, how);
                    }
                    b"iface" if rest.ends_with(b"ppp") => {
                        self.for_an_interface(&path, rest, &[b"pppd"], how);
                    }
                    key if key.contains(&0) => {
                        let says = format!("has something in it that is no text: {}", shown(key));
                        self.not_read(&path, &says);
                        break;
                    }
                    _ => {}
                }
            }
        }
    }
}
