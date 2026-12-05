#![cfg(all(feature = "chat", unix, not(target_os = "android")))]
use openanimates::chat::Chat;
use serde_json::Value;
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

fn peer(dir: &Path, mode: &str) -> Chat {
    let mut chat = Chat::default();
    chat.dsh.program = "python3".into();
    chat.dsh.args = vec![
        concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/dsh_peer.py").into(),
        dir.display().to_string(),
        mode.into(),
        "arg with spaces ; $()".into(),
    ];
    chat.dsh.provider = "test".into();
    chat.dsh_directory = Some(dir.join("identity"));
    chat
}
fn call(chat: &mut Chat, text: &str) -> Result<String, String> {
    chat.ask_with_context("dsh", "test-model", text, "Состояние компаньона".into())
        .unwrap();
    chat.wait()
}
fn lines(dir: &Path, name: &str) -> Vec<Value> {
    fs::read_to_string(dir.join(name))
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect()
}
#[test]
fn diagnostic_only_initializes_and_shuts_down_without_creating_an_identity() {
    let dir = tempfile::tempdir().unwrap();
    let cfg = peer(dir.path(), "ok").dsh.clone();
    let file = dir.path().join("probe.json");
    let run = |model: &str| {
        fs::write(
            &file,
            serde_json::to_vec(&serde_json::json!({"dsh":cfg,"model":model})).unwrap(),
        )
        .unwrap();
        std::process::Command::new(env!("CARGO_BIN_EXE_openanimates"))
            .arg("probe-dsh")
            .arg(&file)
            .output()
            .unwrap()
    };
    let error = run("");
    assert!(!error.status.success() && !dir.path().join("calls").exists());
    let out = run("test-model");
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let data: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(data["runtime"], "custom");
    assert_eq!(data["serverInfo"]["version"], "fixture");
    assert_eq!(lines(dir.path(), "calls"), ["initialize", "shutdown"]);
    assert!(!openanimates::dsh::session_root(&file).exists());
}
#[test]
fn duplex_protocol_resumes_stable_sdk_history_and_reaps_after_delayed_exit() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let mut chat = peer(dir, "slow-exit");
    assert_eq!(call(&mut chat, "Первый вопрос").unwrap(), "Сосна.");
    assert_eq!(call(&mut chat, "Следующий вопрос").unwrap(), "Сосна.");
    drop(chat);
    let calls = lines(dir, "calls");
    assert_eq!(
        calls,
        [
            "initialize",
            "session/prompt",
            "session/wait",
            "shutdown",
            "initialize",
            "session/resume",
            "session/prompt",
            "session/wait",
            "shutdown"
        ]
    );
    let prompts = lines(dir, "prompt");
    assert_eq!(prompts[0]["sessionId"], prompts[1]["sessionId"]);
    assert_eq!(prompts[0]["sessionId"], lines(dir, "resume")[0]);
    assert_eq!(prompts[1]["contentBlocks"].as_array().unwrap().len(), 2);
    assert_eq!(prompts[1]["contentBlocks"][1]["text"], "Следующий вопрос");
    assert_eq!(lines(dir, "exited").len(), 2);
    assert!(call(&mut peer(dir, "broken"), "Вопрос")
        .unwrap_err()
        .contains("session/resume"));
    assert_eq!(lines(dir, "prompt").len(), 2);
}
#[test]
fn explicit_first_rejection_can_retry_and_bad_initialize_never_prompts() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    assert!(call(&mut peer(dir, "wrong"), "Текст")
        .unwrap_err()
        .contains("initialize"));
    assert!(!dir.join("prompt").exists());
    assert!(call(&mut peer(dir, "reject"), "Текст")
        .unwrap_err()
        .contains("-32602"));
    assert_eq!(call(&mut peer(dir, "ok"), "Повтори").unwrap(), "Сосна.");
    assert!(!dir.join("resume").exists());
    assert!(call(&mut peer(dir, "overflow"), "Лимит")
        .unwrap_err()
        .contains("лимит"));
}
#[test]
fn cancellation_reaps_blocked_peer_and_drains_interrupted_session() {
    let dir = tempfile::tempdir().unwrap();
    let dir = dir.path();
    let mut chat = peer(dir, "hang");
    chat.ask("dsh", "test-model", "Отменяем").unwrap();
    let started = Instant::now();
    while !dir.join("pid").exists() {
        assert!(started.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(chat.cancel());
    drop(chat);
    #[cfg(target_os = "linux")]
    assert!(!Path::new("/proc")
        .join(lines(dir, "pid")[0].as_u64().unwrap().to_string())
        .exists());
    assert_eq!(
        call(&mut peer(dir, "ok"), "Новый вопрос").unwrap(),
        "Сосна."
    );
    assert!(lines(dir, "calls")
        .windows(3)
        .any(|w| w == ["session/resume", "session/wait", "session/prompt"]));
}

#[test]
fn probe_and_interactive_cli_get_independent_durable_sessions() {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let dir = tempfile::tempdir().unwrap();
    let cfg = peer(dir.path(), "ok").dsh.clone();
    let profile = dir.path().join("profile.json");
    let value = serde_json::json!({"harness":"dsh","model":"test-model","speech":{"speak_replies":false},"dsh":cfg});
    fs::write(&profile, serde_json::to_vec(&value).unwrap()).unwrap();
    for _ in 0..2 {
        let out = Command::new(env!("CARGO_BIN_EXE_openanimates"))
            .arg("probe-turn")
            .arg(&profile)
            .args(["--text", "Плывут облака"])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let report: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(report["history_messages"], 2);
        assert_eq!(report["wav_bytes"], 0);
    }
    let mut cli = Command::new(env!("CARGO_BIN_EXE_openanimates"))
        .arg("--profile")
        .arg(profile)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    cli.stdin
        .take()
        .unwrap()
        .write_all("ask Морской ветер\nwait\n".as_bytes())
        .unwrap();
    let out = cli.wait_with_output().unwrap();
    assert!(out.status.success() && String::from_utf8_lossy(&out.stdout).contains("Сосна."));
    let prompts = lines(dir.path(), "prompt");
    assert_eq!(prompts.len(), 3);
    assert_eq!(prompts[0]["sessionId"], prompts[1]["sessionId"]);
    assert_ne!(prompts[0]["sessionId"], prompts[2]["sessionId"]);
}
#[test]
fn agent_keeps_one_sdk_session_across_appearance_packages_and_restarts() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("agent.json");
    let cfg = serde_json::json!({"dsh":peer(dir.path(),"ok").dsh,"model":"test-model","harness":"dsh","memory":{"enabled":true,"desktop":false},"speech":{"speak_replies":false,"tts_model":"unique-voice"},"wardrobe":"ani"});
    fs::write(&path, cfg.to_string()).unwrap();
    let avatar = dir.path().join("my avatar.json");
    let manifest = serde_json::json!({"format":"openanimates-avatar/1","wardrobe":{"name":"Ива","default":"trail","outfits":[{"id":"trail","name":"Плащ"},{"id":"hill","name":"Куртка"}]}});
    fs::write(&avatar, manifest.to_string()).unwrap();
    let run = |commands: &str| {
        let mut cli = Command::new(env!("CARGO_BIN_EXE_openanimates"))
            .arg("--profile")
            .arg(&path)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        cli.stdin
            .take()
            .unwrap()
            .write_all(commands.as_bytes())
            .unwrap();
        cli.wait_with_output().unwrap()
    };
    let first=run(&format!("wear 04\npose back\nask Цвет маяка?\nwait\navatar load {}\nwear hill\nask Какой был цвет?\nwait\nquit\n",avatar.display()));
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let bad = dir.path().join("bad.json");
    let mut control = manifest;
    control["harness"] = "stdio".into();
    control["executable"] = "wrong".into();
    fs::write(&bad, control.to_string()).unwrap();
    let second = run(&format!(
        "avatar load {}\navatar status\nask Напомни узор\nwait\navatar reset\nquit\n",
        bad.display()
    ));
    assert!(!second.status.success());
    let output = String::from_utf8(second.stdout).unwrap();
    let rows: Vec<Value> = output
        .lines()
        .filter_map(|s| serde_json::from_str(s).ok())
        .collect();
    assert_eq!(rows[0]["outfit"], "hill");
    assert_eq!(rows[0]["pose"], "Back");
    assert_eq!(rows[1]["outfit"], "outfit_04");
    assert_eq!(rows[1]["package"], Value::Null);
    let prompts = lines(dir.path(), "prompt");
    assert_eq!(prompts.len(), 3);
    assert!(prompts
        .iter()
        .all(|p| p["sessionId"] == prompts[0]["sessionId"]));
    assert!(prompts[1]["contentBlocks"][0]["text"]
        .as_str()
        .unwrap()
        .contains("outfit=hill"));
    let saved: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
    assert_eq!(saved["speech"]["tts_model"], "unique-voice");
    assert_eq!(saved["dsh"]["provider"], "test");
    assert_eq!(saved["memory"]["enabled"], true);
}
