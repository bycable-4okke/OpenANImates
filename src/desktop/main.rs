#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

#[cfg(target_os = "macos")]
#[used]
#[link_section = "__TEXT,__info_plist"]
static APP_INFO: [u8; include_bytes!("Info.plist").len()] = *include_bytes!("Info.plist");

fn main() -> eframe::Result {
    #[cfg(target_os = "linux")]
    let app_id = if openanimates::ui::shoji_input_enabled() { "AnimatesDesktop" } else { "OpenANImates" };
    #[cfg(not(target_os = "linux"))]
    let app_id = "OpenANImates";
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_app_id(app_id)
            .with_window_type(eframe::egui::X11WindowType::Utility)
            .with_inner_size([440., 610.])
            .with_min_inner_size([260., 300.])
            .with_title("OpenANImates")
            .with_decorations(false)
            .with_transparent(true)
            .with_always_on_top(),
        depth_buffer: 24,
        #[cfg(target_os="linux")]
        event_loop_builder: Some(Box::new(|builder|{
            use winit::platform::{wayland::EventLoopBuilderExtWayland,x11::EventLoopBuilderExtX11};
            let requested=std::env::var("OPENANIMATES_WINDOW_BACKEND").unwrap_or_default();
            let shoji=std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default()
                .split(':').any(|name|name.eq_ignore_ascii_case("ShojiWM"));
            if requested=="wayland" || (requested.is_empty() && (shoji || openanimates::ui::shoji_input_enabled()) && std::env::var_os("WAYLAND_DISPLAY").is_some()){
                builder.with_wayland();
            }else if requested=="x11" || (requested.is_empty() && std::env::var_os("DISPLAY").is_some()){
                builder.with_x11();
            }
        })),
        ..Default::default()
    };
    openanimates::ui::launch(options)
}
