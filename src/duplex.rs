//! Device-independent 16 kHz, 10 ms capture/render pipeline.
use crate::voice::Wav;
use serde::Serialize;
use std::collections::VecDeque;
use std::path::Path;
pub const RATE: usize = 16_000;
pub const FRAME: usize = 160;
const PREROLL_FRAMES: usize = 48;
pub type Block = [f32; FRAME];

/// Area resampling for normalized mono input. Keep fractional samples across callbacks.
pub struct Resampler {
    rate: u32,
    left: u32,
    sum: f32,
    frame: Block,
    n: usize,
}
impl Resampler {
    pub fn new(rate: u32) -> Self {
        Self {
            rate,
            left: rate,
            sum: 0.,
            frame: [0.; FRAME],
            n: 0,
        }
    }
    pub fn sample(&mut self, x: f32, mut on_frame: impl FnMut(Block)) {
        let mut units = RATE as u32;
        while units != 0 {
            let take = units.min(self.left);
            self.sum += x * take as f32;
            self.left -= take;
            units -= take;
            if self.left == 0 {
                self.frame[self.n] = self.sum / self.rate as f32;
                self.n += 1;
                self.sum = 0.;
                self.left = self.rate;
                if self.n == FRAME {
                    on_frame(self.frame);
                    self.n = 0;
                }
            }
        }
    }
}
fn normalized(wav: &Wav) -> Vec<Block> {
    let mut resampler = Resampler::new(wav.rate);
    let mut out = vec![];
    for v in wav.samples.chunks_exact(wav.channels) {
        resampler.sample(
            v.iter().map(|v| *v as f32).sum::<f32>() / (32768. * wav.channels as f32),
            |b| out.push(b),
        );
    }
    if resampler.n != 0 {
        resampler.frame[resampler.n..].fill(0.);
        out.push(resampler.frame);
    }
    out
}
fn energy(block: &[f32]) -> f32 {
    block.iter().map(|v| v * v).sum::<f32>() / block.len() as f32
}
fn db(power: f64) -> f64 {
    10. * power.max(1e-12).log10()
}

#[derive(Serialize, Clone, Debug)]
pub struct Segment {
    pub start_ms: u64,
    pub trigger_ms: u64,
    pub end_ms: u64,
    pub audio_end_ms: u64,
}
pub enum Event {
    Start,
    End(Segment, Vec<i16>),
}
#[derive(Default, Serialize)]
pub struct Metrics {
    pub frames: u64,
    pub reference_frames: u64,
    pub speech_frames: u64,
    pub echo_rejected_frames: u64,
    pub estimated_delay_ms: Option<f32>,
    #[serde(skip)]
    mic_energy: f64,
    #[serde(skip)]
    clean_energy: f64,
}
#[derive(Default, Serialize, Clone)]
pub struct Levels {
    mic_dbfs: f64,
    estimated_echo_dbfs: f64,
    linear_residual_dbfs: f64,
    aec3_dbfs: f64,
    holdout_error: f32,
    path_taps: usize,
    last_speech: bool,
}
struct Gate {
    pre: VecDeque<[i16; FRAME]>,
    votes: VecDeque<bool>,
    active: Option<(Segment, Vec<i16>)>,
    silence: u64,
    // A sustained voice is one utterance even after hitting the STT buffer limit.
    wait_for_quiet: bool,
}
impl Gate {
    fn new() -> Self {
        Self {
            pre: VecDeque::with_capacity(PREROLL_FRAMES),
            votes: VecDeque::with_capacity(12),
            active: None,
            silence: 0,
            wait_for_quiet: false,
        }
    }
    fn update(&mut self, index: u64, speech: bool, audio: [i16; FRAME]) -> Option<Event> {
        let end = (index + 1) * 10;
        self.silence = if speech { 0 } else { self.silence + 10 };
        if self.wait_for_quiet {
            if self.silence >= 420 {
                self.wait_for_quiet = false;
            }
            return None;
        }
        if let Some((seg, samples)) = &mut self.active {
            samples.extend_from_slice(&audio);
            if speech {
                seg.end_ms = end;
            }
            if self.silence >= 420 || samples.len() >= RATE * 30 {
                self.wait_for_quiet = self.silence < 420;
                return self.finish(end);
            }
        } else {
            if self.pre.len() == PREROLL_FRAMES {
                self.pre.pop_front();
            }
            self.pre.push_back(audio);
            if self.votes.len() == 12 {
                self.votes.pop_front();
            }
            self.votes.push_back(speech);
            if speech && self.votes.iter().filter(|&&v| v).count() >= 8 {
                let start = end - self.pre.len() as u64 * 10;
                let samples = self.pre.drain(..).flatten().collect();
                self.active = Some((
                    Segment {
                        start_ms: start,
                        trigger_ms: end,
                        end_ms: end,
                        audio_end_ms: end,
                    },
                    samples,
                ));
                self.votes.clear();
                return Some(Event::Start);
            }
        }
        None
    }
    fn finish(&mut self, end: u64) -> Option<Event> {
        let (mut seg, mut samples) = self.active.take()?;
        seg.audio_end_ms = end.min(seg.end_ms + 120);
        samples.truncate(((seg.audio_end_ms - seg.start_ms) * 16) as usize);
        self.pre.clear();
        self.votes.clear();
        Some(Event::End(seg, samples))
    }
}

const HISTORY: usize = 1280;
const MAX_DELAY: usize = 4800;
const HOLDOUT: usize = 320;
const TAPS: usize = 8;
#[derive(Default, Clone)]
struct EchoModel {
    taps: Vec<(usize, f32)>,
    kernel: Vec<(usize, f32)>,
}
impl EchoModel {
    fn predict(&self, far: &[f32], i: usize) -> f32 {
        let coefficients = if self.kernel.is_empty() {
            &self.taps
        } else {
            &self.kernel
        };
        coefficients
            .iter()
            .map(|&(delay, gain)| far[MAX_DELAY + i - delay] * gain)
            .sum()
    }
    fn error(&self, far: &[f32], mic: &[f32], range: std::ops::Range<usize>) -> f32 {
        range.map(|i| (mic[i] - self.predict(far, i)).powi(2)).sum()
    }
    fn fit_gains(&mut self, far: &[f32], mic: &[f32]) {
        let n = self.taps.len();
        let mut a = [[0f64; TAPS + 1]; TAPS];
        for (i, &y) in mic[..HISTORY - HOLDOUT].iter().enumerate() {
            let mut x = [0.; TAPS];
            for k in 0..n {
                x[k] = far[MAX_DELAY + i - self.taps[k].0] as f64;
            }
            for j in 0..n {
                for k in 0..n {
                    a[j][k] += x[j] * x[k];
                }
                a[j][n] += x[j] * y as f64;
            }
        }
        for j in 0..n {
            a[j][j] += 1e-8;
            let d = a[j][j];
            if d.abs() < 1e-12 {
                return;
            }
            for k in j..=n {
                a[j][k] /= d;
            }
            for i in 0..n {
                if i != j {
                    let d = a[i][j];
                    for k in j..=n {
                        a[i][k] -= d * a[j][k];
                    }
                }
            }
        }
        for j in 0..n {
            self.taps[j].1 = (a[j][n] as f32).clamp(-3., 3.);
        }
    }
    fn refine(&mut self, far: &[f32], mic: &[f32]) {
        let mut delays = Vec::new();
        for &(d, _) in &self.taps {
            delays.extend(d.saturating_sub(5)..=(d + 7).min(MAX_DELAY));
        }
        delays.sort_unstable();
        delays.dedup();
        let n = delays.len();
        if n == 0 {
            return;
        }
        // Normal equations for short FIR clusters. A diagonal prior stabilizes fits on voiced
        // vowels where neighbouring samples are strongly correlated.
        let mut gram = vec![0f64; n * (n + 1)];
        let mut xs = vec![0f64; n];
        for (i, &y) in mic[..HISTORY - HOLDOUT].iter().enumerate().step_by(2) {
            for (v, &d) in xs.iter_mut().zip(&delays) {
                *v = far[MAX_DELAY + i - d] as f64;
            }
            for (j, row) in gram.chunks_exact_mut(n + 1).enumerate() {
                let v = xs[j];
                for (a, &x) in row[j..n].iter_mut().zip(&xs[j..]) {
                    *a += v * x;
                }
                row[n] += v * f64::from(y);
            }
        }
        for j in 0..n {
            for k in 0..j {
                gram[j * (n + 1) + k] = gram[k * (n + 1) + j];
            }
            let jj = j * (n + 1) + j;
            gram[jj] += 0.00002 * gram[jj] + 1e-8;
        }
        for j in 0..n {
            let row = j * (n + 1);
            let diag = gram[row + j];
            if diag.abs() < 1e-14 {
                return;
            }
            for k in j..=n {
                gram[row + k] /= diag;
            }
            for i in 0..n {
                if i != j {
                    let other = i * (n + 1);
                    let factor = gram[other + j];
                    for k in j + 1..=n {
                        gram[other + k] -= factor * gram[row + k];
                    }
                }
            }
        }
        self.kernel = delays
            .into_iter()
            .enumerate()
            .map(|(i, d)| (d, (gram[i * (n + 1) + n] as f32).clamp(-3., 3.)))
            .collect();
    }
}
// Matching pursuit estimates early reflections. The final 20 ms are excluded from fitting:
// a near-end voice may correlate with one vowel in training but must not become an echo tap.
struct DirectPath {
    far: Vec<f32>,
    mic: [f32; HISTORY],
    model: EchoModel,
    fit_error: f32,
}
impl DirectPath {
    fn new() -> Self {
        Self {
            far: vec![0.; MAX_DELAY + HISTORY],
            mic: [0.; HISTORY],
            model: EchoModel::default(),
            fit_error: 1.,
        }
    }
    fn estimate(&self) -> EchoModel {
        let mut model = EchoModel::default();
        let n = HISTORY - HOLDOUT;
        let mut residual = self.mic;
        for _ in 0..TAPS {
            let power = residual[..n].iter().map(|v| v * v).sum::<f32>();
            if power < 1e-6 {
                break;
            }
            let score = |delay: usize, stride: usize| {
                let r = &self.far[MAX_DELAY - delay..][..n];
                let (mut xy, mut xx) = (0., 0.);
                for i in (0..n).step_by(stride) {
                    xy += r[i] * residual[i];
                    xx += r[i] * r[i];
                }
                xy * xy / (xx + 1e-9)
            };
            let (mut best, mut d) = (0., 0);
            for lag in (0..=MAX_DELAY).step_by(4) {
                let c = score(lag, 4);
                if c > best {
                    best = c;
                    d = lag;
                }
            }
            let (mut best, mut delay) = (0., d);
            for lag in d.saturating_sub(5)..=(d + 5).min(MAX_DELAY) {
                let c = score(lag, 1);
                if c > best {
                    best = c;
                    delay = lag;
                }
            }
            if best < power * 0.125 || model.taps.iter().any(|(d, _)| *d == delay) {
                break;
            }
            model.taps.push((delay, 0.));
            model.fit_gains(&self.far, &self.mic);
            for i in 0..n {
                residual[i] = self.mic[i] - model.predict(&self.far, i);
            }
        }
        model.refine(&self.far, &self.mic);
        model
    }
    fn feed(&mut self, far: &Block, mic: &Block, index: u64) -> (Block, f32) {
        self.far.copy_within(FRAME.., 0);
        let len = self.far.len();
        self.far[len - FRAME..].copy_from_slice(far);
        self.mic.copy_within(FRAME.., 0);
        self.mic[HISTORY - FRAME..].copy_from_slice(mic);
        let predicted: Block =
            std::array::from_fn(|i| self.model.predict(&self.far, HISTORY - FRAME + i));
        let residual: Block = std::array::from_fn(|i| mic[i] - predicted[i]);
        let raw = energy(mic);
        if index % 4 == 0
            && raw > 2e-7
            && energy(&residual) > raw * 0.00015
            && energy(&self.far) > 1e-7
        {
            let candidate = self.estimate();
            let validation = HISTORY - HOLDOUT..HISTORY;
            let old = self.model.error(&self.far, &self.mic, validation.clone());
            let new = candidate.error(&self.far, &self.mic, validation.clone());
            let baseline = self.mic[validation].iter().map(|v| v * v).sum::<f32>();
            if !candidate.taps.is_empty() && new < old * 0.94 && new < baseline * 0.35 {
                self.model = candidate;
                self.fit_error = new / (baseline + 1e-12);
                let p: Block =
                    std::array::from_fn(|i| self.model.predict(&self.far, HISTORY - FRAME + i));
                return (std::array::from_fn(|i| mic[i] - p[i]), energy(&p));
            }
        }
        (residual, energy(&predicted))
    }
}
pub struct Duplex {
    apm: sonora::AudioProcessing,
    vad: earshot::VoiceActivityDetector,
    direct: DirectPath,
    gate: Gate,
    far_tail: u8,
    pub metrics: Metrics,
    pub levels: Levels,
}
impl Duplex {
    pub fn new() -> Result<Self, String> {
        let config = sonora::Config {
            echo_canceller: Some(Default::default()),
            ..Default::default()
        };
        let apm = sonora::AudioProcessing::builder()
            .config(config)
            .capture_config(sonora::StreamConfig::new(RATE as u32, 1))
            .render_config(sonora::StreamConfig::new(RATE as u32, 1))
            .build();
        Ok(Self {
            apm,
            vad: earshot::VoiceActivityDetector::new(earshot::VoiceActivityProfile::LBR),
            direct: DirectPath::new(),
            gate: Gate::new(),
            far_tail: 0,
            metrics: Metrics::default(),
            levels: Levels::default(),
        })
    }
    pub fn frame(&mut self, far: &Block, mic: &Block) -> Result<Option<Event>, String> {
        let mut nonlinear = [0.; FRAME];
        let mut render = [0.; FRAME];
        self.apm
            .process_render_f32(&[far], &mut [&mut render])
            .map_err(|e| e.to_string())?;
        self.apm
            .process_capture_f32(&[mic], &mut [&mut nonlinear])
            .map_err(|e| e.to_string())?;
        let m = &mut self.metrics;
        let (direct, predicted) = self.direct.feed(far, mic, m.frames);
        let locked = !self.direct.model.taps.is_empty();
        if let Some((d, _)) = self.direct.model.taps.first() {
            m.estimated_delay_ms = Some(*d as f32 / 16.);
        }
        // Keep all PCM sent to recognition on the capture clock. AEC3's delayed nonlinear
        // signal is evidence for the gate only; switching to it would shift the utterance.
        let clean = direct;
        let raw = energy(mic);
        let residual = energy(&clean);
        let pcm = clean.map(|s| (s.clamp(-1., 1.) * 32767.).round() as i16);
        let voiced = self.vad.predict_16khz(&pcm).map_err(|e| e.to_string())?;
        let leakage = (self.direct.fit_error * 5.).clamp(0.0016, 0.20);
        self.far_tail = if energy(far) > 1e-7 {
            30
        } else {
            self.far_tail.saturating_sub(1)
        };
        let nonlinear_power = energy(&nonlinear);
        let nonlinear_veto = locked
            && self.far_tail > 0
            && self.direct.fit_error > 0.0001
            && nonlinear_power < (raw * 0.004).max((raw * 0.06).min(2.0e-6));
        let echo = (locked && predicted > 1e-7 && residual < predicted * leakage) || nonlinear_veto;
        let speech = voiced && residual > 0.0018f32.powi(2) && !echo;
        self.levels = Levels {
            mic_dbfs: db(raw as f64),
            estimated_echo_dbfs: db(predicted as f64),
            linear_residual_dbfs: db(residual as f64),
            aec3_dbfs: db(energy(&nonlinear) as f64),
            holdout_error: self.direct.fit_error,
            path_taps: self.direct.model.taps.len(),
            last_speech: speech,
        };
        if energy(far) > 1e-7 {
            m.reference_frames += 1;
        }
        if echo {
            m.echo_rejected_frames += 1;
        }
        if speech {
            m.speech_frames += 1;
        }
        m.mic_energy += f64::from(raw);
        m.clean_energy += f64::from(residual);
        m.frames += 1;
        Ok(self.gate.update(m.frames - 1, speech, pcm))
    }
    pub fn finish(&mut self) -> Option<Event> {
        self.gate.finish(self.metrics.frames * 10)
    }
}

pub fn probe(args: &[String]) -> Result<String, String> {
    let [far, mic, opts @ ..] = args else {
        return Err("probe-duplex FAR.wav MIC.wav [--segments-dir NEW_DIR] [--trace]".into());
    };
    let mut options = opts.iter();
    let mut dir = None;
    let mut trace = false;
    while let Some(o) = options.next() {
        match o.as_str() {
            "--trace" => trace = true,
            "--segments-dir" => dir = Some(Path::new(options.next().ok_or("Нет каталога")?)),
            _ => return Err("Неизвестный параметр probe-duplex".into()),
        }
    }
    let load = |p: &str| -> Result<Vec<Block>, String> {
        Ok(normalized(&Wav::parse(&crate::voice::read_wav(
            Path::new(p),
        )?)?))
    };
    let far = load(far)?;
    let mic = load(mic)?;
    if let Some(d) = dir {
        std::fs::create_dir(d).map_err(|e| format!("Нужен новый каталог: {e}"))?;
    }
    let mut engine = Duplex::new()?;
    let mut segments = vec![];
    let mut accept = |event: Event| -> Result<(), String> {
        if let Event::End(segment, samples) = event {
            if let Some(d) = dir {
                let wav = Wav::encode_mono(RATE as u32, &samples)?;
                std::fs::write(
                    d.join(format!("utterance-{:03}.wav", segments.len() + 1)),
                    wav,
                )
                .map_err(|e| e.to_string())?;
            }
            segments.push(segment);
        }
        Ok(())
    };
    let mut levels = vec![];
    for (i, frame) in mic.iter().enumerate() {
        if let Some(e) = engine.frame(far.get(i).unwrap_or(&[0.; FRAME]), frame)? {
            accept(e)?;
        }
        if trace && i % 10 == 0 {
            levels.push((i * 10, engine.levels.clone()));
        }
    }
    if let Some(e) = engine.finish() {
        accept(e)?;
    }
    let m = &engine.metrics;
    Ok(serde_json::json!({"sample_rate":RATE,"frame_ms":10,"segments":segments,"metrics":m,"levels":levels,
        "mic_dbfs":db(m.mic_energy/m.frames.max(1) as f64),"clean_dbfs":db(m.clean_energy/m.frames.max(1) as f64)}).to_string())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn late_barge_in_still_delivers_the_first_syllable_to_stt() {
        let mut gate = Gate::new();
        let mut received = None;
        let mut starts = 0;
        for i in 0..170 {
            let voiced = (75..105).contains(&i);
            let mut pcm = [0; FRAME];
            if (50..105).contains(&i) {
                pcm.fill(1234);
            }
            if let Some(event) = gate.update(i, voiced, pcm) {
                match event {
                    Event::Start => starts += 1,
                    Event::End(seg, wav) => received = Some((seg, wav)),
                }
            }
        }
        let (segment, wav) = received.unwrap();
        assert_eq!(starts, 1);
        assert_eq!(segment.trigger_ms, 830);
        assert!(segment.start_ms <= 500);
        let first = wav.iter().position(|s| *s == 1234).unwrap();
        assert_eq!(segment.start_ms as usize * 16 + first, 8000);
    }
    #[test]
    fn variable_rate_callbacks_preserve_sample_count_and_level() {
        for rate in [8000, 16000, 22050, 44100, 48000, 96000] {
            let mut r = Resampler::new(rate);
            let mut count = 0;
            for _ in 0..rate {
                r.sample(0.25, |b| {
                    assert!(b.iter().all(|s| (s - 0.25).abs() < 1e-6));
                    count += 1;
                });
            }
            assert_eq!(count, 100);
        }
    }
    #[test]
    fn dry_speech_keeps_the_capture_clock_and_reaches_one_utterance() {
        let mut engine = Duplex::new().unwrap();
        let mut input = vec![];
        let mut accepted = vec![];
        let mut starts = 0;
        for frame in 0..220 {
            let mic = std::array::from_fn(|i| {
                let t = (frame * 160 + i) as f32 / 16000.;
                if (0.38..1.42).contains(&t) {
                    let phase = std::f32::consts::TAU * (137. * t + 1.7 * (t * 8.).sin());
                    0.09 * (phase.sin() + 0.42 * (3. * phase).sin() + 0.23 * (9. * phase).sin())
                        * (0.65 + 0.35 * (t * 26.).sin())
                } else {
                    0.
                }
            });
            input.extend(mic.map(|x| (x * 32767.).round() as i16));
            match engine.frame(&[0.; FRAME], &mic).unwrap() {
                Some(Event::Start) => starts += 1,
                Some(Event::End(s, wav)) => accepted.push((s, wav)),
                _ => {}
            }
        }
        assert_eq!(starts, 1);
        assert_eq!(accepted.len(), 1);
        let (s, wav) = &accepted[0];
        let start = s.start_ms as usize * 16;
        assert_eq!(wav.as_slice(), &input[start..start + wav.len()]);
    }
}
