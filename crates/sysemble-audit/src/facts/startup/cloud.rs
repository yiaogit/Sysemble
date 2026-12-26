//! What cloud-init starts at the first start: commands in its settings and in
//! what it is given for this machine.

use super::first_start::Settings;
use super::hooks::is_a_way;
use super::made::{What, Written};
use super::shell::Variables;
use super::yaml::{self, Node};
use super::{Happens, How, Reader};
use crate::text::from_base64;

const SETTINGS: &[&str] = &["/etc/cloud/cloud.cfg", "/etc/cloud/cloud.cfg.d/*.cfg"];
/// What counts most stands last.
const GIVEN: &[&str] = &[
    "/var/lib/cloud/seed/*/vendor-data",
    "/var/lib/cloud/seed/*/user-data",
    "/var/lib/cloud/instance/user-data.txt",
];

/// Parts of a mail, as several kinds of data are put together for it.
fn parts(text: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let marks: Vec<&str> = text
        .lines()
        .filter_map(|line| line.split("boundary=").nth(1))
        .map(|mark| mark.trim_matches(['"', ';', ' ']))
        .collect();
    let mut now: Option<(String, String, bool)> = None;
    for line in text.lines() {
        let marked = line.strip_prefix("--").is_some_and(|rest| {
            marks.contains(&rest) || marks.contains(&rest.trim_end_matches('-'))
        });
        if marked {
            found.extend(now.take().map(|(head, body, _)| (head, body)));
            now = Some((String::new(), String::new(), false));
            continue;
        }
        if let Some((head, body, in_body)) = &mut now {
            if *in_body {
                body.push_str(line);
                body.push('\n');
            } else if line.trim().is_empty() {
                *in_body = true;
            } else {
                head.push_str(&line.to_ascii_lowercase());
                head.push('\n');
            }
        }
    }
    found.extend(now.map(|(head, body, _)| (head, body)));
    found
}

impl Reader<'_> {
    pub(super) fn cloud_init(&mut self, how: How) {
        for (path, bytes) in self.texts(SETTINGS) {
            let text = String::from_utf8_lossy(&bytes).into_owned();
            if let Some(settings) = self.settings_in(&path, &text) {
                self.cloud_config(&path, &settings, how);
                self.cloud.push((path.clone(), settings.clone()));
                // Data for one kind of cloud can stand in the settings.
                if let Some(Node::Map(sources)) = settings.get("datasource") {
                    for (_, source) in sources {
                        if let Some(given) = source.get("user-data").and_then(Node::text) {
                            self.cloud_data(&path, given, how, 0);
                        }
                    }
                }
            }
        }
        for (path, bytes) in self.texts(GIVEN) {
            if bytes.starts_with(&[0x1f, 0x8b]) {
                self.not_read(
                    &path,
                    "is compressed, and what cloud-init starts by it was not read",
                );
                continue;
            }
            let text = String::from_utf8_lossy(&bytes).into_owned();
            self.cloud_data(&path, &text, how, 0);
        }
        let mut all = std::mem::take(&mut self.cloud);
        all.reverse();
        self.cloud_makes(&Settings(all));
    }

    fn settings_in(&mut self, by: &[u8], text: &str) -> Option<Node> {
        match yaml::read(text) {
            Ok(settings) => Some(settings),
            Err(why) => {
                self.not_read(by, &format!("was not read: {why}"));
                None
            }
        }
    }

    /// What is given to one machine is one of several kinds, by its first line.
    fn cloud_data(&mut self, by: &[u8], text: &str, how: How, deep: usize) {
        let text = text.trim_start();
        let (first, rest) = text.split_once('\n').unwrap_or((text, ""));
        let kind = match first.strip_prefix("## template:") {
            Some(_) => rest.lines().next().unwrap_or_default(),
            None => first,
        };
        if kind.starts_with("#cloud-config") {
            if let Some(settings) = self.settings_in(by, text) {
                self.cloud_config(by, &settings, how);
                self.cloud.push((by.to_vec(), settings));
            }
        } else if kind.starts_with("#!") || kind.starts_with("#cloud-boothook") {
            self.line(by, text.as_bytes(), how, &mut Variables::at_the_root(), 0);
        } else if first
            .to_ascii_lowercase()
            .starts_with("content-type: multipart")
            && deep < 4
        {
            for (head, body) in parts(text) {
                let body = match head.contains("base64") {
                    true => String::from_utf8_lossy(&from_base64(body.as_bytes())).into_owned(),
                    false => body,
                };
                let body = match () {
                    () if head.contains("text/cloud-config") => format!("#cloud-config\n{body}"),
                    () if head.contains("text/x-shellscript") => format!("#!/bin/sh\n{body}"),
                    () => body,
                };
                self.cloud_data(by, &body, how, deep + 1);
            }
        } else if kind.starts_with("#include") {
            self.not_read(
                by,
                "makes cloud-init fetch more from the network, and start that",
            );
        } else if !text.is_empty() {
            self.not_read(by, "is of a kind of data for cloud-init that is not read");
        }
    }

    fn cloud_config(&mut self, by: &[u8], settings: &Node, how: How) {
        for key in ["bootcmd", "runcmd"] {
            let all = settings.get(key).map_or(&[][..], Node::items);
            for (index, one) in all.iter().enumerate() {
                match one {
                    Node::Text(line) => {
                        self.line(by, line.as_bytes(), how, &mut Variables::at_the_root(), 0);
                    }
                    Node::List(words) => {
                        let words = words.iter().filter_map(Node::text);
                        let words = words.map(|word| word.as_bytes().to_vec()).collect();
                        self.words(by, words, index, how);
                    }
                    _ => {}
                }
            }
        }
        for one in settings.get("write_files").map_or(&[][..], Node::items) {
            let path = one.get("path").and_then(Node::text).unwrap_or_default();
            if is_a_way(path.as_bytes()) && how.only_if.is_none() {
                let own = one.get("content").and_then(Node::text);
                let plain = one.get("encoding").is_none() && one.get("append").is_none();
                self.found.written.push(Written {
                    when: Happens::default(),
                    path: path.as_bytes().to_vec(),
                    by: by.to_vec(),
                    what: own
                        .filter(|_| plain)
                        .map(|text| What::Text(text.as_bytes().to_vec())),
                });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mail_falls_into_its_parts() {
        let mail = "Content-Type: multipart/mixed; boundary=\"==x\"\n\n--==x\nContent-Type: \
                    text/x-shellscript\nContent-Transfer-Encoding: base64\n\nZWNobyBhCg==\n\n--==x\n\
                    Content-Type: text/cloud-config\n\nruncmd: [a]\n--==x--\n";
        let parts = parts(mail);
        assert_eq!(parts.len(), 3);
        assert!(parts[0].0.contains("base64"));
        assert_eq!(from_base64(parts[0].1.as_bytes()), b"echo a\n");
        assert_eq!(parts[1].1, "runcmd: [a]\n");
    }
}
