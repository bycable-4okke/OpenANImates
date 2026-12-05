use super::{
    rig::Rig,
    scene::{Model, View},
};
use crate::{Companion, Outfit, Target};
use eframe::egui::{self, Pos2, Rect};
use glam::Vec3;
use serde_json::{json, Value};
use std::{hint::black_box, path::Path, time::Instant};

const USAGE: &str = "bench-frame FILE [--mode all|rest|hold|release|animated] [--frames N] [--warmup N] [--width N] [--height N] [--outfit 00..04] [--clip INDEX] [--max-texture-side N] [--verify-atlas true|false]";

fn digest(bytes: impl IntoIterator<Item = u8>, hash: &mut u64) {
    for byte in bytes {
        *hash = (*hash ^ u64::from(byte)).wrapping_mul(0x100000001b3);
    }
}
fn fingerprint(
    model: &Model,
    shadow: &egui::Mesh,
    meshes: &[std::sync::Arc<egui::Mesh>],
    masks: &[Rect],
) -> Value {
    let seed = 0xcbf29ce484222325;
    let mut geom = seed;
    for f in &model.faces {
        for p in f.vertices {
            digest(
                p.to_array().into_iter().flat_map(f32::to_le_bytes),
                &mut geom,
            );
        }
        digest(f.color.to_array(), &mut geom);
        digest(format!("{:?}", f.target).bytes(), &mut geom);
    }
    let mesh_hash = |ms: &[&egui::Mesh]| {
        let mut h = seed;
        for m in ms {
            digest(format!("{:?}", m.texture_id).bytes(), &mut h);
            for v in &m.vertices {
                digest(
                    [v.pos.x, v.pos.y, v.uv.x, v.uv.y]
                        .into_iter()
                        .flat_map(f32::to_le_bytes),
                    &mut h,
                );
                digest(v.color.to_array(), &mut h);
            }
            digest(m.indices.iter().copied().flat_map(u32::to_le_bytes), &mut h);
        }
        format!("{h:016x}")
    };
    json!({"triangles":model.faces.len(),"batches":meshes.len(),"geometry":format!("{geom:016x}"),
        "ordered_meshes":mesh_hash(&meshes.iter().map(AsRef::as_ref).collect::<Vec<_>>()),"shadow":mesh_hash(&[shadow]),
        "anchors":model.anchors.iter().map(|(t,p)|(format!("{t:?}"),p.to_array())).collect::<Vec<_>>(),
        "masks":masks.iter().map(|r|[r.min.x,r.min.y,r.max.x,r.max.y]).collect::<Vec<_>>()})
}

pub fn bench_frame(args: &[String]) -> Result<String, String> {
    let path = Path::new(args.first().ok_or(USAGE)?);
    let (mut mode, mut frames, mut warmup, mut width, mut height, mut clip) =
        ("all", 100usize, 10usize, 440usize, 610usize, 0usize);
    let mut outfit = Outfit::Gothic;
    let mut max_texture_side = 8192usize;
    let mut verify_atlas = false;
    for pair in args[1..].chunks(2) {
        let [key, value] = pair else {
            return Err(USAGE.into());
        };
        let number = |min: usize, max: usize| {
            value
                .parse::<usize>()
                .ok()
                .filter(|n| (min..=max).contains(n))
                .ok_or_else(|| format!("Некорректный {key}: {value}"))
        };
        match key.as_str() {
            "--verify-atlas" => verify_atlas = value.parse::<bool>().map_err(|_| USAGE)?,
            "--max-texture-side" => max_texture_side = number(0, 16384)?,
            "--mode" => mode = value,
            "--frames" => frames = number(1, 10000)?,
            "--warmup" => warmup = number(0, 1000)?,
            "--width" => width = number(1, 8192)?,
            "--height" => height = number(1, 8192)?,
            "--clip" => clip = number(0, usize::MAX)?,
            "--outfit" => outfit = Outfit::parse(value).ok_or(USAGE)?,
            _ => return Err(USAGE.into()),
        }
    }
    let modes = match mode {
        "all" => vec!["rest", "hold", "release", "animated"],
        "rest" | "hold" | "release" | "animated" => vec![mode],
        _ => return Err(USAGE.into()),
    };
    let mut rig = Rig::open(path)?;
    rig.headless_texture_ids = true;
    let atlas = rig.prepare_atlas(None, max_texture_side, verify_atlas);
    if clip >= rig.clips.len() && (clip != 0 || !rig.clips.is_empty()) {
        return Err("Индекс клипа вне диапазона".into());
    }
    let mut neutral = Companion::default();
    neutral.outfit = outfit;
    let origin = rig
        .frame_motion(None, &neutral, None, None)
        .anchor(Target::LeftHand);
    let rect = Rect::from_min_size(Pos2::ZERO, egui::vec2(width as f32, height as f32));
    let mut results = serde_json::Map::new();
    for mode in modes {
        let mut state = neutral.clone();
        let target = Target::LeftHand;
        if mode == "animated" {
            state.dance()?;
        }
        if mode == "hold" || mode == "release" {
            origin.ok_or("Для hold и release нужна семантическая кость leftHand")?;
            state.press(target)?;
            if mode == "release" {
                state.advance(1000);
                state.release()?;
            }
        }
        let mut measures = [const { Vec::new() }; 6];
        let mut region = super::input_mask::RegionCache::default();
        let menu = [Rect::from_min_size(
            egui::pos2(12., 12.),
            egui::vec2(83., 32.),
        )];
        let empty = std::sync::Arc::<[Rect]>::default();
        let mut checks = Vec::new();
        let initial = state.clone();
        let mut cache = super::frame::FrameCache::default();
        for k in 0..warmup + frames {
            let i = if k < warmup { k } else { k - warmup };
            if k == warmup || (mode == "release" && i % 14 == 0) {
                state = initial.clone();
            }
            let elapsed = (i % 14) as f32 * 16. / 220.;
            let clip_time = (mode == "animated").then_some((clip, i as f32 * 0.016));
            let start = Instant::now();
            let reach = match mode {
                "hold" => origin.map(|p| {
                    (
                        target,
                        p + Vec3::new(0.07, 0.16 + 0.04 * (i as f32 * 0.07).sin(), 0.09),
                    )
                }),
                "release" => {
                    rig.rest_anchor(None, &state, None, target)
                        .zip(origin)
                        .map(|(rest, p)| {
                            (
                                target,
                                (p + Vec3::new(0.07, 0.16, 0.09))
                                    .lerp(rest, elapsed * elapsed * (3. - 2. * elapsed)),
                            )
                        })
                }
                _ => None,
            };
            let before_prepare = Instant::now();
            let view = View::for_state(rect, state.distance_scale(), &state);
            let (frame, hit, stages) = cache.prepare(
                &rig,
                &state,
                clip_time,
                reach,
                None,
                view,
                Some(rect.center()),
            );
            black_box((&frame, hit));
            let mask_start = Instant::now();
            let drag = mode == "hold";
            let body = if drag {
                &empty
            } else {
                frame.input_region(rect, &rig)
            };
            black_box(region.changed(rect, body, &menu, drag, 1.));
            let done = Instant::now();
            if k >= warmup {
                for (bucket, dt) in measures.iter_mut().zip([
                    stages[0] + (before_prepare - start),
                    stages[1],
                    stages[2],
                    stages[3],
                    done - mask_start,
                    done - start,
                ]) {
                    bucket.push(dt.as_secs_f64() * 1000.);
                }
                if i == 0 || i == frames / 2 || i + 1 == frames {
                    let logical = View::meshes(&frame.faces, &frame.model, false, vec![]);
                    checks.push(json!({"frame":i,"draw_batches":frame.meshes.len(),"result":fingerprint(&frame.model,&frame.shadow,&logical,&frame.masks)}));
                }
            }
            state.advance(16);
        }
        let times = [
            "pose_geometry",
            "shadow",
            "project_sort",
            "meshes_hit_masks",
            "input_mask",
            "total",
        ]
        .into_iter()
        .zip(measures)
        .map(|(name, mut v)| {
            v.sort_unstable_by(f64::total_cmp);
            let p = |percent: usize| v[(v.len() * percent).div_ceil(100) - 1];
            (name.to_owned(), json!({"p50":p(50),"p95":p(95)}))
        })
        .collect::<serde_json::Map<_, _>>();
        results.insert(mode.into(), json!({"ms":times,"checkpoints":checks}));
    }
    Ok(json!({"frames":frames,"warmup":warmup,"size":[width,height],"outfit":outfit.id(),"clip":rig.clips.get(clip).map(|c|&c.name),"atlas":atlas,"modes":results}).to_string())
}
