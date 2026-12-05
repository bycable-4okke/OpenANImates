use openanimates::*;

#[test]
fn outfit_changes_preserve_color_and_bare_uses_previous_style() {
    let mut s = Companion::default();
    s.color = HairColor::AcidGreen;
    for (outfit, style) in [
        (Outfit::Top, HairStyle::Ponytail),
        (Outfit::Kimono, HairStyle::Bun),
        (Outfit::Gothic, HairStyle::TwinTails),
        (Outfit::Lace, HairStyle::TwinTails),
    ] {
        s.wear(outfit);
        s.wear(Outfit::Bare);
        assert_eq!(s.style, style);
        assert_eq!(s.color, HairColor::AcidGreen);
    }
}

#[test]
fn dress_timer_and_stop_are_context_sensitive() {
    let mut s = Companion::default();
    for outfit in Outfit::ALL {
        s.wear(outfit);
        if outfit.is_dress() {
            s.damage_stockings().unwrap();
            assert!(s.stockings_damaged());
            s.reset_stockings();
            assert!(!s.stockings_damaged());
            for zone in [Zone::Left, Zone::Center, Zone::Right] {
                s.lift(zone).unwrap();
                s.advance(29_999);
                assert!(s.stop_dance().is_err());
                assert_eq!(s.activity(), Activity::Lift(zone));
                s.advance(1);
                assert_eq!(s.activity(), Activity::Idle);
                s.lift(zone).unwrap();
                s.stop_lift().unwrap();
            }
        } else {
            assert!(s.damage_stockings().is_err());
            assert!(s.lift(Zone::Center).is_err());
        }
        s.dance().unwrap();
        assert!(s.stop_lift().is_err());
        assert_eq!(s.activity(), Activity::Dance);
        s.stop_dance().unwrap();
    }
}

#[test]
fn calm_hand_rocking_and_abrupt_motion() {
    let mut s = Companion::default();
    s.press(Target::LeftHand).unwrap();
    assert_eq!(s.reaction(), Reaction::LookAtHand);
    s.advance(1000);
    assert_eq!(s.reaction(), Reaction::LookAtViewer);
    s.advance(3000);
    assert_eq!(s.reaction(), Reaction::Puzzled);
    s.move_by(10).unwrap();
    s.advance(100);
    s.move_by(-10).unwrap();
    assert_eq!(s.reaction(), Reaction::Happy);
    for dx in [90, -90, 90] {
        s.advance(10);
        s.move_by(dx).unwrap();
        if dx < 0 {
            assert_eq!(s.reaction(), Reaction::Irritated);
        }
    }
    assert_eq!(s.reaction(), Reaction::BrokeFree);
    assert!(s.release().is_err());
}

#[test]
fn head_requires_held_movement_for_stroke() {
    let mut s = Companion::default();
    s.press(Target::Head).unwrap();
    s.release().unwrap();
    assert_eq!(s.reaction(), Reaction::HeadTap);
    s.press(Target::Head).unwrap();
    s.advance(350);
    assert_eq!(s.reaction(), Reaction::Neutral);
    s.move_by(6).unwrap();
    assert_eq!(s.reaction(), Reaction::HeadStroke);
    s.release().unwrap();
}

#[test]
fn resolver_process_contract() {
    for (phrase, expected) in [
        ("надень кимоно", "outfit_04"),
        ("надень белый топ", "outfit_03"),
        ("надень готическое платье", "outfit_01"),
        ("переоденься в чёрное кружево", "outfit_02"),
        ("разденься полностью", "outfit_00"),
        ("не надевай кимоно", "none"),
        ("как дела?", "none"),
    ] {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_openanimates"))
            .args(["resolve-outfit", phrase])
            .output()
            .unwrap();
        assert!(out.status.success());
        assert_eq!(out.stdout, format!("{expected}\n").as_bytes());
        assert!(out.stderr.is_empty());
    }
}

#[test]
fn model_and_harness_select_independently_in_cli() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new(env!("CARGO_BIN_EXE_openanimates"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"model first\nharness second\nmodel third\nquit\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines.len(), 3);
    let default_harness = if cfg!(feature = "chat") && !cfg!(target_os = "android") {
        "dsh"
    } else {
        "http"
    };
    assert!(lines[0].ends_with(&format!("model=first harness={default_harness}")));
    assert!(lines[1].ends_with("model=first harness=second"));
    assert!(lines[2].ends_with("model=third harness=second"));
}

#[test]
fn cli_wear_dress_lift_and_inherit_hair() {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new(env!("CARGO_BIN_EXE_openanimates"))
        .args(["--preset", "ani"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"wear 04\nwear 00\nwear 03\nwear 02\nlift center\nadvance 30000\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let lines: Vec<_> = text.lines().collect();
    for (line, expected) in lines.iter().zip([
        "outfit=outfit_04 hair=Bun",
        "outfit=outfit_00 hair=Bun",
        "outfit=outfit_03 hair=Ponytail",
        "outfit=outfit_02 hair=TwinTails",
        "activity=Lift(Center)",
        "activity=Idle",
    ]) {
        assert!(line.contains(expected), "{line}");
    }
    assert_eq!(lines.len(), 6);
    for (s, o) in [
        ("outfit_01", Outfit::Gothic),
        ("аутфит 4", Outfit::Kimono),
        ("Ани, надень, пожалуйста, кимоно!", Outfit::Kimono),
    ] {
        assert_eq!(resolve_outfit(s), Some(o));
    }
}

#[test]
fn garment_request_forms_and_quoted_discussion() {
    for (phrase, expected) in [
        ("сними всю одежду", "outfit_00"),
        ("смени наряд на кимоно", "outfit_04"),
        ("переоденься в аутфит 2", "outfit_02"),
        ("одень белый топ", "outfit_03"),
        ("Можешь надеть кимоно?", "outfit_04"),
        ("outfit 02", "outfit_02"),
        ("надень аутфит 04", "outfit_04"),
        ("Надень чёрное кружево, если хочешь.", "outfit_02"),
    ] {
        assert_eq!(resolve_outfit(phrase).unwrap().id(), expected);
    }
    for phrase in [
        "«Надень кимоно»",
        "не надо надевать кимоно",
        "как сказать надень кимоно",
        "обсудим outfit 02",
    ] {
        assert_eq!(resolve_outfit(phrase), None);
    }
}

#[test]
fn foot_hold_tracks_stillness_and_releases() {
    let mut state = Companion::default();
    state.press(Target::RightFoot).unwrap();
    assert_eq!(state.reaction(), Reaction::LookAtFoot);
    state.advance(1000);
    assert_eq!(state.reaction(), Reaction::LookAtViewer);
    state.advance(3000);
    assert_eq!(state.reaction(), Reaction::Puzzled);
    state.release().unwrap();
    assert_eq!(state.reaction(), Reaction::Puzzled);
    assert!(state.move_by(8).is_err());
    state.advance(299);
    assert_eq!(state.reaction(), Reaction::Puzzled);
    state.advance(1);
    assert_eq!(state.reaction(), Reaction::Neutral);
}
