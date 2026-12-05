use crate::chat::endpoint;
use reqwest::multipart::{Form, Part};
use std::future::Future;
use std::io::Read;
use std::sync::mpsc;
use std::time::Duration;

pub const MAX_WAV: usize = 16 * 1024 * 1024;

pub struct Wav {
    pub rate: u32,
    pub channels: usize,
    pub samples: Vec<i16>,
}
impl Wav {
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        Self::parse_limited(bytes, MAX_WAV)
    }
    pub fn parse_limited(bytes: &[u8], limit: usize) -> Result<Self, String> {
        if bytes.len() > limit
            || bytes.len() < 12
            || &bytes[..4] != b"RIFF"
            || &bytes[8..12] != b"WAVE"
        {
            return Err("Нужен WAV RIFF PCM16 в пределах разрешённого размера".into());
        }
        let size = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
        if size != bytes.len() - 8 {
            return Err("Неполный RIFF".into());
        }
        let mut offset = 12;
        let (mut format, mut pcm) = (None, None);
        while let Some(header) = bytes.get(offset..offset + 8) {
            let n = u32::from_le_bytes(header[4..8].try_into().unwrap()) as usize;
            let start = offset + 8;
            let data = bytes
                .get(start..start.checked_add(n).ok_or("Размер блока WAV")?)
                .ok_or("Неполный блок WAV")?;
            match &header[..4] {
                b"fmt " if data.len() >= 16 => {
                    let u16at = |i| u16::from_le_bytes([data[i], data[i + 1]]);
                    let rate = u32::from_le_bytes(data[4..8].try_into().unwrap());
                    let channels = u16at(2);
                    if u16at(0) != 1
                        || u16at(14) != 16
                        || !(1..=2).contains(&channels)
                        || u16at(12) != channels * 2
                        || !(8000..=192000).contains(&rate)
                    {
                        return Err("Поддерживается PCM16 mono/stereo, 8–192 кГц".into());
                    }
                    format = Some((rate, channels as usize));
                }
                b"data" => pcm = Some(data),
                _ => {}
            }
            offset = start + n + (n % 2);
        }
        let (rate, channels) = format.ok_or("Нет формата WAV")?;
        let pcm = pcm.ok_or("Нет отсчётов WAV")?;
        if pcm.is_empty() || pcm.len() % (channels * 2) != 0 || offset != bytes.len() {
            return Err("Некорректные отсчёты WAV".into());
        }
        Ok(Self {
            rate,
            channels,
            samples: pcm
                .chunks_exact(2)
                .map(|s| i16::from_le_bytes([s[0], s[1]]))
                .collect(),
        })
    }
    pub fn encode_mono(rate: u32, samples: &[i16]) -> Result<Vec<u8>, String> {
        if samples.is_empty()
            || samples.len() > (MAX_WAV - 44) / 2
            || !(8000..=192000).contains(&rate)
        {
            return Err("Нет записи или превышен лимит WAV".into());
        }
        let n = samples.len() as u32 * 2;
        let mut v = Vec::with_capacity(n as usize + 44);
        v.extend(b"RIFF");
        v.extend((n + 36).to_le_bytes());
        v.extend(b"WAVEfmt ");
        v.extend(16u32.to_le_bytes());
        v.extend(1u16.to_le_bytes());
        v.extend(1u16.to_le_bytes());
        v.extend(rate.to_le_bytes());
        v.extend((rate * 2).to_le_bytes());
        v.extend(2u16.to_le_bytes());
        v.extend(16u16.to_le_bytes());
        v.extend(b"data");
        v.extend(n.to_le_bytes());
        for sample in samples {
            v.extend(sample.to_le_bytes());
        }
        Ok(v)
    }
    /// Convert any valid PCM16 mono/stereo WAV to mono 16 kHz PCM16 (required by local GigaAM).
    pub fn to_mono_16k(&self) -> Result<Vec<u8>, String> {
        const TARGET: u32 = 16_000;
        let mono: Vec<f32> = if self.channels == 1 {
            self.samples.iter().map(|&s| f32::from(s)).collect()
        } else {
            self.samples
                .chunks_exact(self.channels)
                .map(|frame| frame.iter().map(|&s| f32::from(s)).sum::<f32>() / self.channels as f32)
                .collect()
        };
        if self.rate == TARGET {
            let pcm: Vec<i16> = mono.into_iter().map(|s| s.clamp(-32768., 32767.).round() as i16).collect();
            return Self::encode_mono(TARGET, &pcm);
        }
        let step = self.rate as f64 / TARGET as f64;
        let out_len = ((mono.len() as f64 / step).floor() as usize).max(1);
        let mut out = Vec::with_capacity(out_len);
        for i in 0..out_len {
            let start = i as f64 * step;
            let end = (start + step).min(mono.len() as f64);
            let value = if step >= 1.0 {
                // Box-filter decimation avoids aliasing when downsampling 44.1/48 kHz mics to 16 kHz.
                let first = start.floor() as usize;
                let last = (end.ceil() as usize).min(mono.len());
                if first < last {
                    let sum: f32 = mono[first..last].iter().sum();
                    sum / (last - first) as f32
                } else {
                    mono[first.min(mono.len() - 1)]
                }
            } else {
                let idx = start.floor() as usize;
                let frac = (start - idx as f64) as f32;
                let a = mono[idx.min(mono.len() - 1)];
                let b = mono[(idx + 1).min(mono.len() - 1)];
                a + (b - a) * frac
            };
            out.push(value.clamp(-32768., 32767.).round() as i16);
        }
        Self::encode_mono(TARGET, &out)
    }
}

#[derive(Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SttEngine {
    #[default]
    Gigaam,
    Http,
}

#[derive(Clone, Copy, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TtsEngine {
    #[default]
    Http,
    Silero,
    Espeech,
}

#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Settings {
    pub speak_replies: bool,
    pub stt_engine: SttEngine,
    pub stt_prompt: String,
    pub stt_url: String,
    pub stt_model: String,
    pub tts_url: String,
    pub tts_model: String,
    pub voice: String,
    pub tts_engine: TtsEngine,
    pub silero_voice: String,
    pub espeech_voice: String,
}
impl Default for Settings {
    fn default() -> Self {
        let option = |name, default: &str| std::env::var(name).unwrap_or_else(|_| default.into());
        let custom_stt = std::env::var("OPENANIMATES_STT_URL").is_ok()
            || std::env::var("OPENANIMATES_STT_MODEL").is_ok();
        Self {
            speak_replies: true,
            stt_engine: if custom_stt { SttEngine::Http } else { SttEngine::Gigaam },
            stt_prompt: option("OPENANIMATES_STT_PROMPT", ""),
            stt_url: option(
                "OPENANIMATES_STT_URL",
                "http://127.0.0.1:8080/v1/audio/transcriptions",
            ),
            stt_model: option("OPENANIMATES_STT_MODEL", "whisper-1"),
            tts_url: option(
                "OPENANIMATES_TTS_URL",
                "http://127.0.0.1:8080/v1/audio/speech",
            ),
            tts_model: option("OPENANIMATES_TTS_MODEL", "tts-1"),
            voice: option("OPENANIMATES_TTS_VOICE", "alloy"),
            tts_engine: TtsEngine::Http,
            silero_voice: "baya".into(),
            espeech_voice: "masha".into(),
        }
    }
}

pub struct Job<T> {
    result: mpsc::Receiver<Result<T, String>>,
    _stop: tokio::sync::oneshot::Sender<()>,
}
impl<T: Send + 'static> Job<T> {
    pub(crate) fn start(
        future: impl Future<Output = Result<T, String>> + Send + 'static,
    ) -> Result<Self, String> {
        let (tx, result) = mpsc::channel();
        let (stop, cancelled) = tokio::sync::oneshot::channel();
        std::thread::Builder::new().name("companion-voice".into()).spawn(move||{
            let answer=tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|_|"Не удалось запустить запрос речи".to_string())
                .and_then(|rt|rt.block_on(async{tokio::select!{biased;_=cancelled=>Err("Запрос отменён".into()),
                    result=tokio::time::timeout(Duration::from_secs(90),future)=>result.unwrap_or_else(|_|Err("Истекло время ожидания речи".into()))}}));
            let _=tx.send(answer);
        }).map_err(|_|"Не удалось создать поток речи")?;
        Ok(Self {
            result,
            _stop: stop,
        })
    }
    pub fn poll(&self) -> Option<Result<T, String>> {
        match self.result.try_recv() {
            Ok(v) => Some(v),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Err("Поток речи закрыт".into())),
        }
    }
    pub fn wait(self) -> Result<T, String> {
        self.result.recv().map_err(|_| "Поток речи закрыт")?
    }
}

async fn post(builder: reqwest::RequestBuilder, key: Option<&str>, max: usize) -> Result<Vec<u8>, String> {
    let mut builder = builder;
    if let Some(token) = key.and_then(|key| std::env::var(key).ok()).filter(|token| !token.is_empty()) {
        builder = builder.bearer_auth(token);
    }
    let mut response = builder
        .send()
        .await
        .map_err(|_| "Голосовой провайдер недоступен")?;
    if !response.status().is_success() {
        return Err(format!(
            "Голосовой провайдер вернул HTTP {}",
            response.status().as_u16()
        ));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "Не удалось прочитать голосовой ответ")?
    {
        if chunk.len() > max - bytes.len() {
            return Err("Ответ провайдера слишком велик".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(|_| "Ошибка HTTP-клиента".into())
}

pub struct ResolvedStt {
    pub engine_label: &'static str,
    pub url: reqwest::Url,
    pub model: String,
    pub prompt: String,
    pub key: Option<&'static str>,
    pub resample_16k: bool,
}
impl ResolvedStt {
    pub fn fingerprint(&self) -> String {
        format!("{}|{}|{}", self.engine_label, self.url.as_str(), self.model)
    }
}

pub struct ResolvedTts {
    pub engine_label: &'static str,
    pub url: reqwest::Url,
    pub model: String,
    pub voice: String,
    pub key: Option<&'static str>,
}
impl ResolvedTts {
    pub fn fingerprint(&self) -> String {
        format!("{}|{}|{}|{}", self.engine_label, self.url.as_str(), self.model, self.voice)
    }
}

impl Settings {
    pub fn resolved_stt(&self) -> Result<ResolvedStt, String> {
        let (engine_label, raw_url, raw_model, key, resample_16k) = match self.stt_engine {
            SttEngine::Gigaam => (
                "GigaAM",
                "http://127.0.0.1:8765/v1/audio/transcriptions",
                "v3_e2e_rnnt",
                None,
                true,
            ),
            SttEngine::Http => (
                "HTTP(S)",
                self.stt_url.as_str(),
                self.stt_model.as_str(),
                Some("OPENANIMATES_STT_KEY"),
                false,
            ),
        };
        let url = endpoint(raw_url)?;
        let model = raw_model.trim().to_string();
        if model.is_empty() {
            return Err("Укажите модель STT".into());
        }
        Ok(ResolvedStt {
            engine_label,
            url,
            model,
            prompt: self.stt_prompt.trim().to_owned(),
            key,
            resample_16k,
        })
    }
    pub fn resolved_tts(&self) -> Result<ResolvedTts, String> {
        let (engine_label, raw_url, raw_model, raw_voice, key) = match self.tts_engine {
            TtsEngine::Http => (
                "HTTP(S)",
                self.tts_url.as_str(),
                self.tts_model.as_str(),
                self.voice.as_str(),
                Some("OPENANIMATES_TTS_KEY"),
            ),
            TtsEngine::Silero => (
                "Silero",
                "http://127.0.0.1:8765/v1/audio/speech",
                "v5_ru",
                self.silero_voice.as_str(),
                None,
            ),
            TtsEngine::Espeech => (
                "ESpeech",
                "http://127.0.0.1:8766/v1/audio/speech",
                "espeech",
                self.espeech_voice.as_str(),
                None,
            ),
        };
        let url = endpoint(raw_url)?;
        let model = raw_model.trim().to_string();
        let voice = raw_voice.trim().to_string();
        if model.is_empty() || voice.is_empty() {
            return Err("Укажите модель TTS и голос".into());
        }
        Ok(ResolvedTts {
            engine_label,
            url,
            model,
            voice,
            key,
        })
    }
    pub fn transcribe(&self, wav: Vec<u8>) -> Result<Job<String>, String> {
        let resolved = self.resolved_stt()?;
        Job::start(async move {
            let parsed = Wav::parse(&wav)?;
            let wav = if resolved.resample_16k && (parsed.rate != 16_000 || parsed.channels != 1) {
                parsed.to_mono_16k()?
            } else {
                wav
            };
            let part = Part::bytes(wav)
                .file_name("capture.wav")
                .mime_str("audio/wav")
                .map_err(|_| "Ошибка MIME")?;
            let mut form = Form::new().text("model", resolved.model).part("file", part);
            if !resolved.prompt.is_empty() && !resolved.resample_16k {
                form = form.text("prompt", resolved.prompt);
            }
            let data = post(
                client()?.post(resolved.url).multipart(form),
                resolved.key,
                1024 * 1024,
            )
            .await?;
            let value: serde_json::Value =
                serde_json::from_slice(&data).map_err(|_| "Некорректный ответ STT")?;
            value["text"]
                .as_str()
                .filter(|s| !s.trim().is_empty())
                .map(str::to_string)
                .ok_or("Нет распознанного текста".into())
        })
    }
    pub fn synthesize(&self, text: &str) -> Result<Job<Vec<u8>>, String> {
        let resolved = self.resolved_tts()?;
        let cleaned = if self.tts_engine == TtsEngine::Silero {
            sanitize_silero(text)
        } else {
            text.trim().to_owned()
        };
        if cleaned.is_empty() {
            return Err("Укажите модель TTS, голос и текст".into());
        }
        let json = serde_json::json!({"model":resolved.model,"voice":resolved.voice,"input":cleaned,"response_format":"wav"});
        Job::start(async move {
            let bytes = post(client()?.post(resolved.url).json(&json), resolved.key, MAX_WAV).await?;
            Wav::parse(&bytes)?;
            Ok(bytes)
        })
    }
}

fn sanitize_silero(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_alphanumeric()
            || matches!(
                c,
                ' ' | '\t' | '\n' | '.' | ',' | '!' | '?' | ';' | ':' | '-' | '–' | '—' | '(' | ')' | '«' | '»' | '"' | '\'' | '…'
            )
        {
            out.push(c);
        } else if !out.ends_with(' ') {
            out.push(' ');
        }
    }
    let trimmed = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if trimmed.chars().any(char::is_alphanumeric) {
        trimmed
    } else {
        String::new()
    }
}

pub fn read_wav(path: &std::path::Path) -> Result<Vec<u8>, String> {
    let mut bytes = vec![];
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_WAV as u64 + 1).read_to_end(&mut bytes))
        .map_err(|e| e.to_string())?;
    if bytes.len() > MAX_WAV {
        return Err("Файл WAV превышает 16 МиБ".into());
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resamples_48k_wav_to_mono_16k_for_gigaam() {
        let samples: Vec<i16> = (0..4800).map(|i| ((i as f32 * 0.05).sin() * 12000.) as i16).collect();
        let raw = Wav::encode_mono(48_000, &samples).unwrap();
        let parsed = Wav::parse(&raw).unwrap();
        let out_bytes = parsed.to_mono_16k().unwrap();
        let out = Wav::parse(&out_bytes).unwrap();
        assert_eq!(out.rate, 16_000);
        assert_eq!(out.channels, 1);
        assert_eq!(out.samples.len(), 1600);
    }
}
