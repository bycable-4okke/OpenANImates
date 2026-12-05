#![cfg(all(feature = "chat", unix, not(target_os = "android")))]
use serde_json::{json, Value};
use std::{
    fs,
    io::Write,
    os::unix::fs::PermissionsExt,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};
fn client(dir: &Path, mode: &str) -> Command {
    let peer = dir.join("dsh");
    if !peer.exists() {
        fs::copy(
            concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/memory_dsh.py"),
            &peer,
        )
        .unwrap();
        fs::set_permissions(&peer, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let mut cfg = json!({"harness":"dsh","model":"test","dsh":{"runtime":"path"},"speech":{"speak_replies":false},
        "memory":{"enabled":mode!="off","desktop":true,"repo":dir.join("notes")}});
    if mode == "custom" {
        cfg["dsh"] = json!({"program":peer,"args":["untouched argument"],"custom_memory_mcp":true});
    } else if mode == "compatible" {
        cfg["dsh"]["route"] = "compatible".into();
        cfg["dsh"]["base_url"] = "http://127.0.0.1:1234/v1".into();
    }
    fs::write(dir.join("profile.json"), cfg.to_string()).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_openanimates"));
    let path = std::env::join_paths(
        std::iter::once(dir.to_owned())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    cmd.env("PATH", path)
        .env("OA_MCP_TEST_MODE", mode)
        .env("OA_MCP_TEST_LOG", dir.join("log"));
    if mode == "compatible" {
        cmd.env("OPENANIMATES_DSH_API_KEY", "synthetic-route-key");
    }
    cmd
}
fn turns(dir: &Path) -> Vec<Value> {
    fs::read_to_string(dir.join("log"))
        .unwrap_or_default()
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}
fn probe(dir: &Path, mode: &str, text: &str) {
    let out = client(dir, mode)
        .arg("probe-turn")
        .arg(dir.join("profile.json"))
        .args(["--text", text])
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}
#[test]
fn packaged_mcp_negotiates_reconnects_and_shares_a_bounded_real_turn() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    probe(dir, "stock", "Я придумал белый маяк.");
    probe(dir, "compatible", "У меня всё ещё белый маяк.");
    probe(dir, "stock", "Снова белый маяк, но не записывай это.");
    let events = turns(dir);
    let notes = events
        .iter()
        .filter(|e| e["turn"].is_string())
        .collect::<Vec<_>>();
    assert_eq!(notes.len(), 2);
    assert_eq!(notes[0]["session"], notes[1]["session"]);
    assert_ne!(notes[0]["turn"], notes[1]["turn"]);
    assert_eq!(events.iter().filter(|e| e["revoked"] == true).count(), 3);
    for e in events {
        assert!(!Path::new(e["descriptor"].as_str().unwrap()).exists());
    }
    let existing = fs::read_dir(dir.join("notes"))
        .unwrap()
        .flatten()
        .filter(|e| e.file_name().to_string_lossy().starts_with("raw-"))
        .count();
    assert_eq!(existing, 2);
}
#[test]
fn trusted_custom_peer_can_connect_with_exact_argv_and_disabled_profile_has_no_bridge() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    probe(dir, "off", "Как выглядит белый маяк?");
    assert!(!dir.join("notes").exists());
    probe(dir, "custom", "Вот белый маяк.");
    assert_eq!(
        turns(dir).iter().filter(|v| v["revoked"] == true).count(),
        1
    );
}
#[test]
fn cancelled_turn_removes_credentials_and_rejects_late_mcp_writes() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let mut child = client(dir, "cancel")
        .arg("--profile")
        .arg(dir.join("profile.json"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    writeln!(input, "ask Опиши белый маяк.").unwrap();
    let start = Instant::now();
    while !turns(dir).iter().any(|v| v["waiting"] == true) {
        assert!(start.elapsed() < Duration::from_secs(8));
        std::thread::sleep(Duration::from_millis(10));
    }
    writeln!(input, "cancel").unwrap();
    drop(input);
    assert!(child.wait().unwrap().success());
    let events = turns(dir);
    assert!(events.iter().any(|e| e["revoked"] == true));
    assert!(!dir.join("notes").exists());
}

#[test]
fn missing_registration_is_reported_without_a_write() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let out = client(dir, "unavailable")
        .arg("probe-turn")
        .arg(dir.join("profile.json"))
        .args(["--text", "Расскажи о ветре."])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("MCP"));
    assert!(!dir.join("notes").exists());
}
