#![cfg(feature = "chat")]
use openanimates::memory::{self, Channel, Operation, Settings};
use serde_json::{json, Value};
use std::path::Path;
use std::process::Command;
fn settings(path: &Path) -> Settings {
    Settings {
        repo: path.join("shared"),
        enabled: true,
        desktop: true,
        telegram_enabled: true,
        telegram_ids: vec![17],
        ..Settings::default()
    }
}
fn op(cfg: &Settings, kind: Value, text: &str) -> Result<Value, String> {
    memory::run(
        cfg,
        Channel::Desktop,
        text,
        serde_json::from_value(kind).unwrap(),
    )
}
fn note(cfg: &Settings, text: &str) -> String {
    op(cfg, json!({"op":"note","quote":text}), text).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string()
}
#[test]
fn explicit_memory_is_channel_scoped_quote_bound_and_visible_across_processes() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = settings(tmp.path());
    let profile = tmp.path().join("profile.json");
    std::fs::write(&profile, json!({"memory":cfg}).to_string()).unwrap();
    let call = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_openanimates"))
            .arg("memory")
            .arg(&profile)
            .args(args)
            .output()
            .unwrap()
    };
    let out = call(&[
        r#"{"op":"note","quote":"Ёжик у маяка"}"#,
        "--text",
        "Запомни: Ёжик у маяка",
    ]);
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let first: Value = serde_json::from_slice(&out.stdout).unwrap();
    let id = first["id"].as_str().unwrap();
    let out = call(&[&json!({"op":"read","id":id}).to_string()]);
    assert!(out.status.success());
    let read: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(read["body"], "Ёжик у маяка");
    assert_eq!(read["meta"]["channel"], "cli");
    assert!(read["meta"]["unix_ms"].as_u64().unwrap() > 0);
    assert_eq!(read["meta"]["turn_id"].as_str().unwrap().len(), 32);
    let by_id = || Operation::Read {
        id: id.into(),
        offset: 0,
    };
    assert!(memory::run(&cfg, Channel::Telegram(18), "", by_id()).is_err());
    assert_eq!(
        memory::run(&cfg, Channel::Telegram(17), "", by_id()).unwrap()["body"],
        read["body"]
    );
    assert!(op(&cfg, json!({"op":"note","quote":"Мороз"}), "Снег").is_err());
    for veto in ["не запоминай", "Не записывай", "не сохраняй"] {
        assert!(op(
            &cfg,
            json!({"op":"note","quote":"Снег"}),
            &format!("Снег, {veto}")
        )
        .is_err());
    }
    assert!(memory::command("Не запоминай это. Почему восходит луна?").is_none());
    assert_eq!(
        op(&cfg, json!({"op":"list"}), "").unwrap()["results"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}
#[test]
fn search_ranks_prefixes_topics_and_external_edits_and_archives_sources() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = settings(tmp.path());
    let a = note(&cfg, "Ёжик в саду");
    let b = note(&cfg, "Туманная погода");
    let put = |rev: Value, source: &str, body: &str| {
        op(
            &cfg,
            json!({"op":"topic","slug":"Ёж","body":body,"sources":[source],"previous_revision":rev}),
            "",
        )
    };
    let first = put(Value::Null, &a, "Туман над рекой").unwrap();
    let search = |s: &str| op(&cfg, json!({"op":"search","query":s}), "").unwrap();
    let hits = search("ТУМАН ёж");
    assert_eq!(hits["results"][0]["id"], "topic-Ёж");
    assert_eq!(hits["results"].as_array().unwrap().len(), 3);
    let second = put(first["revision"].clone(), &b, "Новый рассказ").unwrap();
    assert!(put(first["revision"].clone(), &a, "Устаревшая правка").is_err());
    assert_eq!(second["meta"]["sources"].as_array().unwrap().len(), 2);
    let archive = op(
        &cfg,
        json!({"op":"read","id":second["meta"]["previous"]}),
        "",
    )
    .unwrap();
    assert_eq!(archive["body"], first["body"]);
    let path = cfg.repo.join("topic-Ёж.md");
    let bytes = std::fs::read_to_string(&path)
        .unwrap()
        .replace("Новый рассказ", "Звонкий ручей");
    std::fs::write(path, bytes).unwrap();
    assert_eq!(search("руч")["results"][0]["id"], "topic-Ёж");
    assert!(search("новый")["results"].as_array().unwrap().is_empty());
    assert!(put(second["revision"].clone(), &b, "Прошлая ревизия").is_err());
}
#[test]
fn competing_processes_share_one_compare_and_swap_and_extend_sources_beyond_eight() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = settings(tmp.path());
    let profile = tmp.path().join("profile.json");
    std::fs::write(&profile, json!({"memory":cfg}).to_string()).unwrap();
    let sources = (0..9)
        .map(|i| note(&cfg, &format!("Источник {i}")))
        .collect::<Vec<_>>();
    let base = op(
        &cfg,
        json!({"op":"topic","slug":"воды","sources":sources[..8],"body":"Первая версия"}),
        "",
    )
    .unwrap();
    let edit=json!({"op":"topic","slug":"воды","sources":[sources[8]],"body":"Тихая река","previous_revision":base["revision"]}).to_string();
    let launch = || {
        Command::new(env!("CARGO_BIN_EXE_openanimates"))
            .arg("memory")
            .arg(&profile)
            .arg(&edit)
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    };
    let children = [launch(), launch()];
    let results = children.map(|child| child.wait_with_output().unwrap());
    assert_eq!(results.iter().filter(|r| r.status.success()).count(), 1);
    assert!(results
        .iter()
        .any(|r| String::from_utf8_lossy(&r.stderr).contains("Конфликт")));
    assert_eq!(
        op(&cfg, json!({"op":"read","id":"topic-воды"}), "").unwrap()["meta"]["sources"]
            .as_array()
            .unwrap()
            .len(),
        9
    );
}
#[cfg(unix)]
#[test]
fn links_and_paths_cannot_escape_and_owner_directory_mode_is_preserved() {
    use std::os::unix::fs::{symlink, PermissionsExt};
    let tmp = tempfile::tempdir().unwrap();
    let cfg = settings(tmp.path());
    let before = std::fs::metadata(tmp.path()).unwrap().permissions().mode();
    let id = note(&cfg, "Снег в марте");
    assert_eq!(
        std::fs::metadata(&cfg.repo).unwrap().permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        std::fs::metadata(cfg.repo.join(format!("{id}.md")))
            .unwrap()
            .permissions()
            .mode()
            & 0o777,
        0o600
    );
    assert_eq!(
        std::fs::metadata(tmp.path()).unwrap().permissions().mode(),
        before
    );
    let outside = tmp.path().join("outside");
    std::fs::write(&outside, "never return or alter").unwrap();
    symlink(&outside, cfg.repo.join("topic-link.md")).unwrap();
    std::fs::hard_link(&outside, cfg.repo.join("topic-hard.md")).unwrap();
    for id in ["../outside", "topic-link", "topic-hard"] {
        assert!(op(&cfg, json!({"op":"read","id":id}), "").is_err());
    }
    let moved = tmp.path().join("alias");
    symlink(&cfg.repo, &moved).unwrap();
    let alias = Settings {
        repo: moved,
        ..cfg.clone()
    };
    assert!(op(&alias, json!({"op":"list"}), "").is_err());
    assert_eq!(
        std::fs::read_to_string(&outside).unwrap(),
        "never return or alter"
    );
}

#[test]
fn list_and_read_offsets_use_unicode_characters_and_topic_archive_hashes() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = settings(tmp.path());
    let id = note(&cfg, "Река");
    for n in 0..100 {
        note(&cfg, &format!("Строка {n}"));
    }
    let page = op(&cfg, json!({"op":"list"}), "").unwrap();
    assert_eq!(page["results"].as_array().unwrap().len(), 100);
    assert_eq!(page["next_offset"], 100);
    assert_eq!(
        op(&cfg, json!({"op":"list","offset":100}), "").unwrap()["results"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    let first = op(
        &cfg,
        json!({"op":"topic","slug":"река","sources":[id],"body":"Шум воды"}),
        "",
    )
    .unwrap();
    let path = cfg.repo.join("topic-река.md");
    let bytes = std::fs::read_to_string(&path)
        .unwrap()
        .replace("Шум воды", &"ж".repeat(10005));
    std::fs::write(&path, bytes).unwrap();
    let page = op(&cfg, json!({"op":"read","id":"topic-река"}), "").unwrap();
    assert_eq!(page["body"].as_str().unwrap(), "ж".repeat(10_000));
    let next = op(
        &cfg,
        json!({"op":"read","id":"topic-река","offset":page["next_offset"]}),
        "",
    )
    .unwrap();
    assert!(next["body"].as_str().unwrap().starts_with("жжжжж\n"));
    assert_ne!(first["revision"], page["revision"]);
}

#[test]
fn raw_summary_has_its_own_title_and_body_and_an_optional_verbatim_quote() {
    let tmp = tempfile::tempdir().unwrap();
    let cfg = settings(tmp.path());
    let phrase = "Мой вымышленный маяк светит зелёным.";
    let summary = json!({"op":"note","title":"Огни маяка","body":"У маяка зелёный свет.","quote":"светит зелёным"});
    let first = op(&cfg, summary.clone(), phrase).unwrap();
    assert_eq!(first["body"], "У маяка зелёный свет.");
    assert_eq!(first["meta"]["quote"], "светит зелёным");
    let mut without = summary.clone();
    without.as_object_mut().unwrap().remove("quote");
    assert!(op(&cfg, without, phrase).unwrap()["meta"]["quote"].is_null());
    let mut fabricated = summary;
    fabricated["quote"] = "светит красным".into();
    assert!(op(&cfg, fabricated, phrase).is_err());
    let hits = op(&cfg, json!({"op":"search","query":"огн"}), "").unwrap();
    assert_eq!(hits["results"][0]["title"], "Огни маяка");
}
