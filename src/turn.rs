use crate::{
    chat::{Chat, Update},
    voice::{Job, Settings},
    Companion,
};
use serde::Serialize;
use std::time::Instant;

#[derive(Default, Serialize)]
pub struct Metrics {
    pub id: u64,
    pub source: &'static str,
    pub local_action: bool,
    pub capture_end_ms: Option<u64>,
    pub stt_ready_ms: Option<u64>,
    pub request_ms: Option<u64>,
    pub first_text_ms: Option<u64>,
    pub final_text_ms: Option<u64>,
    pub first_tts_request_ms: Option<u64>,
    pub first_wav_ms: Option<u64>,
    pub first_output_ms: Option<u64>,
    pub first_output_request_ms: Option<u64>,
    pub output_end_ms: Option<u64>,
    pub deltas: u64,
    pub tts_requests: u64,
    pub wavs: u64,
    pub outputs: u64,
    pub cancelled: bool,
}
pub struct Turn {
    pub metrics: Metrics,
    started: Instant,
    text: String,
    spoken: usize,
    final_text: bool,
    synth: Option<Job<Vec<u8>>>,
    ready: Option<Vec<u8>>,
    silent: bool,
    pub voice_error: Option<String>,
}
impl Default for Turn {
    fn default() -> Self {
        Self {
            metrics: Metrics::default(),
            started: Instant::now(),
            text: String::new(),
            spoken: 0,
            final_text: false,
            synth: None,
            ready: None,
            silent: false,
            voice_error: None,
        }
    }
}
impl Turn {
    pub fn ms(&self) -> u64 {
        self.started.elapsed().as_millis() as u64
    }
    pub fn begin(&mut self, chat: &mut Chat, source: &'static str) {
        chat.cancel();
        self.reset(source);
    }
    pub fn reset(&mut self, source: &'static str) {
        let next = self.metrics.id.saturating_add(1);
        *self = Self::default();
        self.metrics.id = next;
        self.metrics.source = source;
    }
    pub fn cancel(&mut self, chat: &mut Chat) {
        chat.cancel();
        self.metrics.cancelled = true;
        self.mute();
    }
    fn mute(&mut self) {
        self.silent = true;
        self.synth = None;
        self.ready = None;
        self.text.clear();
        self.spoken = 0;
    }
    pub fn submit(
        &mut self,
        chat: &mut Chat,
        state: &mut Companion,
        input: &str,
    ) -> Result<(), String> {
        let before = state.events().back().map(|e| e.seq);
        if chat.handle_phrase(state, input)? {
            self.metrics.local_action = before != state.events().back().map(|e| e.seq);
            self.metrics.request_ms = Some(self.ms());
        } else {
            self.metrics.local_action = true;
            self.final_text = true;
        }
        Ok(())
    }
    pub fn voice_pending(&self) -> bool {
        self.synth.is_some()
            || self.ready.is_some()
            || (!self.silent && self.spoken < self.text.len())
    }
    pub fn output_failed(&mut self, error: String) {
        self.mute();
        self.voice_error = Some(error);
    }
    pub fn take_wav(&mut self) -> Option<Vec<u8>> {
        self.ready.take()
    }
    pub fn output_requested(&mut self) {
        let ms = self.ms();
        self.metrics.first_output_request_ms.get_or_insert(ms);
        self.metrics.outputs += 1;
    }
    pub fn output_scheduled(&mut self, t: Instant) {
        let ms = t.saturating_duration_since(self.started).as_millis() as u64;
        self.metrics.first_output_ms.get_or_insert(ms);
    }
    pub fn output_end(&mut self) {
        self.metrics.output_end_ms = Some(self.ms());
    }
    pub fn tick(&mut self, chat: &mut Chat, cfg: &Settings) -> Option<Result<String, String>> {
        if !cfg.speak_replies {
            self.mute();
        }
        let mut complete = None;
        while let Some(event) = chat.next_update() {
            let ms = self.ms();
            match event {
                Update::Delta(delta) => {
                    self.metrics.deltas += 1;
                    self.metrics.first_text_ms.get_or_insert(ms);
                    if !self.silent {
                        self.text.push_str(&delta);
                    }
                }
                Update::Final(result) => {
                    self.final_text = true;
                    if let Ok(text) = &result {
                        self.metrics.first_text_ms.get_or_insert(ms);
                        self.metrics.final_text_ms = Some(ms);
                        // Both whole-message providers and SSE publish the authoritative final text.
                        if !self.silent && *text != self.text {
                            if text.starts_with(&self.text[..self.spoken]) {
                                self.text.clone_from(text);
                            } else {
                                self.output_failed(
                                    "Озвучивание прервано: харнесс изменил уже отправленную фразу"
                                        .into(),
                                );
                            }
                        }
                    } else {
                        self.mute();
                    }
                    complete = Some(result);
                    break;
                }
            }
        }
        if let Some(result) = self.synth.as_ref().and_then(Job::poll) {
            self.synth = None;
            match result {
                Ok(wav) => {
                    self.metrics.wavs += 1;
                    let ms = self.ms();
                    self.metrics.first_wav_ms.get_or_insert(ms);
                    self.ready = Some(wav);
                }
                Err(e) => {
                    self.mute();
                    self.voice_error = Some(e);
                }
            }
        }
        if !self.silent && self.synth.is_none() && self.ready.is_none() {
            let tail = &self.text[self.spoken..];
            if let Some(end) = sentence_end(tail, self.final_text) {
                let sentence = tail[..end].trim();
                self.spoken += end;
                if sentence.chars().any(char::is_alphanumeric) {
                    match cfg.synthesize(sentence) {
                        Ok(job) => {
                            self.synth = Some(job);
                            let ms = self.ms();
                            self.metrics.first_tts_request_ms.get_or_insert(ms);
                            self.metrics.tts_requests += 1;
                        }
                        Err(e) => {
                            self.mute();
                            self.voice_error = Some(e);
                        }
                    }
                }
            }
        }
        complete
    }
}
fn sentence_end(text: &str, finished: bool) -> Option<usize> {
    let mut iter = text.char_indices().peekable();
    while let Some((i, c)) = iter.next() {
        if matches!(c, '.' | '?' | '!' | '…' | '\n') {
            if c == '.'
                && text[..i]
                    .chars()
                    .next_back()
                    .is_some_and(|v| v.is_ascii_digit())
                && iter.peek().is_none_or(|(_, v)| v.is_ascii_digit())
            {
                continue;
            }
            let mut end = i + c.len_utf8();
            while let Some(&(_, c)) = iter.peek() {
                if !matches!(c, '?' | '!' | '.' | '…' | '»' | '”' | '"') {
                    break;
                }
                end += c.len_utf8();
                iter.next();
            }
            if iter.peek().is_none_or(|(_, v)| v.is_whitespace()) {
                return Some(end);
            }
        }
    }
    (finished && !text.is_empty()).then_some(text.len())
}

/// Exercise the same text/STT-to-reply queue as desktop using a WAV input and a device-free sink.
pub fn probe(args: &[String]) -> Result<String, String> {
    let [profile, kind, input] = args else {
        return Err("probe-turn PROFILE --text TEXT | --wav FILE".into());
    };
    let path = std::path::Path::new(profile);
    let profile = crate::profile::Profile::load(path)?;
    let mut state = Companion::default();
    let mut chat = Chat::default();
    profile.apply(&mut state, &mut chat);
    chat.channel = crate::memory::Channel::Cli;
    chat.dsh_directory = Some(crate::dsh::session_root(path).join("probe"));
    #[cfg(feature = "ui")]
    if let Some(catalog) = profile.dance_catalog.as_ref() {
        chat.dance_names = crate::ui::dance_names(catalog)?;
    }
    let mut turn = Turn::default();
    let text = match kind.as_str() {
        "--text" => {
            turn.begin(&mut chat, "text");
            input.to_owned()
        }
        "--wav" => {
            let wav = crate::voice::read_wav(std::path::Path::new(input))?;
            turn.begin(&mut chat, "wav");
            turn.metrics.capture_end_ms = Some(0);
            let result = profile.speech.transcribe(wav)?.wait()?;
            turn.metrics.stt_ready_ms = Some(turn.ms());
            result
        }
        _ => return Err("Укажите --text или --wav".into()),
    };
    turn.submit(&mut chat, &mut state, &text)?;
    let mut wav_bytes = 0usize;
    while chat.busy() || turn.voice_pending() {
        chat.pump_profile_avatar(&mut state,&profile);
        if let Some(result) = turn.tick(&mut chat, &profile.speech) {
            result?;
        }
        if let Some(e) = turn.voice_error.take() {
            return Err(e);
        }
        if let Some(wav) = turn.take_wav() {
            wav_bytes += wav.len();
        }
        if chat.busy() || turn.voice_pending() {
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    }
    Ok(serde_json::json!({"turn":turn.metrics,"wav_bytes":wav_bytes,"outfit":state.outfit_id(),"hairstyle":state.hairstyle,
        "activity":format!("{:?}",state.activity()),"hair":state.color,"pose":state.pose,
        "selected_asset":profile.selected_asset(&state),"requested_dance":chat.requested_dance,"history_messages":chat.history.len()}).to_string())
}
