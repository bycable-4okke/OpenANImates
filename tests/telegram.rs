#![cfg(feature = "desktop")]
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Command;
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Duration;

fn incoming(s: &TcpStream) -> (String, Vec<u8>) {
    let mut read = BufReader::new(s);
    let mut line = String::new();
    read.read_line(&mut line).unwrap();
    let path = line.split_whitespace().nth(1).unwrap().to_owned();
    let mut len = 0;
    loop {
        line.clear();
        assert!(read.read_line(&mut line).unwrap() > 0);
        if line == "\r\n" {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            if k.eq_ignore_ascii_case("content-length") {
                len = v.trim().parse().unwrap();
            }
        }
    }
    let mut body = vec![0; len];
    read.read_exact(&mut body).unwrap();
    (path, body)
}
fn run_bot(
    dir: &std::path::Path,
    mock: impl FnMut(&str, &[u8]) -> Vec<u8> + Send + 'static,
) -> std::process::Output {
    run_with_profile(dir, json!({"wardrobe":"ani","harness":"http"}), "101", mock)
}
fn run_with_profile(
    dir: &std::path::Path,
    profile: Value,
    allowed: &str,
    mut mock: impl FnMut(&str, &[u8]) -> Vec<u8> + Send + 'static,
) -> std::process::Output {
    let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = server.local_addr().unwrap();
    server.set_nonblocking(true).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let done = stop.clone();
    let thread = std::thread::spawn(move || {
        while !done.load(Ordering::Acquire) {
            match server.accept() {
                Ok((mut s, _)) => {
                    let (path, body) = incoming(&s);
                    let reply = mock(&path, &body);
                    write!(
                        s,
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        reply.len()
                    )
                    .unwrap();
                    s.write_all(&reply).unwrap();
                }
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(Duration::from_millis(2))
                }
                Err(e) => panic!("{e}"),
            }
        }
    });
    let url = format!("http://{addr}");
    // Each test owns its portable profile, independently of any installed avatar.
    let bot = dir.join(format!(
        "openanimates-telegram{}",
        std::env::consts::EXE_SUFFIX
    ));
    std::fs::copy(env!("CARGO_BIN_EXE_openanimates-telegram"), &bot).unwrap();
    if profile["dsh"]["custom_memory_mcp"] == true {
        std::fs::copy(
            env!("CARGO_BIN_EXE_openanimates"),
            dir.join(format!("openanimates{}", std::env::consts::EXE_SUFFIX)),
        )
        .unwrap();
    }
    std::fs::write(
        dir.join("openanimates-profile.json"),
        serde_json::to_vec(&profile).unwrap(),
    )
    .unwrap();
    let out = Command::new(bot)
        .arg("--once")
        .env("OPENANIMATES_TELEGRAM_TOKEN", "fake-token")
        .env("OPENANIMATES_TELEGRAM_ALLOWED", allowed)
        .env("OPENANIMATES_TELEGRAM_BASE", &url)
        .env("OPENANIMATES_TELEGRAM_STATE", dir.join("state.json"))
        .env_remove("OPENANIMATES_TELEGRAM_PROFILE")
        .env("OPENANIMATES_CHAT_URL", format!("{url}/chat"))
        .env_remove("OPENANIMATES_CHAT_HARNESS")
        .env_remove("OPENANIMATES_CHAT_MODEL")
        .env_remove("OPENANIMATES_DSH_PROGRAM")
        .env_remove("OPENANIMATES_DSH_PROVIDER")
        .env_remove("OPENANIMATES_DSH_ARGS")
        .env("OPENANIMATES_STT_URL", format!("{url}/stt"))
        .env("OPENANIMATES_TTS_URL", format!("{url}/tts"))
        .env_remove("OPENANIMATES_API_KEY")
        .env_remove("OPENANIMATES_STT_KEY")
        .env_remove("OPENANIMATES_TTS_KEY")
        .output()
        .unwrap();
    stop.store(true, Ordering::Release);
    thread.join().unwrap();
    out
}
fn msg(n: i64, id: i64, text: &str) -> Value {
    json!({"update_id":n,"message":{"from":{"id":id},"chat":{"id":id,"type":"private"},"text":text}})
}
fn api(v: Value) -> Vec<u8> {
    json!({"ok":true,"result":v}).to_string().into_bytes()
}
fn json_body(b: &[u8]) -> Value {
    serde_json::from_slice(b).unwrap()
}

#[cfg(unix)]
#[test]
fn dsh_resumes_each_authorized_account_in_its_own_session() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let cfg = json!({"harness":"dsh","model":"test-model","dsh":{"program":"python3","provider":"test",
        "args":[concat!(env!("CARGO_MANIFEST_DIR"),"/tests/fixtures/dsh_peer.py"),dir,"ok","arg with spaces ; $()"]}});
    for (n, users) in [(0, [101, 102]), (3, [102, 101])] {
        let out = run_with_profile(dir, cfg.clone(), "101,102", move |path, body| match path {
            "/botfake-token/getUpdates" => api(json!([
                msg(n + 1, 999, "За пределами списка"),
                msg(n + 2, users[0], "Облака"),
                msg(n + 3, users[1], "Ветер")
            ])),
            "/botfake-token/sendMessage" => {
                let value = json_body(body);
                assert!(users.contains(&value["chat_id"].as_i64().unwrap()));
                assert_eq!(value["text"], "Сосна.");
                api(json!({}))
            }
            _ => panic!("unexpected request {path}"),
        });
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
    let text = std::fs::read_to_string(dir.join("prompt")).unwrap();
    let prompts = text
        .lines()
        .map(|s| serde_json::from_str::<Value>(s).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(prompts.len(), 4);
    assert_ne!(prompts[0]["sessionId"], prompts[1]["sessionId"]);
    assert_eq!(prompts[0]["sessionId"], prompts[3]["sessionId"]);
    assert_eq!(prompts[1]["sessionId"], prompts[2]["sessionId"]);
}

#[test]
fn shared_notes_only_for_enabled_owner_accounts_across_gateway_restarts() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let profile = json!({"memory":{"enabled":true,"desktop":true,"telegram_ids":[101],"repo":dir.join("private-memory")}});
    let observed = Arc::new(std::sync::Mutex::new(Vec::<Value>::new()));
    for (seq, id, text) in [
        (1, 101, "Запомни: Синий флаг у мельницы"),
        (2, 102, "Вспомни мельниц"),
        (3, 101, "Вспомни мельниц"),
    ] {
        let observed = observed.clone();
        let out = run_with_profile(
            dir,
            profile.clone(),
            "101,102",
            move |path, body| match path {
                "/botfake-token/getUpdates" => api(json!([msg(seq, id, text)])),
                "/botfake-token/sendMessage" => {
                    observed.lock().unwrap().push(json_body(body));
                    api(json!({}))
                }
                _ => panic!("unexpected provider call {path}"),
            },
        );
        assert_eq!(out.status.success(), id == 101);
    }
    let replies = observed.lock().unwrap();
    assert!(replies[0]["text"]
        .as_str()
        .unwrap()
        .starts_with("Записано."));
    let denied = replies[1]["text"].as_str().unwrap();
    assert!(denied.contains("выключена") && !denied.contains("Синий"));
    assert!(replies[2]["text"]
        .as_str()
        .unwrap()
        .contains("Синий флаг у мельницы"));
    let profile = dir.join("openanimates-profile.json");
    let id = replies[0]["text"]
        .as_str()
        .unwrap()
        .split_whitespace()
        .last()
        .unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_openanimates"))
        .arg("memory")
        .arg(profile)
        .arg(json!({"op":"read","id":id}).to_string())
        .output()
        .unwrap();
    assert!(out.status.success());
    let source = json_body(&out.stdout);
    assert_eq!(source["meta"]["channel"], "telegram-101");
    assert_eq!(source["body"], "Синий флаг у мельницы");
}

#[cfg(unix)]
#[test]
fn telegram_model_tools_use_the_gateway_sibling_and_actual_private_chat() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let profile = json!({"harness":"dsh","model":"test","dsh":{"program":"python3","custom_memory_mcp":true,
        "args":[concat!(env!("CARGO_MANIFEST_DIR"),"/tests/fixtures/memory_dsh.py"),"--telegram-fixture",dir.join("trace")]},
        "memory":{"enabled":true,"desktop":true,"telegram_ids":[101],"repo":dir.join("notes")}});
    let out = run_with_profile(dir, profile, "101", |path, body| match path {
        "/botfake-token/getUpdates" => api(json!([msg(1, 101, "Мой белый маяк у моря.")])),
        "/botfake-token/sendMessage" => {
            assert_eq!(json_body(body)["text"], "Ответ тестового процесса.");
            api(json!({}))
        }
        _ => panic!("unexpected request {path}"),
    });
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let entry = std::fs::read_dir(dir.join("notes"))
        .unwrap()
        .flatten()
        .find(|e| e.file_name().to_string_lossy().starts_with("raw-"))
        .unwrap();
    let doc = std::fs::read_to_string(entry.path()).unwrap();
    assert!(doc.contains("telegram-101") && doc.contains("session_id"));
}

#[test]
fn telegram_filters_before_provider_and_deduplicates_across_restarts() {
    let dir = tempfile::tempdir().unwrap();
    let replies = Arc::new(std::sync::Mutex::new(Vec::new()));
    let sent = replies.clone();
    let mut unknown = msg(1, 555, "forbidden");
    unknown["message"]["voice"] = json!({"file_id":"forbidden"});
    unknown["message"].as_object_mut().unwrap().remove("text");
    let mut group = msg(2, 101, "group");
    group["message"]["chat"]["type"] = "group".into();
    let updates = json!([
        unknown,
        group,
        msg(3, 101, "/outfit"),
        msg(4, 101, "/outfit 04"),
        msg(5, 101, "/hair pink"),
        msg(5, 101, "duplicate"),
        msg(6, 101, "/hair"),
        msg(7, 101, "Как я выгляжу?")
    ]);
    let repeat = updates.clone();
    let out = run_bot(dir.path(), move |path, body| match path {
        "/botfake-token/getUpdates" => api(updates.clone()),
        "/botfake-token/sendMessage" => {
            let m = json_body(body);
            assert_eq!(m["chat_id"], 101);
            sent.lock()
                .unwrap()
                .push(m["text"].as_str().unwrap().to_string());
            api(json!({}))
        }
        "/chat" => {
            let m = json_body(body);
            assert_eq!(m["messages"][1]["content"], "Как я выгляжу?");
            let context = m["messages"][0]["content"].as_str().unwrap();
            assert!(context.contains("outfit_04") && context.contains("pink"));
            json!({"choices":[{"message":{"role":"assistant","content":"Кимоно"}}]})
                .to_string()
                .into_bytes()
        }
        _ => panic!("unexpected request {path}"),
    });
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let r = replies.lock().unwrap();
    assert_eq!(r.len(), 5);
    assert!(r[0].contains("Готическое"));
    assert!(r[3].contains("розовый"));
    assert_eq!(r[4], "Кимоно");
    drop(r);
    let out = run_bot(dir.path(), move |path, body| {
        assert_eq!(path, "/botfake-token/getUpdates");
        assert_eq!(json_body(body)["offset"], 8);
        api(repeat.clone())
    });
    assert!(out.status.success());
}

#[test]
fn telegram_combined_outfit_question_applies_before_one_text_reply() {
    let dir = tempfile::tempdir().unwrap();
    let sent = Arc::new(std::sync::Mutex::new(Vec::new()));
    let got = sent.clone();
    let out = run_bot(dir.path(), move |path, body| match path {
        "/botfake-token/getUpdates" => api(json!([
            msg(1, 101, "Надень кимоно и скажи, как тебе новый образ?"),
            msg(2, 101, "/outfit")
        ])),
        "/chat" => {
            let m = json_body(body);
            assert!(m["messages"][0]["content"]
                .as_str()
                .unwrap()
                .contains("wear outfit_04"));
            json!({"choices":[{"message":{"role":"assistant","content":"Мне нравится узор."}}]})
                .to_string()
                .into_bytes()
        }
        "/botfake-token/sendMessage" => {
            got.lock()
                .unwrap()
                .push(json_body(body)["text"].as_str().unwrap().to_owned());
            api(json!({}))
        }
        _ => panic!("unexpected request {path}"),
    });
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let got = sent.lock().unwrap();
    assert_eq!(got.len(), 2);
    assert_eq!(got[0], "Мне нравится узор.");
    assert!(got[1].contains("Сейчас: outfit_04"));
}
fn file_part(body: &[u8], magic: &[u8]) -> Vec<u8> {
    let i = body.windows(magic.len()).position(|w| w == magic).unwrap();
    let end = body.windows(4).rposition(|w| w == b"\r\n--").unwrap();
    body[i..end].to_vec()
}

#[test]
#[ignore = "requires FFmpeg/ffprobe with H.264, AAC and Opus software codecs"]
fn telegram_media_uses_real_codecs_and_only_local_endpoints() {
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().to_owned();
    let wav = openanimates::voice::Wav::encode_mono(16000, &[200; 8000]).unwrap();
    std::fs::write(folder.join("voice.wav"), &wav).unwrap();
    let status = Command::new("ffmpeg")
        .args(["-v", "error", "-i"])
        .arg(folder.join("voice.wav"))
        .args(["-c:a", "libopus"])
        .arg(folder.join("input.ogg"))
        .status()
        .unwrap();
    assert!(status.success());
    let ogg = std::fs::read(folder.join("input.ogg")).unwrap();
    let mut voice = msg(2, 101, "");
    voice["message"].as_object_mut().unwrap().remove("text");
    voice["message"]["voice"] = json!({"file_id":"synthetic"});
    let updates = json!([
        msg(1, 101, "/circle"),
        voice,
        msg(3, 101, "/circle скажи привет"),
        msg(4, 101, "Надень кимоно и пришли кружок"),
        msg(
            5,
            101,
            "Надень белый топ и пришли мне кружок с приветствием"
        )
    ]);
    let mut clips = 0;
    let (mut conversations, mut syntheses) = (0, 0);
    let out = run_bot(dir.path(), move |path, body| match path {
        "/botfake-token/getUpdates" => api(updates.clone()),
        "/botfake-token/getFile" => {
            assert_eq!(json_body(body)["file_id"], "synthetic");
            api(json!({"file_path":"voice/test.ogg"}))
        }
        "/file/botfake-token/voice/test.ogg" => ogg.clone(),
        "/stt" => {
            assert!(body.windows(4).any(|w| w == b"RIFF"));
            br#"{"text":"hello"}"#.to_vec()
        }
        "/chat" => {
            conversations += 1;
            if conversations == 3 {
                assert!(String::from_utf8_lossy(body).contains("outfit_03"));
            }
            json!({"choices":[{"message":{"role":"assistant","content":"Привет"}}]})
                .to_string()
                .into_bytes()
        }
        "/tts" => {
            syntheses += 1;
            assert!(syntheses <= 3);
            wav.clone()
        }
        "/botfake-token/sendVoice" => {
            std::fs::write(folder.join("reply.ogg"), file_part(body, b"OggS")).unwrap();
            api(json!({}))
        }
        "/botfake-token/sendVideoNote" => {
            let i = body.windows(4).position(|w| w == b"ftyp").unwrap() - 4;
            let end = body.windows(4).rposition(|w| w == b"\r\n--").unwrap();
            std::fs::write(folder.join(format!("clip{clips}.mp4")), &body[i..end]).unwrap();
            clips += 1;
            api(json!({}))
        }
        _ => panic!("unexpected request {path}"),
    });
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    for (name, expected) in [
        ("reply.ogg", vec!["opus"]),
        ("clip0.mp4", vec!["h264"]),
        ("clip1.mp4", vec!["h264", "aac"]),
        ("clip2.mp4", vec!["h264"]),
        ("clip3.mp4", vec!["h264", "aac"]),
    ] {
        let probe = Command::new("ffprobe")
            .args(["-v", "error", "-show_streams", "-of", "json"])
            .arg(dir.path().join(name))
            .output()
            .unwrap();
        assert!(probe.status.success());
        let info = json_body(&probe.stdout);
        let streams = info["streams"].as_array().unwrap();
        let codecs: Vec<_> = streams
            .iter()
            .map(|s| s["codec_name"].as_str().unwrap())
            .collect();
        assert_eq!(codecs, expected);
        if name.ends_with(".mp4") {
            assert_eq!(streams[0]["width"], 512);
            assert_eq!(streams[0]["height"], 512);
            assert_eq!(streams[0]["r_frame_rate"], "30/1");
        }
    }
}
