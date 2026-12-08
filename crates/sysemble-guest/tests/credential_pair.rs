//! The real helper and the runtime's real credential channel, joined, with
//! `git` itself asking (design 0016 §5).

use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use sysemble_runtime::credential::channel::{Channels, Served};

fn temp(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("sg-cred-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn helper(socket: Option<&std::path::Path>, action: &str, input: &str) -> (String, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_sysemble-guest"));
    command
        .args(["credential", action])
        .env_remove("SYSEMBLE_CREDENTIAL_SOCK")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(socket) = socket {
        command.env("SYSEMBLE_CREDENTIAL_SOCK", socket);
    }
    let mut child = command.spawn().unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    (
        String::from_utf8(out.stdout).unwrap(),
        String::from_utf8(out.stderr).unwrap(),
    )
}

#[test]
fn the_helper_gets_a_token_only_for_its_host_and_keeps_nothing() {
    let dir = temp("pair");
    let channels = Channels::new(dir.join("sockets"), &dir);
    let socket = channels
        .set_tokens(
            "dev",
            vec![Served {
                name: "gh".into(),
                hosts: vec!["github.com".into()],
                value: b"ghp_PAIRTEST0123456789".to_vec(),
            }],
        )
        .unwrap()
        .expect("a server runs");

    let (out, _) = helper(Some(&socket), "get", "protocol=https\nhost=github.com\n");
    assert_eq!(
        out,
        "username=x-access-token\npassword=ghp_PAIRTEST0123456789\n\n"
    );
    let (out, _) = helper(Some(&socket), "get", "protocol=https\nhost=gitlab.com\n\n");
    assert_eq!(out, "\n");
    // store and erase take the request and keep nothing.
    for action in ["store", "erase"] {
        let (out, err) = helper(
            Some(&socket),
            action,
            "protocol=https\nhost=github.com\nusername=x\npassword=y\n\n",
        );
        assert_eq!((out.as_str(), err.as_str()), ("", ""), "{action}");
    }
    // No channel: no answer, no complaint.
    let (out, err) = helper(Some(&dir.join("absent.sock")), "get", "protocol=https\n\n");
    assert_eq!((out.as_str(), err.as_str()), ("", ""));

    // git itself, with the helper configured the way the runtime does it:
    // through the environment, nothing written to any config file.
    let git_home = dir.join("home");
    std::fs::create_dir_all(&git_home).unwrap();
    let filled = Command::new("git")
        .args(["credential", "fill"])
        .env("HOME", &git_home)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", "credential.helper")
        .env(
            "GIT_CONFIG_VALUE_0",
            format!("{} credential", env!("CARGO_BIN_EXE_sysemble-guest")),
        )
        .env("SYSEMBLE_CREDENTIAL_SOCK", &socket)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let Ok(mut git) = filled else {
        eprintln!("git is not there; the last part is skipped");
        return;
    };
    git.stdin
        .take()
        .unwrap()
        .write_all(b"protocol=https\nhost=github.com\npath=org/repo.git\n\n")
        .unwrap();
    let out = git.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let text = String::from_utf8(out.stdout).unwrap();
    assert!(text.contains("username=x-access-token\n"), "{text}");
    assert!(text.contains("password=ghp_PAIRTEST0123456789\n"), "{text}");
    assert_eq!(
        std::fs::read_dir(&git_home).unwrap().count(),
        0,
        "git kept nothing"
    );

    channels.clear("dev");
    let _ = std::fs::remove_dir_all(&dir);
}
