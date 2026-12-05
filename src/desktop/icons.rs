//! Line icons, drawn as strokes with round ends. The general ones are the SL UI Library's own
//! drawings (MIT); those for the character are drawn here to match them.
use eframe::egui::{self, Color32, Pos2, Rect, Stroke};
use std::sync::OnceLock;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::ui) enum Icon {
    Check,
    Chevron,
    Comment,
    Sliders,
    Close,
    Microphone,
    Send,
    Plus,
    Shirt,
    Drop,
    Pose,
    Hem,
    Music,
    Stocking,
    Hammer,
    Power,
    Dance,
    Book,
    Window,
    User,
    Palette,
    Sun,
    Moon,
    Heart,
}

enum Part {
    Path(&'static str),
    Circle(f32, f32, f32),
    Rect { x: f32, y: f32, w: f32, h: f32, r: f32 },
}
use Part::{Circle, Path};

impl Icon {
    /// The side of the drawing's square and its parts.
    fn drawing(self) -> (f32, &'static [Part]) {
        match self {
            Self::Book => (
                24.,
                &[Path(
                    "M4.5 5.5A1.5 1.5 0 0 1 6 4h4.5A2.5 2.5 0 0 1 12 5.4 2.5 2.5 0 0 1 13.5 4H18a1.5 1.5 0 0 1 1.5 1.5v12A1.5 1.5 0 0 1 18 19h-4.5A1.5 1.5 0 0 0 12 20.2 1.5 1.5 0 0 0 10.5 19H6a1.5 1.5 0 0 1-1.5-1.5ZM12 5.5v14.2",
                )],
            ),
            Self::Check => (28., &[Path("m6 14.5 5.5 5.5L22.5 8.5")]),
            Self::Chevron => (28., &[Path("m8.5 11.5 5.5 5.5 5.5-5.5")]),
            Self::Comment => (
                28.,
                &[Path(
                    "M7 5.5h14a3 3 0 0 1 3 3v9.5a3 3 0 0 1-3 3h-8.5l-5.5 3.5v-4.2a3 3 0 0 1-3-2.8V8.5a3 3 0 0 1 3-3ZM9.5 11.2h9M9.5 15.2h6",
                )],
            ),
            Self::Sliders => (
                24.,
                &[
                    Path("M4 7h2.5M11.5 7H20M4 17h9.5M18.5 17H20"),
                    Circle(9., 7., 2.5),
                    Circle(16., 17., 2.5),
                ],
            ),
            Self::Close => (24., &[Path("m7 7 10 10M17 7 7 17")]),
            Self::Microphone => (
                32.,
                &[
                    Part::Rect { x: 12., y: 4.5, w: 8., h: 14., r: 4. },
                    Path("M8.5 14.5v1.5a7.5 7.5 0 0 0 15 0v-1.5M16 23.5v4M12 27.5h8"),
                ],
            ),
            Self::Send => (24., &[Path("m4 5 16 7-16 7 3-7Zm3 7h6.5")]),
            Self::Plus => (28., &[Path("M14 5.5v17M5.5 14h17")]),
            Self::Shirt => (
                24.,
                &[Path(
                    "M9 4.5a3 3 0 0 0 6 0l4.5 2.5-1.8 3.6-2.2-1v9a1.5 1.5 0 0 1-1.5 1.5h-4a1.5 1.5 0 0 1-1.5-1.5v-9l-2.2 1L4.5 7Z",
                )],
            ),
            Self::Drop => (
                24.,
                &[Path(
                    "M12 3.5c3.4 4.1 6 7.4 6 10.6a6 6 0 0 1-12 0c0-3.2 2.6-6.5 6-10.6ZM9.6 15.2a2.6 2.6 0 0 0 2.4 1.8",
                )],
            ),
            Self::Pose => (
                24.,
                &[
                    Circle(12., 5.2, 2.2),
                    Path("M6.5 10.5c1.8-1 3.7-1.3 5.5-1.3 1.8 0 3.7.3 5.5 1.3M12 9.5v5.3M12 14.8l-3 5.5M12 14.8l3 5.5"),
                ],
            ),
            Self::Hem => (
                24.,
                &[Path(
                    "M8.5 4.5h7a1 1 0 0 1 1 .8l3 12.7a1.5 1.5 0 0 1-1.5 1.8H6a1.5 1.5 0 0 1-1.5-1.8l3-12.7a1 1 0 0 1 1-.8ZM8 7.8h8M10.8 11.2 10 17.5M13.2 11.2l.8 6.3",
                )],
            ),
            Self::Music => (
                24.,
                &[
                    Path("M9.5 17.5V6.5l9.5-2v11M9.5 10l9.5-2"),
                    Circle(7.2, 17.5, 2.3),
                    Circle(16.7, 15.5, 2.3),
                ],
            ),
            Self::Stocking => (
                24.,
                &[Path(
                    "M9 3.5h6v8.2l3.4 4.8a2.4 2.4 0 0 1-2 3.8H13a2.8 2.8 0 0 1-2.5-1.6L9 15.5V3.5ZM9 6.8h6",
                )],
            ),
            Self::Hammer => (
                24.,
                &[Path(
                    "M12.7 5.7l5.6 5.6-2.2 2.2-1.65-1.65-7.4 7.4a1.63 1.63 0 0 1-2.3-2.3l7.4-7.4-1.65-1.65Z",
                )],
            ),
            Self::Power => (24., &[Path("M12 4v7.5M7.2 6.8a7.2 7.2 0 1 0 9.6 0")]),
            Self::Dance => (
                24.,
                &[
                    Circle(13.5, 4.8, 2.),
                    Path("M12.5 8.5 10.5 13.5l3.5 2.5-1.2 4.2M10.5 13.5l-4.2 1.8M12.2 9.5l4.3-.8 2.2-2.7M10.5 13.5l-2 4.2-2.8 1.3"),
                ],
            ),
            Self::Window => (
                24.,
                &[
                    Part::Rect { x: 3.5, y: 4.5, w: 17., h: 15., r: 3. },
                    Path("M3.5 9.5h17"),
                ],
            ),
            Self::User => (
                24.,
                &[
                    Circle(12., 8., 3.5),
                    Path("M5.5 19.5a6.5 6.5 0 0 1 13 0"),
                ],
            ),
            Self::Palette => (
                24.,
                &[
                    Path("M12 3.5a8.5 8.5 0 1 0 0 17h1.2a2.2 2.2 0 0 0 1.6-3.7 1.8 1.8 0 0 1 1.3-3.1H18a2.5 2.5 0 0 0 2.5-2.5C20.5 6.9 16.7 3.5 12 3.5Z"),
                    Circle(8.2, 10.2, 1.0),
                    Circle(11.4, 7.6, 1.0),
                    Circle(15.2, 8.6, 1.0),
                ],
            ),
            Self::Sun => (
                24.,
                &[
                    Circle(12., 12., 4.0),
                    Path("M12 3.5v2M12 18.5v2M3.5 12h2M18.5 12h2M6 6l1.4 1.4M16.6 16.6 18 18M18 6l-1.4 1.4M7.4 16.6 6 18"),
                ],
            ),
            Self::Moon => (
                24.,
                &[Path("M18.5 14.5A7.2 7.2 0 0 1 9.5 5.5a7.5 7.5 0 1 0 9 9Z")],
            ),
            Self::Heart => (
                24.,
                &[Path("M12 19.5s-6.5-4.3-8.1-8.1a4.6 4.6 0 0 1 8.1-3.6 4.6 4.6 0 0 1 8.1 3.6c-1.6 3.8-8.1 8.1-8.1 8.1Z")],
            ),
        }
    }

    /// The strokes of the icon in a unit square: each a run of points, closed or not.
    fn strokes(self) -> &'static [(Vec<[f32; 2]>, bool)] {
        static CACHE: OnceLock<Vec<Vec<(Vec<[f32; 2]>, bool)>>> = OnceLock::new();
        const ALL: [Icon; 24] = [
            Icon::Check, Icon::Chevron, Icon::Comment, Icon::Sliders, Icon::Close, Icon::Microphone, Icon::Send,
            Icon::Plus, Icon::Shirt, Icon::Drop, Icon::Pose, Icon::Hem, Icon::Music, Icon::Stocking, Icon::Hammer,
            Icon::Power, Icon::Dance, Icon::Book, Icon::Window, Icon::User, Icon::Palette, Icon::Sun, Icon::Moon,
            Icon::Heart,
        ];
        let all = CACHE.get_or_init(|| {
            ALL.iter()
                .map(|icon| {
                    let (side, parts) = icon.drawing();
                    let mut strokes = Vec::new();
                    for part in parts {
                        match *part {
                            Path(data) => strokes.extend(flatten(data)),
                            Circle(x, y, r) => strokes.push((
                                (0..32).map(|i| {
                                    let a = i as f32 / 32. * std::f32::consts::TAU;
                                    [x + r * a.cos(), y + r * a.sin()]
                                }).collect(),
                                true,
                            )),
                            Part::Rect { x, y, w, h, r } => {
                                let path = format!(
                                    "M{} {}h{}a{r} {r} 0 0 1 {r} {r}v{}a{r} {r} 0 0 1 -{r} {r}h-{}a{r} {r} 0 0 1 -{r} -{r}v-{}a{r} {r} 0 0 1 {r} -{r}Z",
                                    x + r, y, w - 2. * r, h - 2. * r, w - 2. * r, h - 2. * r
                                );
                                strokes.extend(flatten(&path));
                            }
                        }
                    }
                    for (points, _) in &mut strokes {
                        for p in points {
                            *p = [p[0] / side, p[1] / side];
                        }
                    }
                    strokes
                })
                .collect()
        });
        &all[ALL.iter().position(|icon| *icon == self).unwrap_or(0)]
    }

    /// Draw the icon inside `rect`, turned by `turn` quarter turns clockwise.
    pub fn paint(self, painter: &egui::Painter, rect: Rect, color: Color32, turn: u8) {
        let side = rect.width().min(rect.height());
        let origin = rect.center() - egui::vec2(side, side) * 0.5;
        let width = (side / 12.2).clamp(1.3, 1.75);
        let stroke = Stroke::new(width, color);
        let cap_r = width * 0.5;
        for (points, closed) in self.strokes() {
            let points: Vec<Pos2> = points
                .iter()
                .map(|&[x, y]| {
                    let (x, y) = match turn % 4 {
                        1 => (1. - y, x),
                        2 => (1. - x, 1. - y),
                        3 => (y, 1. - x),
                        _ => (x, y),
                    };
                    origin + egui::vec2(x, y) * side
                })
                .collect();
            if *closed {
                painter.add(egui::Shape::closed_line(points, stroke));
            } else {
                if let Some(&first) = points.first() {
                    painter.circle_filled(first, cap_r, color);
                }
                if let Some(&last) = points.last() {
                    painter.circle_filled(last, cap_r, color);
                }
                painter.add(egui::Shape::line(points, stroke));
            }
        }
    }
}

/// The numbers after a path command.
fn numbers(text: &str) -> Vec<f32> {
    let mut out = Vec::new();
    let mut current = String::new();
    let flush = |current: &mut String, out: &mut Vec<f32>| {
        if let Ok(value) = current.parse() {
            out.push(value);
        }
        current.clear();
    };
    for c in text.chars() {
        match c {
            '-' => {
                if !current.is_empty() && !current.ends_with('e') {
                    flush(&mut current, &mut out);
                }
                current.push(c);
            }
            '.' => {
                if current.contains('.') {
                    flush(&mut current, &mut out);
                }
                current.push(c);
            }
            '0'..='9' | 'e' => current.push(c),
            _ => flush(&mut current, &mut out),
        }
    }
    flush(&mut current, &mut out);
    out
}

/// Turn the subset of SVG path data these icons use into runs of points.
fn flatten(data: &str) -> Vec<(Vec<[f32; 2]>, bool)> {
    let mut runs: Vec<(Vec<[f32; 2]>, bool)> = Vec::new();
    let mut at = [0f32; 2];
    let mut start = at;
    let mut commands: Vec<(char, String)> = Vec::new();
    for c in data.chars() {
        if c.is_ascii_alphabetic() && c != 'e' {
            commands.push((c, String::new()));
        } else if let Some(last) = commands.last_mut() {
            last.1.push(c);
        }
    }
    let line = |runs: &mut Vec<(Vec<[f32; 2]>, bool)>, to: [f32; 2]| {
        if let Some(run) = runs.last_mut() {
            run.0.push(to);
        }
    };
    for (command, text) in commands {
        let values = numbers(&text);
        let relative = command.is_ascii_lowercase();
        let base = |at: [f32; 2]| if relative { at } else { [0., 0.] };
        match command.to_ascii_lowercase() {
            'm' => {
                for (i, pair) in values.chunks_exact(2).enumerate() {
                    let origin = base(at);
                    at = [origin[0] + pair[0], origin[1] + pair[1]];
                    if i == 0 {
                        start = at;
                        runs.push((vec![at], false));
                    } else {
                        line(&mut runs, at);
                    }
                }
            }
            'l' => {
                for pair in values.chunks_exact(2) {
                    let origin = base(at);
                    at = [origin[0] + pair[0], origin[1] + pair[1]];
                    line(&mut runs, at);
                }
            }
            'h' => {
                for &x in &values {
                    at[0] = if relative { at[0] + x } else { x };
                    line(&mut runs, at);
                }
            }
            'v' => {
                for &y in &values {
                    at[1] = if relative { at[1] + y } else { y };
                    line(&mut runs, at);
                }
            }
            'c' => {
                for six in values.chunks_exact(6) {
                    let origin = base(at);
                    let p: [[f32; 2]; 3] = std::array::from_fn(|i| [origin[0] + six[2 * i], origin[1] + six[2 * i + 1]]);
                    for step in 1..=14 {
                        let t = step as f32 / 14.;
                        let u = 1. - t;
                        let mix = |k: usize| {
                            u * u * u * at[k] + 3. * u * u * t * p[0][k] + 3. * u * t * t * p[1][k] + t * t * t * p[2][k]
                        };
                        line(&mut runs, [mix(0), mix(1)]);
                    }
                    at = p[2];
                }
            }
            'a' => {
                for seven in values.chunks_exact(7) {
                    let origin = base(at);
                    let to = [origin[0] + seven[5], origin[1] + seven[6]];
                    for point in arc(at, to, seven[0], seven[1], seven[3] != 0., seven[4] != 0.) {
                        line(&mut runs, point);
                    }
                    at = to;
                }
            }
            'z' => {
                if let Some(run) = runs.last_mut() {
                    run.1 = true;
                }
                at = start;
                // Anything drawn after closing starts a new run from the same place.
                runs.push((vec![at], false));
            }
            _ => {}
        }
    }
    for (pts, closed) in &mut runs {
        let mut clean: Vec<[f32; 2]> = Vec::with_capacity(pts.len());
        for &p in pts.iter() {
            let dup = clean.last().is_some_and(|q| {
                let (dx, dy) = (p[0] - q[0], p[1] - q[1]);
                dx * dx + dy * dy < 1e-6
            });
            if !dup {
                clean.push(p);
            }
        }
        if *closed && clean.len() > 2 {
            let (a, b) = (clean[0], *clean.last().unwrap());
            let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
            if dx * dx + dy * dy < 1e-6 {
                clean.pop();
            }
        }
        *pts = clean;
    }
    runs.retain(|run| run.0.len() > 1);
    runs
}

/// Points along an elliptical arc without rotation, from the SVG end-point form.
fn arc(from: [f32; 2], to: [f32; 2], mut rx: f32, mut ry: f32, large: bool, sweep: bool) -> Vec<[f32; 2]> {
    let (hx, hy) = ((from[0] - to[0]) / 2., (from[1] - to[1]) / 2.);
    if rx.abs() < 1e-6 || ry.abs() < 1e-6 || (hx == 0. && hy == 0.) {
        return vec![to];
    }
    rx = rx.abs();
    ry = ry.abs();
    let scale = (hx * hx) / (rx * rx) + (hy * hy) / (ry * ry);
    if scale > 1. {
        rx *= scale.sqrt();
        ry *= scale.sqrt();
    }
    let numerator = (rx * rx * ry * ry - rx * rx * hy * hy - ry * ry * hx * hx).max(0.);
    let denominator = rx * rx * hy * hy + ry * ry * hx * hx;
    let mut factor = (numerator / denominator.max(1e-12)).sqrt();
    if large == sweep {
        factor = -factor;
    }
    let (cx1, cy1) = (factor * rx * hy / ry, -factor * ry * hx / rx);
    let (cx, cy) = (cx1 + (from[0] + to[0]) / 2., cy1 + (from[1] + to[1]) / 2.);
    let angle = |x: f32, y: f32| y.atan2(x);
    let first = angle((hx - cx1) / rx, (hy - cy1) / ry);
    let mut delta = angle((-hx - cx1) / rx, (-hy - cy1) / ry) - first;
    if sweep && delta < 0. {
        delta += std::f32::consts::TAU;
    } else if !sweep && delta > 0. {
        delta -= std::f32::consts::TAU;
    }
    let steps = ((delta.abs() / 0.2).ceil() as usize).max(2);
    (1..=steps)
        .map(|i| {
            let a = first + delta * i as f32 / steps as f32;
            [cx + rx * a.cos(), cy + ry * a.sin()]
        })
        .collect()
}
