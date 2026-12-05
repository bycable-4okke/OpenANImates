use crate::profile::LedgeSettings;
use eframe::egui::{Pos2, Rect};

/// Vertical snap tolerance when landing on a regular window top edge, logical pixels.
const WINDOW_SNAP_Y: f32 = 48.;
/// Vertical snap tolerance when landing on a bottom dock / hotbar, logical pixels.
const DOCK_SNAP_Y: f32 = 64.;
/// Horizontal margin inside the ledge edges so the character doesn't float off a corner.
const EDGE_INSET: f32 = 24.;

#[derive(Clone, Debug)]
pub(super) struct Surface {
    pub id: String,
    pub rect: Rect,
    pub z: i64,
    pub is_self: bool,
    pub is_dock: bool,
    pub visible: bool,
    pub fullscreen: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum LedgePosture {
    /// Sitting on a regular window's upper titlebar/edge.
    Sit,
    /// Lounging / lying along a bottom hotbar or dock.
    Lounge,
}

#[derive(Clone, Debug)]
pub(super) struct LedgeSnap {
    pub surface_id: String,
    pub posture: LedgePosture,
    /// Target logical outer window position `(x, y)` to rest on the ledge.
    pub target_pos: Pos2,
    /// Anchor point on the ledge surface (used to keep the compositor dock visible).
    pub probe: Pos2,
}

#[derive(Default)]
pub(super) struct LedgeTracker {
    active: Option<ActiveLedge>,
}

#[derive(Clone, Debug)]
struct ActiveLedge {
    surface_id: String,
    posture: LedgePosture,
    /// Horizontal offset from the surface left edge where the character rests.
    offset_x: f32,
}

impl LedgeTracker {
    pub fn posture(&self) -> Option<LedgePosture> {
        self.active.as_ref().map(|a| a.posture)
    }

    pub fn active_id(&self) -> Option<&str> {
        self.active.as_ref().map(|a| a.surface_id.as_str())
    }

    pub fn clear(&mut self) {
        self.active = None;
    }

    /// Evaluate window & dock ledges and return a snap target if the character should rest on one.
    ///
    /// `window_rect` is the companion window's logical rect on the desktop.
    /// `foot_y_frac` is where the resting contact line sits inside `window_rect` (0..=1, e.g. 0.84).
    pub fn update(
        &mut self,
        settings: LedgeSettings,
        window_rect: Rect,
        dragging: bool,
        foot_y_frac: f32,
        surfaces: &[Surface],
    ) -> Option<LedgeSnap> {
        if !settings.enabled || surfaces.is_empty() {
            self.active = None;
            return None;
        }
        let anchor_x = window_rect.center().x;
        let contact_y = window_rect.top() + window_rect.height() * foot_y_frac.clamp(0.5, 1.0);

        if dragging {
            // While the user drags, preview/release any previous perch if pulled away.
            if let Some(current) = &self.active {
                let kept = surfaces.iter().find(|s| s.id == current.surface_id && s.visible && !s.fullscreen);
                let still_close = kept.is_some_and(|s| {
                    let tol = if s.is_dock { DOCK_SNAP_Y * 1.35 } else { WINDOW_SNAP_Y * 1.35 };
                    (contact_y - s.rect.top()).abs() <= tol
                        && anchor_x >= s.rect.left() - EDGE_INSET
                        && anchor_x <= s.rect.right() + EDGE_INSET
                });
                if !still_close {
                    self.active = None;
                }
            }
            return None;
        }

        // If already resting on a surface, follow its movement as long as it remains visible.
        if let Some(current) = self.active.clone() {
            if let Some(surface) = surfaces
                .iter()
                .find(|s| s.id == current.surface_id && s.visible && !s.fullscreen && !s.is_self)
            {
                let allowed = if surface.is_dock { settings.snap_to_dock } else { settings.snap_to_windows };
                if allowed && surface.rect.width() >= EDGE_INSET * 2. {
                    let clamped_offset = current
                        .offset_x
                        .clamp(EDGE_INSET, (surface.rect.width() - EDGE_INSET).max(EDGE_INSET));
                    let probe = Pos2::new(surface.rect.left() + clamped_offset, surface.rect.top());
                    let target_pos = Pos2::new(
                        probe.x - window_rect.width() * 0.5,
                        probe.y - window_rect.height() * foot_y_frac.clamp(0.5, 1.0),
                    );
                    return Some(LedgeSnap {
                        surface_id: surface.id.clone(),
                        posture: current.posture,
                        target_pos,
                        probe,
                    });
                }
            }
            self.active = None;
        }

        // Otherwise, search for the best visible ledge under the character's contact line.
        let mut best: Option<(&Surface, f32)> = None;
        for surface in surfaces {
            if surface.is_self || !surface.visible || surface.fullscreen {
                continue;
            }
            if surface.is_dock && !settings.snap_to_dock {
                continue;
            }
            if !surface.is_dock && !settings.snap_to_windows {
                continue;
            }
            if surface.rect.width() < EDGE_INSET * 2. || surface.rect.height() <= 0. {
                continue;
            }
            if anchor_x < surface.rect.left() + EDGE_INSET * 0.5
                || anchor_x > surface.rect.right() - EDGE_INSET * 0.5
            {
                continue;
            }
            let tol = if surface.is_dock { DOCK_SNAP_Y } else { WINDOW_SNAP_Y };
            let dy = (contact_y - surface.rect.top()).abs();
            if dy > tol {
                continue;
            }
            // Prefer docks slightly over overlapping background windows, then higher z, then closer y.
            let score = dy - if surface.is_dock { 12. } else { 0. };
            let replace = match best {
                None => true,
                Some((prev, prev_score)) => {
                    if surface.z != prev.z && surface.is_dock == prev.is_dock {
                        surface.z > prev.z
                    } else {
                        score < prev_score
                    }
                }
            };
            if replace {
                best = Some((surface, score));
            }
        }

        let (surface, _) = best?;
        let posture = if surface.is_dock {
            LedgePosture::Lounge
        } else {
            LedgePosture::Sit
        };
        let offset_x = (anchor_x - surface.rect.left())
            .clamp(EDGE_INSET, (surface.rect.width() - EDGE_INSET).max(EDGE_INSET));
        self.active = Some(ActiveLedge {
            surface_id: surface.id.clone(),
            posture,
            offset_x,
        });
        let probe = Pos2::new(surface.rect.left() + offset_x, surface.rect.top());
        let target_pos = Pos2::new(
            probe.x - window_rect.width() * 0.5,
            probe.y - window_rect.height() * foot_y_frac.clamp(0.5, 1.0),
        );
        Some(LedgeSnap {
            surface_id: surface.id.clone(),
            posture,
            target_pos,
            probe,
        })
    }
}
