use crate::duplex::{Block, Duplex, Event, Resampler, RATE};
use cpal::{
    traits::{DeviceTrait, HostTrait, StreamTrait},
    FromSample, Sample, SampleFormat, SizedSample, StreamInstant,
};
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, SyncSender},
        Arc, RwLock,
    },
    time::{Duration, Instant},
};

#[derive(Clone, Copy)]
struct Packet {
    at: Instant,
    block: Block,
    render: bool,
}
#[derive(Clone)]
struct Sink {
    tx: SyncSender<Packet>,
    lost: Arc<AtomicU64>,
}
impl Sink {
    fn send(&self, p: Packet) {
        if self.tx.try_send(p).is_err() {
            self.lost.fetch_add(1, Ordering::Relaxed);
        }
    }
}
#[derive(Default, Clone)]
pub struct Reference(Arc<RwLock<Option<Sink>>>);
impl Reference {
    pub fn render<T: SizedSample>(
        &self,
        clock: &mut Packetizer,
        output: &[T],
        channels: usize,
        callback: StreamInstant,
        playback: StreamInstant,
    ) where
        f32: FromSample<T>,
    {
        let sink = self.0.try_read().ok().and_then(|s| s.clone());
        if let Some(sink) = sink {
            clock.push(output, channels, callback, playback, |at, block| {
                sink.send(Packet {
                    at,
                    block,
                    render: true,
                })
            });
        }
    }
}
pub struct Packetizer {
    resampler: Resampler,
    origin: Option<(StreamInstant, Instant)>,
    next: Option<Instant>,
    expected: Option<Instant>,
    rate: u32,
}
impl Packetizer {
    pub fn new(rate: u32) -> Self {
        Self {
            resampler: Resampler::new(rate),
            origin: None,
            next: None,
            expected: None,
            rate,
        }
    }
    fn push<T: SizedSample>(
        &mut self,
        buffer: &[T],
        channels: usize,
        callback: StreamInstant,
        device: StreamInstant,
        mut send: impl FnMut(Instant, Block),
    ) where
        f32: FromSample<T>,
    {
        let (base, local) = *self
            .origin
            .get_or_insert_with(|| (callback, Instant::now()));
        let at = if let Some(d) = device.duration_since(&base) {
            local + d
        } else {
            local
                .checked_sub(base.duration_since(&device).unwrap_or_default())
                .unwrap_or(local)
        };
        if self
            .expected
            .is_none_or(|prev| prev.max(at) - prev.min(at) > Duration::from_millis(4))
        {
            self.resampler = Resampler::new(self.rate);
            self.next = Some(at);
        }
        self.expected =
            Some(at + Duration::from_secs_f64((buffer.len() / channels) as f64 / self.rate as f64));
        let next = self.next.as_mut().unwrap();
        for frame in buffer.chunks_exact(channels) {
            let x = frame.iter().map(|&s| f32::from_sample(s)).sum::<f32>() / channels as f32;
            self.resampler.sample(x, |block| {
                send(*next, block);
                *next += Duration::from_millis(10);
            });
        }
    }
}
struct Timeline {
    origin: Instant,
    slots: Vec<(u64, f32)>,
}
impl Timeline {
    fn new() -> Self {
        Self {
            origin: Instant::now()
                .checked_sub(Duration::from_secs(2))
                .unwrap_or_else(Instant::now),
            slots: vec![(u64::MAX, 0.); 2 * RATE],
        }
    }
    fn index(&self, at: Instant) -> u64 {
        (at.saturating_duration_since(self.origin).as_secs_f64() * RATE as f64).round() as u64
    }
    fn mix(&mut self, p: Packet) {
        let start = self.index(p.at);
        let cap = self.slots.len();
        for (i, &x) in p.block.iter().enumerate() {
            let t = start + i as u64;
            let slot = &mut self.slots[t as usize % cap];
            if slot.0 == t {
                slot.1 += x;
            } else {
                *slot = (t, x);
            }
        }
    }
    fn block(&self, at: Instant) -> Block {
        let start = self.index(at);
        std::array::from_fn(|i| {
            let t = start + i as u64;
            let (k, x) = self.slots[t as usize % self.slots.len()];
            if k == t {
                x.clamp(-1., 1.)
            } else {
                0.
            }
        })
    }
}
pub enum Heard {
    Ready,
    Start(u64, Instant),
    End(u64, Vec<i16>),
    Gap,
    Error(String),
}
pub struct Listener {
    quit: Arc<AtomicBool>,
    rx: Receiver<Heard>,
    reference: Reference,
    pub lost: Arc<AtomicU64>,
}
impl Drop for Listener {
    fn drop(&mut self) {
        self.quit.store(true, Ordering::Release);
        if let Ok(mut g) = self.reference.0.write() {
            *g = None;
        }
    }
}
impl Listener {
    pub fn start(reference: Reference) -> Result<Self, String> {
        let (tx, packets) = mpsc::sync_channel(96);
        let (events, rx) = mpsc::sync_channel(8);
        let quit = Arc::new(AtomicBool::new(false));
        let flag = quit.clone();
        let lost = Arc::new(AtomicU64::new(0));
        let sink = Sink {
            tx,
            lost: lost.clone(),
        };
        let input = sink.clone();
        std::thread::Builder::new()
            .name("companion-duplex".into())
            .spawn(move || {
                if let Err(e) = listen(input, packets, &events, &flag) {
                    let _ = events.try_send(Heard::Error(e));
                }
            })
            .map_err(|_| "Не удалось создать поток микрофона")?;
        *reference
            .0
            .write()
            .map_err(|_| "Недоступен ответный аудиоканал")? = Some(sink);
        Ok(Self {
            quit,
            rx,
            reference,
            lost,
        })
    }
    pub fn poll(&self) -> Option<Heard> {
        match self.rx.try_recv() {
            Ok(e) => Some(e),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Heard::Error("Поток микрофона завершился".into())),
        }
    }
}
fn listen(
    sink: Sink,
    packets: Receiver<Packet>,
    events: &SyncSender<Heard>,
    quit: &AtomicBool,
) -> Result<(), String> {
    let dev = cpal::default_host()
        .default_input_device()
        .ok_or("Микрофон недоступен")?;
    let cfg = dev.default_input_config().map_err(|e| e.to_string())?;
    let (er, err) = mpsc::sync_channel(1);
    let stream = match cfg.sample_format() {
        SampleFormat::F32 => input_stream::<f32>(&dev, cfg.config(), sink.clone(), er),
        SampleFormat::I16 => input_stream::<i16>(&dev, cfg.config(), sink.clone(), er),
        SampleFormat::U16 => input_stream::<u16>(&dev, cfg.config(), sink.clone(), er),
        SampleFormat::I32 => input_stream::<i32>(&dev, cfg.config(), sink.clone(), er),
        _ => return Err("Формат микрофона не поддерживается".into()),
    }?;
    let mut engine = Duplex::new()?;
    let mut timeline = Timeline::new();
    let mut pending: Option<Packet> = None;
    let mut sequence = 0u64;
    let mut lost = 0;
    stream.play().map_err(|e| e.to_string())?;
    events
        .try_send(Heard::Ready)
        .map_err(|_| "Слушатель закрыт")?;
    while !quit.load(Ordering::Acquire) {
        if let Ok(e) = err.try_recv() {
            return Err(e);
        }
        let dropped = sink.lost.load(Ordering::Relaxed);
        if dropped != lost {
            lost = dropped;
            pending = None;
            engine = Duplex::new()?;
            timeline = Timeline::new();
            while packets.try_recv().is_ok() {}
            events
                .try_send(Heard::Gap)
                .map_err(|_| "Переполнена очередь распознавания")?;
        }
        let p = match packets.recv_timeout(Duration::from_millis(15)) {
            Ok(v) => v,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => break,
        };
        if p.render {
            timeline.mix(p);
            continue;
        }
        let Some(mic) = pending.replace(p) else {
            continue;
        };
        if p.at.saturating_duration_since(mic.at) > Duration::from_millis(30) || p.at < mic.at {
            engine = Duplex::new()?;
            events
                .try_send(Heard::Gap)
                .map_err(|_| "Переполнена очередь распознавания")?;
            continue;
        }
        let far = timeline.block(mic.at);
        if let Some(event) = engine.frame(&far, &mic.block)? {
            let msg = match event {
                Event::Start => {
                    sequence += 1;
                    Heard::Start(sequence, mic.at + Duration::from_millis(10))
                }
                Event::End(_, pcm) => Heard::End(sequence, pcm),
            };
            events
                .try_send(msg)
                .map_err(|_| "Переполнена очередь реплик микрофона")?;
        }
    }
    Ok(())
}
fn input_stream<T: SizedSample>(
    dev: &cpal::Device,
    cfg: cpal::StreamConfig,
    sink: Sink,
    err: SyncSender<String>,
) -> Result<cpal::Stream, String>
where
    f32: FromSample<T>,
{
    let channels = cfg.channels as usize;
    let rate = cfg.sample_rate.0;
    if channels == 0 || !(8000..=192000).contains(&rate) {
        return Err("Неподдерживаемый формат микрофона".into());
    }
    let mut clock = Packetizer::new(rate);
    dev.build_input_stream(
        &cfg,
        move |buffer: &[T], info| {
            let ts = info.timestamp();
            clock.push(buffer, channels, ts.callback, ts.capture, |at, block| {
                sink.send(Packet {
                    at,
                    block,
                    render: false,
                })
            });
        },
        move |e| {
            let _ = err.try_send(e.to_string());
        },
        None,
    )
    .map_err(|e| e.to_string())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn simultaneous_speech_and_dance_are_mixed_at_device_time() {
        let mut t = Timeline::new();
        let now = Instant::now();
        t.mix(Packet {
            render: true,
            at: now,
            block: [0.25; 160],
        });
        t.mix(Packet {
            render: true,
            at: now + Duration::from_millis(5),
            block: [0.5; 160],
        });
        let a = t.block(now);
        assert_eq!(a[..80], [0.25; 80]);
        assert_eq!(a[80..], [0.75; 80]);
        let b = t.block(now + Duration::from_millis(10));
        assert_eq!(b[..80], [0.5; 80]);
        assert_eq!(b[80..], [0.; 80]);
    }
}
