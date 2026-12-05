#![cfg(feature = "chat")]
use openanimates::{chat::Chat, profile::Profile, Companion, Pose, Zone};
use serde_json::{json, Value};
use std::path::Path;
fn save(path: &Path, value: &Value) {
    std::fs::write(path, serde_json::to_vec(value).unwrap()).unwrap();
}

#[test]
fn exact_commands_load_from_avatar_and_match_whole_utterances() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("avatar.json");
    let mut manifest = json!({"format":"openanimates-avatar/1","wardrobe":{
        "name":"Клён","aliases":["Лист"],"default":"home","outfits":[
            {"id":"home","name":"Домашний"},
            {"id":"road","name":"Плащ","commands":["соберись в поход","пора в путь"]}]}});
    save(&file, &manifest);
    let agent = dir.path().join("agent.json");
    save(&agent, &json!({"avatar_package":"avatar.json"}));
    for (phrase, expected) in [
        ("ЛИСТ,  СОБЕРИСЬ В ПОХОД!", "road\n"),
        ("Не пора в путь", "none\n"),
    ] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_openanimates"))
            .args(["resolve-outfit","--profile"]).arg(&agent).arg(phrase).output().unwrap();
        assert!(out.status.success());
        assert_eq!(out.stdout, expected.as_bytes());
    }
    let (profile, mut state) = Profile::default()
        .stage_avatar(&Companion::default(), Some(&file))
        .unwrap();
    let mut chat = Chat::default();
    profile.apply(&mut state, &mut chat);
    for phrase in [
        "Не соберись в поход",
        "Повтори: соберись в поход",
        "Лист, «пора в путь»!",
        "Если пора в путь, скажи",
        "Клён, пора в путь и дальше",
    ] {
        assert!(state.action_for(phrase).unwrap().is_none(), "{phrase}");
    }
    for phrase in ["ЛИСТ,  СОБЕРИСЬ В ПОХОД!", "клен, пора в путь…"]
    {
        assert!(!chat.handle_phrase(&mut state, phrase).unwrap());
        assert_eq!(state.outfit_id(), "road");
    }
    for clash in ["Клён, соберись в поход!", "надень плащ", "road", "!!!"]
    {
        manifest["wardrobe"]["outfits"][0]["commands"] = json!([clash]);
        save(&file, &manifest);
        assert!(
            profile.stage_avatar(&state, Some(&file)).is_err(),
            "{clash}"
        );
    }
}

#[test]
fn portable_wardrobe_survives_reordering_and_new_entries_after_preferences_saved() {
    let dir = tempfile::tempdir().unwrap();
    let manifest = dir.path().join("sidecar.json");
    let prefs = dir.path().join("settings.json");
    let mut data = json!({"wardrobe":{"name":"Ива","aliases":["Ивушка"],"default":"storm",
        "outfits":[{"id":"storm","name":"Плащ","aliases":["плащик"],"hairstyle":"braid","hem":["right"],"asset":"rain.glb"},
                   {"id":"пар","name":"Гольфы","stockings":true,"hair_assets":{"braid":"walk-braid.glb"}}]}});
    save(&manifest, &data);
    let mut p = Profile::layers(Some(&manifest), Some(&prefs), None).unwrap();
    let mut state = Companion::default();
    let mut chat = Chat::default();
    p.apply(&mut state, &mut chat);
    assert_eq!(
        p.selected_asset(&state),
        Some(dir.path().join("rain.glb").as_path())
    );
    assert_eq!(state.hairstyle, "braid");
    assert!(state.lift(Zone::Center).is_err());
    state.lift(Zone::Right).unwrap();
    state.stop_lift().unwrap();
    assert!(state.damage_stockings().is_err());
    state.pose = Pose::Back;
    let session = chat.dsh_directory.clone();
    assert!(!chat
        .handle_phrase(&mut state, "Ивушка, надень гольфы!")
        .unwrap());
    assert_eq!(chat.dsh_directory, session);
    assert!(!chat.handle_phrase(&mut state, "Ива, порви чулки!").unwrap());
    assert!(state.stockings_damaged());
    assert_eq!(state.outfit_id(), "пар");
    assert_eq!(
        p.selected_asset(&state),
        Some(dir.path().join("walk-braid.glb").as_path())
    );
    assert!(state.lift(Zone::Right).is_err());
    assert!(chat.handle_phrase(&mut state, "надень котелок").is_err());
    assert!(state.action_for("Ани, надень плащ").unwrap().is_none());
    assert!(state.action_for("Не надевай плащ").unwrap().is_none());
    p.capture(&state, &chat);
    p.save(&prefs).unwrap();
    let entries = data["wardrobe"]["outfits"].as_array_mut().unwrap();
    entries.reverse();
    entries.push(json!({"id":"red","name":"Красный"}));
    save(&manifest, &data);
    let p = Profile::layers(Some(&manifest), Some(&prefs), None).unwrap();
    p.apply(&mut state, &mut chat);
    assert_eq!(state.wardrobe.outfits.len(), 3);
    assert_eq!(state.outfit_id(), "пар");
    assert_eq!(state.hairstyle, "braid");
    assert_eq!(state.pose, Pose::Back);
    data["wardrobe"]["outfits"][2]["aliases"] = json!(["ПЛАЩИК"]);
    save(&manifest, &data);
    assert!(Profile::load(&manifest).is_err());
}
#[test]
fn earlier_saved_profile_restores_inherited_legacy_style_and_neutral_is_default() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("test.json");
    let mut s = Companion::default();
    let mut chat = Chat::default();
    Profile::load(&path).unwrap().apply(&mut s, &mut chat);
    assert_eq!(s.outfit_id(), "default");
    assert_eq!(s.wardrobe.outfits.len(), 1);
    save(&path, &json!({"outfit":"Bare","style":"Bun"}));
    Profile::load(&path).unwrap().apply(&mut s, &mut chat);
    assert_eq!(s.outfit_id(), "outfit_00");
    assert_eq!(s.hairstyle, "bun");
    assert!(!chat
        .handle_phrase(&mut s, "Ани, надень белый топ!")
        .unwrap());
    assert_eq!(s.outfit_id(), "outfit_03");
}

#[test]
fn avatar_manifest_rejects_agent_settings_and_paths_outside_its_directory() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("package");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(dir.path().join("outside.glb"), b"outside").unwrap();
    let file = folder.join("avatar.json");
    let p = Profile::default();
    let s = Companion::default();
    let original = json!({"format":"openanimates-avatar/1","wardrobe":{"name":"Лист","default":"d","outfits":[{"id":"d","name":"Дождь"}]}});
    for key in [
        "dsh",
        "speech",
        "harness",
        "memory",
        "endpoint",
        "executable",
        "dance_catalog",
    ] {
        let mut invalid = original.clone();
        invalid[key] = "foreign".into();
        save(&file, &invalid);
        assert!(p.stage_avatar(&s, Some(&file)).is_err());
    }
    let mut invalid = original.clone();
    invalid["wardrobe"]["outfits"][0]["program"] = "foreign".into();
    save(&file, &invalid);
    assert!(p.stage_avatar(&s, Some(&file)).is_err());
    for path in [
        "../outside.glb",
        "https://fake.invalid/a.glb",
        "/outside.glb",
    ] {
        let mut invalid = original.clone();
        invalid["asset"] = path.into();
        save(&file, &invalid);
        assert!(p.stage_avatar(&s, Some(&file)).is_err());
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(dir.path().join("outside.glb"), folder.join("linked.glb"))
            .unwrap();
        let mut invalid = original.clone();
        invalid["asset"] = "linked.glb".into();
        save(&file, &invalid);
        assert!(p.stage_avatar(&s, Some(&file)).is_err());
    }
    let agent = dir.path().join("agent.json");
    save(
        &agent,
        &json!({"avatar_package":"gone.json","model":"unchanged","harness":"dsh"}),
    );
    let saved = Profile::load(&agent).unwrap();
    let mut state = s.clone();
    saved.apply(&mut state, &mut Chat::default());
    assert_eq!(state.model, "unchanged");
    assert_eq!(state.outfit_id(), "default");
    assert!(saved.avatar_status(&state)["error"].is_string());
    assert!(saved
        .stage_avatar(&state, None)
        .unwrap()
        .0
        .avatar_error
        .is_none());
}
