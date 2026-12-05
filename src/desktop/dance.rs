use super::rig::{read, uri_bytes, Rig};
use glam::{Mat4, Quat, Vec2, Vec3};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::Instant;

#[cfg(feature = "packages")]
#[path = "dance_unity.rs"]
mod unity;
#[path = "humanoid.rs"]
pub mod humanoid;

const MAX_MOTION: usize = 128 * 1024 * 1024;
pub const MAX_AUDIO: usize = 192 * 1024 * 1024;

#[derive(Deserialize)]
pub struct Entry {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    motion: PathBuf,
    #[serde(default)]
    clip: usize,
    audio: Option<PathBuf>,
    #[cfg(feature = "packages")]
    clip_id: Option<i64>,
    #[cfg(feature = "packages")]
    audio_id: Option<i64>,
}
#[derive(Deserialize, Default)]
pub struct Catalog {
    version: u32,
    pub dances: Vec<Entry>,
    #[serde(skip)]
    dir: PathBuf,
}
impl Catalog {
    pub fn names(&self) -> Vec<(String, usize)> {
        self.dances
            .iter()
            .enumerate()
            .flat_map(|(i, e)| {
                [&e.id, &e.title]
                    .into_iter()
                    .chain(&e.aliases)
                    .map(move |s| (normalize(s), i))
            })
            .collect()
    }
    pub fn load(path: &Path) -> Result<Self, String> {
        #[cfg(feature = "packages")]
        if path.is_dir() || crate::package_bundle::supported(path) {
            let dances = Self::scan(std::slice::from_ref(&path.to_owned()));
            if dances.is_empty() {
                return Err("В папке нет пакетов танцев .me, .unity3d или .bundle".into());
            }
            return Ok(Self { version: 1, dances, dir: PathBuf::new() });
        }
        let mut c: Self = serde_json::from_slice(&read(path, 1024 * 1024)?)
            .map_err(|e| format!("Каталог танцев: {e}"))?;
        if c.version != 1 || c.dances.len() > 1024 {
            return Err("Неподдерживаемый каталог танцев".into());
        }
        c.dir = path.parent().unwrap_or(Path::new(".")).into();
        let mut labels = HashMap::new();
        for (i, e) in c.dances.iter().enumerate() {
            for name in [&e.id, &e.title].into_iter().chain(&e.aliases) {
                let k = normalize(name);
                if k.is_empty() || labels.insert(k, i).is_some_and(|old| old != i) {
                    return Err(format!("Пустое или повторяющееся имя танца: {name}"));
                }
            }
        }
        Ok(c)
    }
    /// The owner's dance library where the players that install it keep it. The media stay
    /// there: nothing is copied into the application or its profile.
    #[cfg(feature = "packages")]
    pub fn discover() -> Option<Self> {
        let folders: Vec<PathBuf> = match std::env::var_os("OPENANIMATES_DANCE_PATH") {
            Some(given) if !given.is_empty() => std::env::split_paths(&given)
                .filter(|p| p.is_absolute())
                .collect(),
            _ => {
                let home = dirs::home_dir()?;
                vec![
                    home.join(".local/share/Steam/steamapps/workshop/content/3625270"),
                    home.join(".config/unity3d/Shinymoon/MateEngineX/Mods"),
                ]
            }
        };
        let dances = Self::scan(&folders);
        (!dances.is_empty()).then(|| Self { version: 1, dances, dir: PathBuf::new() })
    }
    #[cfg(not(feature = "packages"))]
    pub fn discover() -> Option<Self> {
        None
    }

    /// Dance packages below `roots`, named and ordered as the Linux fork lists them.
    #[cfg(feature = "packages")]
    fn scan(roots: &[PathBuf]) -> Vec<Entry> {
        fn collect(path: &Path, depth: u8, files: &mut Vec<PathBuf>) {
            if path.is_file() {
                if crate::package_bundle::supported(path) && files.len() < 4096 {
                    files.push(path.to_owned());
                }
                return;
            }
            if depth > 4 {
                return;
            }
            let Ok(entries) = std::fs::read_dir(path) else {
                return;
            };
            for entry in entries.flatten() {
                collect(&entry.path(), depth + 1, files);
            }
        }
        let mut found = BTreeMap::<String, Entry>::new();
        for root in roots {
            let mut files = Vec::new();
            collect(root, 0, &mut files);
            files.sort();
            for motion in files {
                let Some(stem) = motion.file_stem().and_then(|s| s.to_str()) else {
                    continue;
                };
                let mut title = stem.replace('_', " ").trim().to_owned();
                // A package that also carries a camera track is still listed by its dance.
                if title.get(..6).is_some_and(|head| head.eq_ignore_ascii_case("camera")) {
                    title = title[6..].trim_start_matches(['-', ' ']).to_owned();
                }
                let mut slug = String::new();
                for c in title.to_lowercase().chars() {
                    if c.is_ascii_alphanumeric() {
                        slug.push(c);
                    } else if !slug.is_empty() && !slug.ends_with('_') {
                        slug.push('_');
                    }
                }
                let id = format!("dance_{}", slug.trim_matches('_'));
                if id.len() <= 6
                    || id.len() > 48
                    || title.chars().count() > 60
                    || found.contains_key(&id)
                {
                    continue;
                }
                if motion.extension().is_some_and(|e| e.eq_ignore_ascii_case("me"))
                    && !crate::package_bundle::dance_archive(&motion)
                {
                    continue;
                }
                found.insert(id.clone(), Entry {
                    id, title, aliases: Vec::new(),
                    motion, clip: 0, audio: None, clip_id: None, audio_id: None,
                });
            }
        }
        found.into_values().take(40).collect()
    }

    pub fn find(&self, name: &str) -> Option<usize> {
        let q = normalize(name);
        self.dances.iter().position(|e| {
            [&e.id, &e.title]
                .into_iter()
                .chain(&e.aliases)
                .any(|s| normalize(s) == q)
        })
    }
    pub fn open(&self, i: usize) -> Result<(Motion, Option<crate::voice::Wav>), String> {
        let e = self.dances.get(i).ok_or("Неизвестный танец")?;
        let path = self.dir.join(&e.motion);
        #[cfg(feature = "packages")]
        if crate::package_bundle::supported(&path) {
            let (motion, audio) = unity::open(&path, e.clip_id, e.audio_id, e.audio.is_none())?;
            motion.validate()?;
            let audio = if let Some(override_path) = &e.audio {
                Some(crate::voice::Wav::parse_limited(&read(&self.dir.join(override_path), MAX_AUDIO)?, MAX_AUDIO)?)
            } else {
                audio
            };
            return Ok((motion, audio));
        }
        let data = read(&path, MAX_MOTION)?;
        let motion = if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("json"))
        {
            serde_json::from_slice::<Motion>(&data).map_err(|e| format!("motion JSON: {e}"))?
        } else {
            Motion::from_gltf(&data, path.parent().unwrap_or(&self.dir), e.clip)?
        };
        motion.validate()?;
        drop(data);
        let wav = e
            .audio
            .as_ref()
            .map(|p| {
                crate::voice::Wav::parse_limited(&read(&self.dir.join(p), MAX_AUDIO)?, MAX_AUDIO)
            })
            .transpose()?;
        Ok((motion, wav))
    }
}
fn normalize(s: &str) -> String {
    s.trim()
        .trim_end_matches(['.', '!', '?'])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
        .replace('ё', "е")
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Track<T> {
    pub times: Vec<f32>,
    pub values: Vec<T>,
    #[serde(default)]
    pub step: bool,
}
impl<T: Copy> Track<T> {
    fn check(&self, duration: f32, valid: impl Fn(T) -> bool) -> Result<(), String> {
        if self.times.is_empty()
            || self.times.len() != self.values.len()
            || self.times.len() > 2_000_000
            || self
                .times
                .iter()
                .any(|t| !t.is_finite() || *t < 0. || *t > duration + 1e-4)
            || self.times.windows(2).any(|p| p[0] >= p[1])
            || self.values.iter().any(|v| !valid(*v))
        {
            return Err("Некорректная дорожка движения".into());
        }
        Ok(())
    }
    fn sample(&self, t: f32, interpolate: impl Fn(T, T, f32) -> T) -> T {
        let j = self.times.partition_point(|v| *v <= t);
        if j == 0 {
            return self.values[0];
        }
        let i = j - 1;
        if self.step || j == self.times.len() {
            return self.values[i];
        }
        interpolate(
            self.values[i],
            self.values[j],
            (t - self.times[i]) / (self.times[j] - self.times[i]),
        )
    }
}
#[derive(Default, Deserialize)]
pub struct Motion {
    version: u32,
    pub duration: f32,
    #[serde(default)]
    rotations: BTreeMap<String, Track<[f32; 4]>>,
    hips: Option<Track<[f32; 3]>>,
    #[serde(default)]
    expressions: BTreeMap<String, Track<f32>>,
    look: Option<Track<[f32; 2]>>,
    /// A Unity Humanoid clip as it is stored: the model's own skeleton decides the bones.
    #[serde(skip)]
    human: Option<(Vec<f32>, Vec<humanoid::Pose>)>,
}
#[derive(Default)]
pub struct Sample {
    /// The moment of a Humanoid clip, and its first moment: the dance stays around the spot
    /// where the character stood when it began.
    pub human: Option<[humanoid::Pose; 2]>,
    pub rotations: BTreeMap<String, Quat>,
    pub hips: Vec3,
    pub expressions: BTreeMap<String, f32>,
    pub look: Vec2,
}
impl Motion {
    fn validate(&self) -> Result<(), String> {
        if self.version != 1
            || !self.duration.is_finite()
            || self.duration <= 0.
            || self.duration > 3600.
            || self.rotations.len() > 256
            || self.expressions.len() > 256
        {
            return Err("Некорректная версия, число дорожек или длительность движения".into());
        }
        if self.rotations.is_empty()
            && self.hips.is_none()
            && self.expressions.is_empty()
            && self.look.is_none()
            && self.human.is_none()
        {
            return Err("Нет сопоставленных дорожек движения".into());
        }
        if let Some((times, poses)) = &self.human {
            if times.is_empty()
                || times.len() != poses.len()
                || times.windows(2).any(|p| p[0] >= p[1])
                || poses.iter().any(|p| {
                    !p.root.is_finite() || !p.turn.is_finite() || p.muscles.iter().any(|m| !m.is_finite())
                })
            {
                return Err("Некорректная дорожка движения".into());
            }
        }
        for r in self.rotations.values() {
            r.check(self.duration, |q| {
                q.iter().all(|f| f.is_finite()) && Quat::from_array(q).length_squared() > 1e-8
            })?;
        }
        if let Some(h) = &self.hips {
            h.check(self.duration, |v| v.iter().all(|f| f.is_finite()))?;
        }
        for e in self.expressions.values() {
            e.check(self.duration, |v| (0.0..=1.).contains(&v))?;
        }
        if let Some(l) = &self.look {
            l.check(self.duration, |v| v.iter().all(|p| (-1.0..=1.).contains(p)))?;
        }
        Ok(())
    }
    pub fn sample(&self, time: f32) -> Sample {
        Sample {
            human: self.human.as_ref().map(|(times, poses)| {
                let j = times.partition_point(|v| *v <= time);
                let now = match (j.checked_sub(1), poses.get(j)) {
                    (None, _) => poses[0],
                    (Some(i), None) => poses[i],
                    (Some(i), Some(next)) => poses[i].lerp(next, (time - times[i]) / (times[j] - times[i])),
                };
                [now, poses[0]]
            }),
            rotations: self
                .rotations
                .iter()
                .map(|(k, t)| {
                    (
                        k.clone(),
                        Quat::from_array(t.sample(time, |a, b, f| {
                            Quat::from_array(a)
                                .normalize()
                                .slerp(Quat::from_array(b).normalize(), f)
                                .to_array()
                        }))
                        .normalize(),
                    )
                })
                .collect(),
            hips: self.hips.as_ref().map_or(Vec3::ZERO, |h| {
                h.sample(time, |a, b, f| {
                    Vec3::from(a).lerp(Vec3::from(b), f).to_array()
                })
                .into()
            }),
            expressions: self
                .expressions
                .iter()
                .map(|(k, t)| (k.clone(), t.sample(time, |a, b, f| a + (b - a) * f)))
                .collect(),
            look: self.look.as_ref().map_or(Vec2::ZERO, |l| {
                l.sample(time, |a, b, f| {
                    Vec2::from(a).lerp(Vec2::from(b), f).to_array()
                })
                .into()
            }),
        }
    }
    fn from_gltf(bytes: &[u8], dir: &Path, index: usize) -> Result<Self, String> {
        use gltf::animation::{util::ReadOutputs, Interpolation};
        let parsed = gltf::Gltf::from_slice_without_validation(bytes).map_err(|e| e.to_string())?;
        let mut root = parsed.document.into_json();
        root.extensions_required
            .retain(|n| n != "VRMC_vrm_animation" && n != "VRMC_vrm");
        let doc = gltf::Document::from_json(root).map_err(|e| e.to_string())?;
        if doc.nodes().len() > 4096 {
            return Err("Слишком много узлов движения".into());
        }
        let mut buffers = vec![];
        let mut budget = MAX_MOTION;
        for buf in doc.buffers() {
            if buf.length() > budget {
                return Err("Слишком большой буфер движения".into());
            }
            let b = match buf.source() {
                gltf::buffer::Source::Bin => {
                    parsed.blob.as_ref().ok_or("Нет BIN движения")?.clone()
                }
                gltf::buffer::Source::Uri(u) => uri_bytes(dir, u, budget)?,
            };
            if b.len() < buf.length() || b.len() > budget {
                return Err("Некорректный размер буфера движения".into());
            }
            budget -= b.len();
            buffers.push(b);
        }
        for view in doc.views() {
            if view
                .offset()
                .checked_add(view.length())
                .is_none_or(|end| end > buffers[view.buffer().index()].len())
            {
                return Err("Некорректный bufferView движения".into());
            }
        }
        let vrma = doc.extension_value("VRMC_vrm_animation");
        let vrm = doc.extension_value("VRMC_vrm");
        let extras = super::wardrobe::extras(&doc.as_json().extras)?;
        let mut bones = HashMap::new();
        if let Some(map) = vrma
            .or(vrm)
            .and_then(|v| v.pointer("/humanoid/humanBones"))
            .or_else(|| extras.pointer("/openanimates/humanoid"))
            .and_then(|v| v.as_object())
        {
            for (name, v) in map {
                let i = v
                    .get("node")
                    .unwrap_or(v)
                    .as_u64()
                    .filter(|i| *i < doc.nodes().len() as u64)
                    .ok_or("Некорректная кость движения")?;
                bones.insert(i as usize, name.clone());
            }
        }
        let mut exp = HashMap::new();
        for group in ["preset", "custom"] {
            if let Some(map) = vrma.and_then(|v| v["expressions"][group].as_object()) {
                for (name, v) in map {
                    if let Some(i) = v["node"].as_u64() {
                        exp.insert(i as usize, name.clone());
                    }
                }
            }
        }
        let look = vrma
            .and_then(|v| v.pointer("/lookAt/node"))
            .and_then(|v| v.as_u64())
            .map(|i| i as usize);
        let mut parents = vec![None; doc.nodes().len()];
        let mut rest = vec![];
        let mut rotations = vec![];
        let mut local = vec![];
        for n in doc.nodes() {
            let (t, r, s) = n.transform().decomposed();
            let q = Quat::from_array(r);
            if !q.is_finite() || q.length_squared() < 1e-8 {
                return Err("Некорректный базис движения".into());
            }
            rest.push(Vec3::from(t));
            rotations.push(q.normalize());
            local.push(Mat4::from_scale_rotation_translation(
                s.into(),
                q.normalize(),
                t.into(),
            ));
            for child in n.children() {
                if parents[child.index()].replace(n.index()).is_some() {
                    return Err("Несколько родителей в движении".into());
                }
            }
        }
        let mut world = vec![Mat4::IDENTITY; rest.len()];
        let mut world_r = vec![Quat::IDENTITY; rest.len()];
        let mut stack: Vec<_> = doc
            .nodes()
            .filter(|n| parents[n.index()].is_none())
            .collect();
        let mut visited = 0;
        while let Some(n) = stack.pop() {
            visited += 1;
            let i = n.index();
            world[i] = parents[i].map_or(Mat4::IDENTITY, |p| world[p]) * local[i];
            world_r[i] = parents[i].map_or(Quat::IDENTITY, |p| world_r[p]) * rotations[i];
            stack.extend(n.children());
        }
        if visited != rest.len() {
            return Err("Цикл в движении".into());
        }
        let y = |key: &str| {
            bones
                .iter()
                .find(|(_, n)| n.as_str() == key)
                .map(|(i, _)| world[*i].w_axis.y)
        };
        let feet = [y("leftFoot"), y("rightFoot")]
            .into_iter()
            .flatten()
            .collect::<Vec<_>>();
        let height = y("hips")
            .map(|h| {
                if feet.is_empty() {
                    h.abs()
                } else {
                    (h - feet.iter().sum::<f32>() / feet.len() as f32).abs()
                }
            })
            .unwrap_or(1.)
            .max(0.001);
        let animation = doc
            .animations()
            .nth(index)
            .ok_or("Неверный индекс клипа движения")?;
        let mut motion = Self {
            version: 1,
            ..Default::default()
        };
        for ch in animation.channels() {
            let n = ch.target().node();
            let i = n.index();
            let bone = bones.get(&i);
            let r = ch.reader(|b| buffers.get(b.index()).map(Vec::as_slice));
            let times = r
                .read_inputs()
                .ok_or("Нет ключей движения")?
                .collect::<Vec<_>>();
            motion.duration = motion.duration.max(*times.last().ok_or("Пустая дорожка")?);
            let step = match ch.sampler().interpolation() {
                Interpolation::Linear => false,
                Interpolation::Step => true,
                Interpolation::CubicSpline => {
                    return Err("Внешние танцы поддерживают LINEAR и STEP".into())
                }
            };
            match r.read_outputs().ok_or("Нет значений движения")? {
                ReadOutputs::Rotations(v) if Some(i) == look => {
                    let values = v
                        .into_f32()
                        .map(|q| {
                            let dir = Quat::from_array(q).normalize() * Vec3::Z;
                            [
                                dir.x.atan2(dir.z).clamp(-1., 1.),
                                dir.y.clamp(-1., 1.).asin().clamp(-1., 1.),
                            ]
                        })
                        .collect();
                    motion.look = Some(Track {
                        times,
                        values,
                        step,
                    });
                }
                ReadOutputs::Rotations(v) if bone.is_some() => {
                    let parent = parents[i].map_or(Quat::IDENTITY, |p| world_r[p]);
                    let values = v
                        .into_f32()
                        .map(|q| {
                            (parent
                                * Quat::from_array(q).normalize()
                                * rotations[i].inverse()
                                * parent.inverse())
                            .normalize()
                            .to_array()
                        })
                        .collect();
                    motion.rotations.insert(
                        bone.unwrap().clone(),
                        Track {
                            times,
                            values,
                            step,
                        },
                    );
                }
                ReadOutputs::Translations(v) if bone.map(String::as_str) == Some("hips") => {
                    let parent = parents[i].map_or(Mat4::IDENTITY, |p| world[p]);
                    let values = v
                        .map(|p| {
                            (parent.transform_vector3(Vec3::from(p) - rest[i]) / height).to_array()
                        })
                        .collect();
                    motion.hips = Some(Track {
                        times,
                        values,
                        step,
                    });
                }
                ReadOutputs::Translations(v) if exp.contains_key(&i) => {
                    motion.expressions.insert(
                        exp[&i].clone(),
                        Track {
                            times,
                            values: v.map(|p| p[0].clamp(0., 1.)).collect(),
                            step,
                        },
                    );
                }
                ReadOutputs::MorphTargetWeights(values) => {
                    if let Some(mesh) = n.mesh() {
                        let width = mesh
                            .primitives()
                            .next()
                            .map_or(0, |p| p.morph_targets().len());
                        let flat = values.into_f32().collect::<Vec<_>>();
                        if width == 0 || times.len().checked_mul(width) != Some(flat.len()) {
                            return Err("Некорректные веса лица в движении".into());
                        }
                        let tags = super::wardrobe::extras(mesh.extras())?;
                        for e in super::wardrobe::Expression::named(&tags, width)
                            .into_iter()
                            .chain(super::wardrobe::Expression::parse(&tags, width)?)
                        {
                            let values = flat
                                .chunks_exact(width)
                                .map(|w| {
                                    e.channels
                                        .iter()
                                        .map(|&c| w[c])
                                        .fold(0., f32::max)
                                        .clamp(0., 1.)
                                })
                                .collect();
                            motion.expressions.insert(
                                e.name,
                                Track {
                                    times: times.clone(),
                                    values,
                                    step,
                                },
                            );
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(motion)
    }
}

pub struct Playback {
    pub index: usize,
    pub motion: Motion,
    pub start: Instant,
    #[cfg(feature = "desktop")]
    pub audio: Option<super::audio::Music>,
}
impl Playback {
    pub fn elapsed(&self) -> f32 {
        #[cfg(feature = "desktop")]
        if let Some(music) = &self.audio {
            return music.elapsed();
        }
        self.start.elapsed().as_secs_f32()
    }
}
pub fn inspect_dance(args: &[String]) -> Result<String, String> {
    let path = args
        .first()
        .ok_or("inspect-dance CATALOG [ID [SECONDS [MODEL]]]")?;
    let cat = Catalog::load(Path::new(path))?;
    if args.len() == 1 {
        return serde_json::to_string_pretty(
            &cat.dances
                .iter()
                .map(|e| serde_json::json!({"id":e.id,"title":e.title,"aliases":e.aliases}))
                .collect::<Vec<_>>(),
        )
        .map_err(|e| e.to_string());
    }
    if args.len() > 4 {
        return Err("Слишком много параметров inspect-dance".into());
    }
    let i = cat.find(&args[1]).ok_or("Танец отсутствует в каталоге")?;
    let t = args
        .get(2)
        .map(|s| s.parse::<f32>().map_err(|_| "Некорректное время"))
        .transpose()?
        .unwrap_or(0.);
    if !t.is_finite() || t < 0. {
        return Err("Некорректное время".into());
    }
    let (m, a) = cat.open(i)?;
    let p = m.sample(t);
    let mut result = serde_json::json!({"id":cat.dances[i].id,"duration":m.duration,"time":t,"ended":t>=m.duration,"audio_seconds":a.map(|w|w.samples.len()as f64/w.channels as f64/f64::from(w.rate)),"rotations":p.rotations.iter().map(|(k,v)|(k,v.to_array())).collect::<BTreeMap<_,_>>(),"hips":p.hips.to_array(),"look":p.look.to_array(),"expressions":p.expressions,
        "human":p.human.map(|[h,_]|serde_json::json!({"muscles":h.muscles.to_vec(),"root":h.root.to_array(),"turn":h.turn.to_array()}))});
    if let Some(path) = args.get(3) {
        let rig = Rig::open(Path::new(path))?;
        let s = crate::Companion::default();
        let mut metrics = serde_json::Value::Null;
        let model = rig.evaluate(
            None,
            &s,
            None,
            (t < m.duration).then_some(&p),
            Some(&mut metrics),
        );
        result["pose_metrics"] = metrics;
        result["geometry_fnv64"] = format!(
            "{:016x}",
            model
                .faces
                .iter()
                .flat_map(|f| f.vertices)
                .flat_map(|p| p.to_array())
                .flat_map(f32::to_le_bytes)
                .fold(0xcbf29ce484222325u64, |h, b| (h ^ u64::from(b))
                    .wrapping_mul(0x100000001b3))
        )
        .into();
        result["anchors"] = serde_json::to_value(
            model
                .anchors
                .iter()
                .map(|(t, v)| (format!("{t:?}"), v.to_array()))
                .collect::<BTreeMap<_, _>>(),
        )
        .map_err(|e| e.to_string())?;
    }
    serde_json::to_string_pretty(&result).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine;
    use serde_json::{json, Value};
    fn vrma() -> Value {
        let q = Quat::from_rotation_z(0.4);
        let chang = Quat::from_rotation_y(0.8);
        let motion = q.inverse() * chang * q;
        let mut bytes = vec![];
        let mut views = vec![];
        let mut accessors = vec![];
        let mut block = |ty: &str, values: &[f32]| {
            let start = bytes.len();
            for &v in values {
                bytes.extend(v.to_le_bytes());
            }
            let i = views.len();
            views.push(json!({"buffer":0,"byteOffset":start,"byteLength":bytes.len()-start}));
            let mut acc = json!({"bufferView":i,"componentType":5126,"count":2,"type":ty});
            if ty == "SCALAR" {
                acc["min"] = json!([0]);
                acc["max"] = json!([1]);
            }
            accessors.push(acc);
            i
        };
        block("SCALAR", &[0., 1.]);
        block(
            "VEC4",
            &[Quat::IDENTITY.to_array(), motion.to_array()].concat(),
        );
        block("VEC3", &[0., 0., 0., 1., 0., 0.]);
        block("VEC3", &[0., 1., 0., 0., 1.2, 0.]);
        block(
            "VEC4",
            &[Quat::IDENTITY.to_array(), chang.to_array()].concat(),
        );
        json!({"asset":{"version":"2.0"},"scene":0,"scenes":[{"nodes":[0,3,4]}],"nodes":[{"translation":[0,1,0],"children":[1],"rotation":q.to_array()},{"children":[2]},{"translation":[0,-1,0]},{},{}],
            "extensionsRequired":["VRMC_vrm_animation"],"extensionsUsed":["VRMC_vrm_animation"],"extensions":{"VRMC_vrm_animation":{"specVersion":"1.0","humanoid":{"humanBones":{"hips":{"node":0},"leftUpperArm":{"node":1},"leftFoot":{"node":2}}},"expressions":{"preset":{"blink":{"node":3}}},"lookAt":{"node":4}}},
            "buffers":[{"byteLength":bytes.len(),"uri":format!("data:application/octet-stream;base64,{}",base64::engine::general_purpose::STANDARD.encode(&bytes))}],"bufferViews":views,"accessors":accessors,
            "animations":[{"samplers":[{"input":0,"output":1},{"input":0,"output":2},{"input":0,"output":3},{"input":0,"output":4}],"channels":[{"sampler":0,"target":{"node":1,"path":"rotation"}},{"sampler":1,"target":{"node":3,"path":"translation"}},{"sampler":2,"target":{"node":0,"path":"translation"}},{"sampler":3,"target":{"node":4,"path":"rotation"}}]}]})
    }
    #[test]
    fn vrma_and_authored_gltf_normalize_body_face_and_look() {
        let mut doc = vrma();
        let load = |v: &Value| {
            Motion::from_gltf(&serde_json::to_vec(v).unwrap(), Path::new("."), 0).unwrap()
        };
        let m = load(&doc);
        m.validate().unwrap();
        let p = m.sample(0.5);
        assert!(
            p.rotations["leftUpperArm"]
                .dot(Quat::from_rotation_y(0.4))
                .abs()
                > 0.99999
        );
        assert!((p.expressions["blink"] - 0.5).abs() < 1e-5);
        assert!((p.look.x - 0.4).abs() < 1e-5);
        assert!((p.hips.y - 0.1 / 0.4f32.cos()).abs() < 1e-5);
        for k in ["extensions", "extensionsUsed", "extensionsRequired"] {
            doc.as_object_mut().unwrap().remove(k);
        }
        doc["extras"] =
            json!({"openanimates":{"humanoid":{"hips":0,"leftUpperArm":1,"leftFoot":2}}});
        let p2 = load(&doc).sample(0.5);
        assert_eq!(p.rotations, p2.rotations);
        assert!(p2.expressions.is_empty());
    }
    #[test]
    fn catalog_voice_selection_cancellation_and_natural_completion_use_same_player() {
        use crate::ui::App;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("dances.json");
        std::fs::write(&file,serde_json::to_vec(&json!({"version":1,"dances":[{"id":"sample","title":"Пример","aliases":["образец"],"motion":"move.json"}]})).unwrap()).unwrap();
        std::fs::write(dir.path().join("move.json"),serde_json::to_vec(&json!({"version":1,"duration":1,"rotations":{"hips":{"times":[0,1],"values":[[0,0,0,1],[0,0,0.5,0.8660254]]}},"look":{"times":[0,1],"values":[[0,0],[0.4,0.2]]}})).unwrap()).unwrap();
        let mut app = App::default();
        app.catalog = std::sync::Arc::new(Catalog::load(&file).unwrap());
        app.chat.dance_names = app.catalog.names();
        let ctx = eframe::egui::Context::default();
        assert!(!app
            .chat
            .handle_phrase(&mut app.state, "Ани, станцуй образец!")
            .unwrap());
        app.tick_dance(&ctx).unwrap();
        assert_eq!(app.state.activity(), crate::Activity::Dance);
        app.chat.handle_phrase(&mut app.state, "хватит").unwrap();
        app.tick_dance(&ctx).unwrap();
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while app.loading.is_some() {
            app.tick_dance(&ctx).unwrap();
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        assert!(app.playback.is_none());
        assert_eq!(app.state.activity(), crate::Activity::Idle);
        app.choose(&ctx, 5, 1);
        app.tick_dance(&ctx).unwrap();
        while app.playback.is_none() {
            app.tick_dance(&ctx).unwrap();
            assert!(Instant::now() < deadline);
            std::thread::yield_now();
        }
        let play = app.playback.as_mut().unwrap();
        let before = super::super::scene::Model::mannequin_motion(
            &app.state,
            None,
            Some(&play.motion.sample(0.)),
        );
        let pose = super::super::scene::Model::mannequin_motion(
            &app.state,
            None,
            Some(&play.motion.sample(0.8)),
        );
        assert!(
            before
                .anchor(crate::Target::LeftHand)
                .unwrap()
                .distance(pose.anchor(crate::Target::LeftHand).unwrap())
                > 0.1
        );
        play.start -= std::time::Duration::from_secs(2);
        app.tick_dance(&ctx).unwrap();
        assert_eq!(app.state.activity(), crate::Activity::Idle);
        assert!(app.playback.is_none());
        let args = [
            file.to_string_lossy().into_owned(),
            "образец".into(),
            "0.5".into(),
        ];
        let out: Value = serde_json::from_str(&inspect_dance(&args).unwrap()).unwrap();
        assert_eq!(out["id"], "sample");
        assert_eq!(out["ended"], false);
    }
    #[test]
    fn music_accepts_pcm_longer_than_a_speech_request_without_a_device() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("dances.json");
        std::fs::write(
            dir.path().join("move.gltf"),
            serde_json::to_vec(&vrma()).unwrap(),
        )
        .unwrap();
        std::fs::write(&path,br#"{"version":1,"dances":[{"id":"music","title":"Music","motion":"move.gltf","audio":"long.wav"}]}"#).unwrap();
        let data = crate::voice::MAX_WAV as u32;
        let mut header = crate::voice::Wav::encode_mono(44_100, &[0]).unwrap();
        header.truncate(44);
        header[4..8].copy_from_slice(&(36 + data).to_le_bytes());
        header[40..44].copy_from_slice(&data.to_le_bytes());
        let sound = dir.path().join("long.wav");
        std::fs::write(&sound, header).unwrap();
        std::fs::OpenOptions::new()
            .write(true)
            .open(&sound)
            .unwrap()
            .set_len(44 + u64::from(data))
            .unwrap();
        let (m, a) = Catalog::load(&path).unwrap().open(0).unwrap();
        assert_eq!(m.duration, 1.);
        assert_eq!(a.unwrap().samples.len(), data as usize / 2);
    }
}
