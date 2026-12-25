mod support;

use std::fs;
use std::io::Write;
use std::os::unix::net::UnixStream;
use std::time::Duration;

use serde_json::json;
use support::*;

fn send_request(socket: &std::path::Path, request: &serde_json::Value) -> UnixStream {
    let mut stream = UnixStream::connect(socket).unwrap();
    stream
        .write_all(serde_json::to_string(request).unwrap().as_bytes())
        .unwrap();
    stream.write_all(b"\n").unwrap();
    stream.flush().unwrap();
    stream
}

fn pid_alive(pid: i32) -> bool {
    std::process::Command::new("kill")
        .arg("-0")
        .arg(pid.to_string())
        .stderr(std::process::Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

#[test]
fn client_disconnect_stops_a_silent_exec() {
    let fixture = Fixture::new("disc-exec");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");
    let pid_file = fixture.home.path().join("silent.pid");
    let request = json!({
        "v": 11,"id":"d1","method":"env.exec",
        "params":{"env":"dev","argv":["sh","-c",format!("echo $$ > {}; sleep 60", pid_file.display())]},
        "client":{"cli":"t","session":"s-test","agent":"t","cwd":"/tmp","actor":"user"}
    });
    let stream = send_request(runtime.socket_path(), &request);
    assert!(wait_until(Duration::from_secs(10), || pid_file.exists()));
    let pid: i32 = fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let supervisor = runtime.runtime().supervisor().unwrap();
    assert!(wait_until(Duration::from_secs(10), || supervisor.workspace_busy("dev")));
    drop(stream);
    assert!(
        wait_until(Duration::from_secs(20), || !pid_alive(pid)),
        "silent command survived client disconnect (pid {pid})"
    );
    assert!(
        wait_until(Duration::from_secs(10), || !supervisor
            .workspace_busy("dev")),
        "workspace reservation was not released"
    );
}

#[test]
fn client_disconnect_stops_a_silent_run() {
    let fixture = Fixture::new("disc-run");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    let up = client.up("dev", &fixture.repo, json!({}));
    assert_eq!(up["result"]["state"], "succeeded", "{up}");
    let pid_file = fixture.home.path().join("silent-run.pid");
    let script = format!("#@step wait\necho $$ > {}\nsleep 60\n", pid_file.display());
    let request = json!({
        "v": 11,"id":"d2","method":"env.run",
        "params":{"env":"dev","script":script},
        "client":{"cli":"t","session":"s-test","agent":"t","cwd":"/tmp","actor":"user"}
    });
    let stream = send_request(runtime.socket_path(), &request);
    assert!(wait_until(Duration::from_secs(10), || pid_file.exists()));
    let pid: i32 = fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let supervisor = runtime.runtime().supervisor().unwrap();
    assert!(wait_until(Duration::from_secs(10), || supervisor.workspace_busy("dev")));
    drop(stream);
    assert!(
        wait_until(Duration::from_secs(20), || !pid_alive(pid)),
        "silent run step survived client disconnect (pid {pid})"
    );
    assert!(
        wait_until(Duration::from_secs(10), || !supervisor
            .workspace_busy("dev")),
        "workspace reservation was not released"
    );
}

#[test]
fn client_write_half_close_is_treated_as_disconnect() {
    let fixture = Fixture::new("half-close");
    let runtime = fixture.start();
    let client = Client::new(runtime.socket_path());
    client.up("dev", &fixture.repo, json!({}));
    let pid_file = fixture.home.path().join("half.pid");
    let request = json!({
        "v": 11,"id":"h1","method":"env.exec",
        "params":{"env":"dev","argv":["sh","-c",format!("echo $$ > {}; sleep 60", pid_file.display())]},
        "client":{"cli":"t","session":"s-test","agent":"t","cwd":"/tmp","actor":"user"}
    });
    let stream = send_request(runtime.socket_path(), &request);
    assert!(wait_until(Duration::from_secs(10), || pid_file.exists()));
    let pid: i32 = fs::read_to_string(&pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    stream.shutdown(std::net::Shutdown::Write).unwrap();
    assert!(
        wait_until(Duration::from_secs(20), || !pid_alive(pid)),
        "half-closed command survived (pid {pid})"
    );
    let supervisor = runtime.runtime().supervisor().unwrap();
    assert!(wait_until(Duration::from_secs(10), || !supervisor
        .workspace_busy("dev")));
}
