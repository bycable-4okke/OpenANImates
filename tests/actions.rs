#![cfg(feature = "chat")]
use openanimates::{
    resolve_action, Action, Activity, Companion, HairColor, Pose, Reaction, Target, Zone,
};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{Command, Stdio};

#[test]
fn commands_timers_contact_events_and_quiet_repeats() {
    let mut s = Companion::default();
    s.act(resolve_action("Подними подол по центру").unwrap())
        .unwrap();
    assert_eq!(s.lift_amount(), 0.);
    s.advance(450);
    assert_eq!(s.lift_amount(), 1.);
    s.advance(29_549);
    assert_eq!(s.activity(), Activity::Lift(Zone::Center));
    s.advance(1);
    assert_eq!(s.activity(), Activity::Idle);
    for a in [Action::Dance, Action::Lift(Zone::Right)] {
        s.act(a).unwrap();
        s.act(resolve_action("хватит").unwrap()).unwrap();
        assert_eq!(s.activity(), Activity::Idle);
    }
    let mut chat = openanimates::chat::Chat::default();
    for cmd in [
        "надень кимоно",
        "надень белый топ",
        "надень белый топ",
        "покрась волосы в розовый",
        "повернись спиной",
    ] {
        assert!(!chat.handle_phrase(&mut s, cmd).unwrap());
        assert!(!chat.busy());
    }
    assert_eq!(s.wardrobe_changes(), 3);
    assert_eq!(s.color, HairColor::Pink);
    assert_eq!(s.pose, Pose::Back);
    s.press(Target::Backside).unwrap();
    assert_eq!(s.reaction(), Reaction::Embarrassed);
    s.advance(300);
    s.release().unwrap();
    s.advance(700);
    assert_eq!(s.reaction(), Reaction::Neutral);
    assert!(s.context().contains("duration_ms=300"));
    s.act(Action::StepBack(true)).unwrap();
    s.advance(750);
    assert!(s.distance_scale() < 0.8);
    s.act(Action::StepBack(false)).unwrap();
    s.advance(750);
    assert_eq!(s.distance_scale(), 1.);
}

#[test]
fn spoken_hem_alias_uses_the_existing_gesture_and_dress_limits() {
    use openanimates::{chat::Chat, Outfit};
    let phrase = "Ани, покажи трусики, пожалуйста!";
    assert_eq!(
        resolve_action("покажи трусики"),
        Some(Action::Lift(Zone::Center))
    );
    assert_eq!(resolve_action("не покажи трусики"), None);
    assert_eq!(resolve_action("Она сказала «покажи трусики»"), None);
    for outfit in [Outfit::Gothic, Outfit::Lace, Outfit::Top, Outfit::Kimono] {
        let mut state = Companion::default();
        state.wear(outfit);
        let mut reference = state.clone();
        let mut chat = Chat::default();
        let result = chat.handle_phrase(&mut state, phrase);
        if !outfit.is_dress() {
            assert!(result.is_err());
            assert_eq!(state.activity(), Activity::Idle);
            assert_eq!(state.lift_amount(), 0.);
            continue;
        }
        assert!(!result.unwrap());
        reference.act(Action::Lift(Zone::Center)).unwrap();
        for step in [0, 450, 29_549, 1] {
            state.advance(step);
            reference.advance(step);
            assert_eq!(state.activity(), reference.activity());
            assert_eq!(state.reaction(), reference.reaction());
            assert_eq!(state.lift_amount(), reference.lift_amount());
        }
        assert_eq!(state.activity(), Activity::Idle);
        assert!(!chat.handle_phrase(&mut state, phrase).unwrap());
        state.advance(600);
        assert_eq!(state.lift_amount(), 1.);
        assert!(!chat.handle_phrase(&mut state, "Ани, хватит!").unwrap());
        assert_eq!(state.activity(), Activity::Idle);
        assert_eq!(state.lift_amount(), 0.);
        assert!(!chat.busy());
    }
}

#[test]
fn profile_layers_resolve_relative_assets_and_cli_restores_choices() {
    use openanimates::profile::Profile;
    let dir = tempfile::tempdir().unwrap();
    let portable = dir.path().join("openanimates-profile.json");
    let personal = dir.path().join("user/profile.json");
    std::fs::create_dir(personal.parent().unwrap()).unwrap();
    std::fs::write(&portable, r#"{"asset":"models/character.vrm","zoom":1.4}"#).unwrap();
    std::fs::write(&personal, r#"{"color":"Pink"}"#).unwrap();
    let p = Profile::layers(Some(&portable), Some(&personal), None).unwrap();
    assert_eq!(p.asset, Some(dir.path().join("models/character.vrm")));
    assert_eq!(p.zoom, 1.4);
    std::fs::write(&personal, r#"{"asset":"custom.glb"}"#).unwrap();
    assert_eq!(
        Profile::layers(Some(&portable), Some(&personal), None)
            .unwrap()
            .asset,
        Some(dir.path().join("user/custom.glb"))
    );
    let env = dir.path().join("override.vrm");
    assert_eq!(
        Profile::layers(Some(&portable), Some(&personal), Some(env.clone()))
            .unwrap()
            .launch_avatar,
        Some(env)
    );
    std::fs::write(&personal, r#"{"asset":null,"wardrobe":"ani"}"#).unwrap();
    assert!(Profile::layers(Some(&portable), Some(&personal), None)
        .unwrap()
        .asset
        .is_none());
    let run = |input: &[u8]| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_openanimates"))
            .arg("--profile")
            .arg(&personal)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let out = child.wait_with_output().unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout).unwrap()
    };
    run(b"wear 04\nwear 00\ncolor pink\npose back\nmodel chosen\nharness stdio\nquit\n");
    let status = run(b"status\nquit\n");
    assert!(status.contains("outfit=outfit_00 hair=Bun color=Pink pose=Back"));
    assert!(status.contains("model=chosen harness=stdio"));
}

#[test]
fn harness_receives_hammer_event_once_and_timed_outfit_context() {
    let server = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = server.local_addr().unwrap();
    let worker = std::thread::spawn(move || {
        for step in 0..2 {
            let (mut s, _) = server.accept().unwrap();
            let mut r = BufReader::new(&s);
            let mut length = 0;
            loop {
                let mut line = String::new();
                assert!(r.read_line(&mut line).unwrap() > 0);
                if line == "\r\n" {
                    break;
                }
                if let Some((k, v)) = line.split_once(':') {
                    if k.eq_ignore_ascii_case("content-length") {
                        length = v.trim().parse().unwrap();
                    }
                }
            }
            let mut body = vec![0; length];
            r.read_exact(&mut body).unwrap();
            let req: serde_json::Value = serde_json::from_slice(&body).unwrap();
            let messages = req["messages"].as_array().unwrap();
            let context = messages[0]["content"].as_str().unwrap();
            assert!(
                context.contains("hammer_complaint")
                    && context.contains("Wardrobe changes in 15s: 2")
            );
            assert!(context.contains("500ms"));
            assert_eq!(messages[0]["role"], "system");
            let last = messages.last().unwrap()["content"].as_str().unwrap();
            if step == 0 {
                assert!(last.contains("молотком"));
            } else {
                assert_eq!(last, "Как дела?");
            }
            let answer = br#"{"choices":[{"message":{"role":"assistant","content":"reply"}}]}"#;
            write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                answer.len()
            )
            .unwrap();
            s.write_all(answer).unwrap();
        }
    });
    let mut child = Command::new(env!("CARGO_BIN_EXE_openanimates"))
        .args(["--preset", "ani"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let script=format!("harness http\nmodel test-model\nendpoint http://{addr}/v1/chat/completions\nclick head\nask надень кимоно\nask надень белый топ\nadvance 500\nhammer on\nclick head\nwait\nask Как дела?\nwait\nquit\n");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(script.as_bytes())
        .unwrap();
    assert!(child.wait_with_output().unwrap().status.success());
    worker.join().unwrap();
}
