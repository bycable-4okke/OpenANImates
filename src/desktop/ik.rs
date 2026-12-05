use glam::{Quat, Vec3};

/// Preserve both rest lengths and carry the authored bend plane with the end effector.
pub(super) fn solve(
    root: Vec3,
    rest_mid: Vec3,
    rest_end: Vec3,
    goal: Vec3,
    pole: Vec3,
) -> (Vec3, Vec3) {
    solve_pole(root, rest_mid, rest_end, goal, pole, 0.0)
}

/// Like `solve`, but smoothly blends the elbow/knee bend plane toward `pole` by `pole_weight`
/// (0 = purely carried authored bend plane, 1 = explicit pole direction perpendicular to `dir`).
pub(super) fn solve_pole(
    root: Vec3,
    rest_mid: Vec3,
    rest_end: Vec3,
    goal: Vec3,
    pole: Vec3,
    pole_weight: f32,
) -> (Vec3, Vec3) {
    if !(root.is_finite()
        && rest_mid.is_finite()
        && rest_end.is_finite()
        && goal.is_finite()
        && pole.is_finite())
    {
        return (rest_mid, rest_end);
    }
    let a = rest_mid.distance(root);
    let b = rest_end.distance(rest_mid);
    if a < 1e-5 || b < 1e-5 {
        return (rest_mid, rest_end);
    }
    let mut axis = (rest_end - root).normalize_or_zero();
    if axis.length_squared() < 0.9 {
        axis = (goal - root)
            .normalize_or_zero()
            .try_normalize()
            .or_else(|| (rest_mid - root).try_normalize())
            .unwrap_or(Vec3::Y);
    }
    let delta = goal - root;
    let mut dir = delta.normalize_or_zero();
    if dir.length_squared() < 0.9 {
        dir = axis;
    }
    let bend = rest_mid - root - axis * (rest_mid - root).dot(axis);
    let mut bend = if bend.length_squared() > 0.000001 {
        bend.normalize()
    } else {
        (pole - axis * pole.dot(axis)).normalize_or_zero()
    };
    if bend.length_squared() < 0.5 {
        bend = axis.any_orthonormal_vector();
    }
    let angle = axis.dot(dir).clamp(-1., 1.).acos();
    let mut tangent = (dir - axis * axis.dot(dir)).normalize_or_zero();
    if tangent.length_squared() < 0.5 {
        tangent = bend;
    }
    let angle = angle.min(145f32.to_radians());
    dir = axis * angle.cos() + tangent * angle.sin();
    let mut bend = Quat::from_rotation_arc(axis, dir) * bend;
    let pw = pole_weight.clamp(0.0, 1.0);
    if pw > 1e-4 {
        let desired = (pole - dir * pole.dot(dir)).normalize_or_zero();
        if desired.length_squared() > 0.5 {
            bend = bend.lerp(desired, pw).try_normalize().unwrap_or(desired);
        }
    }
    let length = |degrees: f32| {
        (a * a + b * b + 2. * a * b * degrees.to_radians().cos())
            .max(0.)
            .sqrt()
    };
    let max_d = length(2.).max(1e-5);
    let min_d = length(150.).min(max_d).max(1e-5);
    let d = delta.length().clamp(min_d, max_d);
    let along = (a * a - b * b + d * d) / (2. * d);
    let height = (a * a - along * along).max(0.).sqrt();
    (root + dir * along + bend * height, root + dir * d)
}

/// Anatomical two-bone leg IK: preserves exact thigh/shin lengths and natural stance turn-out
/// while guaranteeing that the knee hinge never folds backward (`genu recurvatum`) even when
/// the incoming pose is straight or slightly hyperextended.
pub(in crate::ui) fn solve_leg(
    root: Vec3,
    rest_mid: Vec3,
    rest_end: Vec3,
    goal: Vec3,
    forward: Vec3,
) -> (Vec3, Vec3) {
    if !(root.is_finite()
        && rest_mid.is_finite()
        && rest_end.is_finite()
        && goal.is_finite()
        && forward.is_finite())
    {
        return (rest_mid, rest_end);
    }
    let a = rest_mid.distance(root);
    let b = rest_end.distance(rest_mid);
    if a < 1e-5 || b < 1e-5 {
        return (rest_mid, rest_end);
    }
    let mut axis = (rest_end - root).normalize_or_zero();
    if axis.length_squared() < 0.9 {
        axis = (goal - root)
            .normalize_or_zero()
            .try_normalize()
            .or_else(|| (rest_mid - root).try_normalize())
            .unwrap_or(Vec3::NEG_Y);
    }
    let delta = goal - root;
    let mut dir = delta.normalize_or_zero();
    if dir.length_squared() < 0.9 {
        dir = axis;
    }
    let fwd_axis = (forward - axis * forward.dot(axis))
        .try_normalize()
        .unwrap_or_else(|| axis.any_orthonormal_vector());
    let lat_axis = axis.cross(fwd_axis).normalize_or_zero();
    let raw_bend = rest_mid - root - axis * (rest_mid - root).dot(axis);
    let leg_len = a + b;
    let f_safe = raw_bend.dot(fwd_axis).max(0.025 * leg_len);
    let l_clamped = raw_bend.dot(lat_axis).clamp(-0.65 * f_safe, 0.65 * f_safe);
    let rest_bend_dir = (fwd_axis * f_safe + lat_axis * l_clamped)
        .try_normalize()
        .unwrap_or(fwd_axis);

    let angle = axis.dot(dir).clamp(-1., 1.).acos().min(145f32.to_radians());
    let mut tangent = (dir - axis * axis.dot(dir)).normalize_or_zero();
    if tangent.length_squared() < 0.5 {
        tangent = rest_bend_dir;
    }
    dir = axis * angle.cos() + tangent * angle.sin();
    let mut bend = Quat::from_rotation_arc(axis, dir) * rest_bend_dir;
    if let Some(fd) = (forward - dir * forward.dot(dir)).try_normalize() {
        let d_f = bend.dot(fd);
        if d_f < 0.25 {
            bend = (bend + fd * (0.25 - d_f)).try_normalize().unwrap_or(fd);
        }
    }
    let length = |degrees: f32| {
        (a * a + b * b + 2. * a * b * degrees.to_radians().cos())
            .max(0.)
            .sqrt()
    };
    let max_d = length(2.).max(1e-5);
    let min_d = length(150.).min(max_d).max(1e-5);
    let d = delta.length().clamp(min_d, max_d);
    let along = (a * a - b * b + d * d) / (2. * d);
    let height = (a * a - along * along).max(0.).sqrt();
    (root + dir * along + bend * height, root + dir * d)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mirrored_chains_keep_lengths_and_continuous_bend() {
        let mirror = |p: Vec3| p * Vec3::new(-1., 1., 1.);
        let r = Vec3::new(0.2, 0.3, 0.);
        let m = Vec3::new(0.26, 0.06, -0.06);
        let e = Vec3::new(0.31, -0.14, 0.06);
        let mut prev = m;
        for i in 0..101 {
            let t = i as f32 / 100.;
            let goal = e.lerp(r + Vec3::new(0.44, 0.02, 0.01), t);
            let (mid, end) = solve(r, m, e, goal, -Vec3::Z);
            let (other, other_end) = solve(mirror(r), mirror(m), mirror(e), mirror(goal), -Vec3::Z);
            assert!(
                mirror(mid).distance(other) < 0.0001 && mirror(end).distance(other_end) < 0.0001
            );
            assert!(
                (mid.distance(r) - m.distance(r)).abs() < 0.0001
                    && (end.distance(mid) - e.distance(m)).abs() < 0.0001
            );
            assert!(mid.distance(prev) < 0.025);
            prev = mid;
        }
    }
}
