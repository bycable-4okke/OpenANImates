#![cfg(all(feature = "chat", unix, not(target_os = "android")))]
use serde_json::{json, Value};
use std::{fs, os::unix::fs::PermissionsExt, process::Command};

#[test]
fn stock_sdk_controls_current_resource_with_private_memory_off() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let peer = dir.join("dsh");
    fs::copy(
        concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/avatar_dsh.py"),
        &peer,
    )
    .unwrap();
    fs::set_permissions(&peer, fs::Permissions::from_mode(0o700)).unwrap();
    let file = dir.join("profile.json");
    let cfg = json!({"harness":"dsh","model":"test","dsh":{"runtime":"path"},"speech":{"speak_replies":false},
        "wardrobe":{"name":"Ветер","default":"home","outfits":[{"id":"home","name":"Домашний"},{"id":"road","name":"Походный","asset":"road.obj"},{"id":"broken","name":"Повреждённый","asset":"missing.obj"}]}});
    fs::write(&file, cfg.to_string()).unwrap();
    fs::write(dir.join("road.obj"), "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();
    let path = std::env::join_paths(
        std::iter::once(dir.to_owned())
            .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
    )
    .unwrap();
    let cli = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_openanimates"));
        cmd.env("PATH", &path)
            .arg("probe-turn")
            .arg(&file)
            .args(["--text", "Что подойдёт для прогулки?"]);
        cmd
    };
    for _ in 0..2 {
        let out = cli().output().unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let value: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(value["outfit"], "road");
        assert_eq!(value["pose"], "Back");
        assert_eq!(value["selected_asset"], json!(dir.join("road.obj")));
    }
    let rejected = cli().env("OA_AVATAR_FAIL", "1").output().unwrap();
    assert!(!rejected.status.success());
    assert!(String::from_utf8_lossy(&rejected.stderr).contains("не подтверждено"));
    use std::{io::Write, process::Stdio};
    let mut cli = Command::new(env!("CARGO_BIN_EXE_openanimates"))
        .env("PATH", &path)
        .env("OA_AVATAR_MIXED", "1")
        .arg("--profile")
        .arg(&file)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    cli.stdin
        .take()
        .unwrap()
        .write_all("ask Выбери образ по погоде\nwait\nquit\n".as_bytes())
        .unwrap();
    let mixed = cli.wait_with_output().unwrap();
    assert!(mixed.status.success());
    let response = String::from_utf8(mixed.stdout).unwrap();
    assert!(response.contains("Образ выбран.") && response.contains("не подтверждено"));
    let saved: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(saved["selected_outfit"], "road");
}
