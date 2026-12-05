//! Opt-in measurements of the private runtime package. All reported distances are
//! in millimetres after undoing the rig's normalization to the viewport.
//! Set OPENANIMATES_CLOTH_JOINTS=1 to also print root-local sleeve joint transforms.
use super::*;
use super::super::skirt::Simulation;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

#[derive(Default, Debug)]
struct Measurements {
    seam_mm: f32,
    fixed_mm: f32,
    stretch_p99: f32,
    stretch_max: f32,
    excursion_mm: f32,
}

fn seam_pairs(part: &Primitive, active: &[bool]) -> Vec<(usize, usize)> {
    let mut copies: HashMap<[u32; 3], Vec<usize>> = HashMap::new();
    let mut pairs = Vec::new();
    for (v, &point) in part.positions.iter().enumerate().filter(|(v, _)| active[*v]) {
        let previous = copies.entry(point.to_array().map(f32::to_bits)).or_default();
        pairs.extend(previous.iter().map(|&a| (a, v)));
        previous.push(v);
    }
    pairs
}

// Both external captures measure the lowest seven centimetres of the reference frame.
fn lower_hem(reference: &[Vec3], scale: f32, eligible: &[usize]) -> Vec<usize> {
    let low = eligible.iter().map(|&v| reference[v].y).fold(f32::INFINITY, f32::min);
    let hem: Vec<_> = eligible.iter().copied().filter(|&v| reference[v].y <= low + 0.07 * scale).collect();
    assert!(!hem.is_empty());
    hem
}

fn hem_motion(placed: &[Vec3], reference: &[Vec3], shift: Vec3, direction: Vec3, hem: &[usize], mm: f32) -> (f32, f32) {
    let mut mean = 0.;
    let mut peak = 0f32;
    for &v in hem {
        let delta = (placed[v] - shift - reference[v]) * mm;
        mean += delta.dot(direction);
        peak = peak.max(delta.length());
    }
    (mean / hem.len() as f32, peak)
}

fn report_motion(name: &str, path: &str, amplitude: f32, hem_count: usize, start: u64, end: u64, response: &[(u64, f32, f32)], calibrated: bool) -> [(u64, f32); 3] {
    let lag = response.iter().min_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
    let over = response.iter().max_by(|a, b| a.1.total_cmp(&b.1)).unwrap();
    let peak = response.iter().max_by(|a, b| a.2.total_cmp(&b.2)).unwrap();
    let axis = if path == "forward" { "Z" } else { "X" };
    let last = response.iter().rev().find(|r| r.2 > 5.).map(|r| r.0);
    println!("{name} {:.0} cm root {path}: {hem_count} hem vertices, lag {:.2} mm at {}, overshoot {:.2} mm at {}, max 3D {:.2} mm at {}, last >5 mm {last:?}", 100. * amplitude, lag.1, lag.0, over.1, over.0, peak.2, peak.0);
    for &(sample, mean, peak) in response.iter().filter(|r| [start, end, end + 6, end + 13, end + 20, 180, 203, 227, 250].contains(&r.0)) {
        println!("{name} {path} sample {sample}, hem {axis} {mean:.2} mm, hem max {peak:.2} mm");
    }
    let reference = match (name, path) {
        ("Dress", "step") => Some((11.062, 1.063)),
        ("Skirt", "step") => Some((2.940, 0.587)),
        ("Dress", "smooth") => Some((7.524, 1.268)),
        ("Skirt", "smooth") => Some((1.689, 0.336)),
        _ => None,
    };
    if let Some((late, last_ten)) = reference {
        let rms = |first: u64| {
            let sum: f32 = response.iter().filter(|r| r.0 >= first).map(|r| r.1 * r.1).sum();
            (sum / (251 - first) as f32).sqrt()
        };
        let measured_late = rms(181);
        let measured_last_ten = rms(241);
        println!("{name} {path} mean hem X RMS: frames 181–250 {measured_late:.3} mm (reference {late:.3}), frames 241–250 {measured_last_ten:.3} mm (reference {last_ten:.3})");
        if calibrated {
            for (measured, expected) in [(measured_late, late), (measured_last_ten, last_ten)] {
                assert!((measured - expected).abs() <= 1.5 + 0.2 * expected,
                    "{name} {path} late RMS {measured:.3} mm, reference {expected:.3} mm");
            }
        }
    }
    assert!(lag.1 < -1. && peak.2.is_finite(), "{name}: {lag:?} {peak:?}");
    [(lag.0, lag.1), (over.0, over.1), (peak.0, peak.2)]
}

fn measured_root_motion(rig: &Rig, group: usize, rest: &[Vec3], paint: &[bool], bodies: &[wardrobe::LegContact], name: &str, smooth: bool, calibrated: bool) {
    let mesh = &rig.skirts[&group];
    let fabric = &rig.fabrics.get(&group).unwrap_or(&rig.fabric).0;
    let mm = 1000. / rig.scale;
    let mut simulation = Simulation::default();
    let mut reference = Vec::new();
    let mut hem = Vec::new();
    let mut response = Vec::new();
    let mut edge_mm = (f32::INFINITY, 0f32);
    let (reference_frame, start, end, amplitude, path) = if smooth {
        (50, 89, 107, 0.30, "smooth")
    } else {
        (100, 120, 132, 0.12, "step")
    };
    for sample in 0..=250u64 {
        let t = (sample.saturating_sub(start) as f32 / (end - start) as f32).min(1.);
        let progress = if smooth { t * t * (3. - 2. * t) } else { t };
        let shift = Vec3::X * (amplitude * progress * rig.scale);
        let skinned = rest.iter().map(|&p| p + shift).collect::<Vec<_>>();
        let colliders = bodies.iter().map(|b| wardrobe::LegContact {
            start: b.start + shift, end: b.end + shift, ..*b
        }).collect::<Vec<_>>();
        simulation.begin((sample * 1000 + 30) / 60);
        let placed = simulation.pose(group, mesh, fabric, &skinned, &[], &colliders, rig.scale);
        if sample < reference_frame { continue; }
        if sample == reference_frame {
            reference = placed.clone();
            let eligible = (0..paint.len()).filter(|&v| paint[v]).collect::<Vec<_>>();
            hem = lower_hem(&reference, rig.scale, &eligible);
        }
        let (mean, peak) = hem_motion(&placed, &reference, shift, Vec3::X, &hem, mm);
        response.push((sample, mean, peak));
        if name == "Skirt" {
            let length = placed[3636].distance(placed[3637]) * mm;
            edge_mm = (edge_mm.0.min(length), edge_mm.1.max(length));
        }
    }
    let extrema = report_motion(name, path, amplitude, hem.len(), start, end, &response, calibrated);
    if name == "Skirt" { println!("Skirt {path} edge 3636–3637: {:.3} to {:.3} mm", edge_mm.0, edge_mm.1); }
    if calibrated {
        // The 12 cm translation sets the response. The independently recorded 30 cm
        // smooth translation checks both signed extrema and the largest 3D deviation.
        let reference: &[(u64, f32)] = match (smooth, name) {
            (false, "Dress") => &[(133, -63.15), (156, 62.56)],
            (false, "Skirt") => &[(132, -44.00), (153, 33.84)],
            (true, "Dress") => &[(106, -147.197), (129, 133.209), (106, 160.301)],
            (true, "Skirt") => &[(104, -91.348), (124, 68.442), (105, 150.850)],
            _ => return,
        };
        for ((frame, displacement), &(expected_frame, expected_mm)) in extrema.into_iter().zip(reference) {
            assert!(frame.abs_diff(expected_frame) <= 4 && (0.75..=1.25).contains(&(displacement / expected_mm)),
                "{name}: {displacement:.2} mm at frame {frame}, reference {expected_mm:.2} mm at {expected_frame}");
        }
    }
}

fn measure_outfit(directory: &Path, file: &str, name: &str) {
    let rig = Rig::open(&directory.join(file)).unwrap();
    let dynamics = correctives::Dynamics::load(directory).unwrap();
    let paint = &dynamics.skirts[name];
    let part = rig.parts.iter().find(|part| part.tags.role == Role::Skirt).unwrap();
    let group = part.vertex_group;
    let mesh = &rig.skirts[&group];
    let state = Companion::default();
    let model = rig.frame(None, &state, None);
    let mut rest = vec![Vec3::ZERO; paint.len()];
    let mut edges = BTreeSet::new();
    let mut fixed = BTreeSet::new();
    let mut face = 0;
    for part in rig.parts.iter().filter(|p| p.tags.visible(&state)) {
        let triangles = part.indices.chunks_exact(3);
        if part.vertex_group == group {
            for (tri, rendered) in triangles.clone().zip(&model.faces[face..]) {
                let ids = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
                for (id, p) in ids.into_iter().zip(rendered.vertices) { rest[id] = p; }
                if ids.iter().any(|&v| paint[v]) {
                    fixed.extend(ids.into_iter().filter(|&v| !paint[v]));
                    for (a, b) in [(ids[0], ids[1]), (ids[1], ids[2]), (ids[2], ids[0])] {
                        edges.insert((a.min(b), a.max(b)));
                    }
                }
            }
        }
        face += triangles.len();
    }
    assert_eq!(face, model.faces.len());
    if let Some(anchors) = dynamics.skirt_settings.get(name).and_then(|s| s.anchors.as_ref()) {
        fixed = anchors.iter().copied().collect();
    }
    let seams = seam_pairs(part, paint);
    let edges: Vec<_> = edges.into_iter().filter_map(|(a, b)| {
        let length = rest[a].distance(rest[b]);
        (length > 0.001 * rig.scale).then_some((a, b, length))
    }).collect();
    assert!(!edges.is_empty() && !fixed.is_empty() && !seams.is_empty());
    let grip = rig.parts.iter().filter(|p| p.vertex_group == group)
        .flat_map(|p| p.cloth.lift_grips(crate::Zone::Center, 1., 1.))
        .filter(|&(_, v, _)| mesh.can_grab(v))
        .max_by(|a, b| a.0.total_cmp(&b.0)).unwrap().1;
    let (fabric, ids) = rig.fabrics.get(&group).unwrap_or(&rig.fabric);
    let neutral = rig.world(&rig.rest);
    let palettes = rig.skins.iter().map(|s| s.joints.iter().zip(&s.inverse)
        .map(|(&j, inv)| neutral[j] * *inv).collect()).collect::<Vec<_>>();
    let bind = rig.posed_part(part, &rig.weights, &palettes, &neutral).0;
    let mm = 1000. / rig.scale;
    let bind_error = rest.iter().zip(&bind).zip(paint).filter(|(_, free)| **free)
        .map(|((p, q), _)| p.distance(*q) * mm).fold(0., f32::max);
    let native_error = rest.iter().zip(part.positions.iter()).zip(paint).filter(|(_, free)| **free)
        .map(|((p, source), _)| rig.unscaled(*p).distance(*source) * 1000.).fold(0., f32::max);
    println!("{name} maximum default-frame difference from GLB node rest {bind_error:.3} mm, from skin bind {native_error:.3} mm");
    let bodies = rig.posed_bodies(&neutral);
    let bodies: Vec<_> = ids.iter().map(|&id| rig.normalized_body(bodies[id])).collect();
    for smooth in [false, true] {
        let calibrated = dynamics.skirt_settings.get(name).is_some_and(|s| s.swing.is_some());
        measured_root_motion(&rig, group, &rest, paint, &bodies, name, smooth, calibrated);
    }
    let mut simulation = Simulation::default();
    let mut no_grip = Simulation::default();
    let mut results: [Measurements; 4] = Default::default();
    let mut previous = rest.clone();
    let mut equilibrium = Vec::new();
    let mut idle_tremor: f32 = 0.;
    let mut released_mm = 0.;
    let mut standing_residual_mm = 0.;
    let mut held_rise_mm = 0.;
    let mut worst_edges = [(0, 0, 0., 0., 0); 4];
    for frame in 0..300 {
        let ease = |start: i32, duration: f32| {
            let t = ((frame - start) as f32 / duration).clamp(0., 1.);
            t * t * (3. - 2. * t)
        };
        let shift = Vec3::X * (0.3 * rig.scale * ease(89, 18.));
        let skinned: Vec<_> = rest.iter().map(|p| *p + shift).collect();
        let colliders: Vec<_> = bodies.iter().map(|b| wardrobe::LegContact {
            start: b.start + shift, end: b.end + shift, ..*b
        }).collect();
        let phase = match frame { 0..=89 => 0, 90..=149 => 1, 150..=209 => 2, _ => 3 };
        let control = (phase == 2).then(|| {
            let goal = skinned[grip] + Vec3::new(0., 0.16, 0.04) * (ease(149, 24.) * rig.scale);
            (grip, fabric.held(skinned[grip], goal, rig.scale, mesh.length(grip)))
        });
        simulation.begin((frame as u64 * 1000 + 30) / 60);
        no_grip.begin((frame as u64 * 1000 + 30) / 60);
        let points = simulation.pose(group, mesh, fabric, &skinned, control.as_slice(), &colliders, rig.scale);
        let freely = no_grip.pose(group, mesh, fabric, &skinned, &[], &colliders, rig.scale);
        assert!(points.iter().all(|p| p.is_finite()));
        let report = &mut results[phase];
        for &(a, b) in &seams { report.seam_mm = report.seam_mm.max(points[a].distance(points[b]) * mm); }
        for &v in &fixed { report.fixed_mm = report.fixed_mm.max(points[v].distance(skinned[v]) * mm); }
        let mut ratios: Vec<_> = edges.iter().map(|&(a, b, d)| {
            let length = points[a].distance(points[b]);
            let ratio = length / d;
            if ratio > report.stretch_max {
                worst_edges[phase] = (a, b, d * mm, length * mm, frame);
            }
            report.stretch_max = report.stretch_max.max(ratio);
            ratio
        }).collect();
        let percentile = ratios.len() * 99 / 100;
        report.stretch_p99 = report.stretch_p99.max(*ratios.select_nth_unstable_by(percentile, f32::total_cmp).1);
        for (v, _) in paint.iter().enumerate().filter(|(_, &free)| free) {
            report.excursion_mm = report.excursion_mm.max(points[v].distance(skinned[v]) * mm);
            if (60..90).contains(&frame) { idle_tremor = idle_tremor.max(points[v].distance(previous[v]) * mm); }
        }
        if frame == 89 {
            // Compare at the final carrier position with the shape settled before any movement.
            equilibrium = points.iter().map(|p| *p + Vec3::X * (0.30 * rig.scale)).collect();
        }
        if frame == 209 { held_rise_mm = (points[grip].y - freely[grip].y) * mm; }
        if frame == 299 {
            released_mm = points.iter().zip(&freely).map(|(a,b)| a.distance(*b) * mm).fold(0., f32::max);
            standing_residual_mm = points.iter().zip(&equilibrium).map(|(a,b)| a.distance(*b) * mm).fold(0., f32::max);
        }
        previous = points;
    }
    println!("{name}: {} duplicate pairs, {} pinned vertices, {} edges >1 mm, idle tremor {idle_tremor:.3} mm/frame, held rise {held_rise_mm:.1} mm, residual after 1.5 s {released_mm:.2} mm vs unheld control, {standing_residual_mm:.2} mm vs settled rest", seams.len(), fixed.len(), edges.len());
    for (phase, (a, b, before, after, frame)) in ["motion", "hold"].into_iter().zip(&worst_edges[1..3]) {
        let edge_distance = fixed.iter().map(|&v| rest[*a].distance(rest[v]).min(rest[*b].distance(rest[v]))).fold(f32::INFINITY, f32::min);
        let label = |v: usize| if paint[v] { "movable" } else if fixed.contains(&v) { "pin" } else { "ignored" };
        println!("{name} worst {phase} edge {a}-{b} at frame {frame}: {before:.2} -> {after:.2} mm, paint {:?}, {:.1} mm from grip, {:.1} mm from pins", [label(*a), label(*b)], rest[*a].distance(rest[grip]) * mm, edge_distance * mm);
    }
    for (phase, report) in ["rest", "motion", "hold", "release"].into_iter().zip(&results) {
        println!("{name} {phase}: {report:?}");
    }
    assert!(idle_tremor < 1. && held_rise_mm > 20. && released_mm < 10., "{name}: tremor {idle_tremor}, rise {held_rise_mm}, released {released_mm}");
    assert!(results[1].excursion_mm > 2., "{name}: cloth moved rigidly with its carrier");
    for (phase, report) in results.iter().enumerate() {
        assert!(report.fixed_mm < 0.01 && report.seam_mm < 1., "{name}: {report:?}");
        // Peak per-frame strain for the same 30 cm unheld motion in the original.
        // Allow 10% for the percentile and 25% for an individual short edge across bind poses.
        let (p99, peak) = match (phase, name) {
            (1, "Skirt") => (1.70578 * 1.10, 1.936 * 1.25),
            (1, "Dress") => (1.32494 * 1.10, 2.15861 * 1.25),
            _ => (1.5, 3.),
        };
        assert!(report.stretch_p99 <= p99 && report.stretch_max <= peak, "{name}: {report:?}");
    }
}

fn skin_bind_world(rig: &Rig, part: &Primitive) -> Vec<Mat4> {
    let skin = &rig.skins[part.skin.unwrap()];
    let mut world = vec![None; rig.rest.len()];
    for &(joints, weights) in &part.influences {
        for (id, weight) in joints.into_iter().zip(weights) {
            let id = id as usize;
            if weight > 0. { world[skin.joints[id]] = Some(skin.inverse[id].inverse()); }
        }
    }
    // Unweighted attachment nodes have no inverse bind. Recover their world transforms
    // from the skinned children, then fill remaining branches with their authored locals.
    for &n in rig.order.iter().rev() {
        if let (Some(child), Some(p)) = (world[n], rig.parents[n]) {
            world[p].get_or_insert_with(|| child * rig.rest[n].matrix().inverse());
        }
    }
    for &n in &rig.order {
        if world[n].is_none() {
            let parent = rig.parents[n].map_or(rig.basis, |p| world[p].unwrap());
            world[n] = Some(parent * rig.rest[n].matrix());
        }
    }
    world.into_iter().map(Option::unwrap).collect()
}

fn sleeve_mesh<'a>(rig: &'a Rig, doc: &gltf::Gltf) -> (&'a Primitive, Vec<bool>) {
    let garment = doc.nodes().find(|n| n.mesh().is_some_and(|m| m.name() == Some("Kim_top_low"))).unwrap();
    let part = rig.parts.iter().find(|p| p.node == garment.index()).unwrap();
    let skin = &rig.skins[part.skin.unwrap()];
    let sleeve: Vec<_> = doc.nodes().map(|n| n.name().is_some_and(|s| s.contains("_sleeve_"))).collect();
    let free = part.influences.iter().map(|(j, w)| {
        j.iter().zip(w).any(|(&j, &w)| w > 0. && sleeve[skin.joints[j as usize]])
    }).collect();
    (part, free)
}

fn measure_sleeves(directory: &Path, direction: Vec3, native_bind: bool) {
    let path = directory.join("ani-04.glb");
    let doc = crate::avatar::gltf(&read(&path, LIMIT).unwrap()).unwrap();
    let rig = Rig::open(&path).unwrap();
    let (part, free) = sleeve_mesh(&rig, &doc);
    let roots: Vec<_> = correctives::Dynamics::load(directory).unwrap().chains.into_iter()
        .flat_map(|chain| chain.roots).filter(|n| n.contains("_sleeve_"))
        .map(|name| doc.nodes().find(|n| n.name() == Some(&name)).unwrap().index()).collect();
    let seams = seam_pairs(part, &free);
    assert!(!roots.is_empty() && !seams.is_empty());
    let points = |world: &[Mat4]| {
        let palettes = rig.skins.iter().map(|s| s.joints.iter().zip(&s.inverse).map(|(&j, inv)| world[j] * *inv).collect()).collect::<Vec<_>>();
        rig.posed_part(part, &rig.weights, &palettes, world).0
    };
    let neutral = if native_bind { skin_bind_world(&rig, part) } else { rig.world(&rig.rest) };
    let rest = points(&neutral);
    let pose = if native_bind { "skin bind" } else { "GLB node rest" };
    if native_bind {
        for v in [1238, 1240] {
            assert!(rig.unscaled(rest[v]).distance(part.positions[v]) < 0.00001);
        }
    }
    let mut state = Companion::default();
    state.set_outfit(crate::Outfit::Kimono);
    let displayed = rig.frame(None, &state, None);
    let mut first_face = 0;
    let mut displayed_sleeve = rest.clone();
    for p in rig.parts.iter().filter(|p| p.tags.visible(&state)) {
        let triangles = p.indices.chunks_exact(3);
        if p.vertex_group == part.vertex_group {
            for (ids, face) in triangles.clone().zip(&displayed.faces[first_face..]) {
                for (&v, point) in ids.iter().zip(face.vertices) { displayed_sleeve[v as usize] = point; }
            }
        }
        first_face += triangles.len();
    }
    assert_eq!(first_face, displayed.faces.len());
    let mm = 1000. / rig.scale;
    let bind_error = free.iter().enumerate().filter(|(_, active)| **active)
        .map(|(v, _)| displayed_sleeve[v].distance(rest[v]) * mm).fold(0., f32::max);
    let displayed_edge = displayed_sleeve[1238].distance(displayed_sleeve[1240]) * mm;
    println!("Kim_top_low maximum default frame vs {pose} difference {bind_error:.3} mm; displayed edge 1238–1240 {displayed_edge:.3} mm before simulation");
    let mut edges = BTreeSet::new();
    for t in part.indices.chunks_exact(3) {
        for (a, b) in [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])] {
            let (a, b) = (a as usize, b as usize);
            if free[a] || free[b] { edges.insert((a.min(b), a.max(b))); }
        }
    }
    let mut simulation = Simulation::default();
    let mut excursion = [0f32; 3];
    let mut residual = 0f32;
    let mut fixed = 0f32;
    let mut gap = 0f32;
    let mut stretch = [0f32; 3];
    let mut stretch_p99 = [0f32; 3];
    let mut worst_edge = (0, 0, 0., 0.);
    let mut counted = 0;
    let mut settled_edge = 0.;
    let mut squeezed_edge = (0, f32::INFINITY);
    let mut stretched_edge = (0, 0.);
    let mut final_edge = 0.;
    let mut t_pose_samples = Vec::new();
    let mut equilibrium: Vec<Vec3> = Vec::new();
    let mut captured = Vec::new();
    let mut hem = Vec::new();
    let mut response = Vec::new();
    let print_joints = std::env::var("OPENANIMATES_CLOTH_JOINTS").as_deref() == Ok("1");
    for frame in 0..=250 {
        let t = ((frame as f32 - 89.) / 18.).clamp(0., 1.);
        let shift = direction * (0.3 * t * t * (3. - 2. * t));
        let mut world: Vec<_> = neutral.iter().map(|&m| Mat4::from_translation(shift) * m).collect();
        let bodies = rig.posed_bodies(&world);
        simulation.begin((frame * 1000 + 30) / 60);
        for (id, chain) in rig.chains.iter().enumerate() {
            simulation.sway(id, chain, &mut world, &bodies, &rig.hit_nodes);
        }
        for &i in &roots {
            fixed = fixed.max((world[i].w_axis.truncate() - (neutral[i].w_axis.truncate() + shift)).length() * 1000.);
        }
        let now = points(&world);
        if frame >= 50 {
            if frame == 50 {
                captured = now.clone();
                hem = lower_hem(&captured, rig.scale, &(0..now.len()).collect::<Vec<_>>());
            }
            let (mean, peak) = hem_motion(&now, &captured, shift * rig.scale, direction, &hem, mm);
            response.push((frame, mean, peak));
        }
        let phase = match frame { 0..=89 => 0, 90..=107 => 1, _ => 2 };
        for (v, _) in free.iter().enumerate().filter(|(_, &v)| v) {
            let delta = now[v] - rest[v] - shift * rig.scale;
            excursion[phase] = excursion[phase].max(delta.length() * mm);
            if frame == 209 { residual = residual.max((delta - equilibrium[v]).length() * mm); }
        }
        if frame == 89 {
            equilibrium = now.iter().zip(&rest).map(|(a, b)| *a - *b).collect();
            settled_edge = now[1238].distance(now[1240]) * mm;
            println!("Kim_top_low {pose} edge 1238–1240 before physics {:.4} mm, at frame 89 {:.4} mm", rest[1238].distance(rest[1240]) * mm, now[1238].distance(now[1240]) * mm);
        }
        if print_joints && direction == Vec3::X && (frame == 89 || frame == 107) {
            for suffix in ["0_1", "1", "2", "0_2", "4", "5"] {
                let name = format!("outfit_05_sleeve_L_{suffix}");
                let v = doc.nodes().find(|n| n.name() == Some(name.as_str())).unwrap().index();
                let p = rig.parents[v].unwrap();
                let before = neutral[v].w_axis.truncate() - neutral[p].w_axis.truncate();
                let after = world[v].w_axis.truncate() - world[p].w_axis.truncate();
                let (_, q_off, xyz_off) = neutral[v].to_scale_rotation_translation();
                let (_, q_on, xyz_on) = world[v].to_scale_rotation_translation();
                println!("Kim_top_low {pose} f{frame} {name} off/on XYZ {:?}/{:?} m, quaternion {:?}/{:?}, parent lengths {:.2}/{:.2} mm, turn {:.2} deg",
                    xyz_off.to_array(), (xyz_on - shift).to_array(), q_off.normalize().to_array(), q_on.normalize().to_array(),
                    before.length() * 1000., after.length() * 1000., before.angle_between(after).to_degrees());
            }
        }
        let edge = now[1238].distance(now[1240]) * mm;
        if (90..=120).contains(&frame) && edge < squeezed_edge.1 { squeezed_edge = (frame, edge); }
        if (90..=120).contains(&frame) && edge > stretched_edge.1 { stretched_edge = (frame, edge); }
        if frame == 250 { final_edge = edge; }
        for &(a, b) in &seams { gap = gap.max(now[a].distance(now[b]) * mm); }
        if native_bind && frame < 50 { continue; }
        let mut ratios = Vec::new();
        let mut frame_max = 0f32;
        // The native sleeve capture excludes only edges up to one micrometre long.
        let cutoff_mm = if native_bind { 0.001 } else { 1. };
        for &(a, b) in &edges {
            let length = rest[a].distance(rest[b]);
            let deformed = now[a].distance(now[b]);
            if length * mm <= cutoff_mm { continue; }
            let ratio = deformed / length;
            ratios.push(ratio);
            frame_max = frame_max.max(ratio);
            if ratio > stretch[phase] {
                stretch[phase] = ratio;
                if phase == 1 { worst_edge = (a, b, length * mm, deformed * mm); }
            }
        }
        counted = ratios.len();
        let percentile = ratios.len() * 99 / 100;
        let frame_p99 = *ratios.select_nth_unstable_by(percentile, f32::total_cmp).1;
        stretch_p99[phase] = stretch_p99[phase].max(frame_p99);
        if !native_bind && direction == Vec3::X && [89, 104, 105, 106, 107, 108, 120, 250].contains(&frame) {
            t_pose_samples.push((frame, frame_p99, frame_max));
        }
    }
    let motion = if direction == Vec3::Z { "forward" } else { "smooth" };
    let [lag, over, peak] = report_motion(&format!("Kim_top_low {pose}"), motion, 0.30, hem.len(), 89, 107, &response, false);
    println!("Kim_top_low {pose} {direction}: {} weighted sleeve vertices, {} roots, {} duplicate pairs, excursions (rest/motion/stop) {excursion:.2?} mm, final residual {residual:.3} mm, root drift {fixed:.3} mm, seam gap {gap:.3} mm, peak edge ratios {stretch:.3?}, p99 {stretch_p99:.3?}, worst moving edge {worst_edge:?}", free.iter().filter(|&&v| v).count(), roots.len(), seams.len());
    assert!(fixed < 0.01 && gap < 1. && residual < 10. && excursion[1] > 1.);
    let last = response.iter().rev().find(|r| r.2 > 5.).map(|r| r.0).unwrap();
    let fits = |actual: f32, expected: f32| (0.75..=1.25).contains(&(actual / expected));
    if direction == Vec3::X {
        println!("Kim_top_low {pose} validation: {counted} edges, stitch begins at {settled_edge:.3} mm, shortest {squeezed_edge:?}, longest {stretched_edge:?}, ends at {final_edge:.3} mm, last above 5 mm at {last}");
        if !native_bind { println!("Kim_top_low GLB node rest OFF-normalized (frame, P99, max) {t_pose_samples:.3?}"); }
        let (resting, extreme, reference_frame, reference_length) = if native_bind {
            (9.782, squeezed_edge, 103, 2.461)
        } else {
            (2.635, stretched_edge, 106, 15.337)
        };
        assert!(fits(settled_edge, resting) && fits(final_edge, resting) && fits(extreme.1, reference_length) && extreme.0.abs_diff(reference_frame) <= 4,
            "{pose} stitch: rest {settled_edge:.3}, extreme {extreme:?}, final {final_edge:.3}");
        let (expected_lag, expected_peak, peak_frame, last_frame) = if native_bind {
            (-85.09, 123.08, 104, 130)
        } else {
            (-26.95, 126.73, 105, 134)
        };
        assert!(fits(lag.1, expected_lag) && lag.0.abs_diff(104) <= 4 && over.1 < 5. && fits(peak.1, expected_peak) && peak.0.abs_diff(peak_frame) <= 4,
            "{pose} hem lag {lag:?}, overshoot {over:?}, peak {peak:?}");
        assert!(last.abs_diff(last_frame) <= 6, "last above 5 mm at {last}, reference at {last_frame}");
        if native_bind {
            assert_eq!(counted, 2717, "native capture edge selection");
            for (phase, (p99, peak)) in [(2.177, 4.560), (2.586, 5.601), (2.596, 5.555)].into_iter().enumerate() {
                assert!(fits(stretch_p99[phase], p99) && fits(stretch[phase], peak),
                    "phase {phase}: weighted p99 {:.3}, peak {:.3}, reference {p99:.3}/{peak:.3}", stretch_p99[phase], stretch[phase]);
            }
        } else {
            // Each captured edge is divided by its own length with physics switched off in the same T pose.
            let reference = [(1.105077, 1.440647), (2.397443, 5.362997), (2.390607, 5.498688),
                (2.361144, 5.515716), (2.299737, 5.415988), (2.206530, 5.157884),
                (1.200046, 2.053560), (1.105083, 1.440693)];
            assert_eq!(counted, 2713, "T pose capture edge selection");
            assert!(fits(stretch_p99[1], 2.397443) && fits(stretch[1], 5.515716),
                "T pose moving p99 {:.3}, peak {:.3}", stretch_p99[1], stretch[1]);
            assert_eq!(t_pose_samples.len(), reference.len());
            for ((frame, p99, peak), (expected_p99, expected_peak)) in t_pose_samples.into_iter().zip(reference) {
                assert!(fits(p99, expected_p99) && fits(peak, expected_peak),
                    "T pose at {frame}: weighted p99 {p99:.3}, peak {peak:.3}, reference {expected_p99:.3}/{expected_peak:.3}");
            }
        }
    } else {
        assert_eq!(counted, 2713, "T pose forward capture edge selection");
        assert!(fits(lag.1, -29.046) && lag.0.abs_diff(104) <= 4 && fits(peak.1, 140.092) && peak.0.abs_diff(104) <= 4,
            "T pose forward hem lag {lag:?}, peak {peak:?}");
        assert!(last.abs_diff(121) <= 6, "T pose forward last above 5 mm at {last}, reference at 121");
        assert!(fits(stretch_p99[1], 1.702654) && fits(stretch[1], 2.937227),
            "T pose forward moving p99 {:.3}, peak {:.3}", stretch_p99[1], stretch[1]);
    }
}

fn package() -> PathBuf {
    PathBuf::from(std::env::var_os("OPENANIMATES_CLOTH_PACKAGE").expect("set OPENANIMATES_CLOTH_PACKAGE"))
}

#[test]
#[ignore = "requires an explicit path to the private Ani package"]
fn package_cloth_motion_and_seams_dress() {
    measure_outfit(&package(), "ani-01.glb", "Dress");
}

#[test]
#[ignore = "requires an explicit path to the private Ani package"]
fn package_cloth_motion_and_seams_skirt() {
    measure_outfit(&package(), "ani-02.glb", "Skirt");
}

#[test]
#[ignore = "requires an explicit path to the private Ani package"]
fn package_cloth_motion_and_seams_kimono_x() {
    measure_sleeves(&package(), Vec3::X, false);
}

#[test]
#[ignore = "requires an explicit path to the private Ani package"]
fn package_cloth_motion_and_seams_kimono_z() {
    measure_sleeves(&package(), Vec3::Z, false);
}

#[test]
#[ignore = "requires an explicit path to the private Ani package"]
fn package_cloth_motion_and_seams_kimono_bind() {
    measure_sleeves(&package(), Vec3::X, true);
}

#[test]
#[ignore = "requires an explicit path to the private Ani package"]
fn package_cloth_interactive_faces() {
    use super::super::{frame::FrameCache, nylon::Simulator, scene::View};
    use crate::Outfit;
    let directory = package();
    for (file, outfit) in [("ani-01.glb", Outfit::Gothic), ("ani-02.glb", Outfit::Lace), ("ani-04.glb", Outfit::Kimono)] {
        let path = directory.join(file);
        let rig = Rig::open(&path).unwrap();
        let mut state = Companion::default();
        state.set_outfit(outfit);
        let sleeve = outfit == Outfit::Kimono;
        let (part, vertex, target, sleeve_corners) = if sleeve {
            let doc = crate::avatar::gltf(&read(&path, LIMIT).unwrap()).unwrap();
            let (part, sleeve_vertices) = sleeve_mesh(&rig, &doc);
            let corners = part.indices.iter().enumerate().filter_map(|(corner, &v)| sleeve_vertices[v as usize].then_some(corner)).collect();
            (part, 1238, None, corners)
        } else {
            rig.parts.iter().filter(|p| p.tags.visible(&state) && p.tags.role == Role::Skirt)
                .find_map(|p| p.cloth.targets().find_map(|t| {
                    let v = p.cloth.anchor_index(t)?;
                    rig.skirts[&p.vertex_group].can_grab(v).then_some((p, v, Some(t), Vec::new()))
                })).unwrap()
        };
        let first = rig.parts.iter().take_while(|p| !std::ptr::eq(*p, part))
            .filter(|p| p.tags.visible(&state)).map(|p| p.indices.len() / 3).sum::<usize>();
        let corner = part.indices.iter().position(|&v| v as usize == vertex).unwrap();
        let point = |model: &Model, c: usize| model.faces[first + c / 3].vertices[c % 3];
        let rect = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(400., 600.));
        let view = View::for_state(rect, 1., &state);
        let (mut cache, mut nylon) = (FrameCache::default(), Simulator::default());
        let (mut still_air, mut still_nylon) = (FrameCache::default(), Simulator::default());
        let mut rest = Vec3::ZERO;
        let (mut peak, mut released, mut returned) = (0f32, 0., 0.);
        for frame in 0..=210 {
            let now = (frame * 1000 + 30) / 60;
            let dt = now - state.now();
            state.advance(dt);
            let held = (75..=110).contains(&frame);
            if let Some(t) = target {
                if frame == 75 { state.press(t).unwrap(); }
                if frame == 111 { state.release().unwrap(); }
            }
            let reach = target.filter(|_| held).map(|t| {
                let amount = ((frame - 75) as f32 / 12.).min(1.);
                (t, rest + Vec3::new(0., 0.14, 0.03) * (amount * rig.scale))
            });
            if sleeve {
                let pointer = held.then(|| {
                    let across = 0.18 * rig.scale * ((frame - 75) as f32 * 0.27).sin();
                    let p = view.rot() * rest;
                    view.center + egui::vec2(p.x + across, -p.y) * view.scale
                });
                cache.stir(&rig, view, pointer, dt);
            }
            let (prepared, _, _) = cache.prepare_nylon(&rig, &state, None, reach, None, view, None, Some(&mut nylon));
            let shown = point(&prepared.model, corner);
            if frame == 74 { rest = shown; }
            let difference = if sleeve {
                let (control, _, _) = still_air.prepare_nylon(&rig, &state, None, None, None, view, None, Some(&mut still_nylon));
                sleeve_corners.iter().map(|&c| point(&prepared.model, c).distance(point(&control.model, c))).fold(0., f32::max)
            } else { shown.distance(rest) };
            let mm = difference * 1000. / rig.scale;
            if held { peak = peak.max(mm); }
            if frame == 111 { released = mm; }
            if frame == 210 { returned = mm; }
        }
        let observed = if sleeve { format!("{} sleeve corners vs still air", sleeve_corners.len()) } else { format!("hem vertex {vertex}") };
        println!("{outfit:?} interactive faces ({observed}): gesture {peak:.2} mm, first released frame {released:.2} mm, settled {returned:.2} mm");
        let threshold = if sleeve { 1. } else { 20. };
        assert!(peak > threshold && released > 0.5 && returned < peak * 0.20,
            "{outfit:?} displayed gesture {peak:.2} mm, first released frame {released:.2}, settled {returned:.2}");
    }
}

fn characters_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("OPENANIMATES_CHARACTERS_DIR") {
        return PathBuf::from(dir);
    }
    package().parent().expect("package parent").join("characters")
}

fn capsule_clearance(body: &wardrobe::LegContact, point: Vec3) -> f32 {
    let axis = body.end - body.start;
    let l2 = axis.length_squared();
    let t = if l2 > 1e-12 { ((point - body.start).dot(axis) / l2).clamp(0.0, 1.0) } else { 0.0 };
    let c = body.start + axis * t;
    let r = body.start_radius + (body.end_radius - body.start_radius) * t;
    point.distance(c) - r
}

fn apply_world_leg_pose(
    rig: &Rig,
    neutral: &[Mat4],
    local: &mut [Trs],
    side: &str,
    fwd_rad: f32,
    side_rad: f32,
    knee_rad: f32,
) {
    let root_rot = rig.basis.to_scale_rotation_translation().1;
    let bone_world_rot = |idx: usize| -> Quat {
        let (_, r, _) = neutral[idx].to_scale_rotation_translation();
        r.normalize()
    };
    let q_hip = Quat::from_rotation_z(side_rad) * Quat::from_rotation_x(-fwd_rad);
    if let Some(&lu) = rig.bones.get(&format!("{side}UpperLeg")) {
        let p_rot = rig.parents[lu].map(bone_world_rot).unwrap_or(root_rot);
        local[lu].r = (p_rot.inverse() * q_hip * p_rot * local[lu].r).normalize();
        if let Some(&ll) = rig.bones.get(&format!("{side}LowerLeg")) {
            let u_rot = bone_world_rot(lu);
            let q_knee = Quat::from_rotation_x(knee_rad);
            local[ll].r = (u_rot.inverse() * q_knee * u_rot * local[ll].r).normalize();
        }
    }
}

fn audit_character_skirt(path: &Path, label: &str, max_mid_pen_mm: f32, check_mita_skin: bool) {
    let rig = Rig::open(path).unwrap_or_else(|e| panic!("failed to open {label} ({path:?}): {e}"));
    let part = rig
        .parts
        .iter()
        .find(|p| p.tags.role == Role::Skirt && rig.skirts.contains_key(&p.vertex_group))
        .or_else(|| {
            rig.parts
                .iter()
                .filter(|p| rig.skirts.contains_key(&p.vertex_group))
                .max_by_key(|p| {
                    let m = &rig.skirts[&p.vertex_group];
                    p.indices.iter().filter(|&&v| m.is_bound(v as usize)).count()
                })
        })
        .unwrap_or_else(|| panic!("{label}: no simulated skirt part found"));
    let group = part.vertex_group;
    let mesh = &rig.skirts[&group];
    let (fabric, collider_ids) = rig.fabrics.get(&group).unwrap_or(&rig.fabric);
    let mm = 1000.0 / rig.scale;

    let make_palettes = |world: &[Mat4]| -> Vec<Vec<Mat4>> {
        rig.skins
            .iter()
            .map(|s| s.joints.iter().zip(&s.inverse).map(|(&j, inv)| world[j] * *inv).collect())
            .collect()
    };
    let neutral = rig.world(&rig.rest);
    let rest_palettes = make_palettes(&neutral);
    let rest_base = rig.posed_part(part, &rig.weights, &rest_palettes, &neutral).0;
    let rest_bodies_world = rig.posed_bodies(&neutral);
    let rest_bodies: Vec<wardrobe::LegContact> = collider_ids
        .iter()
        .filter_map(|&i| rest_bodies_world.get(i))
        .map(|&b| rig.normalized_body(b))
        .collect();
    assert!(!rest_bodies.is_empty(), "{label}: no skirt colliders");

    // Identify leg-only colliders (thigh/shin capsules) for penetration checks.
    let leg_bone_set: BTreeSet<usize> = ["leftUpperLeg", "rightUpperLeg", "leftLowerLeg", "rightLowerLeg"]
        .into_iter()
        .filter_map(|name| rig.bones.get(name).copied())
        .collect();
    let leg_col_indices: Vec<usize> = collider_ids
        .iter()
        .enumerate()
        .filter_map(|(ci, &body_id)| {
            rig.bodies.get(body_id).and_then(|&(b, _, _, _)| leg_bone_set.contains(&b).then_some(ci))
        })
        .collect();
    assert!(!leg_col_indices.is_empty(), "{label}: no leg colliders");

    // Optional Mita upper-thigh/hip skin coverage check in neutral metres space (leg-weighted
    // body skin only, excluding hips-weighted outer sweaters/clothing).
    if check_mita_skin {
        let upper_leg_set: BTreeSet<usize> = ["leftUpperLeg", "rightUpperLeg"]
            .into_iter()
            .filter_map(|name| rig.bones.get(name).copied())
            .collect();
        let mut total_skin = 0usize;
        let mut covered_skin = 0usize;
        let mut worst_poke_mm = 0.0f32;
        for p in &rig.parts {
            if p.tags.role == Role::Skirt || std::ptr::eq(p, part) {
                continue;
            }
            let Some(s) = p.skin else { continue };
            let skin = &rig.skins[s];
            let thigh_slots: BTreeSet<u16> = skin
                .joints
                .iter()
                .enumerate()
                .filter_map(|(slot, &j)| upper_leg_set.contains(&j).then(|| u16::try_from(slot).ok()).flatten())
                .collect();
            if thigh_slots.is_empty() {
                continue;
            }
            for vi in 0..p.positions.len() {
                let (js, ws) = p.influences[vi];
                let lw: f32 = js.iter().zip(ws).filter(|(sl, _)| thigh_slots.contains(sl)).map(|(_, w)| w).sum();
                if lw <= 0.4 {
                    continue;
                }
                let pt = rig.basis.transform_point3(p.positions[vi]);
                if !(0.78..=1.03).contains(&pt.y) {
                    continue;
                }
                let min_clr = collider_ids
                    .iter()
                    .filter_map(|&bi| rest_bodies_world.get(bi))
                    .map(|b| capsule_clearance(b, pt))
                    .fold(f32::INFINITY, f32::min);
                total_skin += 1;
                if min_clr <= 0.004 {
                    covered_skin += 1;
                }
                worst_poke_mm = worst_poke_mm.max(min_clr * 1000.0);
            }
        }
        let pct = 100.0 * covered_skin as f32 / total_skin.max(1) as f32;
        println!("{label} upper-thigh/hip skin coverage: {covered_skin}/{total_skin} ({pct:.1}% <= 4mm, max poke {worst_poke_mm:.2}mm)");
        if pct < 95.0 {
            for &bi in collider_ids {
                if let Some(&(b, _, _, _)) = rig.bodies.get(bi) {
                    let c = rest_bodies_world[bi];
                    let bname = rig.bones.iter().find_map(|(k, &v)| (v == b).then_some(k.as_str())).unwrap_or("?");
                    println!("  col[{bi}] {bname}: a=({:.3},{:.3},{:.3}) b=({:.3},{:.3},{:.3}) r=({:.3},{:.3})",
                        c.start.x, c.start.y, c.start.z, c.end.x, c.end.y, c.end.z, c.start_radius, c.end_radius);
                }
            }
            let mut poke_samples = Vec::new();
            for p in &rig.parts {
                if p.tags.role == Role::Skirt || std::ptr::eq(p, part) { continue; }
                let Some(s) = p.skin else { continue };
                let skin = &rig.skins[s];
                let thigh_slots: BTreeSet<u16> = skin.joints.iter().enumerate()
                    .filter_map(|(slot, &j)| upper_leg_set.contains(&j).then(|| u16::try_from(slot).ok()).flatten()).collect();
                for vi in 0..p.positions.len() {
                    let (js, ws) = p.influences[vi];
                    let lw: f32 = js.iter().zip(ws).filter(|(sl, _)| thigh_slots.contains(sl)).map(|(_, w)| w).sum();
                    if lw <= 0.4 { continue; }
                    let pt = rig.basis.transform_point3(p.positions[vi]);
                    if !(0.78..=1.03).contains(&pt.y) { continue; }
                    let min_clr = collider_ids.iter().filter_map(|&bi| rest_bodies_world.get(bi)).map(|b| capsule_clearance(b, pt)).fold(f32::INFINITY, f32::min);
                    if min_clr > 0.004 { poke_samples.push((min_clr * 1000.0, pt)); }
                }
            }
            poke_samples.sort_by(|a, b| b.0.total_cmp(&a.0));
            for (pmm, pt) in poke_samples.iter().take(8) {
                println!("  poke +{pmm:.2}mm at ({:.3}, {:.3}, {:.3})", pt.x, pt.y, pt.z);
            }
        }
        assert!(total_skin >= 50 && pct >= 95.0, "{label}: skin coverage {pct:.1}% < 95% (max poke {worst_poke_mm:.2}mm)");
    }

    // Active vertices, unique triangle edges, and UV seam pairs.
    let mut active = vec![false; part.positions.len()];
    let mut movable = vec![false; part.positions.len()];
    for &idx in &part.indices {
        let v = idx as usize;
        active[v] = true;
        if mesh.is_bound(v) {
            movable[v] = true;
        }
    }
    let seams = seam_pairs(part, &active);
    let mut edge_set = BTreeSet::new();
    for tri in part.indices.chunks_exact(3) {
        let [a, b, c] = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
        for (u, v) in [(a, b), (b, c), (c, a)] {
            if u != v && (movable[u] || movable[v]) {
                edge_set.insert((u.min(v), u.max(v)));
            }
        }
    }
    let edges: Vec<(usize, usize, f32)> = edge_set
        .into_iter()
        .map(|(a, b)| (a, b, rest_base[a].distance(rest_base[b])))
        .collect();
    // Clean up diagnostic prints from previous run and add compact Ani edge skinning check.
    let rest_v_pen: Vec<f32> = (0..rest_base.len())
        .map(|v| {
            leg_col_indices
                .iter()
                .map(|&ci| (-capsule_clearance(&rest_bodies[ci], rest_base[v])).max(0.0))
                .fold(0.0f32, f32::max)
        })
        .collect();
    let rest_m_pen: Vec<f32> = edges
        .iter()
        .map(|&(a, b, _)| {
            let m = (rest_base[a] + rest_base[b]) * 0.5;
            leg_col_indices
                .iter()
                .map(|&ci| (-capsule_clearance(&rest_bodies[ci], m)).max(0.0))
                .fold(0.0f32, f32::max)
        })
        .collect();

    let eval_pose = |sim: &mut Simulation, ms: u64, local: &[Trs]| -> (Vec<Vec3>, Vec<Vec3>, Vec<wardrobe::LegContact>) {
        let world = rig.world(local);
        let bodies_w = rig.posed_bodies(&world);
        let bodies: Vec<wardrobe::LegContact> = collider_ids
            .iter()
            .filter_map(|&i| bodies_w.get(i))
            .map(|&b| rig.normalized_body(b))
            .collect();
        let palettes = make_palettes(&world);
        let base = rig.posed_part(part, &rig.weights, &palettes, &world).0;
        sim.begin(ms);
        let out = sim.pose(group, mesh, fabric, &base, &[], &bodies, rig.scale);
        (out, base, bodies)
    };

    #[derive(Default)]
    struct Stats {
        max_stretch: f32,
        worst_edge: (usize, usize, usize, f32, f32, bool, bool),
        max_long_stretch: f32,
        worst_long_edge: (usize, usize, usize, f32, f32, bool, bool),
        max_p99: f32,
        max_jump_mm: f32,
        max_seam_mm: f32,
        max_fixed_mm: f32,
        max_v_pen_mm: f32,
        max_m_pen_mm: f32,
        impossible_midpoint: Option<(usize, usize, usize, f32, f32, f32)>,
    }

    let measure_frame = |frame_idx: usize, out: &[Vec3], base: &[Vec3], prev: &[Vec3], bodies: &[wardrobe::LegContact], stats: &mut Stats| -> f32 {
        assert!(out.iter().all(|p| p.is_finite()), "{label}: non-finite skirt vertex");
        let jump_mm = (0..out.len())
            .filter(|&v| movable[v])
            .map(|v| out[v].distance(prev[v]) * mm)
            .fold(0.0f32, f32::max);
        stats.max_jump_mm = stats.max_jump_mm.max(jump_mm);
        for &(a, b) in &seams {
            let gap = ((out[a] - out[b]) - (base[a] - base[b])).length() * mm;
            stats.max_seam_mm = stats.max_seam_mm.max(gap);
        }
        for v in 0..out.len() {
            if active[v] && !movable[v] {
                stats.max_fixed_mm = stats.max_fixed_mm.max(out[v].distance(base[v]) * mm);
            }
            if movable[v] {
                let pen = leg_col_indices
                    .iter()
                    .map(|&ci| (-capsule_clearance(&bodies[ci], out[v])).max(0.0))
                    .fold(0.0f32, f32::max)
                    - rest_v_pen[v];
                stats.max_v_pen_mm = stats.max_v_pen_mm.max(pen * mm);
            }
        }
        let mut ratios = Vec::with_capacity(edges.len());
        for (ei, &(a, b, rl)) in edges.iter().enumerate() {
            let rl_mm = rl * mm;
            if rl_mm >= 5.0 && movable[a] != movable[b] {
                let pin = if movable[a] { b } else { a };
                let edge_limit = rl * if rl_mm >= 30.0 { 1.25 } else { 2.5 };
                for &ci in &leg_col_indices {
                    let body = &bodies[ci];
                    let axis_len = body.end.distance(body.start);
                    let slope = if axis_len > 1e-6 { (body.start_radius - body.end_radius).abs() / axis_len } else { 0.0 };
                    // Clearance can grow by at most (1 + radius slope) per unit distance.
                    // A valid midpoint must lie within half the permitted edge length of its pin.
                    let depth = -capsule_clearance(body, base[pin]);
                    let lower = (depth - (1.0 + slope) * (edge_limit * 0.5 + 0.01 / mm) - rest_m_pen[ei]) * mm;
                    if lower > max_mid_pen_mm && stats.impossible_midpoint.map_or(true, |x| lower > x.5) {
                        stats.impossible_midpoint = Some((frame_idx, pin, ci, depth * mm, edge_limit * mm, lower));
                    }
                }
            }
            if rl_mm >= 5.0 {
                let cur_mm = out[a].distance(out[b]) * mm;
                let r = cur_mm / rl_mm;
                ratios.push(r);
                if r > stats.max_stretch {
                    stats.max_stretch = r;
                    stats.worst_edge = (frame_idx, a, b, rl_mm, cur_mm, movable[a], movable[b]);
                }
                if rl_mm >= 30.0 {
                    if r > stats.max_long_stretch {
                        stats.max_long_stretch = r;
                        stats.worst_long_edge = (frame_idx, a, b, rl_mm, cur_mm, movable[a], movable[b]);
                    }
                }
            }
            if movable[a] || movable[b] {
                let mid = (out[a] + out[b]) * 0.5;
                let mpen = leg_col_indices
                    .iter()
                    .map(|&ci| (-capsule_clearance(&bodies[ci], mid)).max(0.0))
                    .fold(0.0f32, f32::max)
                    - rest_m_pen[ei];
                stats.max_m_pen_mm = stats.max_m_pen_mm.max(mpen * mm);
            }
        }
        if !ratios.is_empty() {
            ratios.sort_by(|a, b| a.total_cmp(b));
            let idx = ((ratios.len() - 1) as f32 * 0.99).round() as usize;
            stats.max_p99 = stats.max_p99.max(ratios[idx]);
        }
        jump_mm
    };

    // Scenario A: 90 idle frames (zero outward radial rest inflation beyond bind pose)
    let mut sim = Simulation::default();
    let mut ms = 0u64;
    let mut prev = rest_base.clone();
    let mut idle_stats = Stats::default();
    let mut idle_tremor = 0.0f32;
    let mut out = rest_base.clone();
    for f in 0..90u64 {
        ms += 16;
        let (o, base, bodies) = eval_pose(&mut sim, ms, &rig.rest);
        let jump = measure_frame(f as usize, &o, &base, &prev, &bodies, &mut idle_stats);
        if f >= 60 {
            idle_tremor = idle_tremor.max(jump);
        }
        prev = o.clone();
        out = o;
    }
    let waist_center = {
        let mut sum = Vec3::ZERO;
        let mut cnt = 0usize;
        for v in 0..rest_base.len() {
            if active[v] && !movable[v] {
                sum += rest_base[v];
                cnt += 1;
            }
        }
        if cnt > 0 { sum / cnt as f32 } else { Vec3::ZERO }
    };
    let idle_sag_mm = out.iter().zip(&rest_base).map(|(a, b)| a.distance(*b) * mm).fold(0.0f32, f32::max);
    let idle_radial_inflate_mm = (0..rest_base.len())
        .filter(|&v| movable[v])
        .map(|v| {
            let r_out = (out[v].x - waist_center.x).hypot(out[v].z - waist_center.z);
            let r_rest = (rest_base[v].x - waist_center.x).hypot(rest_base[v].z - waist_center.z);
            (r_out - r_rest) * mm
        })
        .fold(0.0f32, f32::max);
    let settled_rest = out.clone();
    println!(
        "{label} IDLE: radial_inflate={idle_radial_inflate_mm:.2}mm sag={idle_sag_mm:.2}mm tremor={idle_tremor:.2}mm/f seam={:.3}mm fixed={:.4}mm",
        idle_stats.max_seam_mm, idle_stats.max_fixed_mm
    );
    let mut failures = Vec::<String>::new();
    let mut check = |cond: bool, msg: String| {
        if !cond {
            failures.push(msg);
        }
    };
    check(idle_sag_mm < 3.0, format!("{label}: rest deviation {idle_sag_mm:.2}mm >= 3mm"));
    check(idle_tremor < 0.5, format!("{label}: idle tremor {idle_tremor:.2}mm/f >= 0.5mm/f"));
    check(idle_stats.max_seam_mm < 0.1, format!("{label}: idle seam {:.3}mm", idle_stats.max_seam_mm));
    check(idle_stats.max_fixed_mm < 0.01, format!("{label}: idle fixed {:.4}mm", idle_stats.max_fixed_mm));

    // Scenario B: Fast 105-deg forward kick + 90-deg knee bend (12f ramp, 45f hold, 30f lower, 60f settle)
    let mut kick_stats = Stats::default();
    let mut kick_hold_jump_mm = 0.0f32;
    for f in 0..147usize {
        ms += 16;
        let k = if f < 12 {
            (f + 1) as f32 / 12.0
        } else if f < 57 {
            1.0
        } else if f < 87 {
            1.0 - (f - 56) as f32 / 30.0
        } else {
            0.0
        };
        let mut local = rig.rest.clone();
        apply_world_leg_pose(&rig, &neutral, &mut local, "left", k * 105.0_f32.to_radians(), 0.0, k * 90.0_f32.to_radians());
        let (o, base, bodies) = eval_pose(&mut sim, ms, &local);
        let kj = measure_frame(f, &o, &base, &prev, &bodies, &mut kick_stats);
        if (20..57).contains(&f) {
            kick_hold_jump_mm = kick_hold_jump_mm.max(kj);
        }
        prev = o.clone();
        out = o;
    }
    let kick_settle_mm = out
        .iter()
        .zip(&settled_rest)
        .map(|(a, b)| a.distance(*b) * mm)
        .fold(0.0f32, f32::max);
    println!(
        "{label} KICK-105: stretch={:.2}x (edge {:?}) long={:.2}x (long_edge {:?}) p99={:.2}x jump={:.1}mm/f hold_jump={kick_hold_jump_mm:.1}mm/f seam={:.3}mm v_pen={:.2}mm m_pen={:.2}mm settle={kick_settle_mm:.1}mm",
        kick_stats.max_stretch, kick_stats.worst_edge, kick_stats.max_long_stretch, kick_stats.worst_long_edge, kick_stats.max_p99, kick_stats.max_jump_mm,
        kick_stats.max_seam_mm, kick_stats.max_v_pen_mm, kick_stats.max_m_pen_mm
    );
    check(kick_stats.max_stretch <= 2.5, format!("{label} kick stretch {:.2}x", kick_stats.max_stretch));
    if let Some((frame, pin, collider, depth, edge_limit, lower)) = kick_stats.impossible_midpoint {
        println!("{label} KICK geometry: frame={frame} pin={pin} collider={collider} pin_depth={depth:.2}mm max_edge={edge_limit:.2}mm unavoidable_mid_pen={lower:.2}mm allowed={max_mid_pen_mm:.2}mm");
    }
    check(kick_stats.max_long_stretch <= 1.25, format!("{label} kick long stretch {:.2}x", kick_stats.max_long_stretch));
    check(kick_stats.max_p99 <= 1.25, format!("{label} kick p99 {:.2}x", kick_stats.max_p99));
    check(kick_stats.max_jump_mm <= 65.0, format!("{label} kick jump {:.1}mm/f", kick_stats.max_jump_mm));
    check(kick_hold_jump_mm <= 15.0, format!("{label} kick hold oscillation {kick_hold_jump_mm:.1}mm/f"));
    check(kick_stats.max_seam_mm < 0.5, format!("{label} kick seam {:.3}mm", kick_stats.max_seam_mm));
    check(kick_stats.max_v_pen_mm <= 1.5, format!("{label} kick v_pen {:.2}mm", kick_stats.max_v_pen_mm));
    check(kick_stats.max_m_pen_mm <= max_mid_pen_mm, format!("{label} kick m_pen {:.2}mm > {max_mid_pen_mm}mm", kick_stats.max_m_pen_mm));
    check(kick_settle_mm < 20.0, format!("{label} kick settle {kick_settle_mm:.1}mm"));

    // Scenario C: 70-deg sideways lift + hold + return (30f ramp, 30f hold, 30f lower, 60f settle)
    let hip_x_norm = rig
        .bones
        .get("leftUpperLeg")
        .map_or(0.085 * rig.scale, |&lu| (neutral[lu].w_axis.x - rig.center.x) * rig.scale);
    let mid_x_norm = match (rig.bones.get("leftUpperLeg"), rig.bones.get("rightUpperLeg")) {
        (Some(&lu), Some(&ru)) => (0.5 * (neutral[lu].w_axis.x + neutral[ru].w_axis.x) - rig.center.x) * rig.scale,
        _ => (0.0 - rig.center.x) * rig.scale,
    };
    let hip_sign = if hip_x_norm >= mid_x_norm { 1.0f32 } else { -1.0f32 };
    let eligible: Vec<usize> = (0..rest_base.len()).filter(|&v| movable[v]).collect();
    let hem = lower_hem(&rest_base, rig.scale, &eligible);
    let outer_hem: Vec<usize> = hem
        .iter()
        .copied()
        .filter(|&v| (rest_base[v].x - mid_x_norm) * hip_sign > (hip_x_norm - mid_x_norm).abs())
        .collect();
    let outer_hem = if outer_hem.is_empty() {
        hem.into_iter().filter(|&v| (rest_base[v].x - mid_x_norm) * hip_sign > 0.02 * rig.scale).collect()
    } else {
        outer_hem
    };
    assert!(!outer_hem.is_empty(), "{label}: no outer left-side hem vertices found");
    let rest_outer_y = outer_hem.iter().map(|&v| rest_base[v].y).sum::<f32>() / outer_hem.len() as f32;
    let mut side_stats = Stats::default();
    let mut hold_jump_mm = 0.0f32;
    let mut held_rise_mm = f32::INFINITY;
    let mut min_outer_x_lower_mm = f32::INFINITY;
    for f in 0..150usize {
        ms += 16;
        let k = if f < 30 {
            (f + 1) as f32 / 30.0
        } else if f < 60 {
            1.0
        } else if f < 90 {
            1.0 - (f - 59) as f32 / 30.0
        } else {
            0.0
        };
        let mut local = rig.rest.clone();
        apply_world_leg_pose(&rig, &neutral, &mut local, "left", 0.0, k * 70.0_f32.to_radians(), 0.0);
        let (o, base, bodies) = eval_pose(&mut sim, ms, &local);
        let jump = measure_frame(f, &o, &base, &prev, &bodies, &mut side_stats);
        if (35..60).contains(&f) {
            hold_jump_mm = hold_jump_mm.max(jump);
            let mean_y = outer_hem.iter().map(|&v| o[v].y).sum::<f32>() / outer_hem.len() as f32;
            held_rise_mm = held_rise_mm.min((mean_y - rest_outer_y) * mm);
        }
        if f >= 60 {
            for &v in &outer_hem {
                min_outer_x_lower_mm = min_outer_x_lower_mm.min(((o[v].x - mid_x_norm) * hip_sign) * mm);
            }
        }
        prev = o.clone();
        out = o;
    }
    let side_settle_mm = out.iter().zip(&settled_rest).map(|(a, b)| a.distance(*b) * mm).fold(0.0f32, f32::max);
    println!(
        "{label} SIDE-70: stretch={:.2}x (edge {:?}) long={:.2}x p99={:.2}x jump={:.1}mm/f hold_jump={hold_jump_mm:.1}mm/f rise={held_rise_mm:.1}mm min_x={min_outer_x_lower_mm:.1}mm v_pen={:.2}mm m_pen={:.2}mm settle={side_settle_mm:.1}mm",
        side_stats.max_stretch, side_stats.worst_edge, side_stats.max_long_stretch, side_stats.max_p99, side_stats.max_jump_mm,
        side_stats.max_v_pen_mm, side_stats.max_m_pen_mm
    );
    check(side_stats.max_stretch <= 2.5, format!("{label} side stretch {:.2}x", side_stats.max_stretch));
    check(side_stats.max_long_stretch <= 1.25, format!("{label} side long stretch {:.2}x", side_stats.max_long_stretch));
    check(side_stats.max_p99 <= 1.25, format!("{label} side p99 {:.2}x", side_stats.max_p99));
    check(side_stats.max_jump_mm <= 35.0, format!("{label} side jump {:.1}mm/f", side_stats.max_jump_mm));
    check(hold_jump_mm <= 15.0, format!("{label} side hold oscillation {hold_jump_mm:.1}mm/f"));
    check(side_stats.max_seam_mm < 0.5, format!("{label} side seam {:.3}mm", side_stats.max_seam_mm));
    check(side_stats.max_v_pen_mm <= 1.5, format!("{label} side v_pen {:.2}mm", side_stats.max_v_pen_mm));
    check(side_stats.max_m_pen_mm <= max_mid_pen_mm, format!("{label} side m_pen {:.2}mm > {max_mid_pen_mm}mm", side_stats.max_m_pen_mm));
    check(held_rise_mm > 100.0, format!("{label} outer hem slipped under raised leg: rise={held_rise_mm:.1}mm"));
    check(min_outer_x_lower_mm > 0.0, format!("{label} outer hem shoveled across x=0: min_x={min_outer_x_lower_mm:.1}mm"));
    check(side_settle_mm < 20.0, format!("{label} side settle {side_settle_mm:.1}mm"));

    // Scenario D: Full 240-frame (4.0s) startup intro dance + 360-deg spin + idle crossfade,
    // followed by 60 frames of neutral rest to verify clean post-spin un-twisting and settle.
    let mut intro_sim = Simulation::default();
    let mut intro_prev = rest_base.clone();
    let mut intro_stats = Stats::default();
    let mut post_spin_tremor = 0.0f32;
    let mut vrm_channels = HashMap::new();
    let mut intro_weights = rig.weights.clone();
    let mut intro_out = rest_base.clone();
    for f in 0..315usize {
        let intro_ms = (f as u64 * 1000 + 30) / 60;
        let t = f as f32 / 60.0;
        let mut local = rig.rest.clone();
        let mut world = rig.world(&local);
        vrm_channels.clear();
        if f < 240 {
            rig.apply_intro(&mut local, &mut world, &mut vrm_channels, t, 1.0);
        } else {
            let fade = (1.0 - (f - 240) as f32 / 15.0).clamp(0.0, 1.0);
            if fade > 0.0 {
                rig.apply_intro(&mut local, &mut world, &mut vrm_channels, t, fade);
            }
        }
        let (o, base, bodies) = eval_pose(&mut intro_sim, intro_ms, &local);
        let jump = measure_frame(f, &o, &base, &intro_prev, &bodies, &mut intro_stats);
        if (210..240).contains(&f) {
            post_spin_tremor = post_spin_tremor.max(jump);
        }
        intro_prev = o.clone();
        intro_out = o;
    }
    let intro_settle_mm = intro_out.iter().zip(&settled_rest).map(|(a, b)| a.distance(*b) * mm).fold(0.0f32, f32::max);
    println!(
        "{label} INTRO-4s: stretch={:.2}x (edge {:?}) long={:.2}x p99={:.2}x seam={:.3}mm v_pen={:.2}mm m_pen={:.2}mm settle_tremor={post_spin_tremor:.2}mm/f settle={intro_settle_mm:.1}mm",
        intro_stats.max_stretch, intro_stats.worst_edge, intro_stats.max_long_stretch, intro_stats.max_p99,
        intro_stats.max_seam_mm, intro_stats.max_v_pen_mm, intro_stats.max_m_pen_mm
    );
    check(intro_stats.max_stretch <= 2.5, format!("{label} intro stretch {:.2}x", intro_stats.max_stretch));
    check(intro_stats.max_long_stretch <= 1.25, format!("{label} intro long stretch {:.2}x", intro_stats.max_long_stretch));
    check(intro_stats.max_p99 <= 1.25, format!("{label} intro p99 {:.2}x", intro_stats.max_p99));
    check(intro_stats.max_seam_mm < 0.5, format!("{label} intro seam {:.3}mm", intro_stats.max_seam_mm));
    check(intro_stats.max_v_pen_mm <= 1.5, format!("{label} intro v_pen {:.2}mm", intro_stats.max_v_pen_mm));
    check(intro_stats.max_m_pen_mm <= max_mid_pen_mm, format!("{label} intro m_pen {:.2}mm > {max_mid_pen_mm}mm", intro_stats.max_m_pen_mm));
    check(post_spin_tremor < 1.0, format!("{label} intro did not settle: tremor={post_spin_tremor:.2}mm/f"));
    check(intro_settle_mm < 20.0, format!("{label} intro remained twisted after spin: settle={intro_settle_mm:.1}mm"));

    assert!(failures.is_empty(), "{label} failed invariants:\n  {}", failures.join("\n  "));
}

#[test]
#[ignore = "requires local character assets"]
fn acceptance_miyabi_openani_skirt() {
    audit_character_skirt(&characters_dir().join("Miyabi-OpenANI/miyabi.glb"), "Miyabi-OpenANI", 4.0, false);
}

#[test]
#[ignore = "requires local character assets"]
fn acceptance_miyabi_vrm_skirt() {
    audit_character_skirt(&characters_dir().join("Miyabi.vrm"), "Miyabi.vrm", 4.0, false);
}

#[test]
#[ignore = "requires local character assets"]
fn acceptance_mita_openani_skirt() {
    audit_character_skirt(&characters_dir().join("Mita-OpenANI/mita.glb"), "Mita-OpenANI", 2.0, true);
}

#[test]
#[ignore = "requires local character assets"]
fn acceptance_mita_vrm_skirt() {
    audit_character_skirt(&characters_dir().join("Mita.vrm"), "Mita.vrm", 2.0, true);
}

#[test]
#[ignore = "requires local character assets"]
fn acceptance_ani_leg_lifts_and_intro() {
    audit_character_skirt(&package().join("ani-02.glb"), "Ani-02-Skirt", 2.0, false);
}

#[test]
#[ignore = "requires local character assets"]
fn acceptance_ani_dress_leg_lifts_and_intro() {
    audit_character_skirt(&package().join("ani-01.glb"), "Ani-01-Dress", 2.0, false);
}

#[test]
#[ignore = "requires local character assets"]
fn acceptance_ani_dress_pointer_foot_hold_and_release() {
    let rig = Rig::open_for_window(&package().join("ani-01.glb"), true).unwrap();
    let mut state = Companion::default();
    state.runtime_hem = rig.has_skirt();
    let mut cloth = Simulation::default();
    let mut nylon = super::super::nylon::Simulator::default();
    let mut grab = grab::Grab::default();
    let foot = Target::LeftFoot;
    let first = rig.frame_interactive(None, &state, None, None, &mut nylon, &mut cloth, &mut grab);
    let start = first.anchor(foot).unwrap();
    let sectors: Vec<_> = (0..24).map(Target::Hem).filter(|&target| first.anchor(target).is_some()).collect();
    assert!(!sectors.is_empty(), "dress has no visible hem anchors");
    let hem = |m: &Model| sectors.iter().map(|&target| m.anchor(target).unwrap()).collect::<Vec<_>>();
    let mut previous = hem(&first);
    let mut rise = 0.0_f32;
    let mut hold_jump = 0.0_f32;
    let mut settled_jump = 0.0_f32;
    for frame in 0..210 {
        state.advance(16);
        if frame == 30 { state.press(foot).unwrap(); }
        if frame == 120 { state.release().unwrap(); }
        let ramp = ((frame as f32 - 30.) / 30.).clamp(0., 1.);
        let goal = start + Vec3::new(0.12, 0.45, 0.25) * rig.scale * ramp;
        let reach = (30..120).contains(&frame).then_some((foot, goal));
        grab.set(grab::Input { rotation: Quat::IDENTITY, pixels: rig.pixels(270.), now_ms: state.now() });
        let model = rig.frame_interactive(None, &state, reach, None, &mut nylon, &mut cloth, &mut grab);
        let current = hem(&model);
        let jump = current.iter().zip(previous).map(|(p, last)| p.distance(last) * 1000. / rig.scale).fold(0., f32::max);
        if (90..120).contains(&frame) {
            rise = rise.max((model.anchor(foot).unwrap().y - start.y) * 1000. / rig.scale);
            hold_jump = hold_jump.max(jump);
        }
        if frame >= 180 { settled_jump = settled_jump.max(jump); }
        previous = current;
    }
    println!("Ani-01 pointer: ankle rose {rise:.1}mm, max hem motion late in hold {hold_jump:.2}mm/frame, after release {settled_jump:.2}mm/frame");
    assert!(rise > 200., "the grab did not lift the ankle");
    assert!(hold_jump < 15. && settled_jump < 1., "hem still moving at a stationary target or after release");
}

#[test]
#[ignore = "requires local character assets"]
fn acceptance_miyabi_pointer_lifts_keep_supporting_side_down() {
    fn covers(points: &[Vec3], faces: &[[usize; 3]], from: Vec3, ray: Vec3, radius: f32) -> bool {
        faces.iter().any(|&[a, b, c]| {
            let e = points[b] - points[a];
            let f = points[c] - points[a];
            let p = ray.cross(f);
            let det = e.dot(p);
            if det.abs() < 1e-9 { return false; }
            let offset = from - points[a];
            let u = offset.dot(p) / det;
            let q = offset.cross(e);
            let v = ray.dot(q) / det;
            u >= 0. && v >= 0. && u + v <= 1. && f.dot(q) / det >= radius
        })
    }
    let mut failures = Vec::new();
    for path in [characters_dir().join("Miyabi-OpenANI/miyabi.glb"), characters_dir().join("Miyabi.vrm")] {
        let rig = Rig::open_for_window(&path, true).unwrap();
        let part = rig.parts.iter().filter(|p| rig.skirts.contains_key(&p.vertex_group))
            .max_by_key(|p| p.indices.iter().filter(|&&v| rig.skirts[&p.vertex_group].can_grab(v as usize)).count()).unwrap();
        let mesh = &rig.skirts[&part.vertex_group];
        let faces: Vec<_> = part.indices.chunks_exact(3).filter(|tri| tri.iter().any(|&v| mesh.is_bound(v as usize)))
            .map(|tri| [tri[0] as usize, tri[1] as usize, tri[2] as usize]).collect();
        let ids = &rig.fabrics.get(&part.vertex_group).unwrap_or(&rig.fabric).1;
        for (foot, other) in [(Target::LeftFoot, Target::RightFoot), (Target::RightFoot, Target::LeftFoot)] {
            let mut state = Companion::default();
            state.runtime_hem = rig.has_skirt();
            let mut cloth = Simulation::default();
            let mut nylon = super::super::nylon::Simulator::default();
            let mut grab = grab::Grab::default();
            let mut frame = rig.frame_interactive(None, &state, None, None, &mut nylon, &mut cloth, &mut grab);
            let start = frame.anchor(foot).unwrap();
            let sign = (start.x - frame.anchor(other).unwrap().x).signum();
            let mut support = Vec::new();
            let mut max_rise = 0.0_f32;
            let mut worst = (0, Target::Hem(0), 0.0, 0.0);
            let offset = |cloth: &Simulation, target| rig.parts.iter().find_map(|p| {
                cloth.surface_offset(p.vertex_group, rig.skirts.get(&p.vertex_group)?, p.cloth.anchor_index(target)?)
            }).unwrap_or(Vec3::ZERO);
            let mut ankle_rise = 0.0_f32;
            let stationary = if other == Target::RightFoot { "rightUpperLeg" } else { "leftUpperLeg" };
            let thigh = ids.iter().position(|&i| rig.bodies[i].0 == rig.bones[stationary]).unwrap();
            let raised = if foot == Target::RightFoot { "rightUpperLeg" } else { "leftUpperLeg" };
            let raised_thigh = ids.iter().position(|&i| rig.bodies[i].0 == rig.bones[raised]).unwrap();
            let mut covered_at_rest = Vec::new();
            let mut raised_samples = Vec::new();
            let mut rest_axis = Vec3::NEG_Y;
            let mut raised_uncovered = 0;
            let mut long_edges = Vec::new();
            let mut max_stretch = 1.0_f32;
            let mut uncovered_frames = 0;
            let mut first_miss = None;
            let mut released_rise = 0.0_f32;
            for tick in 0..200 {
                state.advance(16);
                if tick == 110 { state.release().unwrap(); }
                if tick == 30 {
                    let hip = frame.ground.unwrap().0;
                    support = (0..24).map(Target::Hem).filter_map(|t| {
                        let d = frame.anchor(t)? - hip;
                        (d.x * sign < -0.05 * rig.scale).then_some((t, d.y, offset(&cloth, t).y))
                    }).collect();
                    assert!(!support.is_empty());
                    let (points, bodies) = cloth.rendered_cloth(part.vertex_group);
                    let mut edges = std::collections::BTreeSet::new();
                    for &[a,b,c] in &faces {
                        for (u,v) in [(a,b),(b,c),(c,a)] { edges.insert((u.min(v),u.max(v))); }
                    }
                    for (u,v) in edges {
                        let length = points[u].distance(points[v]);
                        if length >= 0.030 * rig.scale { long_edges.push((u,v,length)); }
                    }
                    assert!(!long_edges.is_empty());
                    let body = bodies[thigh];
                    for t in [0.2, 0.35] {
                        for ray in [Vec3::X * -sign, Vec3::Z, Vec3::NEG_Z] {
                            let radius = (body.start_radius + t * (body.end_radius - body.start_radius)) * 0.95;
                            if covers(points, &faces, body.start.lerp(body.end,t), ray, radius) { covered_at_rest.push((t,ray)); }
                        }
                    }
                    assert!(!covered_at_rest.is_empty(), "no covered reference directions");
                    let body = bodies[raised_thigh];
                    rest_axis = (body.end - body.start).normalize();
                    for t in [0.2, 0.35] {
                        let radius = (body.start_radius + t * (body.end_radius - body.start_radius)) * 0.95;
                        if covers(points, &faces, body.start.lerp(body.end,t), Vec3::X * sign, radius) { raised_samples.push(t); }
                    }
                    assert!(!raised_samples.is_empty(), "raised thigh has no reference coverage");
                    state.press(foot).unwrap();
                }
                let ramp = ((tick as f32 - 30.) / 45.).clamp(0., 1.);
                let goal = start + Vec3::new(0.36 * sign, 0.62, 0.15) * rig.scale * ramp;
                let reach = (30..110).contains(&tick).then_some((foot, goal));
                grab.set(grab::Input { rotation: Quat::IDENTITY, pixels: rig.pixels(270.), now_ms: state.now() });
                frame = rig.frame_interactive(None, &state, reach, None, &mut nylon, &mut cloth, &mut grab);
                let hip = frame.ground.unwrap().0;
                if (30..110).contains(&tick) {
                    let (points, bodies) = cloth.rendered_cloth(part.vertex_group);
                    for &(u,v,rest) in &long_edges {
                        max_stretch = max_stretch.max(points[u].distance(points[v]) / rest);
                    }
                    let body = bodies[thigh];
                    if let Some(&(t, ray)) = covered_at_rest.iter().find(|&&(t,ray)| {
                        let radius = (body.start_radius + t * (body.end_radius - body.start_radius)) * 0.95;
                        !covers(points, &faces, body.start.lerp(body.end,t), ray, radius)
                    }) {
                        first_miss.get_or_insert((tick, t, ray));
                        uncovered_frames += 1;
                    }
                    let body = bodies[raised_thigh];
                    let turn = Quat::from_rotation_arc(rest_axis, (body.end - body.start).normalize());
                    let ray = turn * (Vec3::X * sign);
                    if raised_samples.iter().any(|&t| {
                        let radius = (body.start_radius + t * (body.end_radius - body.start_radius)) * 0.95;
                        !covers(points, &faces, body.start.lerp(body.end,t), ray, radius)
                    }) { raised_uncovered += 1; }
                }
                for &(target, initial_y, initial_offset) in &support {
                    let rise = (frame.anchor(target).unwrap().y - hip.y - initial_y) / rig.scale;
                    if tick >= 185 { released_rise = released_rise.max(rise.abs()); }
                    if rise > max_rise {
                        max_rise = rise;
                        let cloth_rise = (offset(&cloth, target).y - initial_offset) / rig.scale;
                        worst = (tick, target, 1000. * (rise - cloth_rise), 1000. * cloth_rise);
                    }
                }
                ankle_rise = ankle_rise.max((frame.anchor(foot).unwrap().y - start.y) / rig.scale);
            }
            println!("{} {foot:?}: ankle rose {:.0} mm, maximum support-side hem rise {:.0} mm (frame, sector, skin mm, cloth mm) {worst:?}, uncovered frames {uncovered_frames}/80 over {} reference rays, after release {:.1} mm", path.display(), ankle_rise * 1000., max_rise * 1000., covered_at_rest.len(), released_rise * 1000.);
            println!("raised thigh: {raised_uncovered}/80 uncovered frames over {} reference rays, maximum long-edge stretch {max_stretch:.3}x", raised_samples.len());
            if ankle_rise <= 0.25 || max_rise >= ankle_rise * 0.5 || first_miss.is_some() || raised_uncovered != 0 || max_stretch > 1.25 || released_rise >= 0.020 {
                failures.push(format!("{} {foot:?}: ankle {ankle_rise:.3} m, hem {max_rise:.3} m, first uncovered {first_miss:?}, raised thigh {raised_uncovered}/80, long edge {max_stretch:.3}x, released {released_rise:.3} m", path.display()));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
#[ignore = "requires local character assets"]
fn acceptance_press_hem_keeps_displayed_pose() {
    for path in [package().join("ani-01.glb"), characters_dir().join("Miyabi-OpenANI/miyabi.glb")] {
        let mut rig = Rig::open_for_window(&path, true).unwrap();
        let mut state = Companion::default();
        state.runtime_hem = rig.has_skirt();
        let mut cloth = Simulation::default();
        let mut nylon = super::super::nylon::Simulator::default();
        let mut grab = grab::Grab::default();
        let mut frame = rig.frame_interactive(None, &state, None, None, &mut nylon, &mut cloth, &mut grab);
        for i in 0..45 {
            state.advance(16);
            rig.warmup = Some((i as f32 * 0.016, 1.));
            frame = rig.frame_interactive(None, &state, None, None, &mut nylon, &mut cloth, &mut grab);
        }
        let hem: Vec<_> = (0..24).map(Target::Hem).filter_map(|t| Some((t, frame.anchor(t)?))).collect();
        let &(target, visible) = hem.first().unwrap();
        let hip = frame.ground.unwrap().0;
        state.press(target).unwrap();
        let next = rig.frame_interactive(None, &state, Some((target, visible)), None, &mut nylon, &mut cloth, &mut grab);
        let hip_jump = next.ground.unwrap().0.distance(hip) * 1000. / rig.scale;
        let max_jump = hem.iter().map(|&(t, p)| next.anchor(t).unwrap().distance(p) * 1000. / rig.scale).fold(0., f32::max);
        println!("{} press without moving: hips {hip_jump:.2} mm, largest hem displacement {max_jump:.2} mm", path.display());
        assert!(hip_jump < 0.1 && max_jump < 2., "click changed the pose at the same timestamp");
    }
}

#[test]
#[ignore = "requires local character assets"]
fn acceptance_ani_thigh_skin_coverage() {
    for file in ["ani-01.glb", "ani-02.glb"] {
        let path = package().join(file);
        let doc = crate::avatar::gltf(&read(&path, LIMIT).unwrap()).unwrap();
        let body_nodes: BTreeSet<_> = doc.nodes().filter(|n| {
            n.mesh().and_then(|m| m.name()).is_some_and(|s| s.starts_with("Body"))
        }).map(|n| n.index()).collect();
        let rig = Rig::open(&path).unwrap();
        let neutral = rig.world(&rig.rest);
        for (side, sign) in [("left", 1.0), ("right", -1.0)] {
            let thigh = rig.bones[&format!("{side}UpperLeg")];
            let id = *rig.fabric.1.iter().find(|&&id| rig.bodies[id].0 == thigh).unwrap();
            let mut worst = 1.0f32;
            for (kick, lift, knee) in [(0.0_f32,0.0_f32,0.0_f32),(45.,0.,38.),(80.,0.,68.),
                                       (105.,0.,90.),(0.,35.,0.),(0.,70.,0.)] {
                let mut local = rig.rest.clone();
                apply_world_leg_pose(&rig, &neutral, &mut local, side, kick.to_radians(), sign*lift.to_radians(), knee.to_radians());
                let world = rig.world(&local);
                let body = rig.normalized_body(rig.posed_bodies(&world)[id]);
                let palettes: Vec<Vec<_>> = rig.skins.iter().map(|s| s.joints.iter().zip(&s.inverse)
                    .map(|(&j, inv)| world[j] * *inv).collect()).collect();
                let mut unique = BTreeSet::new();
                let mut covered = 0;
                for part in rig.parts.iter().filter(|p| body_nodes.contains(&p.node)) {
                    let Some(s) = part.skin else { continue };
                    let posed = rig.posed_part(part, &rig.weights, &palettes, &world).0;
                    for &v in &part.indices {
                        let v = v as usize;
                        let (j,w) = part.influences[v];
                        let weight: f32 = j.iter().zip(w).filter(|(&j,_)| rig.skins[s].joints[j as usize] == thigh).map(|(_,w)|w).sum();
                        if weight <= 0.4 { continue; }
                        let p = posed[v];
                        if unique.insert(p.to_array().map(|x|(x*1e6).round() as i32))
                            && capsule_clearance(&body,p) <= 0.004 * rig.scale { covered += 1; }
                    }
                }
                assert!(unique.len() >= 50, "{file} {side}: insufficient thigh skin samples");
                let fraction = covered as f32 / unique.len() as f32;
                worst = worst.min(fraction);
                assert!(fraction >= 0.95, "{file} {side} kick={kick} lift={lift}: {covered}/{} vertices within 4 mm",unique.len());
            }
            println!("{file} {side} minimum thigh coverage across six poses: {:.2}%",100. * worst);
        }
    }
}

#[test]
#[ignore = "requires local character assets"]
fn acceptance_miyabi_and_ryuko_shoulders_and_coat_physics() {
    let Some(local_chars) = std::env::var_os("OPENANIMATES_CHARACTERS_DIR").map(PathBuf::from) else {
        eprintln!("skipping: set OPENANIMATES_CHARACTERS_DIR to run local character acceptance");
        return;
    };
    for (dir_name, file_name) in [
        ("Miyabi-Custom", "miyabi_custom-default.glb"),
        ("Ryuko-Matoi", "ryuko_matoi-default.glb"),
    ] {
        let path = local_chars.join(dir_name).join(file_name);
        if !path.exists() {
            panic!("missing local asset {}", path.display());
        }
        let rig = Rig::open(&path).unwrap();

        // 1. Twist::apply must preserve exact world pose of distal elbow & wrist on Rigify `.001` arms.
        let mut local = rig.rest.clone();
        for side in ["left", "right"] {
            let upper = rig.bones[&format!("{side}UpperArm")];
            let lower = rig.bones[&format!("{side}LowerArm")];
            let hand = rig.bones[&format!("{side}Hand")];
            let rest_world = rig.world(&local);
            let axis = (rest_world[lower].w_axis.truncate() - rest_world[upper].w_axis.truncate()).normalize();
            let upper_rot = rest_world[upper].to_scale_rotation_translation().1;
            let local_axis = (upper_rot.inverse() * axis).normalize();
            local[upper].r = (local[upper].r * Quat::from_axis_angle(local_axis, 75_f32.to_radians())).normalize();
            let before = rig.world(&local);
            let before_elbow = before[lower].w_axis.truncate();
            let before_hand = before[hand].w_axis.truncate();
            let before_hand_rot = before[hand].to_scale_rotation_translation().1;

            let mut twisted = local.clone();
            for twist in &rig.twists {
                twist.apply(&rig.rest, &mut twisted);
            }
            let after = rig.world(&twisted);
            let elbow_drift_mm = before_elbow.distance(after[lower].w_axis.truncate()) * 1000. / rig.scale;
            let hand_drift_mm = before_hand.distance(after[hand].w_axis.truncate()) * 1000. / rig.scale;
            let hand_rot_deg = before_hand_rot.angle_between(after[hand].to_scale_rotation_translation().1).to_degrees();
            println!("{dir_name} {side} Twist::apply drift: elbow={elbow_drift_mm:.4} mm, hand={hand_drift_mm:.4} mm, hand_rot={hand_rot_deg:.4} deg");
            assert!(elbow_drift_mm < 0.25, "{dir_name} {side} Twist drifted elbow by {elbow_drift_mm:.3} mm");
            assert!(hand_drift_mm < 0.25, "{dir_name} {side} Twist drifted hand by {hand_drift_mm:.3} mm");
            assert!(hand_rot_deg < 0.5, "{dir_name} {side} Twist rotated hand by {hand_rot_deg:.3} deg");
        }

        // 2. Grab overhead & cross-chest + coat/sleeve cloth physics stability and liveliness.
        let mut state = Companion::default();
        state.runtime_hem = rig.has_skirt();
        let mut cloth = Simulation::default();
        let mut nylon = super::super::nylon::Simulator::default();
        let mut grab = grab::Grab::default();
        let mut show = |s: &Companion, reach| {
            grab.set(grab::Input { rotation: Quat::IDENTITY, pixels: rig.pixels(360.), now_ms: s.now() });
            rig.frame_interactive(None, s, reach, None, &mut nylon, &mut cloth, &mut grab)
        };

        // Idle settle: 120 frames, measure last 30 frames velocity (must settle without 30 Hz buzz).
        let mut prev_pos: Vec<Vec3> = Vec::new();
        let mut idle_tail_max_step_mm = 0.0_f32;
        let mut last_frame = show(&state, None);
        for i in 0..120 {
            state.advance(16);
            last_frame = show(&state, None);
            if !prev_pos.is_empty() && i >= 90 && prev_pos.len() == last_frame.unique.len() {
                let step = last_frame.unique.iter().zip(&prev_pos)
                    .map(|(a, b)| a.distance(*b) * 1000. / rig.scale)
                    .fold(0.0_f32, f32::max);
                idle_tail_max_step_mm = idle_tail_max_step_mm.max(step);
            }
            prev_pos = last_frame.unique.clone();
        }
        println!("{dir_name} idle 90..120 max vertex step: {idle_tail_max_step_mm:.3} mm/frame");
        assert!(idle_tail_max_step_mm.is_finite() && idle_tail_max_step_mm < 8.0,
            "{dir_name} idle jitter too high: {idle_tail_max_step_mm:.3} mm/frame");

        // Active left-hand lift overhead: verify finite pose, responsive hand & live cloth without explosion.
        let start = last_frame.anchor(Target::LeftHand).unwrap();
        let goal = start + Vec3::new(-0.18, 0.55, 0.14);
        state.press(Target::LeftHand).unwrap();
        let mut max_vertex_disp_mm = 0.0_f32;
        let baseline = last_frame.unique.clone();
        for i in 0..90 {
            state.advance(16);
            let t = (i as f32 / 45.).min(1.);
            let p = start.lerp(goal, t);
            last_frame = show(&state, Some((Target::LeftHand, p)));
            for (a, b) in last_frame.unique.iter().zip(&baseline) {
                assert!(a.is_finite(), "{dir_name} non-finite vertex during arm lift");
                max_vertex_disp_mm = max_vertex_disp_mm.max(a.distance(*b) * 1000. / rig.scale);
            }
        }
        let hand_after = last_frame.anchor(Target::LeftHand).unwrap();
        let hand_lift_mm = (hand_after.y - start.y) * 1000. / rig.scale;
        println!("{dir_name} overhead grab: hand_lift={hand_lift_mm:.1} mm, max_mesh_disp={max_vertex_disp_mm:.1} mm");
        assert!(hand_lift_mm > 150.0, "{dir_name} hand did not lift cleanly: {hand_lift_mm:.1} mm");
        assert!(max_vertex_disp_mm < 1500.0, "{dir_name} mesh exploded: {max_vertex_disp_mm:.1} mm");
        state.release().unwrap();
    }
}

#[test]
#[ignore = "requires local character assets"]
fn repro_idle_cloth_twitch() {
    let Some(path) = std::env::var_os("OPENANIMATES_TWITCH_GLB").map(PathBuf::from) else {
        eprintln!("skipping: set OPENANIMATES_TWITCH_GLB to run local cloth twitch repro");
        return;
    };
    let rig = Rig::open(&path).unwrap();
    let mut state = Companion::default();
    state.runtime_hem = rig.has_skirt();
    let mut cloth = Simulation::default();
    let mut nylon = super::super::nylon::Simulator::default();
    let mut grab = grab::Grab::default();
    let mut show = |s: &Companion, reach| {
        grab.set(grab::Input { rotation: Quat::IDENTITY, pixels: rig.pixels(360.), now_ms: s.now() });
        rig.frame_interactive(None, s, reach, None, &mut nylon, &mut cloth, &mut grab)
    };

    let mut frames = Vec::with_capacity(150);
    let mut previous_len = None;
    let mut length_change = None;
    for frame in 0..300 {
        // Sample the initial pose before the first advance, as in the idle harness.
        if frame > 0 {
            state.advance(16);
        }
        let model = show(&state, None);
        assert!(model.unique.iter().all(|p| p.is_finite()), "TWITCH non-finite vertex in frame {frame}");
        let len = model.unique.len();
        if let Some(previous) = previous_len {
            if previous != len {
                length_change.get_or_insert((frame, previous, len));
            }
        }
        previous_len = Some(len);
        if frame >= 150 {
            frames.push(model.unique.clone());
        }
    }
    if let Some((frame, previous, len)) = length_change {
        println!("TWITCH skipped: unique.len() changed from {previous} to {len} at frame {frame}");
        return;
    }

    let reference = &frames[0];
    let min_y = reference.iter().map(|p| p.y).fold(f32::INFINITY, f32::min);
    let count = reference.len().max(1) as f32;
    let mean_x = reference.iter().map(|p| p.x).sum::<f32>() / count;
    let mean_z = reference.iter().map(|p| p.z).sum::<f32>() / count;
    let mm = 1000. / rig.scale;
    let mut vertices = Vec::with_capacity(reference.len());
    for (v, p) in reference.iter().enumerate() {
        let mut step = 0.0_f32;
        let mut jerk = 0.0_f32;
        let mut previous_delta: Option<Vec3> = None;
        for pair in frames.windows(2) {
            let delta = pair[1][v] - pair[0][v];
            step = step.max(delta.length());
            if let Some(previous) = previous_delta {
                jerk = jerk.max((delta - previous).length());
            }
            previous_delta = Some(delta);
        }
        let height = (p.y - min_y) / rig.scale;
        vertices.push((v, height, step * mm, jerk * mm));
    }

    for band in 0..18 {
        let low = band as f32 / 10.;
        let high = (band + 1) as f32 / 10.;
        let mut max_step = 0.0_f32;
        let mut jerks = Vec::new();
        for &(_, height, step, jerk) in &vertices {
            if height >= low && height < high {
                max_step = max_step.max(step);
                jerks.push(jerk);
            }
        }
        jerks.sort_by(f32::total_cmp);
        let n = jerks.len();
        let max_jerk = jerks.last().copied().unwrap_or(0.);
        // Nearest-rank 95th percentile, with zero reported for an empty band.
        let rank = n - n / 20;
        let p95 = jerks.get(rank.saturating_sub(1)).copied().unwrap_or(0.);
        let over = jerks.iter().filter(|&&jerk| jerk > 0.2).count();
        println!("TWITCH band {low:.2}-{high:.2} m: verts {n}  max_step {max_step:.3} mm  max_jerk {max_jerk:.3} mm  p95_jerk {p95:.3} mm  verts_jerk>0.2mm {over}");
    }

    vertices.sort_by(|a, b| b.3.total_cmp(&a.3).then_with(|| a.0.cmp(&b.0)));
    for &(v, height, step, jerk) in vertices.iter().take(12) {
        let x = (reference[v].x - mean_x) / rig.scale;
        let z = (reference[v].z - mean_z) / rig.scale;
        println!("TWITCH vertex {v}: height {height:.3} m  x {x:.3} m  z {z:.3} m  jerk {jerk:.3} mm  step {step:.3} mm");
    }
    let max_jerk = vertices.first().map_or(0., |v| v.3);
    let over = vertices.iter().filter(|v| v.3 > 0.2).count();
    let n = vertices.len();
    println!("TWITCH total: max_jerk {max_jerk:.3} mm, verts_jerk>0.2mm {over} of {n}");
}
