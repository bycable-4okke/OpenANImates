//! Motions authored frame by frame for one model: a knock on the screen, a squat, a backflip.
//! A package keeps them as JSON files in its `clips` folder, each bone under its node's name.
use super::{Rig, Trs};
use glam::{Quat, Vec3};
use serde::Deserialize;
use std::{collections::HashMap, path::Path};

/// A motion blends in and out of the standing pose over this long, seconds.
const BLEND: f32 = 0.32;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct File {
    frame_rate: f32,
    frames: usize,
    #[serde(default)]
    root_path: String,
    #[serde(default)]
    root_positions: Vec<f32>,
    bones: Vec<FileBone>,
    #[serde(default)]
    impacts_seconds: Vec<f32>,
    #[serde(default)]
    shapes: Vec<FileShape>,
}
#[derive(Deserialize)]
struct FileBone {
    path: String,
    rotations: Vec<f32>,
}
#[derive(Deserialize)]
struct FileShape {
    name: String,
    values: Vec<f32>,
}

pub(in crate::ui) struct Act {
    rate: f32,
    frames: usize,
    bones: Vec<(usize, Vec<Quat>)>,
    root: Option<(usize, Vec<Vec3>)>,
    /// Each track drives these morph targets, as node and index, with weights of 0..1.
    shapes: Vec<(Vec<(usize, usize)>, Vec<f32>)>,
    /// When her knuckles land, seconds.
    pub impacts: Vec<f32>,
}

/// The last part of a path of names.
fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

impl Act {
    pub fn seconds(&self) -> f32 {
        self.frames as f32 / self.rate
    }

    /// Read every motion of the package. The files were written for a left-handed space: the
    /// rotations and the positions are mirrored into the rig's on the way in.
    pub fn load(directory: &Path, nodes: &HashMap<String, usize>, morphs: &HashMap<String, Vec<(usize, usize)>>) -> HashMap<String, Act> {
        let mut acts = HashMap::new();
        let Ok(entries) = std::fs::read_dir(directory.join("clips")) else { return acts };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Some(name) = path.file_stem().and_then(|s| s.to_str()).map(str::to_owned) else { continue };
            let Ok(bytes) = super::read(&path, 16 * 1024 * 1024) else { continue };
            let Ok(file) = serde_json::from_slice::<File>(&bytes) else { continue };
            if file.frames == 0 || !(file.frame_rate > 0.) {
                continue;
            }
            let bones: Vec<_> = file
                .bones
                .iter()
                .filter_map(|bone| {
                    let node = *nodes.get(leaf(&bone.path))?;
                    (bone.rotations.len() == file.frames * 4).then(|| {
                        let turns = bone.rotations.chunks_exact(4).map(|q| Quat::from_xyzw(q[0], -q[1], -q[2], q[3]).normalize()).collect();
                        (node, turns)
                    })
                })
                .collect();
            let root = nodes.get(leaf(&file.root_path)).copied().filter(|_| file.root_positions.len() == file.frames * 3).map(|node| {
                (node, file.root_positions.chunks_exact(3).map(|p| Vec3::new(-p[0], p[1], p[2])).collect())
            });
            let shapes: Vec<_> = file
                .shapes
                .iter()
                .filter_map(|shape| {
                    let targets = morphs.get(shape.name.as_str())?.clone();
                    (shape.values.len() == file.frames).then(|| (targets, shape.values.iter().map(|v| (v / 100.).clamp(0., 1.)).collect()))
                })
                .collect();
            if name == "knock" && bones.is_empty() && root.is_none() { continue; }
            let mut impacts = file.impacts_seconds;
            let duration = file.frames as f32 / file.frame_rate;
            impacts.retain(|&at| (0.0..duration).contains(&at));
            impacts.sort_unstable_by(f32::total_cmp);
            acts.insert(name, Act { rate: file.frame_rate, frames: file.frames, bones, root, shapes, impacts });
        }
        acts
    }

    fn weight(&self, time: f32) -> f32 {
        let length = self.seconds();
        let ease = |t: f32| {
            let t = t.clamp(0., 1.);
            t * t * t * (t * (t * 6. - 15.) + 10.)
        };
        ease(time / BLEND) * (1. - ease((time - (length - BLEND)) / BLEND))
    }

    pub(super) fn root_at(&self, time: f32) -> Option<(usize, Vec3, f32)> {
        let weight = self.weight(time);
        if weight <= 0. {
            return None;
        }
        let (node, places) = self.root.as_ref()?;
        let at = (time * self.rate).clamp(0., (self.frames - 1) as f32);
        let (first, mix) = (at.floor() as usize, at.fract());
        let next = (first + 1).min(self.frames - 1);
        Some((*node, places[first].lerp(places[next], mix), weight))
    }

    /// Lay the motion at `time` seconds over the pose.
    pub(super) fn apply(&self, _rig: &Rig, local: &mut [Trs], weights: &mut [Vec<f32>], time: f32) {
        let weight = self.weight(time);
        if weight <= 0. {
            return;
        }
        let at = (time * self.rate).clamp(0., (self.frames - 1) as f32);
        let (first, mix) = (at.floor() as usize, at.fract());
        let next = (first + 1).min(self.frames - 1);
        for (node, turns) in &self.bones {
            local[*node].r = local[*node].r.slerp(turns[first].slerp(turns[next], mix), weight);
        }
        if let Some((node, places)) = &self.root {
            local[*node].t = local[*node].t.lerp(places[first].lerp(places[next], mix), weight);
        }
        for (targets, values) in &self.shapes {
            let value = (values[first] + (values[next] - values[first]) * mix) * weight;
            for &(node, index) in targets {
                if let Some(slot) = weights.get_mut(node).and_then(|w| w.get_mut(index)) {
                    *slot = slot.max(value);
                }
            }
        }
    }
}
