use crate::voice::Wav;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, Sample, SampleFormat, SizedSample};
use std::sync::{
    atomic::{AtomicBool, AtomicU32, Ordering},
    mpsc, Arc, Mutex,
};
use std::time::Duration;

pub struct DeviceJob<T> {
    stop: Arc<AtomicBool>,
    rx: mpsc::Receiver<Result<T, String>>,
}
impl<T: Send + 'static> DeviceJob<T> {
    fn start(
        run: impl FnOnce(Arc<AtomicBool>) -> Result<T, String> + Send + 'static,
    ) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::Builder::new()
            .name("companion-device".into())
            .spawn(move || {
                let _ = tx.send(run(flag));
            })
            .map_err(|_| "Не удалось создать аудиопоток")?;
        Ok(Self { stop, rx })
    }
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }
    pub fn poll(&self) -> Option<Result<T, String>> {
        match self.rx.try_recv() {
            Ok(v) => Some(v),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Err("Аудиопоток закрыт".into())),
        }
    }
}
impl<T> Drop for DeviceJob<T> {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

pub type Spectrum = Arc<[AtomicU32; 5]>;

pub fn record(meter: Spectrum) -> Result<DeviceJob<Vec<u8>>, String> {
    DeviceJob::start(move |stop| {
        if stop.load(Ordering::Acquire) {
            return Err("Запись отпущена".into());
        }
        let dev = cpal::default_host()
            .default_input_device()
            .ok_or("Микрофон недоступен")?;
        let cfg = dev.default_input_config().map_err(|e| e.to_string())?;
        match cfg.sample_format() {
            SampleFormat::F32 => record_t::<f32>(&dev, cfg.config(), stop, meter),
            SampleFormat::I16 => record_t::<i16>(&dev, cfg.config(), stop, meter),
            SampleFormat::U16 => record_t::<u16>(&dev, cfg.config(), stop, meter),
            SampleFormat::I32 => record_t::<i32>(&dev, cfg.config(), stop, meter),
            _ => Err("Формат микрофона не поддерживается".into()),
        }
    })
}

fn record_t<T: SizedSample + Sample>(
    device: &cpal::Device,
    cfg: cpal::StreamConfig,
    stop: Arc<AtomicBool>,
    meter: Spectrum,
) -> Result<Vec<u8>, String>
where
    f32: FromSample<T>,
{
    let rate = cfg.sample_rate.0;
    let channels = cfg.channels as usize;
    if !(8000..=192000).contains(&rate) || channels == 0 {
        return Err("Неподдерживаемая частота микрофона".into());
    }
    let max = rate as usize * 30;
    let samples = Arc::new(Mutex::new(Vec::with_capacity(max)));
    let output = samples.clone();
    let cutoff = [180., 450., 1100., 2800.].map(|hz| 1. - (-std::f32::consts::TAU * hz / rate as f32).exp());
    let mut low = [0.;4];
    let flag = stop.clone();
    let (tx, rx) = mpsc::channel();
    let stream = device
        .build_input_stream(
            &cfg,
            move |input: &[T], _| {
                if flag.load(Ordering::Acquire) {
                    return;
                }
                if let Ok(mut out) = output.lock() {
                    let remaining = max - out.len();
                    let mut peaks = [0.0_f32;5];
                    for frame in input.chunks_exact(channels).take(remaining) {
                        let value = frame.iter().map(|v| f32::from_sample(*v)).sum::<f32>()
                            / channels as f32;
                        out.push((value.clamp(-1., 1.) * 32767.).round() as i16);
                        let mut previous = 0.;
                        for i in 0..4 {
                            low[i] += cutoff[i] * (value - low[i]);
                            peaks[i] = peaks[i].max((low[i] - previous).abs());
                            previous = low[i];
                        }
                        peaks[4] = peaks[4].max((value - previous).abs());
                    }
                    for (bin, peak) in meter.iter().zip(peaks) { bin.store(peak.to_bits(), Ordering::Relaxed); }
                    if out.len() == max {
                        flag.store(true, Ordering::Release);
                    }
                }
            },
            move |e| {
                let _ = tx.send(e.to_string());
            },
            None,
        )
        .map_err(|e| e.to_string())?;
    if !stop.load(Ordering::Acquire) {
        stream.play().map_err(|e| e.to_string())?;
    }
    while !stop.load(Ordering::Acquire) {
        if let Ok(e) = rx.recv_timeout(Duration::from_millis(15)) {
            return Err(e);
        }
    }
    drop(stream);
    let out = samples.lock().map_err(|_| "Ошибка записи")?;
    Wav::encode_mono(rate, &out)
}

/// A knuckle on a pane: a click and a few short ringing tones of the glass, gone within a tenth
/// of a second.
pub fn knock(volume: f32, pitch: f32, reference: super::listening::Reference) -> Result<Music, String> {
    let rate = 24_000u32;
    let tones = [(420f32, 0.9f32, 0.030f32), (1180., 0.6, 0.022), (2350., 0.45, 0.014), (3900., 0.25, 0.008)];
    let mut seed = 7u32;
    let mut wave: Vec<f32> = (0..(rate as f32 * 0.18) as usize)
        .map(|sample| {
            let t = sample as f32 / rate as f32;
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let noise = (seed >> 8) as f32 / 8_388_608. - 1.;
            let mut value = noise * 0.5 * (-t / 0.002).exp();
            for (tone, level, fade) in tones {
                value += level * (std::f32::consts::TAU * tone * pitch * t).sin() * (-t / fade).exp();
            }
            value * (t / 0.0005).min(1.)
        })
        .collect();
    let peak = wave.iter().fold(0f32, |peak, v| peak.max(v.abs())).max(1e-6);
    for v in &mut wave {
        *v *= 0.8 / peak;
    }
    let samples = wave.into_iter().map(|v| (v * volume.clamp(0., 1.) * 24_000.) as i16).collect();
    Music::play(Wav { rate, channels: 1, samples }, reference)
}

pub fn hammer_squeak(reference: super::listening::Reference) -> Result<Music, String> {
    let rate = 24_000;
    let samples = (0..rate / 8).map(|sample| {
        let t = sample as f32 / rate as f32;
        let phase = std::f32::consts::TAU * (1100. * t - 2800. * t * t);
        let envelope = (t * 650.).min(1.) * (-31. * t).exp();
        ((phase.sin() + 0.26 * (phase * 2.).sin()) * 6_000. * envelope) as i16
    }).collect();
    Music::play(Wav { rate, channels: 1, samples }, reference)
}

pub fn play(bytes: Vec<u8>, reference: super::listening::Reference) -> Result<Music, String> {
    let start = Start::default();
    let track = Arc::new(std::sync::OnceLock::new());
    let set = track.clone();
    let job = play_source(
        move || {
            let wav = Wav::parse(&bytes)?;
            let _ = set.set(super::SpeechTrack::analyze(&wav));
            Ok(wav)
        },
        Some(start.clone()),
        reference,
    )?;
    Ok(Music {
        job,
        start,
        track: Some(track),
    })
}
type Start = Arc<std::sync::OnceLock<std::time::Instant>>;
pub struct Music {
    pub job: DeviceJob<()>,
    start: Start,
    track: Option<Arc<std::sync::OnceLock<super::SpeechTrack>>>,
}
impl Music {
    #[cfg(test)]
    pub(super) fn simulated_speech(wav: &Wav, time: std::time::Instant) -> Self {
        let start = Start::default();
        start.set(time).unwrap();
        let track = Arc::new(std::sync::OnceLock::new());
        assert!(track.set(super::SpeechTrack::analyze(wav)).is_ok());
        let (_, rx) = mpsc::channel();
        Self {
            job: DeviceJob {
                stop: Default::default(),
                rx,
            },
            start,
            track: Some(track),
        }
    }
    pub fn speech_at(&self, now: std::time::Instant) -> super::SpeechPose {
        if self.job.stop.load(Ordering::Acquire) {
            return Default::default();
        }
        self.scheduled_start()
            .and_then(|s| now.checked_duration_since(s))
            .zip(self.track.as_ref().and_then(|c| c.get()))
            .map_or_else(Default::default, |(t, track)| track.at(t.as_secs_f64()))
    }
    pub fn scheduled_start(&self) -> Option<std::time::Instant> {
        self.start.get().copied()
    }
    pub fn elapsed(&self) -> f32 {
        self.start.get().map_or(0., |t| t.elapsed().as_secs_f32())
    }
    pub fn play(wav: Wav, reference: super::listening::Reference) -> Result<Self, String> {
        let start = Start::default();
        let job = play_source(move || Ok(wav), Some(start.clone()), reference)?;
        Ok(Self {
            job,
            start,
            track: None,
        })
    }
}
fn play_source(
    source: impl FnOnce() -> Result<Wav, String> + Send + 'static,
    start: Option<Start>,
    reference: super::listening::Reference,
) -> Result<DeviceJob<()>, String> {
    DeviceJob::start(move |stop| {
        let wav = source()?;
        if stop.load(Ordering::Acquire) {
            return Ok(());
        }
        let dev = cpal::default_host()
            .default_output_device()
            .ok_or("Устройство вывода недоступно")?;
        let cfg = dev.default_output_config().map_err(|e| e.to_string())?;
        match cfg.sample_format() {
            SampleFormat::F32 => play_t::<f32>(&dev, cfg.config(), wav, stop, start, reference),
            SampleFormat::I16 => play_t::<i16>(&dev, cfg.config(), wav, stop, start, reference),
            SampleFormat::U16 => play_t::<u16>(&dev, cfg.config(), wav, stop, start, reference),
            SampleFormat::I32 => play_t::<i32>(&dev, cfg.config(), wav, stop, start, reference),
            _ => Err("Формат устройства вывода не поддерживается".into()),
        }
    })
}

fn play_t<T: SizedSample + FromSample<f32>>(
    device: &cpal::Device,
    cfg: cpal::StreamConfig,
    wav: Wav,
    stop: Arc<AtomicBool>,
    start: Option<Start>,
    reference: super::listening::Reference,
) -> Result<(), String>
where
    f32: FromSample<T>,
{
    let frames = wav.samples.len() / wav.channels;
    let channels = cfg.channels as usize;
    if channels == 0 || cfg.sample_rate.0 == 0 {
        return Err("Некорректная конфигурация вывода".into());
    }
    let step = wav.rate as f64 / cfg.sample_rate.0 as f64;
    let mut pos = 0f64;
    let (tx, rx) = mpsc::channel();
    let err = tx.clone();
    let mut reported = false;
    let flag = stop.clone();
    let mut tap = super::listening::Packetizer::new(cfg.sample_rate.0);
    let stream = device
        .build_output_stream(
            &cfg,
            move |out: &mut [T], info| {
                if let Some(start) = &start {
                    start.get_or_init(|| {
                        let ts = info.timestamp();
                        std::time::Instant::now()
                            + ts.playback.duration_since(&ts.callback).unwrap_or_default()
                    });
                }
                fill_buffer(
                    &wav,
                    out,
                    channels,
                    step,
                    &mut pos,
                    flag.load(Ordering::Acquire),
                );
                let ts = info.timestamp();
                reference.render(&mut tap, out, channels, ts.callback, ts.playback);
                if pos >= frames as f64 && !reported {
                    reported = true;
                    let ts = info.timestamp();
                    let latency = ts.playback.duration_since(&ts.callback).unwrap_or_default();
                    let buffer = Duration::from_secs_f64(
                        out.len() as f64 / channels as f64 / f64::from(cfg.sample_rate.0),
                    );
                    let _ = tx.send(Ok(latency + buffer));
                }
            },
            move |e| {
                let _ = err.send(Err(e.to_string()));
            },
            None,
        )
        .map_err(|e| e.to_string())?;
    stream.play().map_err(|e| e.to_string())?;
    while !stop.load(Ordering::Acquire) {
        if let Ok(event) = rx.recv_timeout(Duration::from_millis(15)) {
            let until = std::time::Instant::now() + event?;
            while std::time::Instant::now() < until && !stop.load(Ordering::Acquire) {
                std::thread::sleep(Duration::from_millis(5));
            }
            break;
        }
    }
    Ok(())
}
fn fill_buffer<T: SizedSample + FromSample<f32>>(
    wav: &Wav,
    out: &mut [T],
    channels: usize,
    step: f64,
    pos: &mut f64,
    stopped: bool,
) {
    let frames = wav.samples.len() / wav.channels;
    for frame in out.chunks_exact_mut(channels) {
        let i = *pos as usize;
        if i >= frames || stopped {
            frame.fill(T::from_sample(0.));
            continue;
        }
        for (c, dest) in frame.iter_mut().enumerate() {
            let sample = |index: usize| {
                let a = index * wav.channels;
                if channels == 1 && wav.channels == 2 {
                    (wav.samples[a] as f32 + wav.samples[a + 1] as f32) / 65536.
                } else {
                    wav.samples[a + c.min(wav.channels - 1)] as f32 / 32768.
                }
            };
            let f = (*pos - i as f64) as f32;
            *dest = T::from_sample(sample(i) * (1. - f) + sample((i + 1).min(frames - 1)) * f);
        }
        *pos += step;
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn articulation_waits_for_the_scheduled_sample_and_detaches_on_stop() {
        let now = std::time::Instant::now();
        let wav = Wav {
            rate: 8000,
            channels: 1,
            samples: (0..8000)
                .map(|i| ((i as f32 * 0.42).sin() * 8000.) as i16)
                .collect(),
        };
        let music = Music::simulated_speech(&wav, now + Duration::from_millis(150));
        assert_eq!(music.speech_at(now), Default::default());
        assert!(music.speech_at(now + Duration::from_millis(350)).opening() > 0.1);
        assert_eq!(
            music.speech_at(now + Duration::from_millis(1150)),
            Default::default()
        );
        music.job.stop();
        assert_eq!(
            music.speech_at(now + Duration::from_millis(350)),
            Default::default()
        );
    }
    #[test]
    fn fake_output_resamples_stereo_and_silences_on_stop() {
        let wav = Wav {
            rate: 8000,
            channels: 2,
            samples: vec![8192, 0, 16384, 0, 24576, 0],
        };
        let mut pos = 0.;
        let mut output = [0f32; 4];
        fill_buffer(&wav, &mut output, 1, 0.5, &mut pos, false);
        assert_eq!(output, [0.125, 0.1875, 0.25, 0.3125]);
        assert_eq!(pos, 2.);
        fill_buffer(&wav, &mut output, 1, 0.5, &mut pos, true);
        assert_eq!(output, [0.; 4]);
        assert_eq!(pos, 2.);
    }
}
