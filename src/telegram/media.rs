use openanimates::{ui::VideoAvatar, voice::Wav, Companion};
use std::path::Path;
use std::process::Stdio;
use tokio::io::AsyncWriteExt;

fn encoder() -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new("ffmpeg");
    cmd.kill_on_drop(true)
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-threads",
            "1",
        ])
        .stderr(Stdio::null());
    cmd
}

async fn convert(mut cmd: tokio::process::Command) -> Result<(), String> {
    let mut child = cmd.spawn().map_err(|_| "Не удалось запустить FFmpeg")?;
    let status = tokio::time::timeout(std::time::Duration::from_secs(90), child.wait())
        .await
        .map_err(|_| "FFmpeg: время ожидания истекло")?
        .map_err(|_| "FFmpeg завершился с ошибкой")?;
    if !status.success() {
        return Err(format!("FFmpeg: {status}"));
    }
    Ok(())
}

pub async fn decode_voice(ogg: &[u8]) -> Result<Vec<u8>, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let source = dir.path().join("voice.ogg");
    let raw = dir.path().join("speech.s16le");
    std::fs::write(&source, ogg).map_err(|e| e.to_string())?;
    let mut cmd = encoder();
    cmd.args(["-protocol_whitelist", "file", "-f", "ogg", "-i"])
        .arg(source)
        .args(["-t", "60", "-vn", "-ac", "1", "-ar", "16000", "-f", "s16le"])
        .arg(&raw);
    convert(cmd).await?;
    let pcm = std::fs::read(raw).map_err(|e| e.to_string())?;
    let samples = pcm
        .chunks_exact(2)
        .map(|v| i16::from_le_bytes([v[0], v[1]]))
        .collect::<Vec<_>>();
    Wav::encode_mono(16000, &samples)
}

pub async fn encode_voice(wav: &[u8]) -> Result<Vec<u8>, String> {
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let source = dir.path().join("speech.wav");
    let out = dir.path().join("voice.ogg");
    std::fs::write(&source, wav).map_err(|e| e.to_string())?;
    let mut cmd = encoder();
    cmd.args(["-f", "wav", "-i"])
        .arg(source)
        .args(["-vn", "-c:a", "libopus", "-b:a", "32k", "-f", "ogg"])
        .arg(&out);
    convert(cmd).await?;
    std::fs::read(out).map_err(|e| e.to_string())
}

pub async fn circle(mut state: Companion, wav: Option<&[u8]>) -> Result<Vec<u8>, String> {
    const SIDE: u16 = 512;
    const FPS: u32 = 30;
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let source = dir.path().join("speech.wav");
    let out = dir.path().join("circle.mp4");
    let (seconds, track) = if let Some(bytes) = wav {
        let parsed = Wav::parse(bytes)?;
        let duration = parsed.samples.len() as f64 / parsed.channels as f64 / parsed.rate as f64;
        if duration > 59. {
            return Err("Ответ длиннее максимальной длительности кружка".into());
        }
        std::fs::write(&source, bytes).map_err(|e| e.to_string())?;
        (
            duration,
            Some(openanimates::ui::SpeechTrack::analyze(&parsed)),
        )
    } else {
        (2.0, None)
    };
    let profile = std::env::var_os("OPENANIMATES_TELEGRAM_PROFILE").map(std::path::PathBuf::from);
    let mut avatar = VideoAvatar::open(profile.as_deref(), &state)?;
    let mut cmd = encoder();
    cmd.args([
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgb24",
        "-s",
        &format!("{SIDE}x{SIDE}"),
        "-r",
        &FPS.to_string(),
        "-i",
        "pipe:0",
    ]);
    if wav.is_some() {
        cmd.args(["-f", "wav", "-i"])
            .arg(&source)
            .args(["-c:a", "aac", "-b:a", "64k"]);
    }
    cmd.args([
        "-c:v",
        "libx264",
        "-threads",
        "1",
        "-preset",
        "ultrafast",
        "-pix_fmt",
        "yuv420p",
        "-movflags",
        "+faststart",
    ])
    .arg(&out)
    .stdin(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|_| "Не удалось запустить видеокодек FFmpeg")?;
    let mut input = child.stdin.take().ok_or("Нет stdin FFmpeg")?;
    let result = tokio::time::timeout(std::time::Duration::from_secs(180), async {
        for index in 0..(seconds * FPS as f64).ceil() as u64 {
            let speech = track
                .as_ref()
                .map_or_else(Default::default, |t| t.at(index as f64 / f64::from(FPS)));
            let frame = avatar.speaking_rgb(&state, SIDE, speech);
            input
                .write_all(&frame)
                .await
                .map_err(|_| "Видеокодек не принял кадр")?;
            state.advance((index + 1) * 1000 / u64::from(FPS) - index * 1000 / u64::from(FPS));
        }
        drop(input);
        child
            .wait()
            .await
            .map_err(|_| "FFmpeg завершился с ошибкой")
    })
    .await
    .map_err(|_| "Время рендера истекло")??;
    if !result.success() {
        return Err(format!("FFmpeg: {result}"));
    }
    std::fs::read(out).map_err(|e| e.to_string())
}

pub fn safe_file_path(path: &str) -> bool {
    !path.is_empty()
        && !path.contains(['\\', ':', '%', '?', '#'])
        && Path::new(path)
            .components()
            .all(|p| matches!(p, std::path::Component::Normal(_)))
}
