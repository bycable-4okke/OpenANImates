//! Deterministic companion interactions. Every duration is in milliseconds.
mod actions;
pub mod wardrobe;
pub use actions::{resolve_action, Action, Effect, Event};
#[cfg(feature = "packages")]
#[path = "packages/bundle.rs"]
#[doc(hidden)]
pub mod package_bundle;

#[cfg(feature = "chat")]
pub mod avatar;
#[cfg(feature = "chat")]
pub mod chat;
#[cfg(feature="chat")]
pub mod openani;
#[cfg(feature = "chat")]
pub mod dsh;
#[cfg(feature = "duplex")]
pub mod duplex;
#[cfg(feature = "chat")]
pub mod memory;
#[cfg(feature = "chat")]
pub mod profile;
#[cfg(feature = "chat")]
pub mod turn;
#[cfg(feature = "chat")]
pub mod voice;

#[cfg(feature = "ui")]
#[path = "desktop/app.rs"]
pub mod ui;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "chat", derive(serde::Serialize, serde::Deserialize))]
pub enum Outfit {
    Bare,
    Gothic,
    Lace,
    Top,
    Kimono,
    Custom(u16),
}

impl Outfit {
    pub const ALL: [Self; 5] = [
        Self::Bare,
        Self::Gothic,
        Self::Lace,
        Self::Top,
        Self::Kimono,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Self::Bare => "outfit_00",
            Self::Gothic => "outfit_01",
            Self::Lace => "outfit_02",
            Self::Top => "outfit_03",
            Self::Kimono => "outfit_04",
            Self::Custom(_) => "",
        }
    }

    pub fn parse(input: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|o| o.id() == input || o.id().strip_prefix("outfit_") == Some(input))
    }

    pub fn is_dress(self) -> bool {
        matches!(self, Self::Gothic | Self::Lace)
    }
}

pub fn resolve_outfit(phrase: &str) -> Option<Outfit> {
    let normalized = phrase.to_lowercase().replace('ё', "е");
    if normalized.contains(['«', '»', '"', '“', '”']) {
        return None;
    }
    if normalized.trim().starts_with("outfit_") {
        return Outfit::parse(normalized.trim());
    }
    let words: Vec<_> = normalized
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .collect();
    let words: Vec<_> = words.into_iter().filter(|w| *w != "пожалуйста").collect();
    let words = words.strip_prefix(&["ани"]).unwrap_or(&words);
    let words = words.strip_suffix(&["если", "хочешь"]).unwrap_or(words);
    let garment = match words {
        ["надень" | "наденьте" | "одень", rest @ ..]
        | ["можешь", "надеть", rest @ ..]
        | ["смени", "наряд", "на", rest @ ..]
        | ["переоденься" | "переоденьтесь", "в", rest @ ..] => rest,
        ["сними", "всю", "одежду"]
        | ["разденься" | "разденьтесь"]
        | ["разденься" | "разденьтесь", "полностью"] => {
            return Some(Outfit::Bare)
        }
        ["аутфит" | "outfit", _] => words,
        _ => return None,
    };
    match garment {
        ["аутфит" | "outfit", n] if n.len() <= 2 && n.bytes().all(|c| c.is_ascii_digit()) => {
            n.parse::<usize>()
                .ok()
                .and_then(|i| Outfit::ALL.get(i).copied())
        }
        ["кимоно"] => Some(Outfit::Kimono),
        ["белый", "топ"] => Some(Outfit::Top),
        ["готическое", "платье"] => Some(Outfit::Gothic),
        ["черное", "кружево"] => Some(Outfit::Lace),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "chat", derive(serde::Serialize, serde::Deserialize))]
pub enum HairStyle {
    TwinTails,
    Ponytail,
    Bun,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[cfg_attr(feature = "chat", derive(serde::Serialize, serde::Deserialize))]
pub enum HairColor {
    #[default]
    Default,
    Blond,
    DarkGreen,
    AcidGreen,
    Purple,
    Pink,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(feature = "chat", derive(serde::Serialize, serde::Deserialize))]
pub enum Pose {
    Front,
    Back,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    feature = "chat",
    derive(serde::Serialize, serde::Deserialize),
    serde(rename_all = "lowercase")
)]
pub enum Zone {
    Left,
    Center,
    Right,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Target {
    Head,
    Torso,
    Breast { left: bool },
    Backside,
    LeftHand,
    RightHand,
    LeftFoot,
    RightFoot,
    Hem(u8),
    Stocking { left: bool, row: u8, col: u8 },
}
impl Target {
    pub fn is_limb(self) -> bool {
        matches!(
            self,
            Self::LeftHand | Self::RightHand | Self::LeftFoot | Self::RightFoot
        )
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reaction {
    Neutral,
    Embarrassed,
    HammerComplaint,
    HeadTap,
    HeadStroke,
    LookAtHand,
    LookAtFoot,
    LookAtViewer,
    Puzzled,
    Happy,
    Irritated,
    Frustrated,
    BrokeFree,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activity {
    Idle,
    Dance,
    Lift(Zone),
}

/// Interaction thresholds for hosts that need a different input scale or timing.
#[derive(Clone, Copy, Debug)]
pub struct Tuning {
    pub viewer_ms: u64,
    pub puzzled_ms: u64,
    pub stroke_hold_ms: u64,
    pub min_motion: u32,
    pub jerk_units_per_sec: u32,
    pub jerks_to_escape: u32,
}
impl Default for Tuning {
    fn default() -> Self {
        Self {
            viewer_ms: 1000,
            puzzled_ms: 4000,
            stroke_hold_ms: 350,
            min_motion: 4,
            jerk_units_per_sec: 600,
            jerks_to_escape: 3,
        }
    }
}

#[derive(Clone, Debug)]
struct Contact {
    target: Target,
    started: u64,
    last_motion: u64,
    direction: i32,
    jerks: u32,
    stroke_travel: f32,
    stroke_side: f32,
    tap_possible: bool,
}

/// An underdamped neck response. A second impact adds momentum at the current angle.
#[derive(Clone, Debug, Default)]
struct HeadImpact {
    angle: f32,
    speed: f32,
    roll: f32,
    roll_speed: f32,
    side: f32,
}
impl HeadImpact {
    fn strike(&mut self, speed: f32) {
        self.speed = (self.speed + speed).min(16.);
        self.roll_speed = (self.roll_speed + self.side * speed * 0.55).clamp(-8., 8.);
    }

    fn advance(&mut self, dt: f32) {
        if self.speed == 0. && self.angle == 0. && self.roll == 0. && self.roll_speed == 0. { return; }
        let (sin, cos) = (18. * dt).sin_cos();
        let decay = (-8.5 * dt).exp();
        for (angle, speed) in [(&mut self.angle, &mut self.speed), (&mut self.roll, &mut self.roll_speed)] {
            let amplitude = (*speed + 8.5 * *angle) / 18.;
            let next = decay * (*angle * cos + amplitude * sin);
            *speed = 18. * decay * (amplitude * cos - *angle * sin) - 8.5 * next;
            *angle = next;
            if next.abs() < 0.0006 && speed.abs() < 0.01 { *speed = 0.; *angle = 0.; }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Companion {
    #[cfg(feature="chat")]
    body_generation: u64,
    pub wardrobe: std::sync::Arc<wardrobe::Wardrobe>,
    pub legacy: bool,
    pub runtime_hem: bool,
    pub runtime_stockings: bool,
    pub hairstyle: String,
    pub outfit: Outfit,
    pub hide_censor_bars: bool,
    pub style: HairStyle,
    pub color: HairColor,
    spray_from: HairColor,
    pub pose: Pose,
    pub model: String,
    pub harness: String,
    pub tuning: Tuning,
    now: u64,
    activity: Activity,
    lift_started: u64,
    holes: Vec<Target>,
    #[cfg(feature = "ui")]
    nylon_torn: bool,
    #[cfg(feature = "ui")]
    nylon_epoch: u64,
    #[cfg(feature = "ui")]
    foot_grip: Option<ui::FootGrip>,
    reaction: Reaction,
    reaction_started: u64,
    hover_stroke: Option<(u64, f32, f32)>,
    affection: f32,
    head_lean: f32,
    torso_hold: f32,
    torso_lean: f32,
    torso_intent: f32,
    head_impact: HeadImpact,
    contact: Option<Contact>,
    events: std::collections::VecDeque<Event>,
    next_event: u64,
    /// How many times each kind of touch has happened since the window opened.
    gestures: std::collections::BTreeMap<String, u32>,
    #[cfg(feature = "chat")]
    last_reacted_sequence: u64,
    effect: Option<(Effect, u64, u64)>,
    pub hammer: bool,
    pub stepped_back: bool,
    step_from: Option<(f32, u64, u64)>,
    reaction_until: Option<u64>,
    turn_from: Option<(f32, u64)>,
    dance_return: Option<u64>,
    back_tap: Option<u64>,
}

impl Default for Companion {
    fn default() -> Self {
        Self {
            #[cfg(feature="chat")]
            body_generation: 0,
            outfit: Outfit::Gothic,
            hide_censor_bars: false,
            wardrobe: std::sync::Arc::new(wardrobe::Wardrobe::preset(true)),
            legacy: true,
            runtime_hem: false,
            runtime_stockings: false,
            hairstyle: "twin_tails".into(),
            style: HairStyle::TwinTails,
            color: HairColor::Default,
            spray_from: HairColor::Default,
            pose: Pose::Front,
            model: "default".into(),
            harness: "http".into(),
            tuning: Tuning::default(),
            now: 0,
            activity: Activity::Idle,
            lift_started: 0,
            holes: Vec::new(),
            #[cfg(feature = "ui")]
            nylon_torn: false,
            #[cfg(feature = "ui")]
            nylon_epoch: 0,
            #[cfg(feature = "ui")]
            foot_grip: None,
            reaction: Reaction::Neutral,
            reaction_started: 0,
            hover_stroke: None,
            affection: 0.,
            head_lean: 0.,
            torso_hold: 0.,
            torso_lean: 0.,
            torso_intent: 0.,
            head_impact: HeadImpact::default(),
            contact: None,
            events: Default::default(),
            next_event: 0,
            gestures: Default::default(),
            #[cfg(feature = "chat")]
            last_reacted_sequence: 0,
            effect: None,
            hammer: false,
            stepped_back: false,
            step_from: None,
            reaction_until: None,
            turn_from: None,
            dance_return: None,
            back_tap: None,
        }
    }
}

impl Companion {
    pub const TURN_MS: u64 = 1100;
    fn ease(age: u64, duration: u64) -> f32 {
        let t = (age as f32 / duration as f32).clamp(0., 1.);
        t * t * t * (t * (t * 6. - 15.) + 10.)
    }
    pub fn turn_fraction(&self) -> f32 {
        let end = if self.pose == Pose::Back { 1. } else { 0. };
        self.turn_from.map_or(end, |(from, at)| {
            from + (end - from) * Self::ease(self.now.saturating_sub(at), Self::TURN_MS)
        })
    }
    pub fn back_stance(&self) -> f32 {
        if self.activity == Activity::Dance {
            return 0.;
        }
        let p = ((self.turn_fraction() - 0.35) / 0.65).clamp(0., 1.);
        let lean = p * p * p * (p * (p * 6. - 15.) + 10.);
        lean * self
            .dance_return
            .map_or(1., |at| Self::ease(self.now.saturating_sub(at), 550))
    }
    pub fn back_recoil(&self) -> f32 {
        self.back_tap.map_or(0., |at| {
            let t = self.now.saturating_sub(at);
            Self::ease(t, 100) * (1. - Self::ease(t.saturating_sub(100), 480))
        }) * self.back_stance()
    }
    pub fn turn_to(&mut self, pose: Pose) {
        if pose != self.pose {
            let from = self.turn_fraction();
            self.pose = pose;
            self.turn_from = Some((from, self.now));
        }
    }
    pub const LIFT_MS: u64 = 30_000;
    pub fn now(&self) -> u64 {
        self.now
    }
    pub fn activity(&self) -> Activity {
        self.activity
    }
    pub fn reaction(&self) -> Reaction {
        self.reaction
    }
    pub fn gaze_to_limb(&self) -> f32 {
        let Some(c) = self.contact.as_ref().filter(|c| c.target.is_limb()) else {
            return 0.;
        };
        fn smooth(v: f32) -> f32 {
            let t = v.clamp(0., 1.);
            t * t * (3. - 2. * t)
        }
        let age = (self.now - c.started) as f32;
        let still = (self.now - c.last_motion) as f32;
        let transition = self.tuning.viewer_ms as f32;
        smooth(age / 170.) * (1. - smooth((still - (transition - 220.).max(0.)) / 420.))
    }
    pub fn stockings_damaged(&self) -> bool {
        #[cfg(feature = "ui")]
        if self.nylon_torn {
            return true;
        }
        !self.holes.is_empty()
    }
    pub fn torn(&self, patch: Target) -> bool {
        self.holes.contains(&patch)
    }
    pub fn tear(&mut self, patch: Target) -> Result<(), &'static str> {
        if !self.has_stockings() {
            return Err("this outfit has no damageable stockings");
        }
        if !matches!(
            patch,
            Target::Stocking {
                row: 0..8,
                col: 0..16,
                ..
            }
        ) {
            return Err("invalid stocking patch");
        }
        if !self.torn(patch) {
            self.holes.push(patch);
            self.log(format!("stocking_tear {patch:?}"));
        }
        Ok(())
    }

    pub fn wear(&mut self, outfit: Outfit) {
        if self.entry(outfit).is_none() {
            return;
        }
        self.set_outfit(outfit);
        self.log(format!("wear {}", self.outfit_id()));
        self.effect = Some((Effect::Change, self.now, 650));
        self.clear_stockings();
        self.activity = Activity::Idle;
        self.contact = None;
        self.reaction = Reaction::Neutral;
    }
    pub(crate) fn set_outfit(&mut self, outfit: Outfit) {
        if let Some(h) = self.entry(outfit).and_then(|e| e.hairstyle.clone()) {
            self.set_hairstyle(h);
        }
        self.outfit = outfit;
    }
    pub(crate) fn set_hairstyle(&mut self, id: String) {
        self.style = match id.as_str() {
            "ponytail" => HairStyle::Ponytail,
            "bun" => HairStyle::Bun,
            _ => HairStyle::TwinTails,
        };
        self.hairstyle = id;
    }
    #[cfg(feature = "chat")]
    pub(crate) fn changed_body(&mut self) {
        self.invalidate_body_actions();
        self.activity = Activity::Idle;
        self.contact = None;
        self.clear_stockings();
        self.reaction = Reaction::Neutral;
        self.reaction_until = None;
        self.effect = None;
        self.back_tap = None;
        self.dance_return = None;
        self.log(format!("avatar_changed {}", self.wardrobe.name));
    }
    #[cfg(feature="chat")]
    pub(crate) fn invalidate_body_actions(&mut self){self.body_generation=self.body_generation.wrapping_add(1);}

    pub fn damage_stockings(&mut self) -> Result<(), &'static str> {
        if !self.has_stockings() {
            return Err("this outfit has no damageable stockings");
        }
        for i in 0..16 {
            let patch = Target::Stocking {
                left: i % 2 == 0,
                row: 1 + (i * 3) % 6,
                col: 2 + (i * 5) % 10,
            };
            if !self.torn(patch) {
                return self.tear(patch);
            }
        }
        Ok(())
    }
    pub fn reset_stockings(&mut self) {
        self.clear_stockings();
        self.log("stockings_repaired".into());
    }
    fn clear_stockings(&mut self) {
        self.holes.clear();
        #[cfg(feature = "ui")]
        {
            self.nylon_torn = false;
            self.nylon_epoch = self.nylon_epoch.wrapping_add(1);
        }
    }

    pub fn lift(&mut self, zone: Zone) -> Result<(), &'static str> {
        if !self.can_lift(zone) {
            return Err("this outfit has no dress to lift");
        }
        if self.activity != Activity::Idle {
            return Err("stop the current activity first");
        }
        self.activity = Activity::Lift(zone);
        self.lift_started = self.now;
        self.log(format!("lift {zone:?}"));
        Ok(())
    }

    pub fn stop_lift(&mut self) -> Result<(), &'static str> {
        if !matches!(self.activity, Activity::Lift(_)) {
            return Err("no active dress lift");
        }
        self.activity = Activity::Idle;
        self.log("lift_stopped".into());
        Ok(())
    }
    pub fn dance(&mut self) -> Result<(), &'static str> {
        if self.activity != Activity::Idle {
            return Err("stop the current activity first");
        }
        self.activity = Activity::Dance;
        self.log("dance_started".into());
        Ok(())
    }
    pub fn stop_dance(&mut self) -> Result<(), &'static str> {
        if self.activity != Activity::Dance {
            return Err("no active dance");
        }
        self.activity = Activity::Idle;
        if self.turn_fraction() > 0. {
            self.dance_return = Some(self.now);
        }
        self.log("dance_stopped".into());
        Ok(())
    }

    pub fn advance(&mut self, ms: u64) {
        let before = self.reaction;
        self.now = self.now.saturating_add(ms);
        let dt = ms as f32 * 0.001;
        let held = self.contact.as_ref().is_some_and(|c| c.target == Target::Torso);
        let blend = 1. - (-dt * if held { 10. } else { 7. }).exp();
        self.torso_hold += (f32::from(held as u8) - self.torso_hold) * blend;
        let lean = if held { self.torso_intent } else { 0. };
        self.torso_lean += (lean - self.torso_lean) * blend;
        self.torso_intent *= (-9. * dt).exp();
        if !held && self.torso_hold < 0.001 { self.torso_hold = 0.; self.torso_lean = 0.; }
        self.head_impact.advance(dt);
        let rubbing_contact = self.contact.as_ref().filter(|c| c.target == Target::Head && !self.hammer
            && c.stroke_travel >= 0.27 && self.now - c.started >= 120
            && self.now - c.last_motion < if self.reaction == Reaction::HeadStroke { 360 } else { 200 })
            .map(|c| c.stroke_side);
        let rubbing_hover = self.hover_stroke.filter(|&(last, travel, _)| !self.hammer
            && travel >= 0.27
            && self.now.saturating_sub(last) < if self.reaction == Reaction::HeadStroke { 420 } else { 240 })
            .map(|(_, _, side)| side);
        if rubbing_hover.is_none()
            && self.hover_stroke.is_some_and(|(last, _, _)| self.now.saturating_sub(last) >= 480)
        {
            self.hover_stroke = None;
            if self.contact.is_none() && self.reaction == Reaction::HeadStroke {
                self.reaction_until.get_or_insert(self.now.saturating_add(650));
            }
        }
        if let Some(side) = rubbing_contact.or(rubbing_hover) {
            self.reaction = Reaction::HeadStroke;
            self.reaction_until = None;
            self.affection = (self.affection + 0.85 * dt).min(1.);
            self.head_lean += (side - self.head_lean) * (1. - (-8. * dt).exp());
        } else {
            self.affection = (self.affection - dt * 1.9).max(0.);
            if self.affection < 0.02 {
                self.affection = 0.;
                self.head_lean = 0.;
                if self.reaction == Reaction::HeadStroke {
                    self.reaction = if self.contact.as_ref().is_some_and(|c| matches!(c.target, Target::LeftHand | Target::RightHand)) {
                        Reaction::LookAtHand
                    } else {
                        Reaction::Neutral
                    };
                }
            }
        }
        if self
            .turn_from
            .is_some_and(|(_, at)| self.now - at >= Self::TURN_MS)
        {
            self.turn_from = None;
        }
        if self.dance_return.is_some_and(|at| self.now - at >= 550) {
            self.dance_return = None;
        }
        if self.step_from.is_some_and(|(_, at, duration)| self.now - at >= duration) {
            self.step_from = None;
        }
        if self.back_tap.is_some_and(|at| self.now - at >= 580) {
            self.back_tap = None;
        }
        if self.reaction_until.is_some_and(|t| self.now >= t) {
            self.reaction = Reaction::Neutral;
            self.reaction_until = None;
        }
        if self
            .effect
            .is_some_and(|(_, start, duration)| self.now - start >= duration)
        {
            self.effect = None;
        }
        if matches!(self.activity, Activity::Lift(_))
            && self.now - self.lift_started >= Self::LIFT_MS
        {
            self.activity = Activity::Idle;
            self.log("lift_timed_out".into());
        }
        if let Some(c) = &self.contact {
            if c.target.is_limb() && self.now - c.last_motion >= self.tuning.viewer_ms {
                self.reaction = if self.now - c.last_motion >= self.tuning.puzzled_ms {
                    Reaction::Puzzled
                } else {
                    Reaction::LookAtViewer
                };
            }
        }
        if self.reaction != before {
            self.reaction_started = self.now;
            self.log(format!("reaction {:?}", self.reaction));
        }
    }

    /// Record head-petting motion without requiring a direct LMB press on the head
    /// (e.g. moving her hand over her head or rubbing back-and-forth across her crown).
    pub fn stroke_head(&mut self, travel: f32, side: f32) {
        if self.hammer {
            return;
        }
        self.hover_stroke = Some((self.now, travel, side.clamp(-1., 1.)));
        if travel >= 0.27 && self.reaction != Reaction::HeadStroke {
            self.reaction = Reaction::HeadStroke;
            self.reaction_started = self.now;
            self.reaction_until = None;
            self.log("reaction HeadStroke".into());
        }
    }

    /// Immediately stop an active head stroke (e.g. pointer dragged off her head while LMB stays held).
    pub fn stop_head_stroke(&mut self) {
        self.hover_stroke = None;
        if let Some(c) = self.contact.as_mut().filter(|c| c.target == Target::Head) {
            c.stroke_travel = 0.;
            c.last_motion = 0;
            c.tap_possible = false;
        }
        if self.reaction == Reaction::HeadStroke {
            self.reaction = if self.contact.as_ref().is_some_and(|c| matches!(c.target, Target::LeftHand | Target::RightHand)) {
                Reaction::LookAtHand
            } else {
                Reaction::Neutral
            };
            self.reaction_started = self.now;
            self.reaction_until = None;
        }
    }

    pub fn reaction_age_ms(&self) -> u64 {
        self.now.saturating_sub(self.reaction_started)
    }

    pub fn press(&mut self, target: Target) -> Result<(), &'static str> {
        if self.contact.is_some() {
            return Err("release the current contact first");
        }
        if !self.permits_target(target) {
            return Err("this outfit has no grabbable fabric");
        }
        if target == Target::Backside && self.pose != Pose::Back {
            return Err("requires the back pose");
        }
        self.log(format!("contact_begin {target:?}"));
        self.reaction_until = None;
        self.contact = Some(Contact {
            target,
            started: self.now,
            last_motion: self.now,
            direction: 0,
            jerks: 0,
            stroke_travel: 0.,
            stroke_side: 0.,
            tap_possible: !self.hammer && self.affection <= 0.05,
        });
        self.reaction = match target {
            Target::LeftHand | Target::RightHand => Reaction::LookAtHand,
            Target::LeftFoot | Target::RightFoot => Reaction::LookAtFoot,
            Target::Backside => {
                self.back_tap = Some(self.now);
                self.reaction_until = Some(self.now.saturating_add(650));
                Reaction::Embarrassed
            }
            Target::Head if self.hammer => {
                self.head_impact.strike(12.);
                self.effect = Some((Effect::Hammer, self.now, 650));
                self.log("hammer_complaint".into());
                Reaction::HammerComplaint
            }
            _ => Reaction::Neutral,
        };
        Ok(())
    }

    /// A signed horizontal displacement since the last motion event, in host-defined units.
    pub fn move_by(&mut self, dx: i32) -> Result<(), &'static str> {
        let before = self.reaction;
        let c = self.contact.as_mut().ok_or("no active contact")?;
        let distance = dx.unsigned_abs();
        if dx == 0 || (c.target != Target::Head && distance < self.tuning.min_motion) {
            return Ok(());
        }
        let elapsed = (self.now - c.last_motion).max(1);
        let direction = dx.signum();
        if c.target == Target::Head {
            c.tap_possible = false;
            if !self.hammer && self.now - c.started >= self.tuning.stroke_hold_ms {
                self.reaction = Reaction::HeadStroke;
                self.affection = 1.;
                c.stroke_travel = 1.;
                c.stroke_side = direction as f32;
            }
        } else if !c.target.is_limb() {
            return Ok(());
        } else if u64::from(distance) * 1000
            >= u64::from(self.tuning.jerk_units_per_sec).saturating_mul(elapsed)
        {
            c.jerks = c.jerks.saturating_add(1);
            if c.jerks >= self.tuning.jerks_to_escape {
                self.contact = None;
                self.reaction = Reaction::BrokeFree;
                self.reaction_until = Some(self.now.saturating_add(800));
                self.log("broke_free".into());
                return Ok(());
            }
            self.reaction = Reaction::Irritated;
        } else if c.direction == -direction {
            c.jerks = 0;
            self.reaction = Reaction::Happy;
        }
        c.last_motion = self.now;
        c.direction = direction;
        if self.reaction != before {
            self.log(format!("reaction {:?}", self.reaction));
        }
        Ok(())
    }

    /// The outfit was changed by her own gesture: she does not also turn on the spot.
    pub fn keep_facing(&mut self) {
        if matches!(self.effect, Some((Effect::Change, _, _))) {
            self.effect = None;
        }
    }
    /// How she takes being held by a hand, as the hold itself reads the pointer.
    pub fn hand_mood(&mut self, reaction: Reaction) {
        if !self.contact.as_ref().is_some_and(|c| matches!(c.target, Target::LeftHand | Target::RightHand))
            || self.reaction == reaction
        {
            return;
        }
        // Do not flicker rapidly between moods during hand grabs: allow immediate escalation
        // to irritation, otherwise hold an active expressive mood briefly before switching.
        let expressive = matches!(
            self.reaction,
            Reaction::Irritated | Reaction::Happy | Reaction::Puzzled | Reaction::Embarrassed | Reaction::HeadStroke
        );
        let escalating = reaction == Reaction::Irritated;
        if expressive && !escalating && self.now.saturating_sub(self.reaction_started) < 900 {
            return;
        }
        self.reaction = reaction;
        self.reaction_started = self.now;
        self.log(format!("reaction {reaction:?}"));
    }
    /// The held hand was moved: she watches it again.
    pub fn hand_moved(&mut self) {
        let now = self.now;
        if let Some(c) = self.contact.as_mut().filter(|c| c.target.is_limb()) {
            c.last_motion = now;
        }
    }
    /// She pulled the held hand away after too many tugs.
    pub fn hand_broke_free(&mut self) {
        if self.contact.take().is_some() {
            self.reaction = Reaction::BrokeFree;
            self.reaction_until = Some(self.now.saturating_add(1500));
            self.log("broke_free".into());
        }
    }

    pub fn release(&mut self) -> Result<(), &'static str> {
        let c = self.contact.take().ok_or("no active contact")?;
        if c.target == Target::Head
            && !self.hammer
            && c.tap_possible
            && c.stroke_travel == 0.
            && self.affection <= 0.05
            && self.reaction != Reaction::HeadStroke
            && self.now - c.started <= self.tuning.stroke_hold_ms.min(250)
        {
            self.reaction = Reaction::HeadTap;
            self.head_impact.strike(5.);
            self.log("head_tap".into());
        } else if c.target.is_limb() {
            if matches!(
                self.reaction,
                Reaction::Puzzled | Reaction::Irritated | Reaction::Happy
            ) {
                self.reaction_until = Some(self.now.saturating_add(300));
            } else {
                self.reaction = Reaction::Neutral;
            }
        }
        self.log(format!(
            "contact_end {:?} duration_ms={} reaction={:?}",
            c.target,
            self.now - c.started,
            self.reaction
        ));
        if !c.target.is_limb() && c.target != Target::Backside {
            self.reaction_until = Some(self.now.saturating_add(650));
        }
        Ok(())
    }
}
