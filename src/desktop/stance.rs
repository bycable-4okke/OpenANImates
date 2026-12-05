use glam::{Quat, Vec3};

/// Canonical anatomical directions in the skeleton's evaluated world space.
#[derive(Clone, Copy)]
pub(super) struct Body {
    pub center: Vec3,
    pub up: Vec3,
    pub front: Vec3,
    pub side: Vec3,
    pub length: f32,
    width: f32,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Action, Companion, Pose, Target};
    #[test]
    fn stance_progress_reversal_recoil_and_dance_return() {
        let mut c = Companion::default();
        c.act(Action::Pose(Pose::Back)).unwrap();
        assert_eq!(c.turn_fraction(), 0.);
        c.advance(300);
        assert_eq!(c.turn_fraction(), 0.5);
        c.act(Action::Pose(Pose::Front)).unwrap();
        assert_eq!(c.turn_fraction(), 0.5);
        c.advance(300);
        assert_eq!(c.turn_fraction(), 0.25);
        c.advance(300);
        assert_eq!(c.turn_fraction(), 0.);
        c.turn_to(Pose::Back);
        c.advance(600);
        c.press(Target::Backside).unwrap();
        c.release().unwrap();
        c.advance(100);
        assert_eq!(c.back_recoil(), 1.);
        c.advance(550);
        assert_eq!(c.back_recoil(), 0.);
        assert_eq!(c.back_stance(), 1.);
        c.dance().unwrap();
        assert_eq!(c.back_stance(), 0.);
        c.stop_dance().unwrap();
        assert_eq!(c.back_stance(), 0.);
        c.advance(190);
        assert_eq!(c.back_stance(), 0.5);
        c.advance(190);
        assert_eq!(c.back_stance(), 1.);
    }
    #[test]
    fn anatomical_axes_and_pelvic_region_follow_rotation_scale_and_translation() {
        let pos = |name: &str| match name {
            "leftUpperLeg" => Some(Vec3::new(0.13, 0., 0.)),
            "rightUpperLeg" => Some(Vec3::new(-0.13, 0., 0.)),
            "leftLowerLeg" => Some(Vec3::new(0.14, -0.4, 0.04)),
            "rightLowerLeg" => Some(Vec3::new(-0.14, -0.4, 0.04)),
            "leftFoot" => Some(Vec3::new(0.15, -0.8, 0.)),
            "rightFoot" => Some(Vec3::new(-0.15, -0.8, 0.)),
            "chest" => Some(Vec3::Y * 0.45),
            _ => None,
        };
        let base = Body::measure(&pos).unwrap();
        for scale in [0.02, 1., 120.] {
            let r = Quat::from_euler(glam::EulerRot::XYZ, -0.3, 1.27, 0.54);
            let t = |v: Vec3| Vec3::new(-2., 1., 3.) + r * v * scale;
            let b = Body::measure(|name| pos(name).map(t)).unwrap();
            assert!(
                (r.inverse() * b.shift(1., 0.) / scale - base.shift(1., 0.)).length() < 0.00002
            );
            for (p, inside) in [
                (Vec3::new(0.03, -0.05, -0.13), true),
                (Vec3::new(0., 0.3, -0.16), false),
                (Vec3::new(0., 0., 0.14), false),
            ] {
                assert_eq!(b.seat(t(p)), inside);
            }
        }
    }
}
impl Body {
    pub fn mannequin(center: Vec3) -> Self {
        Self {
            center,
            up: Vec3::Y,
            front: Vec3::Z,
            side: Vec3::X,
            length: 0.71,
            width: 0.23,
        }
    }
    pub fn measure(pos: impl Fn(&str) -> Option<Vec3>) -> Option<Self> {
        let (l, r) = (pos("leftUpperLeg")?, pos("rightUpperLeg")?);
        let center = (l + r) * 0.5;
        let side = (l - r).try_normalize()?;
        let torso = pos("chest")
            .or_else(|| pos("head"))
            .or_else(|| pos("spine"))?
            - center;
        let up = (torso - side * side.dot(torso)).try_normalize()?;
        let mut front = side.cross(up).try_normalize()?;
        // Use the lower (supporting) foot's toe vector so lifting and curling a raised foot
        // never flips the torso's forward axis by 180 degrees.
        let foot_dir = |toe: &str, foot: &str| {
            let f = pos(foot)?;
            let t = pos(toe)?;
            let dir = t - f;
            let flat = dir - up * dir.dot(up);
            (flat.length_squared() > 1e-8).then_some((f.dot(up), flat))
        };
        let toes = match (
            foot_dir("leftToes", "leftFoot"),
            foot_dir("rightToes", "rightFoot"),
        ) {
            (Some((ly, ld)), Some((ry, rd))) => {
                if (ly - ry).abs() > 0.03 {
                    Some(if ly < ry { ld } else { rd })
                } else {
                    Some(ld + rd)
                }
            }
            (Some((_, ld)), None) => Some(ld),
            (None, Some((_, rd))) => Some(rd),
            (None, None) => None,
        };
        if let Some(toes) = toes {
            if toes.dot(front) < 0. {
                front = -front;
            }
        }
        let length = (l.distance(pos("leftLowerLeg")?)
            + pos("leftLowerLeg")?.distance(pos("leftFoot")?)
            + r.distance(pos("rightLowerLeg")?)
            + pos("rightLowerLeg")?.distance(pos("rightFoot")?))
            * 0.5;
        (length.is_finite() && length > 1e-8).then_some(Self {
            center,
            side,
            up,
            front,
            length,
            width: l.distance(r),
        })
    }
    pub fn shift(&self, stance: f32, recoil: f32) -> Vec3 {
        self.length
            * (self.front * (-0.075 * stance + 0.024 * recoil)
                - self.up * (0.018 * stance + 0.008 * recoil))
    }
    pub fn pitch(&self, angle: f32) -> Quat {
        Quat::from_axis_angle(self.up.cross(self.front).normalize(), angle)
    }
    pub fn seat(&self, p: Vec3) -> bool {
        let v = p - self.center;
        let y = v.dot(self.up) / self.length;
        let z = v.dot(self.front) / self.length;
        v.dot(self.side).abs() < self.width * 0.65 + self.length * 0.075
            && (-0.19..0.11).contains(&y)
            && (-0.39..-0.025).contains(&z)
    }
}
