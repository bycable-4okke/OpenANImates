#![cfg(feature = "chat")]
use openanimates::voice::{Settings, Wav};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::process::Command;
use std::time::Duration;

fn receive(stream: &TcpStream) -> (String, Vec<u8>) {
    stream
        .set_read_timeout(Some(Duration::from_secs(4)))
        .unwrap();
    let mut reader = BufReader::new(stream);
    let mut headers = String::new();
    loop {
        let mut line = String::new();
        assert!(reader.read_line(&mut line).unwrap() > 0);
        if line == "\r\n" {
            break;
        }
        headers.push_str(&line);
    }
    let length = headers
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            k.eq_ignore_ascii_case("content-length")
                .then(|| v.trim().parse::<usize>().unwrap())
        })
        .unwrap();
    let mut body = vec![0; length];
    reader.read_exact(&mut body).unwrap();
    (headers, body)
}
fn reply(stream: &mut TcpStream, kind: &str, bytes: &[u8]) {
    write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",bytes.len()).unwrap();
    stream.write_all(bytes).unwrap();
}

#[test]
fn cli_voice_sends_recorded_bytes_and_saves_provider_wav() {
    let wav = Wav::encode_mono(16000, &[-324, 23, 1100, -200, 0]).unwrap();
    let provider = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = provider.local_addr().unwrap();
    let data = wav.clone();
    let server = std::thread::spawn(move || {
        let (mut stt, _) = provider.accept().unwrap();
        let (headers, body) = receive(&stt);
        assert!(headers.starts_with("POST /stt HTTP/1.1"));
        assert!(headers.contains("multipart/form-data"));
        assert!(headers.contains("Bearer mock-stt"));
        assert!(!headers.contains("mock-tts"));
        assert!(body.windows(data.len()).any(|b| b == data));
        assert!(String::from_utf8_lossy(&body).contains("recognizer"));
        let multipart = String::from_utf8_lossy(&body);
        assert!(multipart.contains("name=\"prompt\""));
        assert!(multipart.contains("киноварь, шарф"));
        assert!(String::from_utf8_lossy(&body).contains("filename=\"capture.wav\""));
        reply(
            &mut stt,
            "application/json",
            r#"{"text":"Слышно"}"#.as_bytes(),
        );
        let (mut tts, _) = provider.accept().unwrap();
        let (headers, body) = receive(&tts);
        assert!(headers.starts_with("POST /tts HTTP/1.1"));
        assert!(headers.contains("Bearer mock-tts"));
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&body).unwrap(),
            serde_json::json!({"model":"speaker","voice":"test","input":"Слышу","response_format":"wav"})
        );
        reply(&mut tts, "audio/wav", &data);
    });
    let dir = std::env::temp_dir().join(format!("openanimates-voice-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let input = dir.join("test.wav");
    let output = dir.join("reply.wav");
    std::fs::write(&input, &wav).unwrap();
    let cli = env!("CARGO_BIN_EXE_openanimates");
    let stt = Command::new(cli)
        .arg("transcribe")
        .arg(&input)
        .env("OPENANIMATES_STT_URL", format!("http://{addr}/stt"))
        .env("OPENANIMATES_STT_KEY", "mock-stt")
        .env("OPENANIMATES_STT_MODEL", "recognizer")
        .env("OPENANIMATES_STT_PROMPT", "киноварь, шарф")
        .output()
        .unwrap();
    assert!(stt.status.success(), "{:?}", stt.stderr);
    assert_eq!(String::from_utf8(stt.stdout).unwrap().trim(), "Слышно");
    let tts = Command::new(cli)
        .arg("synthesize")
        .arg(&output)
        .arg("Слышу")
        .env("OPENANIMATES_TTS_URL", format!("http://{addr}/tts"))
        .env("OPENANIMATES_TTS_KEY", "mock-tts")
        .env("OPENANIMATES_TTS_MODEL", "speaker")
        .env("OPENANIMATES_TTS_VOICE", "test")
        .output()
        .unwrap();
    assert!(tts.status.success(), "{:?}", tts.stderr);
    assert_eq!(std::fs::read(output).unwrap(), wav);
    server.join().unwrap();
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn dropping_voice_job_cancels_an_inflight_request() {
    let provider = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let mut cfg = Settings::default();
    cfg.tts_url = format!("http://{}/speech", provider.local_addr().unwrap());
    let job = cfg.synthesize("cancel").unwrap();
    let (mut peer, _) = provider.accept().unwrap();
    let _ = receive(&peer);
    drop(job);
    let mut b = [0];
    match peer.read(&mut b) {
        Ok(n) => assert_eq!(n, 0),
        Err(e) => assert!(
            matches!(
                e.kind(),
                std::io::ErrorKind::ConnectionReset | std::io::ErrorKind::ConnectionAborted
            ),
            "{e}"
        ),
    }
}

#[test]
fn rejects_invalid_wavs_before_transcribing() {
    assert!(Wav::parse(b"hello").is_err());
    let mut wav = Wav::encode_mono(16000, &[0, 100]).unwrap();
    assert_eq!(Wav::parse(&wav).unwrap().samples, [0, 100]);
    wav.pop();
    assert!(Wav::parse(&wav).is_err());
}
