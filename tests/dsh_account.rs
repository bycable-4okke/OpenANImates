#![cfg(all(feature = "chat", unix, not(target_os = "android")))]
use serde_json::Value;
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpStream},
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::Duration,
};

fn launch(dir: &Path, agent: &str, fail: bool) -> Child {
    let profile = dir.join(agent);
    fs::write(&profile, r#"{"dsh":{"runtime":"path","route":"gpt"}}"#).unwrap();
    let path = std::env::join_paths(
        std::iter::once(dir.to_owned())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_openanimates"));
    cmd.arg("dsh-account")
        .arg(profile)
        .arg("--no-open")
        .env("PATH", path)
        .env("OPENANIMATES_DSH_API_KEY", "test-key")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if fail {
        cmd.env("OA_ACCOUNT_FAIL", "1");
    }
    cmd.spawn().unwrap()
}

fn ready(child: &mut Child) -> SocketAddr {
    let pipe = child.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        BufReader::new(pipe).read_line(&mut line).unwrap();
        let _ = tx.send(line);
    });
    let line = rx
        .recv_timeout(Duration::from_secs(6))
        .expect("bounded readiness");
    let row: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(row["status"], "ready");
    let address: SocketAddr = row["origin"]
        .as_str()
        .unwrap()
        .strip_prefix("http://")
        .unwrap()
        .parse()
        .unwrap();
    assert!(address.ip().is_loopback());
    TcpStream::connect(address).unwrap();
    address
}

#[test]
fn account_web_is_private_singleton_per_agent_and_reaps_its_listener() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let peer = dir.join("dsh");
    fs::copy(
        concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/account_dsh.py"),
        &peer,
    )
    .unwrap();
    fs::set_permissions(&peer, fs::Permissions::from_mode(0o700)).unwrap();
    let mut first = launch(dir, "one.json", false);
    let a = ready(&mut first);
    let duplicate = launch(dir, "one.json", false).wait_with_output().unwrap();
    assert!(!duplicate.status.success());
    assert!(String::from_utf8_lossy(&duplicate.stderr).contains("уже открыта"));
    let mut other = launch(dir, "two.json", false);
    let b = ready(&mut other);
    assert_ne!(a, b);
    let scope = dir.join("one.json.dsh/account");
    assert_eq!(
        fs::metadata(&scope).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert!(!scope.join(".credentials.yaml").exists());
    writeln!(first.stdin.as_mut().unwrap(), "stop").unwrap();
    let finished = first.wait_with_output().unwrap();
    assert!(finished.status.success());
    assert!(finished.stderr.is_empty());
    assert!(TcpStream::connect(a).is_err());
    TcpStream::connect(b).unwrap();
    drop(other.stdin.take());
    assert!(other.wait().unwrap().success());
    assert!(TcpStream::connect(b).is_err());
    let mut failed = launch(dir, "one.json", true);
    // Keep stdin open until the fixture has exited.
    let _input = failed.stdin.take().unwrap();
    assert!(!failed.wait().unwrap().success());
    let failed = failed.wait_with_output().unwrap();
    assert!(!String::from_utf8_lossy(&failed.stderr).contains("account-fixture-private"));
}
