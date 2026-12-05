use crate::voice::Wav;
use std::f32::consts::TAU;
use std::path::Path;

pub const VOWELS: [&str; 5] = ["aa", "ih", "ou", "ee", "oh"];
pub(super) fn channel(name: &str) -> Option<usize> {
    let name = name.trim().to_lowercase();
    let suffix = name.rsplit_once('.').map_or(name.as_str(), |(_, s)| s);
    let plain = suffix
        .strip_prefix("vrc.v_")
        .or_else(|| suffix.strip_prefix("viseme_"))
        .or_else(|| suffix.strip_prefix("fcl_mth_"))
        .or_else(|| suffix.strip_prefix("mouth_"))
        .unwrap_or(suffix);
    match plain {
        "aa" | "a" | "ah" | "あ" => Some(0),
        "ih" | "i" | "い" => Some(1),
        "ou" | "u" | "uh" | "う" => Some(2),
        "ee" | "e" | "え" => Some(3),
        "oh" | "o" | "お" => Some(4),
        "jawopen" | "mouthopen" | "jaw_open" => Some(5),
        _ => None,
    }
}
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SpeechPose {
    pub vowels: [f32; 5],
    pub nod: f32,
    pub sway: f32,
}
impl SpeechPose {
    pub fn opening(&self) -> f32 {
        self.vowels
            .iter()
            .zip([1., 0.45, 0.55, 0.65, 0.85])
            .map(|(w, a)| w * a)
            .sum::<f32>()
            .clamp(0., 1.)
    }
}
struct AcousticFrame {
    vowels: [f32; 5],
    formants: [f32; 2],
}
pub struct SpeechTrack {
    frames: Vec<AcousticFrame>,
    seconds: f64,
}
impl SpeechTrack {
    pub fn analyze(wav: &Wav) -> Self {
        const RATE: usize = 8000;
        const HOP: usize = 160;
        const WINDOW: usize = 240;
        let n = wav.samples.len() / wav.channels;
        let seconds = n as f64 / f64::from(wav.rate);
        let mut mono = Vec::with_capacity((seconds * RATE as f64).ceil() as usize);
        for k in 0..(n as u64 * RATE as u64).div_ceil(u64::from(wav.rate)) {
            let lo = (k * u64::from(wav.rate) / RATE as u64) as usize;
            let hi = (((k + 1) * u64::from(wav.rate) / RATE as u64) as usize).min(n);
            let src = &wav.samples[lo * wav.channels..hi * wav.channels];
            mono.push(src.iter().map(|&x| f32::from(x)).sum::<f32>() / (32768. * src.len() as f32));
        }
        let hann: [f32; WINDOW] =
            std::array::from_fn(|i| 0.5 - 0.5 * (TAU * i as f32 / (WINDOW - 1) as f32).cos());
        // The short-time LPC envelope estimates broad vowel resonances independently of pitch.
        let basis: Vec<[(f32, f32); 11]> = (0..65)
            .map(|i| {
                std::array::from_fn(|k| {
                    (TAU * (180. + i as f32 * 45.) * k as f32 / RATE as f32).sin_cos()
                })
            })
            .collect();
        let mut frames = Vec::new();
        for center in (0..mono.len()).step_by(HOP) {
            let mut buf = [0.; WINDOW];
            let mut power = 0.;
            let mut last = 0.;
            for (i, s) in buf.iter_mut().enumerate() {
                let x = (center + i)
                    .checked_sub(WINDOW / 2)
                    .and_then(|j| mono.get(j))
                    .copied()
                    .unwrap_or(0.);
                power += x * x * hann[i];
                *s = (x - 0.94 * last) * hann[i];
                last = x;
            }
            let rms = (power / (WINDOW as f32 * 0.5)).sqrt();
            let gain = ((rms - 0.0025).max(0.) * 8.).sqrt().clamp(0., 1.);
            if gain == 0. {
                frames.push(AcousticFrame {
                    vowels: [0.; 5],
                    formants: [0.; 2],
                });
                continue;
            }
            let r: [f32; 11] =
                std::array::from_fn(|lag| buf[lag..].iter().zip(&buf).map(|(a, b)| a * b).sum());
            let mut a = [0.; 11];
            a[0] = 1.;
            let mut error = r[0] * 1.001 + 1e-10;
            for i in 1..=10 {
                let k = (-(r[i] + (1..i).map(|j| a[j] * r[i - j]).sum::<f32>()) / error)
                    .clamp(-0.98, 0.98);
                let old = a;
                for j in 1..i {
                    a[j] += k * old[i - j];
                }
                a[i] = k;
                error = (error * (1. - k * k)).max(1e-10);
            }
            let env: Vec<_> = basis
                .iter()
                .map(|bins| {
                    let (mut re, mut im) = (0., 0.);
                    for (&a, &(s, c)) in a.iter().zip(bins) {
                        re += a * c;
                        im += a * s;
                    }
                    1. / (re * re + im * im + 1e-8)
                })
                .collect();
            let peak = |lo: f32, hi: f32| {
                let range = (1..env.len() - 1).filter(|&i| {
                    let f = 180. + 45. * i as f32;
                    f >= lo && f <= hi
                });
                let peaks: Vec<_> = range
                    .clone()
                    .filter(|&i| env[i] >= env[i - 1] && env[i] >= env[i + 1])
                    .collect();
                let strongest = peaks.iter().map(|&i| env[i]).fold(0f32, f32::max);
                let best = peaks
                    .into_iter()
                    .find(|&i| env[i] >= strongest * 0.10)
                    .or_else(|| range.max_by(|&a, &b| env[a].total_cmp(&env[b])))
                    .unwrap();
                180. + 45. * best as f32
            };
            let f1 = peak(225., 935.);
            let f2 = peak((f1 + 170.).max(720.), 2950.);
            let scores = [
                (760., 1380.),
                (300., 2350.),
                (360., 880.),
                (500., 2050.),
                (525., 1030.),
            ]
            .map(|(x, y)| {
                (-0.5
                    * ((f1 / x).ln().powi(2) / 0.24f32.powi(2)
                        + (f2 / y).ln().powi(2) / 0.21f32.powi(2)))
                .exp()
            });
            let sum = scores.iter().sum::<f32>().max(1e-12);
            frames.push(AcousticFrame {
                vowels: scores.map(|v| gain * v / sum),
                formants: [f1, f2],
            });
        }
        Self { frames, seconds }
    }
    pub fn at(&self, sec: f64) -> SpeechPose {
        if !sec.is_finite() || sec < 0. || sec >= self.seconds {
            return SpeechPose::default();
        }
        let pos = sec * 50.;
        let i = pos as usize;
        let mix = pos.fract() as f32;
        let a = self.frames.get(i).map(|f| f.vowels).unwrap_or_default();
        let b = self.frames.get(i + 1).map(|f| f.vowels).unwrap_or_default();
        let vowels = std::array::from_fn(|k| a[k] + (b[k] - a[k]) * mix);
        let level = vowels.iter().sum::<f32>();
        let t = sec as f32;
        SpeechPose {
            vowels,
            nod: level * (0.017 + 0.024 * (t * 6.3).sin()),
            sway: level * 0.014 * (t * 3.7).sin(),
        }
    }
}

pub fn inspect_speech(args: &[String]) -> Result<String, String> {
    const HELP:&str="inspect-speech MODEL|mannequin WAV [--time-ms 0,100,300] [--outfit 01] [--pose front|back]";
    let path = Path::new(args.first().ok_or(HELP)?);
    let wav = Wav::parse(&super::rig::read(
        Path::new(args.get(1).ok_or(HELP)?),
        crate::voice::MAX_WAV,
    )?)?;
    let track = SpeechTrack::analyze(&wav);
    let mut times = vec![0u64];
    let mut state = crate::Companion::default();
    for pair in args[2..].chunks(2) {
        let [k, v] = pair else {
            return Err(HELP.into());
        };
        match k.as_str() {
            "--time-ms" => {
                times = v
                    .split(',')
                    .take(257)
                    .map(|s| s.parse().map_err(|_| HELP))
                    .collect::<Result<_, _>>()?
            }
            "--outfit" => state.wear(crate::Outfit::parse(v).ok_or(HELP)?),
            "--pose" => {
                state.pose = match v.as_str() {
                    "front" => crate::Pose::Front,
                    "back" => crate::Pose::Back,
                    _ => return Err(HELP.into()),
                }
            }
            _ => return Err(HELP.into()),
        }
    }
    if times.len() > 256 {
        return Err("Не более 256 временных точек".into());
    }
    let mut rig = if path == Path::new("mannequin") {
        None
    } else {
        Some(super::Rig::open(path)?)
    };
    let mut frames = vec![];
    for ms in times {
        let speech = track.at(ms as f64 / 1000.);
        let mut metrics = serde_json::Value::Null;
        let model = if let Some(r) = &mut rig {
            r.speech = speech;
            r.evaluate(None, &state, None, None, Some(&mut metrics))
        } else {
            super::Model::speaking(&state, None, speech)
        };
        let hash = model
            .faces
            .iter()
            .flat_map(|f| f.vertices)
            .flat_map(|p| p.to_array())
            .flat_map(f32::to_le_bytes)
            .fold(0xcbf29ce484222325u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x100000001b3)
            });
        let formants = track.frames.get((ms / 20) as usize).map(|f| f.formants);
        frames.push(serde_json::json!({"time_ms":ms,"formants_hz":formants,"vowels":VOWELS.into_iter().zip(speech.vowels).collect::<std::collections::BTreeMap<_,_>>(),"jaw":speech.opening(),"nod":speech.nod,"sway":speech.sway,"geometry_fnv64":format!("{hash:016x}"),"pose_metrics":metrics}));
    }
    Ok(serde_json::json!({"duration":track.seconds,"interval_ms":20,"bindings":rig.as_ref().map(|r|r.speech_report()),"frames":frames}).to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn speech_track_is_quiet_in_pauses_and_varies_with_resonance() {
        for rate in [8000, 22050, 48000] {
            let samples = (0..rate)
                .map(|i| {
                    let t = i as f32 / rate as f32;
                    let (f1, f2) = if (0.10..0.36).contains(&t) {
                        (720., 1330.)
                    } else if (0.54..0.84).contains(&t) {
                        (275., 2410.)
                    } else {
                        return 0;
                    };
                    let sample = (1..28)
                        .map(|h| {
                            let f = h as f32 * 114.;
                            let resonator = |fc: f32| 1. / (1. + ((f - fc) / 85.).powi(2));
                            (resonator(f1) + resonator(f2)) * (TAU * t * f).sin()
                        })
                        .sum::<f32>();
                    (sample * 3500.) as i16
                })
                .collect();
            let t = SpeechTrack::analyze(&Wav {
                rate,
                channels: 1,
                samples,
            });
            for s in [-0.1, 0., 0.45, 0.93, 1., 1.3] {
                assert_eq!(t.at(s), SpeechPose::default());
            }
            let a = t.at(0.22);
            let i = t.at(0.7);
            assert!(a.opening() > 0.1 && i.opening() > 0.1);
            assert!(
                a.vowels[0] > i.vowels[0] && i.vowels[1] > a.vowels[1],
                "{rate}: {a:?} {i:?}"
            );
        }
    }
}
