use super::{
    dance::Sample,
    rig::Rig,
    scene::{Model, Projected, View},
};
use crate::{Companion, HairColor, Reaction, Target};
use eframe::egui::{self, Pos2, Rect};
use glam::Vec3;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

#[derive(PartialEq)]
struct IdleKey {
    view: View,
    event: Option<u64>,
    outfit: String,
    censor: bool,
    hair: (String, HairColor),
    reaction: Reaction,
}
impl IdleKey {
    fn new(state: &Companion, view: View, moving: bool) -> Option<Self> {
        (!moving && !state.animated()).then(|| Self {
            view,
            event: state.events().back().map(|e| e.seq),
            outfit: state.outfit_id().to_owned(),
            censor: state.censor(),
            hair: (state.hairstyle.clone(), state.color),
            reaction: state.reaction(),
        })
    }
}

pub(super) struct Prepared {
    geometry: std::cell::RefCell<Option<(crate::profile::LightingSettings, Rect, Arc<super::surface_gl::Geometry>)>>,
    pub input: std::cell::OnceCell<std::sync::Arc<[Rect]>>,
    pub model: Model,
    pub shadow: Arc<egui::Mesh>,
    pub meshes: Vec<Arc<egui::Mesh>>,
    pub masks: Vec<Rect>,
    pub(super) faces: Vec<Projected>,
    last_hit: (Option<Pos2>, Option<Option<Target>>),
}
impl Prepared {
    pub fn paint_gl(
        &self,
        painter: &egui::Painter,
        renderer: &Arc<super::surface_gl::Renderer>,
        assets: &Arc<super::surface_gl::Assets>,
        view: View,
        rect: Rect,
        corner_radius: f32,
        lighting: crate::profile::LightingSettings,
    ) {
        if !self.shadow.is_empty(){painter.add(egui::Shape::Mesh(self.shadow.clone()));}
        let geometry = {
            let mut slot = self.geometry.borrow_mut();
            let reuse = slot
                .as_ref()
                .filter(|(l, r, _)| *l == lighting && *r == rect)
                .map(|(_, _, g)| g.clone());
            match reuse {
                Some(g) => g,
                None => {
                    let g = Arc::new(super::surface_gl::Geometry::new(
                        &self.model, &self.faces, assets, view, rect, lighting,
                    ));
                    *slot = Some((lighting, rect, g.clone()));
                    g
                }
            }
        };
        painter.add(egui::Shape::Callback(renderer.callback(rect,corner_radius,geometry,assets.clone())));
        for mask in &self.masks{super::scene::censor_bar(painter,*mask);}
    }
    pub fn input_region(&self, rect: Rect, rig: &Rig) -> &Arc<[Rect]> {
        self.input.get_or_init(|| {
            super::input_mask::silhouette(rect, &self.faces, &self.model, Some(rig), &self.masks)
        })
    }
    pub fn paint(&self, painter: &egui::Painter) {
        painter.add(egui::Shape::Mesh(self.shadow.clone()));
        painter.extend(self.meshes.iter().cloned().map(egui::Shape::Mesh));
        for rect in &self.masks {
            super::scene::censor_bar(painter, *rect);
        }
    }
}
#[derive(Default)]
pub(super) struct FrameCache {
    skirt: super::skirt::Simulation,
    grab: super::rig::grab::Grab,
    stir: super::skirt::Stir,
    #[cfg(feature = "desktop")]
    static_input: Option<(IdleKey, Arc<[Rect]>)>,
    key: Option<IdleKey>,
    prev: Option<Prepared>,
}
impl FrameCache {
    pub fn skirt_active(&self) -> bool { self.skirt.enabled() && self.skirt.active() }
    pub fn set_physics(&mut self, physics: crate::profile::PhysicsSettings) {
        if self.skirt.physics() != physics {
            let toggles_changed = !self.skirt.physics().toggles_eq(physics);
            self.skirt.set_physics(physics);
            if toggles_changed {
                self.stir.reset();
            }
            self.key = None;
            self.prev = None;
        }
    }
    pub fn reset_physics(&mut self) {
        self.skirt.reset();
        self.stir.reset();
    }
    pub fn invalidate(&mut self) {
        self.key = None;
        self.prev = None;
    }
    pub fn pause_stir(&mut self, rig: &Rig) {
        self.stir.reset();
        self.skirt.blow(super::skirt::Wind::default(), rig.unscaled(Vec3::ZERO));
    }
    pub fn hold_chest(
        &mut self,
        rig: &Rig,
        view: View,
        grab: Option<(Target, Pos2)>,
        pointer: Option<Pos2>,
    ) {
        if let (Some((target, start)), Some(p)) = (grab, pointer) {
            let drag_px = p - start;
            let px_per_m = rig.pixels(view.scale).max(1.);
            let pull = (Vec3::new(drag_px.x, -drag_px.y, 0.) * 0.45 / px_per_m).clamp_length_max(0.011);
            let press = Vec3::new(0., -0.001, -0.002);
            self.skirt
                .touch_chest(Some(target), view.rot().inverse() * (pull + press));
        } else {
            self.skirt.touch_chest(None, Vec3::ZERO);
        }
    }
    /// The pointer moving in front of her stirs the air: hair and cloth near it follow.
    pub fn stir(&mut self, rig: &Rig, view: View, pointer: Option<Pos2>, ms: u64) {
        let back = view.rot().inverse();
        let physics = self.skirt.physics();
        let wind = self.stir.update(
            pointer.map(|p| rig.unscaled(view.world(p))),
            rig.middle(),
            [back * Vec3::X, back * Vec3::Y, back * Vec3::NEG_Z],
            ms as f32 / 1000.,
            physics.cursor_radius,
            physics.cursor_turbulence,
        );
        self.skirt.blow(wind, rig.unscaled(Vec3::ZERO));
    }
    /// The snap of the fingers that changes an outfit, see `Grab::snapping`.
    pub fn snapping(&mut self, time: Option<(f32, f32)>) { self.grab.snapping(time) }
    pub fn painting(&mut self, time: Option<f32>) { self.grab.painting(time) }
    /// A hand is held or being let go.
    pub fn grab_active(&self) -> bool { self.grab.active() }
    /// The hand or the foot of the last posed frame that lies under the pointer.
    pub fn pick_limb(&self, rig: &Rig, view: View, pointer: Pos2) -> Option<Target> {
        self.grab.pick(rig.unscaled(view.world(pointer)), view.rot(), rig.pixels(view.scale))
    }
    pub fn grab_events(&mut self) -> std::vec::Drain<'_, super::rig::grab::Event> { self.grab.events() }
    #[cfg(feature = "desktop")]
    pub fn static_region(
        &mut self,
        state: &Companion,
        view: View,
        moving: bool,
        rect: Rect,
        faces: &[Projected],
        model: &Model,
    ) -> Arc<[Rect]> {
        let key = IdleKey::new(state, view, moving);
        if let Some((old, region)) = &self.static_input {
            if key.as_ref() == Some(old) {
                return region.clone();
            }
        }
        let region =
            super::input_mask::silhouette(rect, faces, model, None, &view.censor_rects(model));
        self.static_input = key.map(|k| (k, region.clone()));
        region
    }
    pub fn prepare(
        &mut self,
        rig: &Rig,
        state: &Companion,
        clip: Option<(usize, f32)>,
        reach: Option<(Target, Vec3)>,
        sample: Option<&Sample>,
        view: View,
        cursor: Option<Pos2>,
    ) -> (&Prepared, Option<Option<Target>>, [Duration; 4]) {
        self.prepare_nylon(rig,state,clip,reach,sample,view,cursor,None)
    }
    pub fn prepare_nylon(
        &mut self,
        rig: &Rig,
        state: &Companion,
        clip: Option<(usize, f32)>,
        reach: Option<(Target, Vec3)>,
        sample: Option<&Sample>,
        view: View,
        cursor: Option<Pos2>,
        nylon: Option<&mut super::nylon::Simulator>,
    ) -> (&Prepared, Option<Option<Target>>, [Duration; 4]) {
        let start = Instant::now();
        let key = IdleKey::new(
            state,
            view,
            clip.is_some()
                || reach.is_some()
                || sample.is_some()
                || rig.live_pose.is_some()
                || rig.warmup.is_some()
                || nylon.as_deref().is_some_and(super::nylon::Simulator::active)
                || self.skirt.active()
                || self.grab.active()
                || rig.act.is_some()
                || rig.knock_time.is_some()
                || rig.look.is_some_and(|(_, weight)| weight > 0.)
                || rig.speech != super::SpeechPose::default(),
        );
        let mut times = [Duration::ZERO; 4];
        if key.is_none() || self.key != key || self.prev.is_none() {
            let batches = self.prev.take().map(|p| p.meshes).unwrap_or_default();
            let mut model = if let Some(nylon) = nylon {
                self.grab.set(super::rig::grab::Input {
                    rotation: view.rot(),
                    pixels: rig.pixels(view.scale),
                    now_ms: state.now(),
                });
                rig.frame_interactive(clip, state, reach, sample, nylon, &mut self.skirt, &mut self.grab)
            } else {
                rig.frame_motion(clip, state, reach, sample)
            };
            model.dancing = state.activity() == crate::Activity::Dance;
            let posed = Instant::now();
            // A lit package casts its shadow in the surface pass, on a floor and a wall.
            let cast = model.ground.is_some() && rig.fragments.as_ref().is_some_and(|assets| assets.lit());
            let shadow = if cast || model.hide_shadow { Arc::default() } else { Arc::new(view.shadow_mesh(&model)) };
            let shaded = Instant::now();
            let faces = if rig.fragments.is_some() {
                view.project_gl(&model)
            } else {
                view.project_lit(&model, true)
            };
            let projected = Instant::now();
            let meshes = if rig.fragments.is_some(){Vec::new()}else{View::meshes(&faces, &model, true, batches)};
            let masks = view.censor_rects(&model);
            let hit = super::input_mask::pick(&faces, &model, rig, cursor,view);
            self.prev = Some(Prepared {
                geometry:Default::default(),
                input: Default::default(),
                model,
                shadow,
                meshes,
                masks,
                faces,
                last_hit: (cursor, hit),
            });
            self.key = key;
            times = [
                posed - start,
                shaded - posed,
                projected - shaded,
                projected.elapsed(),
            ];
        }
        let frame = self.prev.as_mut().unwrap();
        if frame.last_hit.0 != cursor {
            frame.last_hit = (
                cursor,
                super::input_mask::pick(&frame.faces, &frame.model, rig, cursor,view),
            );
        }
        (frame, frame.last_hit.1, times)
    }
}
