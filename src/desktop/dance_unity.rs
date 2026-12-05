use super::{Motion, Track, MAX_AUDIO};
use glam::{Quat, Vec3};
use std::{collections::BTreeMap, path::Path};
use unity_rs_core::animation_clip::AnimationClip;

const SAMPLE_LIMIT: usize = 8_000_000;
const MUSCLE_BASE: u32 = 42;

pub(super) fn open(
    path: &Path, clip_id: Option<i64>, audio_id: Option<i64>, embedded_audio: bool,
) -> Result<(Motion, Option<crate::voice::Wav>), String> {
    let bundle = crate::package_bundle::open(path)?;
    let mut winner: Option<(String, AnimationClip)> = None;
    let slug = path.file_stem().and_then(|s| s.to_str()).unwrap_or("").to_lowercase();
    for object in bundle.objects().filter(|o| o.class_id() == 74) {
        if clip_id.is_some_and(|id| id != object.path_id()) {
            continue;
        }
        let clip = object.read_animation_clip(Default::default()).map_err(|e| e.to_string())?;
        if !clip.binding_constant.generic_bindings.iter().any(|b| b.type_id == 95 && b.custom_type == 8 && b.attribute >= MUSCLE_BASE) {
            continue;
        }
        let name = clip.name.to_lowercase();
        if winner.is_none() || name == slug || name.ends_with("_dance") {
            winner = Some((name, clip));
        }
    }
    let (_, clip) = winner.ok_or("В пакете нет подходящей анимации Humanoid")?;
    let motion = decode(clip)?;
    let mut sound = None;
    if embedded_audio {
        let object = bundle.objects()
            .filter(|o| o.class_id() == 83 && audio_id.is_none_or(|id| o.path_id() == id))
            .filter_map(|o| {
                let audio = o.read_audio_clip(Default::default()).ok()?;
                let duration = o.read_type_tree_json(false, 1024 * 1024).ok()
                    .and_then(|json| serde_json::from_slice::<serde_json::Value>(&json).ok())
                    .and_then(|tree| tree["m_Length"].as_f64());
                Some((audio, duration))
            })
            .max_by(|(a, a_duration), (b, b_duration)| {
                a_duration.unwrap_or(0.).total_cmp(&b_duration.unwrap_or(0.))
                    .then_with(|| a.payload.len().cmp(&b.payload.len()))
            });
        if let Some((audio, _)) = object {
            let codec = audio.direct_wav.ok_or("Этот формат звука требует отдельного файла WAV в каталоге")?;
            let mut bytes = Vec::new();
            unity_rs_core::audio::write_direct_wav(&audio.payload, codec, MAX_AUDIO as u64, &mut bytes)
                .map_err(|e| e.to_string())?;
            sound = Some(crate::voice::Wav::parse_limited(&bytes, MAX_AUDIO)?);
        } else if audio_id.is_some() || bundle.objects().any(|o| o.class_id() == 83) {
            return Err("Звук танца не удалось прочитать".into());
        }
    }
    Ok((motion, sound))
}

struct Curves {
    streamed: Vec<Vec<(f32, [f32; 4])>>,
    dense: Vec<f32>,
    stride: usize,
    begin: f32,
    rate: f32,
    constants: Vec<f32>,
}

impl Curves {
    fn at(&self, index: usize, time: f32) -> f32 {
        if let Some(keys) = self.streamed.get(index) {
            let key = keys.partition_point(|(t, _)| *t <= time).saturating_sub(1);
            let Some(&(t, [a, b, c, d])) = keys.get(key) else { return 0. };
            let dt = if t < -1e20 { 0. } else { (time - t).max(0.) };
            return ((a * dt + b) * dt + c) * dt + d;
        }
        let index = index - self.streamed.len();
        if index < self.stride {
            let end = self.dense.len() / self.stride - 1;
            let frame = ((time - self.begin) * self.rate).clamp(0., end as f32);
            let lower = frame.floor() as usize;
            let a = self.dense[lower * self.stride + index];
            let b = self.dense[(lower + 1).min(end) * self.stride + index];
            return a + (b - a) * frame.fract();
        }
        self.constants.get(index - self.stride).copied().unwrap_or(0.)
    }
}

fn decode(source: AnimationClip) -> Result<Motion, String> {
    let segment = source.muscle_clip.ok_or("Нет данных движения")?;
    let duration = segment.stop_time - segment.start_time;
    if !(0.01..=3600.).contains(&duration) || !(1.0..=240.).contains(&source.sample_rate) {
        return Err("Некорректная длительность или частота танца".into());
    }
    let rate = source.sample_rate.min(60.);
    let times = (0..=(duration * rate).ceil() as usize)
        .map(|i| (i as f32 / rate).min(duration)).collect::<Vec<_>>();
    if times.len() > 32_000 || times.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err("Слишком много кадров или повтор времени".into());
    }
    let clip = segment.clip;
    if clip.acl.is_some() {
        return Err("Этот пакет использует неподдерживаемое сжатие ACL".into());
    }
    if clip.streamed.curve_count > 4096 || clip.dense.curve_count > 4096 {
        return Err("Слишком много кривых в танце".into());
    }
    let mut streamed = vec![Vec::new(); clip.streamed.curve_count as usize];
    let words = clip.streamed.data.read_values(SAMPLE_LIMIT).map_err(|e| e.to_string())?;
    let mut at = 0;
    while let Some(header) = words.get(at..at + 2) {
        let time = f32::from_bits(header[0]);
        let count = header[1] as usize;
        at += 2;
        let end = count.checked_mul(5).and_then(|n| at.checked_add(n)).ok_or("Размер кадра движения переполнен")?;
        let frame = words.get(at..end).ok_or("Кадр движения оборван")?;
        if time.is_finite() && time < 1e20 {
            for key in frame.chunks_exact(5) {
                let channel = streamed.get_mut(key[0] as usize).ok_or("Неверный индекс кривой")?;
                if channel.last().is_some_and(|(t, _)| *t >= time) {
                    return Err("Нарушен порядок ключей движения".into());
                }
                channel.push((time, [key[1], key[2], key[3], key[4]].map(f32::from_bits)));
            }
        }
        at = end;
    }
    if at != words.len() {
        return Err("Заголовок кадра движения оборван".into());
    }
    let dense = clip.dense.samples.read_values(SAMPLE_LIMIT).map_err(|e| e.to_string())?;
    let constants = clip.constant.values.read_values(4096).map_err(|e| e.to_string())?;
    let stride = clip.dense.curve_count as usize;
    if (stride != 0 && (clip.dense.frame_count == 0 || !clip.dense.sample_rate().is_finite() || clip.dense.sample_rate() <= 0.
        || !clip.dense.begin_time().is_finite())) || stride.checked_mul(clip.dense.frame_count) != Some(dense.len()) {
        return Err("Неверные размеры плотных кривых движения".into());
    }
    let curves = Curves { streamed, dense, stride, begin: clip.dense.begin_time(), rate: clip.dense.sample_rate(), constants };
    let mut column = 0;
    let mut humanoid = BTreeMap::new();
    let mut expression = BTreeMap::<&str, Vec<(usize, f32)>>::new();
    for binding in source.binding_constant.generic_bindings {
        if binding.type_id == 95 && binding.custom_type == 8 {
            humanoid.insert(binding.attribute, column);
        }
        if binding.type_id == 137 && binding.custom_type == 20 {
            if let Some((name, scale)) = face_channel(binding.attribute) {
                expression.entry(name).or_default().push((column, scale));
            }
        }
        column += if binding.type_id == 4 {
            match binding.attribute { 1 | 3 | 4 => 3, 2 => 4, _ => 1 }
        } else { 1 };
    }
    if column != curves.streamed.len() + stride + curves.constants.len() {
        return Err("Размер таблицы дорожек не совпадает с движением".into());
    }
    let value = |attribute, time| humanoid.get(&attribute)
        .map_or(0., |&index| curves.at(index, segment.start_time + time));
    // Muscles and the body's centre of mass stay as the clip has them: the skeleton of the
    // model that dances decides what they mean for its bones.
    // Unity Humanoid eye/jaw muscles (15..20) are intentionally omitted here, matching AniDanceFace:
    // muscle 19 is `Jaw Close` (+1 = closed), and retargeted MMD eye muscles carry large DC offsets
    // that otherwise roll the pupils upward and force the jaw bone wide open on top of blendshapes.
    let whole = (10..14).all(|id| humanoid.contains_key(&id));
    let poses = times.iter().map(|&t| super::humanoid::Pose {
        muscles: std::array::from_fn(|muscle| value(MUSCLE_BASE + muscle as u32, t)),
        root: if humanoid.contains_key(&8) { Vec3::new(value(7, t), value(8, t), value(9, t)) } else { Vec3::Y },
        turn: if whole {
            let turn = Quat::from_xyzw(value(10, t), value(11, t), value(12, t), value(13, t));
            if turn.length_squared() > 1e-8 { turn.normalize() } else { Quat::IDENTITY }
        } else {
            Quat::IDENTITY
        },
    }).collect();
    let rotations = BTreeMap::new();
    let expressions = expression.into_iter().map(|(name, channels)| {
        let values = times.iter().map(|&time| channels.iter()
            .map(|&(index, scale)| (curves.at(index, segment.start_time + time) * 0.01).clamp(0., 1.) * scale)
            .fold(0., f32::max).clamp(0., 1.)).collect();
        (name.to_owned(), Track { times: times.clone(), values, step: false })
    }).collect();
    Ok(Motion { version: 1, duration, rotations, hips: None, expressions, look: None, human: Some((times, poses)) })
}

fn face_channel(crc: u32) -> Option<(&'static str, f32)> {
    const NAMES: &[(&str, f32, &[&str])] = &[
        ("blink", 1.0, &["まばたき", "Blink", "blink", "はぅ"]),
        ("blinkLeft", 1.0, &["ウィンク", "ｳｨﾝｸ", "ｳｨﾝｸ２", "ウィンク２", "eyeBlinkLeft"]),
        ("blinkRight", 1.0, &["ウィンク右", "ｳｨﾝｸ右", "ｳｨﾝｸ２右", "ウィンク２右", "eyeBlinkRight"]),
        ("smilingEyes", 0.85, &["笑い", "なごみ", "ｷﾘｯ"]),
        ("happy", 0.85, &["にこり", "にっこり", "にやり", "にやり２", "口角上げ"]),
        ("angry", 0.85, &["怒り", "真面目"]),
        ("sad", 0.85, &["困る", "口角下げ"]),
        ("surprised", 0.85, &["びっくり"]),
        ("narrowEyes", 0.60, &["ジト目", "じと目"]),
        ("pupilSmall", 0.85, &["瞳小"]),
        ("pupilLarge", 0.85, &["瞳大"]),
        ("tongueOut", 0.80, &["ぺろっ", "てへぺろ"]),
        // Match AniDanceFace.cs mouth scaling so singing shapes stay proportional without jaw hyper-extension.
        ("aa", 0.68, &["あ", "あ２", "A", "ワ", "▲"]),
        ("ih", 0.78, &["い", "I"]),
        ("ou", 0.75, &["う", "U"]),
        ("ee", 0.60, &["え", "えー", "E"]),
        ("oh", 0.78, &["お", "O"]),
    ];
    let hash = |name: &str| !name.bytes().fold(!0u32, |sum, byte| {
        (0..8).fold(sum ^ u32::from(byte), |sum, _| {
            (sum >> 1) ^ (0xedb8_8320 & 0u32.wrapping_sub(sum & 1))
        })
    });
    NAMES.iter().find_map(|&(semantic, scale, aliases)| {
        aliases.iter().any(|a| hash(a) == crc).then_some((semantic, scale))
    })
}
