use crate::profile::WindowMode;
use eframe::egui::{self, Pos2, Rect};
use serde_json::{json, Value};
use std::{
    io::{BufRead, BufReader, Read, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    sync::{Arc, Mutex, Weak},
    time::{Duration, Instant},
};

#[derive(Default)]
struct State {
    mode: WindowMode,
    shape: Value,
    placement: Value,
    pressed: bool,
    pressed_at: Option<Instant>,
    release_tap: Option<bool>,
    focus_input: bool,
    ptt_enabled: bool,
    lower: f32,
    received: Option<Instant>,
    menu: Option<[f32; 2]>,
    wheel: i32,
    surfaces: Vec<super::ledge::Surface>,
    seat_target: Option<String>,
    seat_probe: Option<[f32; 2]>,
    pending_move: Option<[f32; 2]>,
    pointer: Option<[f32; 2]>,
    follow_cursor: bool,
    move_supported: bool,
}

pub(super) struct Bridge(Arc<Mutex<State>>);

/// On by default in ShojiWM; `OPENANIMATES_SHOJI_INPUT` set to 1 or 0 decides otherwise.
pub fn enabled() -> bool {
    match std::env::var("OPENANIMATES_SHOJI_INPUT").as_deref() {
        Ok("1") => true,
        Ok(_) => false,
        Err(_) => std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default()
            .split(':').any(|name| name.eq_ignore_ascii_case("ShojiWM")),
    }
}

impl Bridge {
    pub fn start(ctx: &egui::Context) -> Option<Self> {
        if !enabled() {
            return None;
        }
        let display = std::env::var("WAYLAND_DISPLAY").ok()?;
        if display.is_empty() || display.contains('/') {
            return None;
        }
        let runtime = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?);
        let path = runtime.join(format!("shojiwm-{display}.sock"));
        let state = Arc::new(Mutex::new(State {
            move_supported: true,
            ..State::default()
        }));
        let weak = Arc::downgrade(&state);
        let ctx = ctx.clone();
        std::thread::Builder::new().name("shoji-input".into()).spawn(move || {
            while weak.strong_count() > 0 {
                let _ = poll(&path, &weak, &ctx);
                if let Some(state) = weak.upgrade() {
                    let mut state = state.lock().unwrap();
                    state.pressed = false;
                    state.pressed_at = None;
                    state.release_tap = Some(false);
                    state.received = None;
                    ctx.request_repaint();
                }
                std::thread::sleep(Duration::from_millis(700));
            }
        }).ok()?;
        Some(Self(state))
    }

    pub fn update(
        &self,
        mode: WindowMode,
        ptt_enabled: bool,
        lower: f32,
        solid_input: bool,
        follow_cursor: bool,
        screen: Rect,
        body: &[Rect],
    ) {
        let mut state = self.0.lock().unwrap();
        state.mode = mode;
        state.ptt_enabled = ptt_enabled;
        state.lower = lower.clamp(0., 1.);
        state.follow_cursor = follow_cursor;
        let width = screen.width().round() as usize;
        let height = screen.height().round() as usize;
        if !(1..=8192).contains(&width) || !(1..=8192).contains(&height) || (!solid_input && body.is_empty()) {
            return;
        }
        let band = 16;
        let mut spans = if solid_input {
            vec![[0i32, width as i32]; height.div_ceil(band)]
        } else {
            let mut s = vec![[width as i32, -1]; height.div_ceil(band)];
            for rect in body.iter().map(|r| r.intersect(screen)).filter(|r| r.is_positive()) {
                let first = ((rect.top() - screen.top()) as usize / band).min(s.len() - 1);
                let last = (((rect.bottom() - screen.top()).ceil() as usize).saturating_sub(1) / band).min(s.len() - 1);
                for span in &mut s[first..=last] {
                    span[0] = span[0].min((rect.left() - screen.left()).floor() as i32);
                    span[1] = span[1].max((rect.right() - screen.left()).ceil() as i32);
                }
            }
            s
        };
        let _ = &mut spans;
        let spans = json!(spans.into_iter().flatten().collect::<Vec<_>>());
        if state.shape["spans"] != spans || state.shape["width"] != width || state.shape["height"] != height {
            let previous = state.shape["revision"].as_u64().unwrap_or_else(|| {
                std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)
                    .unwrap_or_default().as_millis() as u64
            });
            state.shape = json!({
                "revision": (previous + 1) & 0x7fff_ffff,
                "width": width, "height": height, "band": band, "spans": spans
            });
        }
    }

    pub fn input(&self, screen: Rect) -> (Option<Pos2>, i32, bool, bool, Option<bool>) {
        let mut state = self.0.lock().unwrap();
        let ready = state.received.is_some_and(|at| at.elapsed() < Duration::from_secs(1))
            && state.placement["available"] == true;
        let position = state.menu.take().and_then(|[x, y]| {
            let window = &state.placement["window"];
            let width = window["width"].as_f64()? as f32;
            let height = window["height"].as_f64()? as f32;
            if width <= 0. || height <= 0. {
                return None;
            }
            Some(screen.min + egui::vec2(
                (x - window["x"].as_f64()? as f32) * screen.width() / width,
                (y - window["y"].as_f64()? as f32) * screen.height() / height,
            ))
        });
        let wheel = std::mem::take(&mut state.wheel);
        let release = state.release_tap.take();
        (position, wheel, ready && state.ptt_enabled && state.pressed, ready, release)
    }

    pub fn focus_input(&self) {
        self.0.lock().unwrap().focus_input = true;
    }

    pub fn surfaces(&self) -> Vec<super::ledge::Surface> {
        let state = self.0.lock().unwrap();
        if !state.received.is_some_and(|at| at.elapsed() < Duration::from_secs(1)) {
            return Vec::new();
        }
        state.surfaces.clone()
    }

    pub fn set_seat(&self, target: Option<String>, probe: Option<Pos2>) {
        let mut state = self.0.lock().unwrap();
        state.seat_target = target;
        state.seat_probe = probe.map(|p| [p.x, p.y]);
    }

    pub fn request_move(&self, pos: Pos2) {
        self.0.lock().unwrap().pending_move = Some([pos.x, pos.y]);
    }

    /// Global compositor pointer mapped into local window logical coordinates (unclamped across all monitors).
    pub fn global_pointer(&self, screen: Rect) -> Option<Pos2> {
        let state = self.0.lock().unwrap();
        if !state.received.is_some_and(|at| at.elapsed() < Duration::from_secs(1)) {
            return None;
        }
        let [px, py] = state.pointer?;
        let window = &state.placement["window"];
        let width = window["width"].as_f64()? as f32;
        let height = window["height"].as_f64()? as f32;
        if width <= 0. || height <= 0. {
            return None;
        }
        let wx = window["x"].as_f64()? as f32;
        let wy = window["y"].as_f64()? as f32;
        Some(screen.min + egui::vec2(
            (px - wx) * screen.width() / width,
            (py - wy) * screen.height() / height,
        ))
    }

    /// Global compositor pointer in compositor logical coordinates.
    pub fn global_pointer_raw(&self) -> Option<Pos2> {
        let state = self.0.lock().unwrap();
        if !state.received.is_some_and(|at| at.elapsed() < Duration::from_secs(1)) {
            return None;
        }
        let [px, py] = state.pointer?;
        Some(Pos2::new(px, py))
    }

    /// Whether the compositor accepted `animates.move`.
    pub fn can_move(&self) -> bool {
        let state = self.0.lock().unwrap();
        state.move_supported
            && state.received.is_some_and(|at| at.elapsed() < Duration::from_secs(1))
            && state.placement["available"] == true
    }

    /// Whether the window currently spans a full monitor output.
    pub fn is_full_output(&self) -> bool {
        let state = self.0.lock().unwrap();
        let window = &state.placement["window"];
        state.placement["outputs"].as_array().is_some_and(|outputs| {
            outputs.iter().any(|output| {
                ["width", "height"].iter().all(|side| {
                    window[side]
                        .as_f64()
                        .zip(output[side].as_f64())
                        .is_some_and(|(a, b)| (a - b).abs() <= 4.)
                })
            })
        })
    }

    /// Logical size of the monitor output currently holding the window (or the first output).
    pub fn output_size(&self) -> Option<egui::Vec2> {
        let state = self.0.lock().unwrap();
        if !state.received.is_some_and(|at| at.elapsed() < Duration::from_secs(2))
            || state.placement["available"] != true
        {
            return None;
        }
        let outputs = state.placement["outputs"].as_array()?;
        let win = &state.placement["window"];
        let cx = win["x"].as_f64().unwrap_or(0.) + win["width"].as_f64().unwrap_or(0.) * 0.5;
        let cy = win["y"].as_f64().unwrap_or(0.) + win["height"].as_f64().unwrap_or(0.) * 0.5;
        let mut fallback = None;
        for out in outputs {
            let (Some(x), Some(y), Some(w), Some(h)) = (
                out["x"].as_f64(),
                out["y"].as_f64(),
                out["width"].as_f64(),
                out["height"].as_f64(),
            ) else {
                continue;
            };
            if w <= 0. || h <= 0. {
                continue;
            }
            let size = egui::vec2(w as f32, h as f32);
            if fallback.is_none() {
                fallback = Some(size);
            }
            if cx >= x && cx < x + w && cy >= y && cy < y + h {
                return Some(size);
            }
        }
        fallback
    }

    pub fn window_rect(&self) -> Option<Rect> {
        let state = self.0.lock().unwrap();
        if !state.received.is_some_and(|at| at.elapsed() < Duration::from_secs(1))
            || state.placement["available"] != true
        {
            return None;
        }
        let rect = &state.placement["window"];
        let (x, y) = (rect["x"].as_f64()? as f32, rect["y"].as_f64()? as f32);
        let (w, h) = (rect["width"].as_f64()? as f32, rect["height"].as_f64()? as f32);
        (w > 0. && h > 0.).then(|| Rect::from_min_size(Pos2::new(x, y), egui::vec2(w, h)))
    }

    pub fn geometry(&self) -> Option<Value> {
        let state = self.0.lock().unwrap();
        if !state.received.is_some_and(|at| at.elapsed() < Duration::from_secs(1))
            || state.placement["available"] != true
        {
            return None;
        }
        let rect = &state.placement["window"];
        let (x, y) = (rect["x"].as_f64()?, rect["y"].as_f64()?);
        let (width, height) = (rect["width"].as_f64()?, rect["height"].as_f64()?);
        if width <= 0. || height <= 0. {
            return None;
        }
        Some(json!({"x":x,"y":y,"width":width,"height":height,
            "workspace_visible":state.placement["workspace_visible"] == true,
            "minimized":state.placement["minimized"] == true}))
    }
}

fn poll(path: &std::path::Path, state: &Weak<Mutex<State>>, ctx: &egui::Context) -> Result<(), std::io::Error> {
    let mut stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(Duration::from_millis(500)))?;
    stream.set_write_timeout(Some(Duration::from_millis(500)))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut sequence = 0;
    let mut acknowledged = None;
    let mut initialized = false;
    // Always announce floating transparent mode so ShojiWM does not lock the window to a single
    // full output; bridge.request_move can then drag the character freely across all monitors.
    let mut mateengine_supported = true;
    loop {
        let Some(shared) = state.upgrade() else { return Ok(()) };
        let mut parameters = {
            let state = shared.lock().unwrap();
            let key = if state.ptt_enabled { "Alt_R" } else { "Super+Ctrl+Alt+Shift+F30" };
            let mode = match state.mode {
                WindowMode::Transparent => "enlarged",
                WindowMode::Framed => "transparent",
            };
            let mut params = json!({"enabled":true,"key":key,"after":sequence,"mode":mode,"lower":state.lower});
            if let Some(target) = &state.seat_target {
                params["seat"] = json!(target);
            }
            if let Some([px, py]) = state.seat_probe {
                params["probe"] = json!({"x": px, "y": py});
            }
            params
        };
        {
            let state = shared.lock().unwrap();
            if !state.shape.is_null() && state.shape["revision"].as_i64() != acknowledged {
                parameters["shape"] = state.shape.clone();
            }
        }
        if std::mem::take(&mut shared.lock().unwrap().focus_input) {
            serde_json::to_writer(&mut stream, &json!({"id":2,"method":"animates.focus","params":{"surface":"input"}}))?;
            stream.write_all(b"\n")?;
        }
        if let Some([mx, my]) = shared.lock().unwrap().pending_move.take() {
            serde_json::to_writer(&mut stream, &json!({"id":3,"method":"animates.move","params":{"x":mx.round(),"y":my.round()}}))?;
            stream.write_all(b"\n")?;
        }
        let request = json!({"id":1,"method":"animates.input","params":parameters});
        serde_json::to_writer(&mut stream, &request)?;
        stream.write_all(b"\n")?;
        if mateengine_supported {
            serde_json::to_writer(&mut stream, &json!({"id":4,"method":"mateengine.state","params":{}}))?;
            stream.write_all(b"\n")?;
        }
        let mut result = None;
        let mut mate_pointer: Option<[f32; 2]> = None;
        let mut mate_seen = !mateengine_supported;
        for _ in 0..32 {
            let mut line = String::new();
            let size = reader.by_ref().take(65_537).read_line(&mut line)?;
            if size == 0 || size > 65_536 {
                break;
            }
            if let Ok(value) = serde_json::from_str::<Value>(&line) {
                if value["id"] == 1 {
                    result = value.get("result").cloned();
                } else if value["id"] == 3 {
                    if value.get("error").is_some() {
                        shared.lock().unwrap().move_supported = false;
                    }
                } else if value["id"] == 4 {
                    mate_seen = true;
                    if value.get("error").is_some() {
                        mateengine_supported = false;
                    } else if let Some(ptr) = value.get("result").and_then(|r| r.get("pointer")) {
                        if let (Some(x), Some(y)) = (ptr["x"].as_f64(), ptr["y"].as_f64()) {
                            if x.is_finite() && y.is_finite() {
                                mate_pointer = Some([x as f32, y as f32]);
                            }
                        }
                    }
                }
                if result.is_some() && mate_seen {
                    break;
                }
            }
        }
        let result = result.ok_or_else(|| std::io::Error::other("Нет ответа ShojiWM"))?;
        let mut pointer_moved = false;
        {
            let mut state = shared.lock().unwrap();
            let pressed = result["pttDown"] == true;
            let placement = result["scene"].clone();
            let mut changed = state.pressed != pressed || state.received.is_none()
                || state.placement["available"] != placement["available"];
            if mate_pointer.is_some() {
                pointer_moved = match (state.pointer, mate_pointer) {
                    (Some([ox, oy]), Some([nx, ny])) => (ox - nx).abs() > 0.5 || (oy - ny).abs() > 0.5,
                    (None, Some(_)) => true,
                    _ => false,
                };
                state.pointer = mate_pointer;
                if pointer_moved && state.follow_cursor {
                    changed = true;
                }
            }
            if pressed && !state.pressed {
                state.pressed_at = Some(Instant::now());
            } else if !pressed && state.pressed {
                let start = state.pressed_at.take();
                state.release_tap = Some(state.ptt_enabled && start.is_some_and(|at| at.elapsed() < super::ALT_HOLD));
            }
            state.pressed = pressed;
            state.placement = placement;
            state.surfaces = parse_surfaces(
                result.get("surfaces")
                    .or_else(|| state.placement.get("surfaces")),
            );
            state.received = Some(Instant::now());
            if let Some(events) = initialized.then(|| result["events"].as_array()).flatten() {
                for event in events.iter().take(64) {
                    match event["type"].as_str() {
                        Some("menu") => {
                            state.menu = event["x"].as_f64().zip(event["y"].as_f64())
                                .map(|(x, y)| [x as f32, y as f32]);
                            changed |= state.menu.is_some();
                        }
                        Some("wheel") => {
                            state.wheel += event["delta"].as_i64().unwrap_or(0).clamp(-4, 4) as i32;
                            changed = true;
                        }
                        _ => {}
                    }
                }
            }
            if changed {
                ctx.request_repaint();
            }
        }
        sequence = result["sequence"].as_u64().unwrap_or(0);
        acknowledged = result["shape"].as_i64();
        initialized = true;
        drop(shared);
        std::thread::sleep(Duration::from_millis(if pointer_moved { 16 } else { 30 }));
    }
}

fn parse_surfaces(value: Option<&Value>) -> Vec<super::ledge::Surface> {
    let Some(items) = value.and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items.iter().take(64) {
        let Some(id) = item["id"].as_str() else { continue };
        let rect_val = item.get("visualRect").filter(|v| v.is_object()).unwrap_or(&item["rect"]);
        let (Some(x), Some(y), Some(w), Some(h)) = (
            rect_val["x"].as_f64(),
            rect_val["y"].as_f64(),
            rect_val["width"].as_f64(),
            rect_val["height"].as_f64(),
        ) else {
            continue;
        };
        if !x.is_finite() || !y.is_finite() || !w.is_finite() || !h.is_finite() || w <= 0. || h <= 0. {
            continue;
        }
        out.push(super::ledge::Surface {
            id: id.to_owned(),
            rect: Rect::from_min_size(Pos2::new(x as f32, y as f32), egui::vec2(w as f32, h as f32)),
            z: item["z"].as_i64().unwrap_or(0),
            is_self: item["self"] == true,
            is_dock: item["dock"] == true,
            visible: item["visible"].as_bool().unwrap_or(true),
            fullscreen: item["fullscreen"] == true,
        });
    }
    out
}
