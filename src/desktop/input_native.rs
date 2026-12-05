use eframe::egui::{self, Rect};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[derive(Default)]
pub(super) struct Native {
    backend: Option<Backend>,
    #[cfg(target_os = "linux")]
    region: super::input_mask::RegionCache,
    #[cfg(target_os = "linux")]
    alt_code: u8,
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    ignoring: bool,
}
enum Backend {
    #[cfg(target_os = "linux")]
    X11(x11rb::rust_connection::RustConnection, u32),
    #[cfg(target_os = "linux")]
    Wayland(linux::Wayland),
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    Cursor,
}
impl Native {
    pub fn enabled(&self) -> bool {
        self.backend.is_some()
    }
    pub fn open(&mut self, cc: &eframe::CreationContext<'_>) -> Result<(), String> {
        let raw = cc.window_handle().map_err(|e| e.to_string())?.as_raw();
        let backend = match raw {
            #[cfg(target_os = "linux")]
            RawWindowHandle::Xlib(handle) => {
                use raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
                use x11rb::protocol::shape::ConnectionExt;
                let RawDisplayHandle::Xlib(d) =
                    cc.display_handle().map_err(|e| e.to_string())?.as_raw()
                else {
                    return Err("Нет дисплея X11".into());
                };
                let d = d.display.ok_or("Нет соединения X11")?;
                let lib = x11_dl::xlib::Xlib::open().map_err(|e| e.to_string())?;
                self.alt_code = unsafe {
                    (lib.XKeysymToKeycode)(d.as_ptr().cast(), x11_dl::keysym::XK_Alt_R.into())
                };
                // Borrow the live display only to discover its name. The shape connection owns its socket.
                let name =
                    unsafe { std::ffi::CStr::from_ptr((lib.XDisplayString)(d.as_ptr().cast())) }
                        .to_str()
                        .map_err(|e| e.to_string())?;
                let (c, _) = x11rb::connect(Some(name)).map_err(|e| e.to_string())?;
                let v = c
                    .shape_query_version()
                    .map_err(|e| e.to_string())?
                    .reply()
                    .map_err(|e| e.to_string())?;
                if (v.major_version, v.minor_version) < (1, 1) {
                    return Err("Требуется X Shape 1.1".into());
                }
                Backend::X11(c, handle.window as u32)
            }
            #[cfg(target_os = "linux")]
            RawWindowHandle::Wayland(h) => Backend::Wayland(linux::Wayland::open(cc, h)?),
            #[cfg(target_os = "windows")]
            RawWindowHandle::Win32(_) => Backend::Cursor,
            #[cfg(target_os = "macos")]
            RawWindowHandle::AppKit(_) => Backend::Cursor,
            _ => return Err("Система окна не поддерживает сквозной ввод".into()),
        };
        self.backend = Some(backend);
        Ok(())
    }

    pub fn global_ptt(&self, ctx: &egui::Context) -> bool {
        #[cfg(target_os = "linux")]
        if let Some(Backend::X11(connection, _)) = &self.backend {
            use x11rb::protocol::xproto::ConnectionExt;
            ctx.request_repaint_after(std::time::Duration::from_millis(35));
            let code = self.alt_code;
            return code != 0 && connection.query_keymap().ok().and_then(|cookie| cookie.reply().ok())
                .is_some_and(|keys| keys.keys[usize::from(code / 8)] & (1 << (code % 8)) != 0);
        }
        #[cfg(target_os = "windows")]
        {
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_RMENU};
            ctx.request_repaint_after(std::time::Duration::from_millis(35));
            return (unsafe { GetAsyncKeyState(i32::from(VK_RMENU)) }) < 0;
        }
        #[cfg(target_os = "macos")]
        {
            #[link(name = "CoreGraphics", kind = "framework")]
            extern "C" {
                fn CGEventSourceKeyState(state_id: i32, key: u16) -> bool;
            }
            ctx.request_repaint_after(std::time::Duration::from_millis(35));
            return unsafe { CGEventSourceKeyState(1, 0x3d) };
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        false
    }

    /// Global pointer position mapped into local window logical coordinates (unclamped across all
    /// monitors) plus physical LMB button state when supported by the OS backend.
    pub fn global_cursor(
        &self,
        _frame: &eframe::Frame,
        screen: Rect,
        physical: f32,
        _logical: f32,
    ) -> Option<(egui::Pos2, Option<bool>)> {
        #[cfg(target_os = "linux")]
        if let Some(Backend::X11(c, window)) = &self.backend {
            use x11rb::connection::Connection;
            use x11rb::protocol::xproto::{ConnectionExt, KeyButMask};
            let root = c.setup().roots.first()?.root;
            let qp = c.query_pointer(root).ok()?.reply().ok()?;
            let tr = c
                .translate_coordinates(root, *window, qp.root_x, qp.root_y)
                .ok()?
                .reply()
                .ok()?;
            let pos = screen.min + egui::vec2(tr.dst_x as f32, tr.dst_y as f32) / physical;
            let lmb = qp.mask.contains(KeyButMask::BUTTON1);
            return Some((pos, Some(lmb)));
        }
        #[cfg(target_os = "windows")]
        {
            use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
            let raw = _frame.window_handle().ok()?.as_raw();
            let (x, y) = cursor(raw)?;
            let pos = screen.min + egui::vec2(x, y) / physical;
            let lmb = (unsafe { GetAsyncKeyState(i32::from(VK_LBUTTON)) }) < 0;
            return Some((pos, Some(lmb)));
        }
        #[cfg(target_os = "macos")]
        {
            let raw = _frame.window_handle().ok()?.as_raw();
            let (x, y) = cursor(raw)?;
            let pos = screen.min + egui::vec2(x, y) / _logical;
            return Some((pos, None));
        }
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        None
    }

    /// Global pointer position in virtual-desktop (root) logical coordinates, independent of the
    /// window's current position so 1:1 OS window drags across multiple monitors never feedback-loop.
    pub fn global_cursor_root(&self, physical: f32) -> Option<egui::Pos2> {
        #[cfg(target_os = "linux")]
        if let Some(Backend::X11(c, _window)) = &self.backend {
            use x11rb::connection::Connection;
            use x11rb::protocol::xproto::ConnectionExt;
            let root = c.setup().roots.first()?.root;
            let qp = c.query_pointer(root).ok()?.reply().ok()?;
            return Some(egui::pos2(qp.root_x as f32 / physical, qp.root_y as f32 / physical));
        }
        #[cfg(target_os = "windows")]
        {
            use windows_sys::Win32::{Foundation::POINT, UI::WindowsAndMessaging::GetCursorPos};
            let mut p = POINT { x: 0, y: 0 };
            if unsafe { GetCursorPos(&mut p) } != 0 {
                return Some(egui::pos2(p.x as f32 / physical, p.y as f32 / physical));
            }
            return None;
        }
        #[cfg(not(target_os = "windows"))]
        None
    }

    pub fn is_wayland(&self) -> bool {
        #[cfg(target_os = "linux")]
        {
            matches!(self.backend, Some(Backend::Wayland(_)))
        }
        #[cfg(not(target_os = "linux"))]
        {
            false
        }
    }
    pub fn update(
        &mut self,
        ctx: &egui::Context,
        _frame: &eframe::Frame,
        body: &std::sync::Arc<[Rect]>,
        ui: &[Rect],
        drag: bool,
    ) -> Result<(), String> {
        let Some(backend) = &mut self.backend else {
            return Ok(());
        };
        let screen = ctx.screen_rect();
        let physical = ctx.pixels_per_point();
        #[cfg(any(target_os = "linux", target_os = "macos"))]
        let logical = physical / ctx.native_pixels_per_point().unwrap_or(1.);
        match backend {
            #[cfg(target_os = "linux")]
            Backend::X11(c, window) => {
                use x11rb::connection::Connection;
                use x11rb::protocol::{
                    shape::{ConnectionExt, SK, SO},
                    xproto::{ClipOrdering, Rectangle},
                };
                let result = (|| -> Result<(), String> {
                    if let Some(x11rb::protocol::Event::Error(e)) =
                        c.poll_for_event().map_err(|e| e.to_string())?
                    {
                        return Err(format!("X Shape: {:?}", e.error_kind));
                    }
                    let Some(rects) = self.region.changed(screen, body, ui, drag, physical) else {
                        return Ok(());
                    };
                    let rects = rects
                        .iter()
                        .map(|&[x, y, w, h]| {
                            Ok(Rectangle {
                                x: i16::try_from(x).map_err(|_| "Слишком широкое окно")?,
                                y: i16::try_from(y).map_err(|_| "Слишком высокое окно")?,
                                width: u16::try_from(w).map_err(|_| "Слишком широкая область")?,
                                height: u16::try_from(h).map_err(|_| "Слишком высокая область")?,
                            })
                        })
                        .collect::<Result<Vec<_>, String>>()?;
                    // Dropping the void cookie routes asynchronous errors into our private queue.
                    drop(
                        c.shape_rectangles(
                            SO::SET,
                            SK::INPUT,
                            ClipOrdering::UNSORTED,
                            *window,
                            0,
                            0,
                            &rects,
                        )
                        .map_err(|e| e.to_string())?,
                    );
                    ctx.request_repaint_after(std::time::Duration::from_millis(30));
                    c.flush().map_err(|e| e.to_string())
                })();
                if let Err(e) = result {
                    let _ = c
                        .shape_mask(SO::SET, SK::INPUT, *window, 0, 0, 0u32)
                        .map(|r| r.check());
                    return Err(e);
                }
            }
            #[cfg(target_os = "linux")]
            Backend::Wayland(w) => {
                if let Some(rects) = self.region.changed(screen, body, ui, drag, logical) {
                    w.set(rects)?;
                }
            }
            #[cfg(any(target_os = "windows", target_os = "macos"))]
            Backend::Cursor => {
                // A transparent native window no longer receives mouse motion. Sample its local
                // cursor position to restore hit testing on re-entry, even when occluded.
                let raw = _frame.window_handle().map_err(|e| e.to_string())?.as_raw();
                #[cfg(target_os = "windows")]
                let local = cursor(raw).map(|(x, y)| screen.min + egui::vec2(x, y) / physical);
                #[cfg(target_os = "macos")]
                let local = cursor(raw).map(|(x, y)| screen.min + egui::vec2(x, y) / logical);
                let ignore =
                    !drag && local.is_some_and(|p| !body.iter().chain(ui).any(|r| r.contains(p)));
                if ignore {
                    ctx.request_repaint_after(std::time::Duration::from_millis(20));
                }
                if self.ignoring != ignore {
                    ctx.send_viewport_cmd(egui::ViewportCommand::MousePassthrough(ignore));
                    self.ignoring = ignore;
                }
            }
        }
        Ok(())
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use raw_window_handle::{HasDisplayHandle, RawDisplayHandle, WaylandWindowHandle};
    use wayland_client::{
        backend::{Backend, ObjectId},
        globals::{registry_queue_init, GlobalListContents},
        protocol::{
            wl_compositor::WlCompositor, wl_region::WlRegion, wl_registry, wl_surface::WlSurface,
        },
        Connection, Dispatch, EventQueue, Proxy, QueueHandle,
    };
    struct State;
    impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for State {
        fn event(
            _: &mut Self,
            _: &wl_registry::WlRegistry,
            _: wl_registry::Event,
            _: &GlobalListContents,
            _: &Connection,
            _: &QueueHandle<Self>,
        ) {
        }
    }
    wayland_client::delegate_noop!(State: ignore WlCompositor);
    wayland_client::delegate_noop!(State: ignore WlRegion);
    pub(super) struct Wayland {
        surface: WlSurface,
        compositor: WlCompositor,
        queue: EventQueue<State>,
        _conn: Connection,
    }
    impl Wayland {
        pub fn open(
            cc: &eframe::CreationContext<'_>,
            h: WaylandWindowHandle,
        ) -> Result<Self, String> {
            let RawDisplayHandle::Wayland(d) =
                cc.display_handle().map_err(|e| e.to_string())?.as_raw()
            else {
                return Err("Нет дисплея Wayland".into());
            };
            // eframe owns both handles through on_exit. This guest backend never disconnects
            // the display, destroys the surface, or dispatches the host's event queue.
            let backend = unsafe { Backend::from_foreign_display(d.display.as_ptr().cast()) };
            let conn = Connection::from_backend(backend);
            let id =
                unsafe { ObjectId::from_ptr(WlSurface::interface(), h.surface.as_ptr().cast()) }
                    .map_err(|e| e.to_string())?;
            let surface = WlSurface::from_id(&conn, id).map_err(|e| e.to_string())?;
            let (globals, queue) =
                registry_queue_init::<State>(&conn).map_err(|e| e.to_string())?;
            let compositor = globals
                .bind(&queue.handle(), 1..=1, ())
                .map_err(|e| e.to_string())?;
            Ok(Self {
                surface,
                compositor,
                queue,
                _conn: conn,
            })
        }
        pub fn set(&mut self, rects: &[[i32; 4]]) -> Result<(), String> {
            self.queue
                .dispatch_pending(&mut State)
                .map_err(|e| e.to_string())?;
            let region = self.compositor.create_region(&self.queue.handle(), ());
            for &[x, y, w, h] in rects {
                region.add(x, y, w, h);
            }
            self.surface.set_input_region(Some(&region));
            region.destroy();
            // Eframe commits the new input region with the matching visual buffer.
            Ok(())
        }
    }
    impl Drop for Wayland {
        fn drop(&mut self) {
            self.surface.set_input_region(None);
        }
    }
}

#[cfg(target_os = "windows")]
fn cursor(raw: RawWindowHandle) -> Option<(f32, f32)> {
    use windows_sys::Win32::{
        Foundation::POINT, Graphics::Gdi::ScreenToClient, UI::WindowsAndMessaging::GetCursorPos,
    };
    let RawWindowHandle::Win32(h) = raw else {
        return None;
    };
    let mut p = POINT { x: 0, y: 0 };
    // Called on the owning UI thread in the window's DPI context.
    unsafe {
        (GetCursorPos(&mut p) != 0 && ScreenToClient(h.hwnd.get() as _, &mut p) != 0)
            .then_some((p.x as f32, p.y as f32))
    }
}
#[cfg(target_os = "macos")]
fn cursor(raw: RawWindowHandle) -> Option<(f32, f32)> {
    let RawWindowHandle::AppKit(h) = raw else {
        return None;
    };
    // Valid only during this frame, on the AppKit main thread.
    let view = unsafe { h.ns_view.cast::<objc2_app_kit::NSView>().as_ref() };
    let p = view.convertPoint_fromView(view.window()?.mouseLocationOutsideOfEventStream(), None);
    let b = view.bounds();
    let y = p.y - b.origin.y;
    Some((
        (p.x - b.origin.x) as f32,
        (if view.isFlipped() {
            y
        } else {
            b.size.height - y
        }) as f32,
    ))
}
