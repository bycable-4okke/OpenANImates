#![cfg(feature = "chat")]
use openanimates::chat::Chat;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;

#[test]
fn local_provider_checks_request_and_returns_unicode_history() {
    let server = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let addr = server.local_addr().unwrap();
    let thread = std::thread::spawn(move || {
        for n in 0..2 {
            let (mut stream, _) = server.accept().unwrap();
            let mut input = BufReader::new(&stream);
            let mut line = String::new();
            input.read_line(&mut line).unwrap();
            assert_eq!(line, "POST /v1/chat/completions HTTP/1.1\r\n");
            let mut length = None;
            loop {
                line.clear();
                input.read_line(&mut line).unwrap();
                if line == "\r\n" {
                    break;
                }
                if let Some((name, value)) = line.split_once(':') {
                    if name.eq_ignore_ascii_case("content-length") {
                        length = Some(value.trim().parse::<usize>().unwrap());
                    }
                }
            }
            let mut payload = vec![0; length.unwrap()];
            input.read_exact(&mut payload).unwrap();
            let request: Value = serde_json::from_slice(&payload).unwrap();
            assert_eq!(request["model"], ["первый", "второй"][n]);
            let messages = request["messages"].as_array().unwrap();
            assert_eq!(messages.len(), 2 * n + 1);
            assert_eq!(messages.last().unwrap()["content"], ["Привет", "Ещё"][n]);
            if n == 1 {
                assert_eq!(messages[1]["content"], "Локальный ответ");
            }
            let reply =
                json!({"choices":[{"message":{"role":"assistant","content":"Локальный ответ"}}]})
                    .to_string();
            write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",reply.len(),reply).unwrap();
        }
    });
    let mut chat = Chat::default();
    chat.endpoint = format!("http://{addr}/v1/chat/completions");
    for (model, question) in [("первый", "Привет"), ("второй", "Ещё")] {
        chat.ask("http", model, question).unwrap();
        assert_eq!(chat.wait().unwrap(), "Локальный ответ");
    }
    thread.join().unwrap();
    assert_eq!(chat.history.len(), 4);
}

#[test]
fn invalid_remote_urls_and_unknown_adapters_preserve_history() {
    let mut chat = Chat::default();
    chat.endpoint = "http://example.invalid/path".into();
    assert!(chat.ask("http", "x", "hello").is_err());
    assert!(chat.ask("other", "x", "hello").is_err());
    assert!(chat.ask("stdio", "x", "hello").is_err());
    assert!(!chat.busy());
    assert!(chat.history.is_empty());
}

#[cfg(unix)]
#[test]
fn external_json_lines_and_cancellation() {
    use std::os::unix::fs::PermissionsExt;
    let path = std::env::temp_dir().join(format!("openanimates-echo-{}", std::process::id()));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .unwrap();
    file.write_all(r#"#!/bin/sh
IFS= read -r request || exit 2
case "$request" in
  *"slow"*) exec sleep 10 ;;
  *'"model":"fragments"'*) printf '%s\n' '{"choices":[{"delta":{"content":"Белая "}}]}' '{"choices":[{"delta":{"content":"башня."},"finish_reason":"stop"}]}' ;;
  *'"model":"echo"'*) printf '%s\n' '{"choices":[{"message":{"role":"assistant","content":"echo"}}]}' ;;
  *) exit 3 ;;
esac
"#.as_bytes()).unwrap();
    file.set_permissions(std::fs::Permissions::from_mode(0o700))
        .unwrap();
    drop(file);
    let mut chat = Chat::default();
    chat.executable = path.to_str().unwrap().into();
    chat.ask("stdio", "echo", "Проверка").unwrap();
    assert_eq!(chat.wait().unwrap(), "echo");
    chat.ask("stdio", "echo", "slow").unwrap();
    assert!(chat.cancel());
    assert!(!chat.busy());
    assert_eq!(chat.history.len(), 2);
    chat.ask("stdio", "fragments", "Проверка потока").unwrap();
    assert_eq!(chat.wait().unwrap(), "Белая башня.");
    assert_eq!(chat.history.len(), 4);
    chat.ask("stdio", "bad", "check error").unwrap();
    assert!(chat.wait().is_err());
    assert_eq!(chat.history.len(), 4);
    std::fs::remove_file(path).unwrap();
}
