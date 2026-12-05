use base64::Engine;
use serde_json::{json, Value};
use std::{process::Stdio, time::Duration};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::Command,
    time::timeout,
};

pub fn requested(question: &str) -> bool {
    let text = question.trim().to_lowercase();
    let text = text.strip_prefix("ани,").map_or(text.as_str(), str::trim_start);
    ["/экран", "посмотри на экран", "посмотри на мой экран", "что у меня на экране", "что на моём экране"]
        .iter().any(|prefix| text.strip_prefix(*prefix).is_some_and(|tail| {
            tail.is_empty() || tail.starts_with(|c: char| c.is_whitespace() || ".,!?".contains(c))
        }))
}

async fn output(program: &str, args: &[&str], limit: usize) -> Result<Vec<u8>, String> {
    let mut child = Command::new(program).args(args)
        .env_remove("OPENANIMATES_API_KEY").env_remove("OPENANIMATES_DSH_API_KEY")
        .env_remove("OPENANIMATES_TELEGRAM_TOKEN")
        .env_remove("OPENANIMATES_STT_KEY").env_remove("OPENANIMATES_TTS_KEY")
        .kill_on_drop(true).stdin(Stdio::null()).stdout(Stdio::piped())
        .stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
    let mut bytes = Vec::new();
    child.stdout.take().ok_or("Нет потока захвата")?.take((limit + 1) as u64)
        .read_to_end(&mut bytes).await.map_err(|e| e.to_string())?;
    if bytes.len() > limit || !child.wait().await.map_err(|e| e.to_string())?.success() {
        return Err("Захват экрана завершился ошибкой".into());
    }
    Ok(bytes)
}

async fn wayland(display: &str) -> Result<Vec<u8>, String> {
    if display.contains('/') {
        return Err("Некорректное имя дисплея".into());
    }
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").ok_or("Нет каталога сеанса")?;
    let socket = std::path::PathBuf::from(runtime).join(format!("shojiwm-{display}.sock"));
    let mut stream = tokio::net::UnixStream::connect(socket).await.map_err(|e| e.to_string())?;
    stream.write_all(b"{\"id\":1,\"method\":\"workspaces.get\"}\n").await.map_err(|e| e.to_string())?;
    let mut stream = BufReader::new(stream);
    for _ in 0..32 {
        let mut line = Vec::new();
        (&mut stream).take(65_537).read_until(b'\n', &mut line).await.map_err(|e| e.to_string())?;
        if line.last() != Some(&b'\n') || line.len() > 65_536 {
            break;
        }
        let reply: Value = serde_json::from_slice(&line).map_err(|e| e.to_string())?;
        if reply["id"] != 1 { continue; }
        let monitor = reply["result"]["currentMonitor"].as_str()
            .filter(|s| !s.is_empty() && s.len() <= 128 && !s.starts_with('-')
                && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.:-".contains(&b)))
            .ok_or("Нет активного монитора")?;
        return output("grim", &["-c", "-o", monitor, "-s", "1", "-t", "jpeg", "-q", "88", "-"], 16 * 1024 * 1024).await;
    }
    Err("Монитор Wayland недоступен".into())
}

async fn x11() -> Result<Vec<u8>, String> {
    let display = std::env::var("DISPLAY").map_err(|_| "Нет дисплея X11")?;
    let monitors = output("xrandr", &["--listactivemonitors"], 16 * 1024).await?;
    let monitors = std::str::from_utf8(&monitors).map_err(|e| e.to_string())?;
    let geometry = monitors.lines().skip(1).filter_map(|row| {
        let mut parts = row.split_whitespace().skip(1);
        let flags = parts.next()?;
        let geometry = parts.next()?;
        Some((flags.contains('*'), geometry))
    }).max_by_key(|(primary, _)| *primary).ok_or("Нет активного монитора")?.1;
    let (w, rest) = geometry.split_once('/').ok_or("Нет ширины монитора")?;
    let (_, rest) = rest.split_once('x').ok_or("Нет размеров монитора")?;
    let (h, rest) = rest.split_once('/').ok_or("Нет высоты монитора")?;
    let i = rest.find(['+', '-']).ok_or("Нет координат монитора")?;
    let position = &rest[i..];
    let j = position[1..].find(['+', '-']).ok_or("Нет координаты Y")? + 1;
    let x = position[..j].parse::<i32>().map_err(|_| "Неверная координата X")?;
    let y = position[j..].parse::<i32>().map_err(|_| "Неверная координата Y")?;
    let w = w.parse::<u32>().map_err(|_| "Неверная ширина монитора")?;
    let h = h.parse::<u32>().map_err(|_| "Неверная высота монитора")?;
    if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 64_000_000 {
        return Err("Некорректные размеры монитора".into());
    }
    output("ffmpeg", &["-nostdin", "-loglevel", "error", "-f", "x11grab", "-draw_mouse", "1",
        "-video_size", &format!("{w}x{h}"), "-i", &format!("{display}+{x},{y}"),
        "-frames:v", "1", "-threads", "1", "-f", "image2pipe", "-vcodec", "mjpeg", "pipe:1"], 16 * 1024 * 1024).await
}

pub async fn capture() -> Result<Value, String> {
    let bytes = timeout(Duration::from_secs(5), async {
        if let Ok(display) = std::env::var("WAYLAND_DISPLAY") {
            wayland(&display).await
        } else {
            x11().await
        }
    }).await.map_err(|_| "Истекло время захвата")??;
    tokio::task::spawn_blocking(move || {
        let mut reader = image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Jpeg);
        let mut limits = image::Limits::default();
        limits.max_image_width = Some(16_384);
        limits.max_image_height = Some(16_384);
        limits.max_alloc = Some(256 * 1024 * 1024);
        reader.limits(limits);
        let image = reader.decode().map_err(|e| e.to_string())?.thumbnail(1920, 1920).to_rgb8();
        for quality in [85, 68, 50] {
            let mut jpeg = Vec::new();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, quality)
                .encode_image(&image).map_err(|e| e.to_string())?;
            if jpeg.len() <= 600 * 1024 {
                return Ok(json!({"type":"image","mimeType":"image/jpeg","name":"monitor.jpg",
                    "data":base64::engine::general_purpose::STANDARD.encode(jpeg)}));
            }
        }
        Err("Снимок превышает лимит DSH".into())
    }).await.map_err(|e| e.to_string())?
}
