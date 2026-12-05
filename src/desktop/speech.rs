use super::audio::{self, DeviceJob};
use super::listening::{Heard, Listener, Reference};
use crate::{
    chat::Chat,
    turn::Turn,
    voice::{Job, Settings, SttEngine, TtsEngine},
    Companion,
};
use eframe::egui;
use std::time::{Duration, Instant};

#[derive(Default)]
enum Input {
    #[default]
    Idle,
    Waiting,
    Capture(DeviceJob<Vec<u8>>),
    Recognize(Job<String>),
}
#[derive(Default)]
enum StageState {
    #[default]
    Untested,
    Active(String),
    Ok(String),
    Err(String, String),
}

#[derive(Default)]
enum DuplexState {
    #[default]
    Off,
    Starting,
    Listening,
    Capturing,
    Degraded(u64),
    Failed(String),
}

#[derive(Default)]
enum PlaybackState {
    #[default]
    Idle,
    Queued,
    Playing,
    Failed(String),
}

#[derive(Default)]
pub struct Speech {
    pub reference: Reference,
    pub hands_free: bool,
    listener: Option<Listener>,
    heard: Option<(u64, u64)>,
    ignore_before: Option<Instant>,
    pub settings: Settings,
    stt_models: super::models::Catalog,
    tts_models: super::models::Catalog,
    http_voices: super::models::Catalog,
    pub turn: Turn,
    input: Input,
    ptt_down: bool,
    ptt_source: bool,
    pointer_viewport: Option<egui::ViewportId>,
    output: Option<(u64, audio::Music)>,
    quiet_until: Option<Instant>,
    pub status: String,
    meter: audio::Spectrum,
    pub input_error: Option<String>,
    pub started_speech: Option<Vec<u8>>,
    pub cleared_speech: bool,
    stt_state: StageState,
    tts_state: StageState,
    duplex_state: DuplexState,
    playback_state: PlaybackState,
}
impl Speech {
    pub fn pose(&self, now: Instant) -> super::SpeechPose {
        self.output
            .as_ref()
            .filter(|(g, _)| {
                *g == self.turn.metrics.id
                    && !self.turn.metrics.cancelled
                    && self.settings.speak_replies
            })
            .map_or_else(Default::default, |(_, p)| p.speech_at(now))
    }
    pub fn active(&self) -> bool {
        self.heard.is_some()
            || !matches!(self.input, Input::Idle)
            || self.output.is_some()
            || self.turn.voice_pending()
    }
    fn stop_output(&self) {
        if let Some((_, job)) = &self.output {
            job.job.stop();
        }
    }
    pub fn cancel(&mut self, chat: &mut Chat) {
        self.heard = None;
        self.ignore_before = Some(Instant::now());
        self.stop_output();
        self.started_speech = None;
        self.cleared_speech = true;
        self.input = Input::Idle;
        self.turn.cancel(chat);
        self.status = "Остановлено".into();
    }
    pub fn submit_text(
        &mut self,
        chat: &mut Chat,
        state: &mut Companion,
        text: &str,
    ) -> Result<(), String> {
        self.heard = None;
        self.ignore_before = Some(Instant::now());
        self.stop_output();
        self.started_speech = None;
        self.cleared_speech = true;
        self.input = Input::Idle;
        self.status.clear();
        self.turn.begin(chat, "text");
        self.turn.submit(chat, state, text)
    }
    pub fn status_ui(&self, ui: &mut egui::Ui) {
        use super::theme;
        // 1. STT effective endpoint & last result
        match self.settings.resolved_stt() {
            Ok(resolved) => {
                let fp = resolved.fingerprint();
                let (label, color) = match &self.stt_state {
                    StageState::Active(f) if *f == fp => ("Распознавание…".to_owned(), theme::accent()),
                    StageState::Ok(f) if *f == fp => ("Последний запрос ОК".to_owned(), theme::accent()),
                    StageState::Err(f, e) if *f == fp => (format!("Ошибка: {e}"), egui::Color32::from_rgb(220, 90, 90)),
                    _ => ("Настроено · не проверялось".to_owned(), theme::subtle()),
                };
                theme::value_row(ui, &format!("STT · {} ({})", resolved.engine_label, resolved.model), |ui| {
                    ui.label(egui::RichText::new(label).strong().color(color));
                });
                theme::caption(ui, resolved.url.as_str());
            }
            Err(e) => {
                theme::value_row(ui, "STT", |ui| {
                    ui.label(egui::RichText::new(super::i18n::tr(&format!("Не настроено: {e}"))).strong().color(egui::Color32::from_rgb(220, 90, 90)));
                });
            }
        }
        theme::rule(ui);
        // 2. TTS effective endpoint & synthesis / playback status
        if !self.settings.speak_replies {
            theme::value_row(ui, "TTS и вывод", |ui| {
                ui.label(egui::RichText::new(super::i18n::tr("Озвучка выключена")).color(theme::subtle()));
            });
        } else {
            match self.settings.resolved_tts() {
                Ok(resolved) => {
                    let fp = resolved.fingerprint();
                    let (label, color) = if matches!(self.playback_state, PlaybackState::Playing) {
                        ("Воспроизведение…".to_owned(), theme::accent())
                    } else if let PlaybackState::Failed(e) = &self.playback_state {
                        (format!("Ошибка вывода: {e}"), egui::Color32::from_rgb(220, 90, 90))
                    } else {
                        match &self.tts_state {
                            StageState::Active(f) if *f == fp => ("Синтез речи…".to_owned(), theme::accent()),
                            StageState::Ok(f) if *f == fp => ("Последний синтез ОК".to_owned(), theme::accent()),
                            StageState::Err(f, e) if *f == fp => (format!("Ошибка синтеза: {e}"), egui::Color32::from_rgb(220, 90, 90)),
                            _ => ("Настроено · не проверялось".to_owned(), theme::subtle()),
                        }
                    };
                    theme::value_row(
                        ui,
                        &format!("TTS · {} ({} / {})", resolved.engine_label, resolved.model, resolved.voice),
                        |ui| {
                            ui.label(egui::RichText::new(label).strong().color(color));
                        },
                    );
                    theme::caption(ui, resolved.url.as_str());
                }
                Err(e) => {
                    theme::value_row(ui, "TTS", |ui| {
                        ui.label(egui::RichText::new(super::i18n::tr(&format!("Не настроено: {e}"))).strong().color(egui::Color32::from_rgb(220, 90, 90)));
                    });
                }
            }
        }
        theme::rule(ui);
        // 3. Microphone / duplex status
        let (mic_label, mic_color) = if self.hands_free {
            match &self.duplex_state {
                DuplexState::Off | DuplexState::Starting => ("Запуск свободного микрофона…".to_owned(), theme::subtle()),
                DuplexState::Listening => ("Свободный микрофон активен".to_owned(), theme::accent()),
                DuplexState::Capturing => ("Слушает реплику…".to_owned(), theme::accent()),
                DuplexState::Degraded(lost) => (format!("Активен · пропущено блоков: {lost}"), egui::Color32::from_rgb(220, 90, 90)),
                DuplexState::Failed(e) => (format!("Ошибка: {e}"), egui::Color32::from_rgb(220, 90, 90)),
            }
        } else if let DuplexState::Failed(e) = &self.duplex_state {
            (format!("Дуплекс остановлен: {e}"), egui::Color32::from_rgb(220, 90, 90))
        } else if self.recording() {
            ("Идёт запись (PTT)…".to_owned(), theme::accent())
        } else {
            ("Режим по кнопке (PTT)".to_owned(), theme::subtle())
        };
        theme::value_row(ui, "Микрофон / дуплекс", |ui| {
            ui.label(egui::RichText::new(mic_label).strong().color(mic_color));
        });
    }

    pub fn recognition_ui(&mut self, ui: &mut egui::Ui) {
        use super::theme;
        let cfg = &mut self.settings;
        theme::choices(ui, "Движок распознавания", &mut cfg.stt_engine, &[
            (SttEngine::Gigaam, "GigaAM · v3_e2e_rnnt"),
            (SttEngine::Http, "HTTP(S)"),
        ]);
        match cfg.stt_engine {
            SttEngine::Gigaam => {
                theme::caption(ui, "Локальный GigaAM · http://127.0.0.1:8765/v1/audio/transcriptions (16 кГц)");
            }
            SttEngine::Http => {
                self.stt_models.speech(ui, "Модель распознавания", &cfg.stt_url, super::models::HttpList::Transcription, &mut cfg.stt_model);
                theme::caption(ui, "Модель (вручную)");
                theme::field(ui, &mut cfg.stt_model);
                theme::caption(ui, "Адрес сервиса распознавания");
                theme::field(ui, &mut cfg.stt_url);
                theme::caption(ui, "Слова-подсказки");
                theme::field(ui, &mut cfg.stt_prompt);
            }
        }
    }

    pub fn synthesis_ui(&mut self, ui: &mut egui::Ui) {
        use super::theme;
        let cfg = &mut self.settings;
        theme::choices(ui, "Движок синтеза", &mut cfg.tts_engine, &[
            (TtsEngine::Silero, "Silero · v5_ru"), (TtsEngine::Espeech, "ESpeech · Маша"), (TtsEngine::Http, "HTTP(S)"),
        ]);
        let (voice, choices): (&mut String, &[&str]) = match cfg.tts_engine {
            TtsEngine::Silero => (&mut cfg.silero_voice, &["baya", "aidar", "kseniya", "xenia", "eugene"]),
            TtsEngine::Espeech => (&mut cfg.espeech_voice, &["masha", "masha-laughing"]),
            TtsEngine::Http => {
                self.tts_models.speech(ui, "Модель синтеза", &cfg.tts_url, super::models::HttpList::Speech, &mut cfg.tts_model);
                self.http_voices.speech(ui, "Голос", &cfg.tts_url, super::models::HttpList::Voices, &mut cfg.voice);
                theme::caption(ui, "Адрес сервиса озвучки");
                theme::field(ui, &mut cfg.tts_url);
                return;
            }
        };
        let options: Vec<_> = choices.iter().map(|&name| (name.to_owned(), name)).collect();
        theme::choices(ui, "Голос", voice, &options);
    }

    pub fn timings_ui(&self, ui: &mut egui::Ui) {
        if self.turn.metrics.id != 0 {
            super::theme::fold(ui, "Время последней реплики, мс", |ui| {
                if let Ok(metrics) = serde_json::to_string_pretty(&self.turn.metrics) {
                    ui.monospace(metrics);
                }
            });
        }
    }
    pub fn button(&mut self, ui: &mut egui::Ui, chat: &mut Chat) {
        let label = match self.input {
            Input::Idle if self.output.is_some() || chat.busy() => "Удерживайте, чтобы перебить",
            Input::Idle => "Удерживайте, чтобы говорить",
            Input::Waiting => "Останавливаю воспроизведение…",
            Input::Capture(_) => "Идёт запись · отпустите для отправки",
            Input::Recognize(_) => "Распознавание…",
        };
        let (rect, response) = ui.allocate_exact_size(egui::vec2(32.,32.), egui::Sense::click());
        let listening = self.recording();
        let ink = if listening { super::theme::accent() } else { super::theme::muted() };
        for (i, idle) in [20.,30.,15.,25.,12.].into_iter().enumerate() {
            let h = if listening {
                let amplitude = f32::from_bits(self.meter[i].load(std::sync::atomic::Ordering::Relaxed));
                3. + 11. * ((1. + amplitude * 50.).ln() / 11f32.ln()).min(1.)
            } else { 14. * idle / 30. };
            let center = rect.center() + egui::vec2(4. * (i as f32 - 2.), 0.);
            ui.painter().rect_filled(egui::Rect::from_center_size(center,egui::vec2(2.5,h)), 2., ink);
        }
        let pressed = !self.hands_free && response.on_hover_text(label).is_pointer_button_down_on()
            && ui.input(|i| i.pointer.primary_pressed());
        if pressed {
            self.pointer_viewport = Some(ui.ctx().viewport_id());
            self.start_capture(chat, false);
            ui.ctx().request_repaint();
        }
    }
    pub fn recording(&self) -> bool {
        matches!(self.input, Input::Waiting | Input::Capture(_))
    }
    fn start_capture(&mut self, chat: &mut Chat, ptt: bool) {
        self.stop_output();
        self.started_speech = None;
        self.cleared_speech = true;
        self.turn.begin(chat, if ptt { "ptt" } else { "microphone" });
        self.status.clear();
        for band in self.meter.iter() { band.store(0,std::sync::atomic::Ordering::Relaxed); }
        self.ptt_source = ptt;
        self.input = Input::Waiting;
    }
    pub fn advance(
        &mut self,
        ctx: &egui::Context,
        chat: &mut Chat,
        state: &mut Companion,
        open: bool,
        global_ptt: bool,
    ) -> Option<Result<String, String>> {
        let f9 = |i: &egui::InputState| i.key_down(egui::Key::F9);
        let ptt = !self.hands_free && (global_ptt || ctx.input(f9));
        if ptt && !self.ptt_down {
            self.start_capture(chat, true);
        }
        self.ptt_down = ptt;
        self.listen(chat);
        if !self.settings.speak_replies {
            self.stop_output();
        }
        if let Some((id, audio)) = &self.output {
            if *id == self.turn.metrics.id && !self.turn.metrics.cancelled {
                if let Some(time) = audio.scheduled_start() {
                    self.turn.output_scheduled(time);
                    self.playback_state = PlaybackState::Playing;
                }
            }
        }
        if let Some((generation, res)) = self
            .output
            .as_ref()
            .and_then(|(g, j)| j.job.poll().map(|r| (*g, r)))
        {
            self.output = None;
            self.quiet_until = Some(Instant::now() + Duration::from_millis(100));
            if generation == self.turn.metrics.id && !self.turn.metrics.cancelled {
                match res {
                    Ok(()) => {
                        self.turn.output_end();
                        self.playback_state = PlaybackState::Idle;
                    }
                    Err(e) => {
                        self.playback_state = PlaybackState::Failed(e.clone());
                        self.turn.output_failed(e);
                    }
                }
            } else {
                self.playback_state = PlaybackState::Idle;
            }
        }
        let held = if self.ptt_source { ptt } else {
            open && ctx.input_for(self.pointer_viewport.unwrap_or(egui::ViewportId::ROOT), |i| i.pointer.primary_down())
        };
        let stt_fp = self.settings.resolved_stt().ok().map(|r| r.fingerprint());
        let next: Option<Result<Input, String>> = match &self.input {
            Input::Waiting if !held => Some(Ok(Input::Idle)),
            Input::Waiting
                if self.output.is_none()
                    && self.quiet_until.is_none_or(|t| Instant::now() >= t) =>
            {
                Some(audio::record(self.meter.clone()).map(Input::Capture))
            }
            Input::Capture(_) if !open && !self.ptt_source => Some(Ok(Input::Idle)),
            Input::Capture(job) => {
                if !held {
                    job.stop();
                }
                job.poll().map(|r| {
                    r.and_then(|wav| {
                        self.turn.metrics.capture_end_ms = Some(self.turn.ms());
                        eprintln!("[speech] captured wav: {} bytes", wav.len());
                        if let Some(fp) = &stt_fp {
                            self.stt_state = StageState::Active(fp.clone());
                        }
                        match self.settings.transcribe(wav) {
                            Ok(job) => Ok(Input::Recognize(job)),
                            Err(e) => {
                                if let Some(fp) = &stt_fp {
                                    self.stt_state = StageState::Err(fp.clone(), e.clone());
                                }
                                Err(e)
                            }
                        }
                    })
                })
            }
            Input::Recognize(job) => job.poll().map(|r| {
                match r {
                    Ok(text) => {
                        if let Some(fp) = &stt_fp {
                            self.stt_state = StageState::Ok(fp.clone());
                        }
                        self.turn.metrics.stt_ready_ms = Some(self.turn.ms());
                        eprintln!("[speech] stt ready ({} ms, {} chars)", self.turn.ms(), text.chars().count());
                        self.turn.submit(chat, state, &text)?;
                        self.status = text;
                        Ok(Input::Idle)
                    }
                    Err(e) => {
                        if let Some(fp) = &stt_fp {
                            self.stt_state = StageState::Err(fp.clone(), e.clone());
                        }
                        Err(e)
                    }
                }
            }),
            _ => None,
        };
        if let Some(next) = next {
            self.input = next.unwrap_or_else(|e| {
                eprintln!("[speech] input error: {e}");
                self.input_error = Some(e.clone());
                self.status = e;
                Input::Idle
            });
        }
        let prev_tts_reqs = self.turn.metrics.tts_requests;
        let prev_wavs = self.turn.metrics.wavs;
        let complete = self.turn.tick(chat, &self.settings);
        let tts_fp = self.settings.resolved_tts().ok().map(|r| r.fingerprint());
        if let Some(fp) = &tts_fp {
            if self.turn.metrics.wavs > prev_wavs {
                self.tts_state = StageState::Ok(fp.clone());
            } else if self.turn.metrics.tts_requests > prev_tts_reqs {
                self.tts_state = StageState::Active(fp.clone());
            }
        }
        if complete.as_ref().is_some_and(Result::is_err) {
            self.stop_output();
            self.playback_state = PlaybackState::Idle;
        }
        if self.output.is_none() {
            if let Some(wav) = self.turn.take_wav() {
                if let Some(fp) = &tts_fp {
                    self.tts_state = StageState::Ok(fp.clone());
                }
                match audio::play(wav.clone(), self.reference.clone()) {
                    Ok(job) => {
                        self.turn.output_requested();
                        self.started_speech = Some(wav);
                        self.output = Some((self.turn.metrics.id, job));
                        self.playback_state = PlaybackState::Queued;
                    }
                    Err(e) => {
                        eprintln!("[speech] playback error: {e}");
                        self.playback_state = PlaybackState::Failed(e.clone());
                        self.turn.output_failed(e);
                    }
                }
            }
        }
        if let Some(e) = self.turn.voice_error.take() {
            eprintln!("[speech] voice error: {e}");
            if !matches!(self.playback_state, PlaybackState::Failed(_)) {
                if let Some(fp) = &tts_fp {
                    self.tts_state = StageState::Err(fp.clone(), e.clone());
                }
            }
            self.stop_output();
            self.status = e;
        }
        if self.active() || chat.busy() || self.listener.is_some() {
            ctx.request_repaint_after(Duration::from_millis(15));
        }
        complete
    }
    fn listen(&mut self, chat: &mut Chat) {
        if !self.hands_free {
            if self.listener.take().is_some() {
                self.heard = None;
                self.duplex_state = DuplexState::Off;
                self.status = "Свободный микрофон выключен".into();
            }
            return;
        }
        if self.listener.is_none() {
            if matches!(self.input, Input::Capture(_) | Input::Waiting) {
                self.input = Input::Idle;
            }
            self.duplex_state = DuplexState::Starting;
            match Listener::start(self.reference.clone()) {
                Ok(listener) => self.listener = Some(listener),
                Err(e) => {
                    self.hands_free = false;
                    self.duplex_state = DuplexState::Failed(e.clone());
                    self.status = e;
                    return;
                }
            }
        }
        while let Some(event) = self.listener.as_ref().and_then(Listener::poll) {
            self.receive(event, chat);
        }
    }
    fn receive(&mut self, event: Heard, chat: &mut Chat) {
        match event {
            Heard::Ready => {
                self.duplex_state = DuplexState::Listening;
                self.status = "Свободный микрофон включён".into();
            }
            Heard::Start(id, at) => {
                if self.ignore_before.is_some_and(|limit| at <= limit) {
                    return;
                }
                self.stop_output();
                self.input = Input::Idle;
                self.turn.begin(chat, "duplex");
                self.heard = Some((id, self.turn.metrics.id));
                self.duplex_state = DuplexState::Capturing;
                self.status = "Слушаю реплику…".into();
            }
            Heard::End(id, pcm) => {
                if self.heard != Some((id, self.turn.metrics.id)) {
                    return;
                }
                self.heard = None;
                self.duplex_state = DuplexState::Listening;
                self.turn.metrics.capture_end_ms = Some(self.turn.ms());
                let stt_fp = self.settings.resolved_stt().ok().map(|r| r.fingerprint());
                if let Some(fp) = &stt_fp {
                    self.stt_state = StageState::Active(fp.clone());
                }
                match crate::voice::Wav::encode_mono(crate::duplex::RATE as u32, &pcm)
                    .and_then(|b| self.settings.transcribe(b))
                {
                    Ok(job) => {
                        self.input = Input::Recognize(job);
                        self.status = "Распознавание…".into();
                    }
                    Err(e) => {
                        if let Some(fp) = &stt_fp {
                            self.stt_state = StageState::Err(fp.clone(), e.clone());
                        }
                        self.status = e;
                    }
                }
            }
            Heard::Gap => {
                self.heard = None;
                let lost = self
                    .listener
                    .as_ref()
                    .unwrap()
                    .lost
                    .load(std::sync::atomic::Ordering::Relaxed);
                self.duplex_state = DuplexState::Degraded(lost);
                self.status = format!("Пропуск аудио · потеряно блоков: {lost}");
            }
            Heard::Error(e) => {
                self.listener = None;
                self.heard = None;
                self.hands_free = false;
                self.duplex_state = DuplexState::Failed(e.clone());
                self.status = e;
                return;
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn articulation_drops_the_previous_sentence_between_buffers_and_on_replacement() {
        let mut s = Speech::default();
        s.settings.speak_replies = true;
        s.turn.metrics.id = 10;
        let t = Instant::now();
        let wav = crate::voice::Wav {
            rate: 8000,
            channels: 1,
            samples: (0..800)
                .map(|i| ((i as f32 * 0.37).sin() * 9000.) as i16)
                .collect(),
        };
        s.output = Some((10, audio::Music::simulated_speech(&wav, t)));
        assert!(s.pose(t + Duration::from_millis(40)).opening() > 0.1);
        assert_eq!(s.pose(t + Duration::from_millis(105)), Default::default());
        let next = t + Duration::from_millis(130);
        s.output = Some((10, audio::Music::simulated_speech(&wav, next)));
        assert_eq!(s.pose(t + Duration::from_millis(125)), Default::default());
        assert!(s.pose(next + Duration::from_millis(40)).opening() > 0.1);
        s.turn.metrics.id = 11;
        assert_eq!(s.pose(next + Duration::from_millis(40)), Default::default());
        s.output = Some((11, audio::Music::simulated_speech(&wav, next)));
        s.cancel(&mut Chat::default());
        assert_eq!(s.pose(next + Duration::from_millis(40)), Default::default());
    }
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
    };
    #[test]
    fn one_barge_in_cancels_the_old_turn_and_submits_one_completed_capture() {
        let srv = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let mut speech = Speech::default();
        assert!(!speech.hands_free && speech.listener.is_none());
        speech.settings.stt_engine = SttEngine::Http;
        speech.settings.stt_url = format!("http://{}/stt", srv.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let (mut s, _) = srv.accept().unwrap();
            s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let mut reader = BufReader::new(&s);
            let mut len = 0;
            loop {
                let mut line = String::new();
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
            let mut data = vec![0; len];
            reader.read_exact(&mut data).unwrap();
            assert!(data.windows(4).any(|b| b == b"RIFF"));
            let r = r#"{"text":"надень кимоно"}"#;
            write!(
                s,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{r}",
                r.len()
            )
            .unwrap();
            srv.set_nonblocking(true).unwrap();
            std::thread::sleep(Duration::from_millis(30));
            assert!(srv.accept().is_err());
        });
        let mut chat = Chat::default();
        chat.endpoint = "http://127.0.0.1:1/chat".into();
        let mut state = Companion::default();
        speech
            .submit_text(&mut chat, &mut state, "Который час?")
            .unwrap();
        assert!(chat.busy());
        speech.receive(Heard::Start(1, Instant::now()), &mut chat);
        assert!(!chat.busy());
        speech.receive(Heard::End(1, vec![123; 1600]), &mut chat);
        speech.receive(Heard::End(1, vec![321; 1600]), &mut chat);
        let end = Instant::now() + Duration::from_secs(2);
        let ctx = egui::Context::default();
        while state.outfit != crate::Outfit::Kimono {
            assert!(Instant::now() < end);
            speech.advance(&ctx, &mut chat, &mut state, false, false);
            std::thread::sleep(Duration::from_millis(2));
        }
        assert!(speech.turn.metrics.local_action);
        assert_eq!(speech.turn.metrics.source, "duplex");
        assert!(chat.history.is_empty());
        server.join().unwrap();
    }
}
