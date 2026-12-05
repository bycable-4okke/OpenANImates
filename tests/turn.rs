#![cfg(feature = "chat")]
use openanimates::{
    chat::Chat,
    turn::Turn,
    voice::{Settings, Wav},
    Companion,
};
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    time::{Duration, Instant},
};

fn request(s: &TcpStream) -> (String, Value) {
    let mut reader = BufReader::new(s);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    let path = line.split_whitespace().nth(1).unwrap().to_owned();
    let mut len = 0;
    loop {
        line.clear();
        assert!(reader.read_line(&mut line).unwrap() > 0);
        if line == "\r\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                len = v.trim().parse().unwrap();
            }
        }
    }
    let mut bytes = vec![0; len];
    reader.read_exact(&mut bytes).unwrap();
    (path, serde_json::from_slice(&bytes).unwrap())
}
fn response(s: &mut TcpStream, kind: &str, data: &[u8]) {
    write!(s,"HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",data.len()).unwrap();
    s.write_all(data).unwrap();
}
fn delta(text: &str) -> String {
    format!(
        "data: {}\r\n\r\n",
        json!({"choices":[{"index":0,"delta":{"content":text}}]})
    )
}
fn complete(text: &str) -> String {
    json!({"choices":[{"message":{"role":"assistant","content":text}}]}).to_string()
}
fn until(mut f: impl FnMut() -> bool) {
    let end = Instant::now() + Duration::from_secs(5);
    while !f() {
        assert!(Instant::now() < end, "timed out");
        std::thread::sleep(Duration::from_millis(2));
    }
}

#[test]
fn speech_starts_from_one_completed_sentence_while_the_next_is_still_streaming() {
    let srv = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = srv.local_addr().unwrap();
    let server = std::thread::spawn(move || {
        let (mut llm, _) = srv.accept().unwrap();
        let (path, q) = request(&llm);
        assert_eq!(path, "/chat");
        assert_eq!(q["stream"], true);
        assert!(q["messages"][0]["content"]
            .as_str()
            .unwrap()
            .contains("outfit=outfit_01"));
        write!(llm,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nConnection: close\r\n\r\n: keepalive\r\n\r\n").unwrap();
        for text in ["На полке ", "лежит ключ.", " Через"] {
            let event = delta(text);
            for bytes in event.as_bytes().chunks(3) {
                llm.write_all(bytes).unwrap();
            }
        }
        let wav = Wav::encode_mono(16000, &[1, 2, 3]).unwrap();
        let (mut tts, _) = srv.accept().unwrap();
        let (path, p) = request(&tts);
        assert_eq!(path, "/tts");
        assert_eq!(p["input"], "На полке лежит ключ.");
        response(&mut tts, "audio/wav", &wav);
        write!(llm, "{}data: [DONE]\r\n\r\n", delta(" минуту вернусь")).unwrap();
        let (mut second, _) = srv.accept().unwrap();
        assert_eq!(request(&second).1["input"], "Через минуту вернусь");
        response(&mut second, "audio/wav", &wav);
    });
    let mut chat = Chat::default();
    chat.endpoint = format!("http://{addr}/chat");
    let mut cfg = Settings::default();
    cfg.tts_url = format!("http://{addr}/tts");
    let mut state = Companion::default();
    let mut turn = Turn::default();
    turn.begin(&mut chat, "text");
    turn.submit(&mut chat, &mut state, "Где ключ?").unwrap();
    let mut w = 0;
    let mut saw_partial = false;
    until(|| {
        if let Some(r) = turn.tick(&mut chat, &cfg) {
            assert_eq!(r.unwrap(), "На полке лежит ключ. Через минуту вернусь");
        }
        saw_partial |= !chat.partial.is_empty();
        assert!(turn.voice_error.is_none());
        if turn.take_wav().is_some() {
            w += 1;
        }
        !chat.busy() && !turn.voice_pending()
    });
    assert!(saw_partial);
    assert_eq!(w, 2);
    assert_eq!(chat.history.len(), 2);
    assert_eq!(turn.metrics.tts_requests, 2);
    assert_eq!(turn.metrics.deltas, 4);
    assert!(turn.metrics.first_tts_request_ms <= turn.metrics.final_text_ms);
    server.join().unwrap();
}

#[test]
fn a_new_turn_discards_an_inflight_voice_and_an_old_harness_response() {
    let srv = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = srv.local_addr().unwrap();
    let (ready, seen) = mpsc::channel();
    let (go, proceed) = mpsc::channel();
    let server = std::thread::spawn(move || {
        let (mut old, _) = srv.accept().unwrap();
        request(&old);
        write!(
            old,
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{}",
            delta("Старая реплика.")
        )
        .unwrap();
        let (mut stale, _) = srv.accept().unwrap();
        assert_eq!(request(&stale).1["input"], "Старая реплика.");
        ready.send(()).unwrap();
        proceed.recv_timeout(Duration::from_secs(5)).unwrap();
        let _ = old.write_all(format!("{}data: [DONE]\n\n", delta(" Лишнее.")).as_bytes());
        let _ = stale.write_all(b"HTTP/1.1 500 Error\r\nContent-Length:0\r\n\r\n");
        let (mut fresh, _) = srv.accept().unwrap();
        let (_, request) = request(&fresh);
        assert_eq!(request["messages"].as_array().unwrap().len(), 2); // context and new question only
        response(
            &mut fresh,
            "application/json",
            complete("Новый ответ.").as_bytes(),
        );
    });
    let mut chat = Chat::default();
    chat.endpoint = format!("http://{addr}/chat");
    let mut cfg = Settings::default();
    cfg.tts_url = format!("http://{addr}/tts");
    let mut state = Companion::default();
    let mut turn = Turn::default();
    turn.begin(&mut chat, "text");
    turn.submit(&mut chat, &mut state, "Первый?").unwrap();
    until(|| {
        turn.tick(&mut chat, &cfg);
        seen.try_recv().is_ok()
    });
    let old = turn.metrics.id;
    turn.begin(&mut chat, "microphone");
    cfg.speak_replies = false;
    turn.submit(&mut chat, &mut state, "Второй?").unwrap();
    go.send(()).unwrap();
    until(|| {
        let r = turn.tick(&mut chat, &cfg);
        assert!(turn.take_wav().is_none());
        assert!(turn.voice_error.is_none());
        r.is_some_and(|reply| reply.unwrap() == "Новый ответ.")
    });
    assert!(turn.metrics.id > old);
    assert_eq!(turn.metrics.tts_requests, 0);
    assert_eq!(chat.history.len(), 2);
    assert_eq!(chat.history[0].content, "Второй?");
    server.join().unwrap();
}

#[test]
fn local_clothing_and_specific_stop_stay_silent_and_keep_their_context() {
    let mut chat = Chat::default();
    chat.endpoint = "invalid".into();
    let mut state = Companion::default();
    let mut turn = Turn::default();
    for phrase in [
        "надень готическое платье",
        "подними подол слева",
        "хватит поднимать платье",
    ] {
        turn.begin(&mut chat, "text");
        turn.submit(&mut chat, &mut state, phrase).unwrap();
        assert!(turn.metrics.local_action);
        assert!(!chat.busy());
        assert!(!turn.voice_pending());
    }
    assert_eq!(state.activity(), openanimates::Activity::Idle);
    assert!(state.context().contains("lift_stopped"));
    assert!(!state.context().contains("dance_stopped"));
    assert!(openanimates::resolve_action("Я вчера рассказывала про кимоно").is_none());
}

#[test]
fn appearance_conversation_allows_one_optional_comment_and_suppresses_rapid_changes() {
    let srv = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let mut chat = Chat::default();
    chat.endpoint = format!("http://{}/chat", srv.local_addr().unwrap());
    let server = std::thread::spawn(move || {
        for (n, answer) in ["Вижу узор на рукаве.", "", "Цвет напоминает янтарь."]
            .into_iter()
            .enumerate()
        {
            let (mut peer, _) = srv.accept().unwrap();
            let (_, q) = request(&peer);
            let messages = q["messages"].as_array().unwrap();
            if n > 0 {
                assert!(messages
                    .iter()
                    .any(|m| m["content"] == "Вижу узор на рукаве."));
                assert!(messages[0]["content"]
                    .as_str()
                    .unwrap()
                    .contains("Wardrobe changes in 15s: 1"));
            }
            if n == 1 {
                assert!(messages[0]["content"]
                    .as_str()
                    .unwrap()
                    .contains("wear outfit_04"));
                assert!(messages.last().unwrap()["content"]
                    .as_str()
                    .unwrap()
                    .contains("промолчать"));
            }
            if n == 2 {
                assert!(messages[0]["content"]
                    .as_str()
                    .unwrap()
                    .contains("outfit=outfit_03"));
            }
            response(&mut peer, "application/json", complete(answer).as_bytes());
        }
    });
    let mut state = Companion::default();
    assert!(chat
        .handle_phrase(&mut state, "Как тебе этот наряд?")
        .unwrap());
    chat.wait().unwrap();
    state.wear(openanimates::Outfit::Kimono);
    assert!(!chat.notify_events(&state).unwrap());
    state.advance(850);
    assert!(chat.notify_events(&state).unwrap());
    assert_eq!(chat.wait().unwrap(), "");
    assert_eq!(chat.history.len(), 2);
    assert!(!chat.notify_events(&state).unwrap());
    state.advance(16_000);
    assert!(chat
        .handle_phrase(&mut state, "Надень белый топ и скажи, как тебе этот образ?")
        .unwrap());
    assert_eq!(state.outfit, openanimates::Outfit::Top);
    chat.wait().unwrap();
    state.wear(openanimates::Outfit::Kimono);
    state.wear(openanimates::Outfit::Gothic);
    state.advance(1500);
    assert!(!chat.notify_events(&state).unwrap());
    state.advance(16_000);
    assert!(!chat.notify_events(&state).unwrap());
    server.join().unwrap();
}
