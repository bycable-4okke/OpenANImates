use crate::{Activity, Companion, HairColor, Outfit, Pose, Reaction, Zone};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Effect {
    Change,
    Spray,
    Knock,
    StepBack,
    Approach,
    Hammer,
}
#[derive(Clone, Debug)]
pub struct Event {
    pub seq: u64,
    pub ms: u64,
    pub kind: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Wear(Outfit),
    Color(HairColor),
    Pose(Pose),
    Lift(Zone),
    StopLift,
    Dance,
    StopDance,
    Stop,
    Hammer(bool),
    Knock,
    StepBack(bool),
    Damage,
    Repair,
    React(Reaction),
}

pub fn resolve_action(phrase: &str) -> Option<Action> {
    if let Some(o) = crate::resolve_outfit(phrase) {
        return Some(Action::Wear(o));
    }
    let text = crate::wardrobe::norm(phrase);
    other_action(text.strip_prefix("ани, ").unwrap_or(&text))
}
pub(crate) fn other_action(phrase: &str) -> Option<Action> {
    if phrase.contains(['«', '»', '"', '“', '”']) {
        return None;
    }
    let text = phrase.trim().to_lowercase().replace('ё', "е");
    let words: Vec<_> = text
        .split(|c: char| !c.is_alphanumeric() && c != '-')
        .filter(|w| !w.is_empty() && *w != "пожалуйста")
        .collect();
    Some(match words.as_slice() {
        ["хватит"] | ["остановись"] | ["стоп"] => Action::Stop,
        ["потанцуй"] | ["начни", "танцевать"] => Action::Dance,
        ["покажи", "трусики"] => Action::Lift(Zone::Center),
        ["останови" | "прекрати", "танец"] | ["хватит" | "перестань", "танцевать"] => {
            Action::StopDance
        }
        ["отпусти" | "опусти", "подол" | "платье"]
        | ["хватит" | "перестань", "поднимать", "подол" | "платье"] => {
            Action::StopLift
        }
        ["подними" | "приподними" | "возьми", "подол", place @ ..] => {
            Action::Lift(match place {
                [] | ["в", "центре"] | ["по", "центру"] => Zone::Center,
                ["слева"] => Zone::Left,
                ["справа"] => Zone::Right,
                _ => return None,
            })
        }
        ["повернись", "спиной"] => Action::Pose(Pose::Back),
        ["повернись", "лицом"] => Action::Pose(Pose::Front),
        ["постучи", "по", "экрану"] | ["постучи", "в", "экран"] => {
            Action::Knock
        }
        ["отойди", "назад"] => Action::StepBack(true),
        ["подойди", "ближе"] | ["вернись"] => Action::StepBack(false),
        ["дай", "молоток"] | ["возьми", "молоток"] => Action::Hammer(true),
        ["убери", "молоток"] => Action::Hammer(false),
        ["порви" | "разорви", "чулок" | "чулки"] => Action::Damage,
        ["почини" | "восстанови", "чулки"] => Action::Repair,
        ["покрась", "волосы", "в", color @ ..] | ["перекрась", "волосы", "в", color @ ..] => {
            Action::Color(match color.strip_suffix(&["цвет"]).unwrap_or(color) {
                ["стандартный" | "родной" | "обычный" | "исходный"] => HairColor::Default,
                ["блонд"] => HairColor::Blond,
                ["темно-зеленый"] => HairColor::DarkGreen,
                ["кислотно-зеленый"] => HairColor::AcidGreen,
                ["фиолетовый"] => HairColor::Purple,
                ["розовый"] => HairColor::Pink,
                _ => return None,
            })
        }
        _ => return None,
    })
}

impl Companion {
    pub(crate) fn log(&mut self, kind: String) {
        self.next_event = self.next_event.saturating_add(1);
        const TOUCHES: [&str; 6] = [
            "contact_begin ", "contact_end ", "reaction ", "broke_free", "stocking_tear", "hammer",
        ];
        if TOUCHES.iter().any(|prefix| kind.starts_with(prefix))
            && (self.gestures.len() < 64 || self.gestures.contains_key(&kind))
        {
            let total = self.gestures.entry(kind.clone()).or_default();
            *total = total.saturating_add(1);
        }
        if self.events.len() == 48 {
            self.events.pop_front();
        }
        self.events.push_back(Event {
            seq: self.next_event,
            ms: self.now,
            kind,
        });
    }
    pub fn events(&self) -> &std::collections::VecDeque<Event> {
        &self.events
    }
    /// Totals of the touches logged so far, by event.
    pub fn gestures(&self) -> &std::collections::BTreeMap<String, u32> {
        &self.gestures
    }
    pub fn effect(&self) -> Option<(Effect, f32)> {
        self.effect.map(|(kind, start, duration)| {
            (
                kind,
                ((self.now - start) as f32 / duration as f32).clamp(0., 1.),
            )
        })
    }
    pub(crate) fn visible_hair_color(&self) -> HairColor {
        if matches!(self.effect(), Some((Effect::Spray, phase)) if phase < 0.68 / 1.35) {
            self.spray_from
        } else {
            self.color
        }
    }
    /// Smoothly blends from the previous hair colour to the target colour across the spray mist window.
    pub(crate) fn hair_color_blend(&self) -> (HairColor, HairColor, f32) {
        if let Some((Effect::Spray, phase)) = self.effect() {
            let t = phase * 1.35;
            let u = ((t - 0.48) / 0.40).clamp(0., 1.);
            let mix = u * u * u * (u * (u * 6. - 15.) + 10.);
            (self.spray_from, self.color, mix)
        } else {
            (self.color, self.color, 1.)
        }
    }
    pub fn wardrobe_changes(&self) -> usize {
        self.events
            .iter()
            .filter(|e| self.now - e.ms <= 15_000 && e.kind.starts_with("wear "))
            .count()
    }
    pub fn context(&self) -> String {
        let mut text=format!("Companion: outfit={}, hair={:?}, pose={:?}, activity={:?}, reaction={:?}. Wardrobe changes in 15s: {}.",
            self.outfit_id(),self.color,self.pose,self.activity,self.reaction,self.wardrobe_changes());
        text.push_str(&format!(
            " Name: {}. Outfit: {}. Hairstyle: {}.",
            self.wardrobe.name,
            self.entry(self.outfit).map_or("", |v| &v.name),
            self.hairstyle
        ));
        for e in self
            .events
            .iter()
            .rev()
            .take(12)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            text.push_str(&format!("\n{}ms #{} {}", e.ms, e.seq, e.kind));
        }
        text
    }
    pub fn act(&mut self, action: Action) -> Result<(), &'static str> {
        match action {
            Action::Wear(o) if self.entry(o).is_some() => self.wear(o),
            Action::Wear(_) => return Err("Наряд отсутствует в гардеробе"),
            Action::Color(c) => {
                if c == self.color && !matches!(self.effect, Some((Effect::Spray, _, _))) {
                    return Ok(());
                }
                self.spray_from = self.visible_hair_color();
                self.color = c;
                self.effect = Some((Effect::Spray, self.now, 1350));
                self.log(format!("hair_color {c:?}"));
            }
            Action::Pose(p) => {
                self.turn_to(p);
                self.log(format!("pose {p:?}"));
            }
            Action::Lift(z) => return self.lift(z),
            Action::StopLift => return self.stop_lift(),
            Action::Dance => return self.dance(),
            Action::StopDance => return self.stop_dance(),
            Action::Stop => match self.activity {
                Activity::Lift(_) => return self.stop_lift(),
                Activity::Dance => return self.stop_dance(),
                Activity::Idle => {
                    self.effect = None;
                    self.log("stop".into());
                }
            },
            Action::Hammer(b) => {
                self.hammer = b;
                self.log(format!("hammer_equipped {b}"));
            }
            Action::Knock => {
                self.effect = Some((Effect::Knock, self.now, 1000));
                self.log("screen_knock".into());
            }
            Action::StepBack(b) => {
                if b == self.stepped_back {
                    return Ok(());
                }
                let from = self.step_depth();
                let duration = (920. * (f32::from(b) - from).abs()).ceil().max(1.) as u64;
                self.step_from = Some((from, self.now, duration));
                self.stepped_back = b;
                self.effect = Some((
                    if b {
                        Effect::StepBack
                    } else {
                        Effect::Approach
                    },
                    self.now,
                    duration,
                ));
                self.log(format!("stepped_back {b}"));
            }
            Action::Damage => return self.damage_stockings(),
            Action::Repair if self.has_stockings() => self.reset_stockings(),
            Action::Repair => return Err("У этого наряда нет разрываемых чулок"),
            Action::React(reaction) => {
                self.reaction = reaction;
                self.reaction_started = self.now;
                self.reaction_until = Some(self.now.saturating_add(2400));
                self.log(format!("interaction_effect {reaction:?}"));
            }
        }
        Ok(())
    }
    pub(crate) fn lift_phase(&self) -> (f32, f32) {
        if matches!(self.activity, Activity::Lift(_)) {
            let elapsed = self.now - self.lift_started;
            let remain = Self::LIFT_MS.saturating_sub(elapsed);
            let edge = elapsed.min(remain) as f32;
            let smooth = |t: f32| {
                let t = t.clamp(0., 1.);
                t * t * t * (t * (t * 6. - 15.) + 10.)
            };
            (smooth(edge / 550.), smooth((edge - 300.) / 750.))
        } else {
            (0., 0.)
        }
    }
    pub fn lift_amount(&self) -> f32 {
        self.lift_phase().1
    }
    pub(crate) fn step_depth(&self) -> f32 {
        let end = f32::from(self.stepped_back);
        self.step_from.map_or(end, |(from, start, duration)| {
            from + (end - from) * Self::ease(self.now - start, duration)
        })
    }
    pub fn distance_scale(&self) -> f32 {
        1. - 0.22 * self.step_depth()
    }
    pub fn step_offset(&self, side: f32) -> (f32, f32) {
        let depth = self.step_depth();
        let swing = (2. * depth - if side > 0. { 0. } else { 1. }).clamp(0., 1.);
        let landed = swing * swing * (3. - 2. * swing);
        // Relative to the moving pelvis. Each ankle spends half the step fixed in world space.
        (1.2 * (swing * (1. - swing)).powi(2), 0.24 * (depth - landed))
    }
    pub fn animated(&self) -> bool {
        self.torso_hold > 0. || self.head_impact.angle != 0. || self.head_impact.speed != 0.
            || self.affection > 0. || self.hover_stroke.is_some()
            || self.step_from.is_some() || self.activity != Activity::Idle
            || self.effect.is_some()
            || self.reaction_until.is_some()
            || self.turn_from.is_some()
            || self.dance_return.is_some()
            || self.back_tap.is_some()
    }

    pub(crate) fn pet_joy(&self) -> f32 {
        let t = ((self.affection - 0.45) / 0.55).clamp(0., 1.);
        t * t * t * (t * (t * 6. - 15.) + 10.)
    }
}
