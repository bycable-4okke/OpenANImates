#[path = "articulation.rs"]
mod articulation;
#[cfg(all(feature="desktop",not(target_os="android")))]
mod live;
#[cfg(all(feature="desktop",not(target_os="android")))]
pub use live::probe_openani;
#[cfg(feature = "desktop")]
#[path = "audio.rs"]
mod audio;
#[path = "bench.rs"]
mod bench;
#[path = "backdrop.rs"]
mod backdrop;
#[path = "ledge.rs"]
mod ledge;
pub use articulation::{inspect_speech, SpeechPose, SpeechTrack};
#[path = "dance.rs"]
mod dance;
#[path = "frame.rs"]
mod frame;
#[path = "input_mask.rs"]
mod input_mask;
pub use input_mask::inspect_input_mask;
#[path = "ik.rs"]
mod ik;
#[cfg(feature = "desktop")]
#[path = "input_native.rs"]
mod input_native;
#[cfg(all(feature = "desktop", target_os = "linux"))]
mod shoji;
#[cfg(all(feature = "desktop", target_os = "linux"))]
pub use shoji::enabled as shoji_input_enabled;
#[cfg(feature = "desktop")]
#[path = "listening.rs"]
mod listening;
#[path = "rig.rs"]
mod rig;
pub use bench::bench_frame;
pub use dance::inspect_dance;
pub fn dance_names(path: &std::path::Path) -> Result<Vec<(String, usize)>, String> {
    Ok(dance::Catalog::load(path)?.names())
}
#[path = "wardrobe.rs"]
mod wardrobe;
mod nylon;
mod skirt;
pub use rig::inspect_model;
mod material;
mod models;
mod surface_gl;
mod i18n;
mod theme;
mod icons;
#[path = "emotions.rs"]
mod emotions;
#[path = "scene.rs"]
mod scene;
#[path = "stance.rs"]
mod stance;
pub use scene::companion_rgb;
pub struct VideoAvatar(Option<Resource>);
impl VideoAvatar {
    pub fn open(profile: Option<&Path>, state: &Companion) -> Result<Self, String> {
        let portable = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("openanimates-profile.json")));
        if let Some(p) = profile {
            std::fs::metadata(p).map_err(|e| format!("Профиль Telegram: {e}"))?;
        }
        let config = crate::profile::Profile::layers(portable.as_deref(), profile, None)?;
        Ok(Self(
            config
                .selected_asset(state)
                .map(Resource::open)
                .transpose()?,
        ))
    }
    pub fn rgb(&self, state: &Companion, side: u16) -> Vec<u8> {
        match self.0.as_ref() {
            Some(Resource::Animated(r)) => r.rgb(state, side),
            Some(Resource::Static(m)) => {
                scene::model_rgb(m, state, side, |_, _| egui::Color32::WHITE)
            }
            None => companion_rgb(state, side),
        }
    }
    pub fn speaking_rgb(&mut self, state: &Companion, side: u16, speech: SpeechPose) -> Vec<u8> {
        if let Some(Resource::Animated(r)) = &mut self.0 {
            r.speech = speech;
            let rgb = r.rgb(state, side);
            r.speech = Default::default();
            rgb
        } else if let Some(Resource::Static(m)) = &self.0 {
            scene::model_rgb(m, state, side, |_, _| egui::Color32::WHITE)
        } else {
            let model = Model::speaking(state, None, speech);
            scene::model_rgb(&model, state, side, |_, _| egui::Color32::WHITE)
        }
    }
}
#[cfg(feature = "desktop")]
#[path = "speech.rs"]
mod speech;

use crate::{
    profile::{BehaviorSettings, FrameCorner, FrameSettings, LedgeSettings, WindowMode},
    Action, Activity, Companion, HairColor, Pose, Target,
};
use eframe::egui::{self, Key, Pos2, Rect, ViewportCommand};
use glam::Vec3;
const ALT_HOLD: std::time::Duration = std::time::Duration::from_millis(200);
use rig::Rig;
use scene::{Model, View};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const GROUPS: &[&str] = &[
    "Персонаж",
    "Одежда",
    "Цвет волос",
    "Позы",
    "Танцы",
    "Колготки",
    "Предметы",
    "Режим окна",
    "Настройки",
    "Диалог",
    "Закрыть окно",
];
const ITEMS: &[&[&str]] = &[
    &[],
    &[],
    &[
        "Стандартный",
        "Блонд",
        "Тёмно-зелёный",
        "Кислотно-зелёный",
        "Фиолетовый",
        "Розовый",
    ],
    &["Обычная", "Спиной"],
    &["Остановить танец", "Начать танец"],
    &["Восстановить"],
    &["Взять молоток", "Убрать молоток"],
    &["На рабочем столе", "Портретный режим"],
];
const COLORS: [HairColor; 6] = [
    HairColor::Default,
    HairColor::Blond,
    HairColor::DarkGreen,
    HairColor::AcidGreen,
    HairColor::Purple,
    HairColor::Pink,
];

/// A change of outfit in progress: when it began, what is put on, and which snaps have passed.
struct Switch {
    started: u64,
    target: crate::Outfit,
    first: bool,
    second: bool,
    lower_from: f32,
}

struct Menu {
    anchor: Pos2,
    group: Option<usize>,
    row: usize,
    /// The row is being chosen with the keys: it is lit without the pointer on it.
    keys: bool,
    /// The row of the main list the pointer rests on and since when: its list opens after a moment.
    hover: Option<(usize, f64)>,
    /// Since when the pointer is on neither the open row nor its list: the list then closes.
    away: Option<f64>,
    /// When the menu came up, last interaction timestamp, and when the list beside it last changed, seconds.
    opened: Option<f64>,
    last_active: Option<f64>,
    had_focus: bool,
    listed: Option<(usize, f64)>,
}

/// The icon of each row of the main menu.
const GROUP_ICONS: [icons::Icon; 11] = [
    icons::Icon::User,
    icons::Icon::Shirt,
    icons::Icon::Drop,
    icons::Icon::Pose,
    icons::Icon::Dance,
    icons::Icon::Stocking,
    icons::Icon::Hammer,
    icons::Icon::Window,
    icons::Icon::Sliders,
    icons::Icon::Comment,
    icons::Icon::Power,
];

const MENU_WIDTH: f32 = 220.;
/// Draggable strip at the top of an in-app panel (title row plus frame padding).
const PANEL_DRAG_STRIP_H: f32 = 46.;
/// Width kept out of the strip at the panel's right edge so the close button stays clickable.
const PANEL_DRAG_CLOSE_GUARD: f32 = 52.;
const MENU_GAP: f32 = 6.;
const MENU_PADDING: f32 = 7.;
/// The title over a list of choices.
const MENU_HEAD: f32 = 28.;
/// Height of an inset section divider in the root menu.
const MENU_RULE: f32 = 9.;
/// Visual section index for a canonical root menu group id (Character, Wardrobe/Actions, Settings/Dialog, Quit).
fn root_menu_section(gid: usize) -> usize {
    match gid {
        0 => 0,
        1..=6 => 1,
        7..=9 => 2,
        _ => 3,
    }
}
fn root_menu_rules(ids: &[usize]) -> usize {
    (1..ids.len())
        .filter(|&i| root_menu_section(ids[i]) != root_menu_section(ids[i - 1]))
        .count()
}
/// The pointer rests on a row this long before its list opens, and the list stays this long after
/// the pointer has left both, seconds.
const MENU_OPENS: f64 = 0.12;
const MENU_CLOSES: f64 = 0.25;
const MENU_IDLE_HIDE: f64 = 5.0;
const MENU_ROW: f32 = if cfg!(target_os = "android") { 44. } else { 34. };
/// The closest and the farthest she can be brought.
const ZOOM: (f32, f32) = (0.35, 2.5);
const WINDOW_MODES: [(WindowMode, &str); 2] = [
    (WindowMode::Transparent, "На рабочем столе"),
    (WindowMode::Framed, "Портретный режим"),
];
const FRAME_CORNERS: [(FrameCorner, &str); 4] = [
    (FrameCorner::TopRight, "Верхний правый"),
    (FrameCorner::TopLeft, "Верхний левый"),
    (FrameCorner::BottomRight, "Нижний правый"),
    (FrameCorner::BottomLeft, "Нижний левый"),
];

#[derive(Clone, Copy)]
struct Release {
    target: Target,
    start: Vec3,
    at: u64,
    carry: Vec3,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct FootGrip {
    target: Target,
    start: Vec3,
    fraction: f32,
    toward_view: Vec3,
    engage: f32,
}

enum Resource {
    Static(Model),
    Animated(Rig),
}
pub fn validate_model(path: &Path) -> Result<(), String> {
    Resource::open(path).map(drop)
}

impl Resource {
    fn open(path: &Path) -> Result<Self, String> {
        Self::open_for_window(path,false)
    }
    fn open_for_window(path:&Path,fragments:bool)->Result<Self,String>{
        match path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "obj" => Model::open(path).map(Self::Static),
            "gltf" | "glb" | "vrm" => Rig::open_for_window(path,fragments).map(Self::Animated),
            _ => Err("Выберите файл GLB, glTF, VRM или OBJ".into()),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum SettingsPage {
    Scene, Engine, Avatar, ModelFiles, PackageFiles, Dialog, Harness, Voice, Dances,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
enum SceneSubtab {
    #[default]
    General,
    Portrait,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum BodySliderCategory {
    #[default]
    All,
    Chest,
    Hips,
    Torso,
    Legs,
    FaceOther,
}

const BODY_SLIDER_TABS: [(BodySliderCategory, &str); 6] = [
    (BodySliderCategory::All, "Все"),
    (BodySliderCategory::Chest, "Грудь"),
    (BodySliderCategory::Hips, "Бёдра"),
    (BodySliderCategory::Torso, "Торс"),
    (BodySliderCategory::Legs, "Ноги"),
    (BodySliderCategory::FaceOther, "Прочее"),
];

fn body_slider_category(name: &str, label: &str) -> BodySliderCategory {
    use BodySliderCategory::*;

    fn by_text(text: &str) -> Option<BodySliderCategory> {
        use BodySliderCategory::*;

        let mut words = String::new();
        let mut chars = text.chars().peekable();
        let mut previous: Option<char> = None;
        while let Some(c) = chars.next() {
            if c.is_uppercase()
                && previous.is_some_and(|p| {
                    p.is_lowercase()
                        || (p.is_uppercase() && chars.peek().is_some_and(|n| n.is_lowercase()))
                })
            {
                words.push(' ');
            }
            words.extend(c.to_lowercase().map(|c| if c == 'ё' { 'е' } else { c }));
            previous = Some(c);
        }
        let starts = |word: &str, roots: &[&str]| roots.iter().any(|root| word.starts_with(*root));
        words.split(|c: char| !c.is_alphabetic()).find_map(|word| match word {
            "breast" | "breasts" | "bust" | "underbust" | "chest" | "boob" | "boobs"
            | "nipple" | "nipples" | "areola" | "areolas" => Some(Chest),
            "hip" | "hips" | "pelvis" | "glute" | "glutes" | "butt" | "buttock" | "buttocks"
            | "groin" | "crotch" | "pubic" => Some(Hips),
            "waist" | "torso" | "belly" | "abdomen" | "abdominal" | "stomach" | "ribcage"
            | "back" | "spine" | "shoulder" | "shoulders" => Some(Torso),
            "leg" | "legs" | "thigh" | "thighs" | "knee" | "knees" | "calf" | "calves"
            | "shin" | "shins" | "ankle" | "ankles" | "foot" | "feet" | "toe" | "toes" => Some(Legs),
            "face" | "head" | "eye" | "eyes" | "brow" | "eyebrow" | "nose" | "lip" | "lips"
            | "mouth" | "jaw" | "chin" | "cheek" | "cheeks" | "ear" | "ears" => Some(FaceOther),
            _ if starts(word, &["груд", "бюст", "соск", "сосоч", "ареол"]) => Some(Chest),
            _ if starts(word, &["бедр", "бедер", "таз", "ягод", "пах", "лобк", "лобок"]) => Some(Hips),
            _ if starts(word, &["тали", "торс", "живот", "спин", "ребр", "плеч"]) => Some(Torso),
            _ if starts(word, &["ног", "колен", "голен", "икр", "щиколот", "лодыж", "стоп", "ступ"]) => Some(Legs),
            _ => None,
        })
    }

    by_text(name).or_else(|| by_text(label)).unwrap_or(FaceOther)
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
enum EngineSubtab {
    #[default]
    Physics,
    Body,
    Lighting,
    Misc,
}

#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
enum HarnessSubtab {
    #[default]
    Plugins,
    Tools,
    Providers,
    Runtime,
    Telegram,
}

impl SettingsPage {
    fn title(self) -> &'static str {
        match self {
            Self::Scene => "Окно и сцена",
            Self::Engine => "Опции движка",
            Self::Avatar => "Персонаж",
            Self::ModelFiles => "Выбор 3D-модели",
            Self::PackageFiles => "Выбор пакета персонажа",
            Self::Dialog => "Диалог",
            Self::Harness => "Харнесс",
            Self::Voice => "Голос и микрофон",
            Self::Dances => "Библиотека танцев",
        }
    }

    fn tab(self) -> Self {
        match self {
            Self::ModelFiles | Self::PackageFiles => Self::Avatar,
            other => other,
        }
    }

    fn parent(self) -> Option<Self> {
        match self {
            Self::ModelFiles | Self::PackageFiles => Some(Self::Avatar),
            _ => None,
        }
    }
}

struct SettingsSearchEntry {
    title: &'static str,
    section: &'static str,
    keywords: &'static str,
    page: SettingsPage,
    scene: Option<SceneSubtab>,
    engine: Option<EngineSubtab>,
    harness: Option<HarnessSubtab>,
}

impl SettingsSearchEntry {
    fn matches(&self, words: &[String]) -> bool {
        if words.is_empty() {
            return true;
        }
        let hay = format!(
            "{} {} {} {} {}",
            self.title,
            i18n::tr(self.title),
            self.section,
            i18n::tr(self.section),
            self.keywords,
        )
        .to_lowercase();
        words.iter().all(|w| hay.contains(w.as_str()))
    }
}

const SETTINGS_SEARCH: &[SettingsSearchEntry] = &[
    SettingsSearchEntry {
        title: "Оформление",
        section: "Окно и сцена",
        keywords: "theme appearance color dark light graphite obsidian nord paper sand тема цвет оформление светлая темная",
        page: SettingsPage::Scene,
        scene: Some(SceneSubtab::General),
        engine: None,
        harness: None,
    },
    SettingsSearchEntry {
        title: "Режим окна",
        section: "Окно и сцена",
        keywords: "window mode transparent framed overlay zoom scale ledge snap dock hotbar окно прозрачный рамка масштаб посадка док хотбар",
        page: SettingsPage::Scene,
        scene: Some(SceneSubtab::General),
        engine: None,
        harness: None,
    },
    SettingsSearchEntry {
        title: "Поведение",
        section: "Окно и сцена",
        keywords: "behavior follow cursor gaze eyes поведение курсор взгляд глаза следить",
        page: SettingsPage::Scene,
        scene: Some(SceneSubtab::General),
        engine: None,
        harness: None,
    },
    SettingsSearchEntry {
        title: "Портрет",
        section: "Окно и сцена",
        keywords: "portrait frame background image wallpaper camera yaw pitch offset corner размер рамка портрет фон картинка камера угол",
        page: SettingsPage::Scene,
        scene: Some(SceneSubtab::Portrait),
        engine: None,
        harness: None,
    },
    SettingsSearchEntry {
        title: "Физика",
        section: "Опции движка",
        keywords: "physics cloth skirt hair breasts ears tails gravity stiffness damping cursor turbulence stockings tear физика ткань юбка волосы грудь уши хвост гравитация чулки",
        page: SettingsPage::Engine,
        scene: None,
        engine: Some(EngineSubtab::Physics),
        harness: None,
    },
    SettingsSearchEntry {
        title: "Настройка тела",
        section: "Опции движка",
        keywords: "body sliders proportions shape waist hips bust height тело слайдеры пропорции фигура",
        page: SettingsPage::Engine,
        scene: None,
        engine: Some(EngineSubtab::Body),
        harness: None,
    },
    SettingsSearchEntry {
        title: "Освещение",
        section: "Опции движка",
        keywords: "lighting shader preset cel rim shadow azimuth elevation intensity ambient wall shadow освещение шейдер тени свет азимут",
        page: SettingsPage::Engine,
        scene: None,
        engine: Some(EngineSubtab::Lighting),
        harness: None,
    },
    SettingsSearchEntry {
        title: "Прочее",
        section: "Опции движка",
        keywords: "misc censor bars debug прочее цензура полоски",
        page: SettingsPage::Engine,
        scene: None,
        engine: Some(EngineSubtab::Misc),
        harness: None,
    },
    SettingsSearchEntry {
        title: "Персонаж",
        section: "Персонаж",
        keywords: "avatar character model vrm glb fbx blend package outfit wardrobe hair color style convert openani персонаж аватар модель пакет наряд гардероб прическа цвет волос конвертация",
        page: SettingsPage::Avatar,
        scene: None,
        engine: None,
        harness: None,
    },
    SettingsSearchEntry {
        title: "Диалог",
        section: "Диалог",
        keywords: "dialog chat streaming hotkey alt ptt push to talk history диалог чат стриминг клавиша история",
        page: SettingsPage::Dialog,
        scene: None,
        engine: None,
        harness: None,
    },
    SettingsSearchEntry {
        title: "Плагины",
        section: "Харнесс",
        keywords: "plugins companion memory wiki touch launcher desktop control плагины память вики касания запуск приложений",
        page: SettingsPage::Harness,
        scene: None,
        engine: None,
        harness: Some(HarnessSubtab::Plugins),
    },
    SettingsSearchEntry {
        title: "Инструменты",
        section: "Харнесс",
        keywords: "tools mcp system instructions prompt dsh инструменты системные инструкции промпт",
        page: SettingsPage::Harness,
        scene: None,
        engine: None,
        harness: Some(HarnessSubtab::Tools),
    },
    SettingsSearchEntry {
        title: "Провайдер",
        section: "Харнесс",
        keywords: "provider llm model api key endpoint openai anthropic deepseek ollama openrouter dsh http провайдер модель ключ апи эндпоинт",
        page: SettingsPage::Harness,
        scene: None,
        engine: None,
        harness: Some(HarnessSubtab::Providers),
    },
    SettingsSearchEntry {
        title: "Среда",
        section: "Харнесс",
        keywords: "runtime openani-1 openani motion generator auto start python server среда автозапуск генератор движений жесты",
        page: SettingsPage::Harness,
        scene: None,
        engine: None,
        harness: Some(HarnessSubtab::Runtime),
    },
    SettingsSearchEntry {
        title: "Telegram",
        section: "Харнесс",
        keywords: "telegram bot gateway token chat id allowed телеграм бот шлюз токен",
        page: SettingsPage::Harness,
        scene: None,
        engine: None,
        harness: Some(HarnessSubtab::Telegram),
    },
    SettingsSearchEntry {
        title: "Голос и микрофон",
        section: "Голос",
        keywords: "voice speech tts stt whisper microphone audio lip sync ptt vad голос речь микрофон озвучка распознавание губы",
        page: SettingsPage::Voice,
        scene: None,
        engine: None,
        harness: None,
    },
    SettingsSearchEntry {
        title: "Библиотека танцев",
        section: "Танцы",
        keywords: "dances library motion music choreography vmd танцы библиотека музыка хореография",
        page: SettingsPage::Dances,
        scene: None,
        engine: None,
        harness: None,
    },
];

enum AvatarSelection {
    Package(PathBuf),
    File(PathBuf),
    Outfit,
    Previous,
}

#[derive(Default)]
struct AvatarFiles {
    directory: PathBuf,
    entries: Vec<(PathBuf, bool)>,
    error: String,
}

impl AvatarFiles {
    fn browse(&mut self, directory: PathBuf, packages: bool) {
        self.directory = directory;
        self.entries.clear();
        self.error.clear();
        let entries = match std::fs::read_dir(&self.directory) {
            Ok(entries) => entries,
            Err(error) => { self.error = format!("Не удалось открыть папку: {error}"); return; }
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(metadata) = path.metadata() else { continue };
            let folder = metadata.is_dir();
            let extension = path.extension().and_then(|s| s.to_str()).unwrap_or("").to_ascii_lowercase();
            let fname = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            let accepts = if packages {
                fname.eq_ignore_ascii_case("avatar.json") || extension == "zip"
            } else {
                matches!(extension.as_str(), "glb" | "gltf" | "vrm" | "obj")
            };
            if folder || (metadata.is_file() && accepts) { self.entries.push((path, folder)); }
        }
        self.entries.sort_by(|(a, ad), (b, bd)| bd.cmp(ad).then_with(|| a.file_name().cmp(&b.file_name())));
    }

    fn pick(&mut self, ui: &mut egui::Ui, packages: bool) -> Option<PathBuf> {
        use icons::Icon;
        let mut next = None;
        let mut selected = None;
        theme::caption(ui, &self.directory.display().to_string());
        if let Some(parent) = self.directory.parent() {
            if theme::setting_row(ui, "На папку выше", None, Some((Icon::Chevron, 2)), false).clicked() { next = Some(parent.to_owned()); }
        }
        if let Some(home) = dirs::home_dir().filter(|home| *home != self.directory) {
            if theme::setting_row(ui, "Домашняя папка", None, None, false).clicked() { next = Some(home); }
        }
        if !self.error.is_empty() { theme::alert(ui, &self.error); }
        if self.entries.is_empty() && self.error.is_empty() {
            theme::caption(ui, if packages { "В папке нет манифестов JSON" } else { "В папке нет моделей GLB, glTF, VRM или OBJ" });
        }
        let list_max = (ui.ctx().screen_rect().height() * 0.55).clamp(360., 700.);
        let list_min = (self.entries.len() as f32 * 35.).min(list_max);
        egui::ScrollArea::vertical()
            .id_salt(&self.directory)
            .min_scrolled_height(list_min)
            .max_height(list_max)
            .show_rows(ui, 34., self.entries.len(), |ui, visible| {
                for (path, folder) in &self.entries[visible] {
                    let label = path.file_name().unwrap_or_default().to_string_lossy();
                    let mark = folder.then_some((Icon::Chevron, 3));
                    if theme::setting_row(ui, &label, None, mark, false).on_hover_text(path.display().to_string()).clicked() {
                        if *folder { next = Some(path.clone()); } else { selected = Some(path.clone()); }
                    }
                }
            });
        if theme::setting_row(ui, "Обновить список", None, None, false).clicked() { next = Some(self.directory.clone()); }
        if let Some(dir) = next { self.browse(dir, packages); }
        selected
    }
}

struct App {
    gpu: Option<(std::sync::Arc<eframe::glow::Context>,std::sync::Arc<surface_gl::Renderer>)>,
    #[cfg(not(target_os = "android"))]
    account_panel: Option<crate::dsh::account::Panel>,
    #[cfg(all(feature="desktop",not(target_os="android")))]
    live:Option<crate::openani::producer::Session>,
    #[cfg(all(feature = "desktop", not(target_os = "android")))]
    live_pending_gesture: Option<(String, f32)>,
    #[cfg(all(feature = "desktop", not(target_os = "android")))]
    live_start_pending: bool,
    #[cfg(all(feature = "desktop", not(target_os = "android")))]
    live_retry_at: Option<Instant>,
    live_user_stopped: bool,
    #[cfg(feature = "desktop")]
    last_input_region: Option<(Instant, Rect, f32, std::sync::Arc<[Rect]>)>,
    #[cfg(all(feature = "desktop", not(target_os = "android")))]
    live_clock_ms: u64,
    #[cfg(all(feature = "desktop", not(target_os = "android")))]
    live_last_tick: Option<Instant>,
    ui_rects: Vec<Rect>,
    #[cfg(feature = "desktop")]
    input_native: input_native::Native,
    #[cfg(all(feature = "desktop", target_os = "linux"))]
    shoji: Option<shoji::Bridge>,
    frame: frame::FrameCache,
    catalog: std::sync::Arc<dance::Catalog>,
    requested: Option<usize>,
    loading: Option<(
        usize,
        std::sync::mpsc::Receiver<Result<(dance::Motion, Option<crate::voice::Wav>), String>>,
    )>,
    playback: Option<dance::Playback>,
    state: Companion,
    mesh: Option<Resource>,
    selected_clip: usize,
    clip_started: u64,
    avatar_files: AvatarFiles,
    last_package: Option<PathBuf>,
    loaded_path: String,
    dance_path: String,
    dance_catalog_path: Option<std::path::PathBuf>,
    /// The scale on screen; it follows `target_zoom`.
    zoom: f32,
    target_zoom: f32,
    /// When the transparent window was last asked to cover its monitor, and how many times.
    spanned: Option<(Instant, u8)>,
    window_mode: WindowMode,
    frame_settings: FrameSettings,
    frame_bg_input: String,
    backdrop: backdrop::Backdrop,
    bg_picker: Option<std::sync::mpsc::Receiver<Option<PathBuf>>>,
    convert_job: Option<std::sync::mpsc::Receiver<Result<PathBuf, String>>>,
    ledge_settings: LedgeSettings,
    ledge: ledge::LedgeTracker,
    contact: Option<(Target, Vec3)>,
    breast_grab: Option<(Target, Pos2)>,
    nylon: nylon::Simulator,
    nylon_contact: bool,
    nylon_epoch: u64,
    nylon_applied: usize,
    window_press: Option<(Pos2, bool)>,
    /// Stage offset for dragging the character inside a fullscreen transparent overlay.
    stage_offset: egui::Vec2,
    /// Last pointer sample during an active torso / framed-window drag (no OS StartDrag).
    torso_drag_last: Option<Pos2>,
    /// `(window_origin, global_cursor_origin)` captured at drag start for 1:1 compositor window moves.
    drag_win_origin: Option<(Pos2, Pos2)>,
    /// `(window_origin, global_cursor_origin)` captured when a title-bar drag on an in-app panel
    /// starts moving the whole OS window.
    panel_drag: Option<(Pos2, Pos2)>,
    /// Pointer press point inside the panel title strip on backends with no root-cursor query
    /// (Wayland, macOS). The compositor drag only starts once the pointer actually moved, so a
    /// plain click in the strip never hands pointer control to the compositor.
    panel_press: Option<Pos2>,
    /// Timestamp when native Wayland `ViewportCommand::StartDrag` was issued; Wayland consumes
    /// `wl_pointer::button(released)` and signals drag end via `wl_pointer::enter` (`PointerMoved`).
    wayland_drag_started: Option<Instant>,
    grab_offset: Vec3,
    grab_origin: Vec3,
    head_press_origin: Option<Pos2>,
    stroke_sample: Option<Pos2>,
    hover_stroke: Option<(Pos2, f32, u64)>,
    grab_velocity: Vec3,
    releasing: Option<Release>,
    /// An outfit being changed with a snap of the fingers.
    switching: Option<Switch>,
    /// An authored motion being played: its name, when it began, and how many knocks have landed.
    performing: Option<(String, u64, usize)>,
    /// Whether the angry emotion burst before the final 3 hard knocks has already fired.
    knock_angry_triggered: bool,
    /// SmoothDamp state `(anchor, velocity)` for hips during knock close-up (`SmoothTime = 0.15s`).
    knock_anchor: Option<(Vec3, Vec3)>,
    /// LinuxKnock.cs window lowering state (`0..1`) and vertical compensation in logical pixels.
    knock_lowering: f32,
    knock_lowered: bool,
    knock_from_y: f32,
    knock_shift: f32,
    knock_settle: f32,
    /// Sliding timestamps (ms) of head pokes used to decide when she gets mad and knocks.
    head_pokes: std::collections::VecDeque<u64>,
    /// Cooldown timestamp (ms) before head pokes start counting again after a knock.
    poke_count_again_at: u64,
    /// The desktop has been shaken by her knocks and not yet put back.
    shaken: bool,
    last_action_event: u64,
    answer_knock_at: Option<u64>,
    /// Where her eyes are led by the pointer, in the view's space, and how much of her gaze it has.
    look: (Vec3, f32),
    #[cfg(feature = "desktop")]
    knocks: Vec<audio::Music>,
    menu: Option<Menu>,
    menu_button: Option<egui::Id>,
    cached_characters: Option<Vec<(String, Option<AvatarSelection>, Option<PathBuf>)>>,
    settings: bool,
    settings_page: SettingsPage,
    settings_search: String,
    scene_tab: SceneSubtab,
    engine_tab: EngineSubtab,
    harness_tab: HarnessSubtab,
    chatting: bool,
    focus_draft: bool,
    chat_screen: bool,
    chat_history_open: bool,
    alt_started: Option<Instant>,
    alt_recording: bool,
    chat: crate::chat::Chat,
    models: models::Catalog,
    providers: models::Catalog,
    draft: String,
    chat_status: String,
    harness_reply_status: Option<(String, Result<(), String>)>,
    #[cfg(not(target_os = "android"))]
    dsh_probe: Option<(String, std::sync::mpsc::Receiver<Result<String, String>>)>,
    #[cfg(not(target_os = "android"))]
    dsh_probe_result: Option<(String, Result<String, String>)>,
    #[cfg(feature = "desktop")]
    live_error: Option<String>,
    #[cfg(feature = "desktop")]
    speech: speech::Speech,
    #[cfg(feature = "desktop")]
    prop_audio: Option<audio::Music>,
    #[cfg(feature = "desktop")]
    global_ptt: bool,
    physics: crate::profile::PhysicsSettings,
    lighting: crate::profile::LightingSettings,
    behavior: BehaviorSettings,
    theme_preset: crate::profile::ThemePreset,
    ui_language: crate::profile::UiLanguage,
    last_system_theme: Option<egui::Theme>,
    notice: String,
    last: Instant,
    profile_path: Option<std::path::PathBuf>,
    saved: crate::profile::Profile,
    changed: Option<Instant>,
}

impl Default for App {
    fn default() -> Self {
        Self {
            gpu:None,
            #[cfg(not(target_os = "android"))]
            account_panel: None,
            #[cfg(all(feature="desktop",not(target_os="android")))]
            live:None,
            #[cfg(all(feature = "desktop", not(target_os = "android")))]
            live_pending_gesture: None,
            #[cfg(all(feature = "desktop", not(target_os = "android")))]
            live_start_pending: false,
            #[cfg(all(feature = "desktop", not(target_os = "android")))]
            live_retry_at: None,
            live_user_stopped: false,
            #[cfg(feature = "desktop")]
            last_input_region: None,
            #[cfg(all(feature = "desktop", not(target_os = "android")))]
            live_clock_ms: 0,
            #[cfg(all(feature = "desktop", not(target_os = "android")))]
            live_last_tick: None,
            ui_rects: Vec::new(),
            #[cfg(feature = "desktop")]
            input_native: Default::default(),
            #[cfg(all(feature = "desktop", target_os = "linux"))]
            shoji: None,
            frame: Default::default(),
            catalog: Default::default(),
            requested: None,
            loading: None,
            playback: None,
            state: Companion::default(),
            mesh: None,
            selected_clip: 0,
            clip_started: 0,
            avatar_files: Default::default(),
            last_package: None,
            loaded_path: String::new(),
            dance_path: String::new(),
            dance_catalog_path: None,
            zoom: 1.,
            target_zoom: 1.,
            spanned: None,
            window_mode: WindowMode::default(),
            frame_settings: FrameSettings::default(),
            frame_bg_input: String::new(),
            backdrop: backdrop::Backdrop::default(),
            bg_picker: None,
            convert_job: None,
            ledge_settings: LedgeSettings::default(),
            ledge: ledge::LedgeTracker::default(),
            contact: None,
            breast_grab: None,
            nylon: Default::default(),
            nylon_contact: false,
            nylon_epoch: 0,
            nylon_applied: 0,
            window_press: None,
            stage_offset: egui::Vec2::ZERO,
            torso_drag_last: None,
            drag_win_origin: None,
            panel_drag: None,
            panel_press: None,
            wayland_drag_started: None,
            grab_offset: Vec3::ZERO,
            grab_origin: Vec3::ZERO,
            head_press_origin: None,
            stroke_sample: None,
            hover_stroke: None,
            grab_velocity: Vec3::ZERO,
            releasing: None,
            switching: None,
            performing: None,
            knock_angry_triggered: false,
            knock_anchor: None,
            knock_lowering: 0.,
            knock_lowered: false,
            knock_from_y: 0.,
            knock_shift: 0.,
            knock_settle: 0.,
            head_pokes: std::collections::VecDeque::new(),
            poke_count_again_at: 0,
            shaken: false,
            last_action_event: 0,
            answer_knock_at: None,
            look: (Vec3::ZERO, 0.),
            #[cfg(feature = "desktop")]
            knocks: Vec::new(),
            menu: None,
            menu_button: None,
            cached_characters: None,
            settings: false,
            settings_page: SettingsPage::Scene,
            settings_search: String::new(),
            scene_tab: SceneSubtab::default(),
            engine_tab: EngineSubtab::default(),
            harness_tab: HarnessSubtab::default(),
            chatting: false,
            focus_draft: false,
            chat_screen: false,
            chat_history_open: false,
            alt_started: None,
            alt_recording: false,
            chat: Default::default(),
            models: Default::default(),
            providers: Default::default(),
            draft: String::new(),
            chat_status: String::new(),
            harness_reply_status: None,
            #[cfg(not(target_os = "android"))]
            dsh_probe: None,
            #[cfg(not(target_os = "android"))]
            dsh_probe_result: None,
            #[cfg(feature = "desktop")]
            live_error: None,
            #[cfg(feature = "desktop")]
            speech: Default::default(),
            #[cfg(feature = "desktop")]
            prop_audio: None,
            #[cfg(feature = "desktop")]
            global_ptt: true,
            physics: crate::profile::PhysicsSettings::default(),
            lighting: crate::profile::LightingSettings::default(),
            behavior: BehaviorSettings::default(),
            theme_preset: crate::profile::ThemePreset::default(),
            ui_language: crate::profile::UiLanguage::default(),
            last_system_theme: None,
            notice: String::new(),
            last: Instant::now(),
            profile_path: None,
            saved: Default::default(),
            changed: None,
        }
    }
}

/// The pointer leads her eyes on a plane this far in front of her head, metres.
const LOOK_DEPTH: f32 = 0.65;
/// The knock on the screen, seconds into it: she starts to walk up, arrives, and turns to leave.
/// Matches LinuxKnock.cs (`Starts`, `Arrives`, `Leaves`, `Impacts`).
const KNOCK: (f32, f32, f32) = (0.2, 1.567, 4.833);
const KNOCK_FALLBACK_DURATION: f32 = rig::intro::KNOCK_DURATION;
const KNOCK_FALLBACK_IMPACTS: &[f32] = &[2.033, 2.2, 2.7, 2.867, 3.833, 4.0, 4.167];
/// Close-up distance ratio (`CloseDistance = 1.75m` vs base `~4.025m`), and `LookHeight = 0.47m` above hips.
const KNOCK_VIEW: (f32, f32) = (2.3, 0.47);
const KNOCK_CLOSE_DISTANCE: f32 = 1.75;
const KNOCK_SMOOTH_TIME: f32 = 0.15;
/// Head poke thresholds matching the original behavior: 10 rapid taps or 20 taps within 15 seconds.
const POKE_FAST_COUNT: usize = 10;
const POKE_FAST_WINDOW_MS: u64 = 2_500;
const POKE_MANY_COUNT: usize = 20;
const POKE_MANY_WINDOW_MS: u64 = 15_000;
const POKE_KNOCK_COOLDOWN_MS: u64 = 9_000;

/// Tell the desktop shell of a knock, or that it may put itself together again. The shell watches
/// this file and shakes its bars.
fn shake_desktop(kind: &str, strength: f32) -> std::io::Result<()> {
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};
    let folder = dirs::home_dir().ok_or_else(|| std::io::Error::other("Нет домашней папки"))?
        .join(".local/state/animates");
    std::fs::create_dir_all(&folder)?;
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    let mut file = tempfile::NamedTempFile::new_in(&folder)?;
    serde_json::to_writer(file.as_file_mut(), &serde_json::json!({
        "seq": now.as_micros() as u64, "at": now.as_millis() as u64, "kind": kind, "strength": strength
    }))?;
    file.as_file_mut().flush()?;
    file.persist(folder.join("desktop-shake.json"))?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn popup(
    ctx: &egui::Context,
    id: &str,
    pos: Pos2,
    labels: &[&str],
    selected: Option<usize>,
    checked: Option<usize>,
    root_ids: Option<&[usize]>,
    heading: Option<&str>,
    show_back: bool,
    max_height: f32,
    panel_width: f32,
    opened: f64,
) -> (Option<usize>, Option<usize>, bool, Rect) {
    let root = root_ids.is_some();
    // The panel fades in and settles the last few pixels; its rows follow one after another.
    let shown = theme::appear(ctx, opened, 0., theme::OPEN);
    let area = egui::Area::new(egui::Id::new(id))
        .fixed_pos(pos + egui::vec2(0., (1. - shown) * -6.))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            ui.set_opacity(shown);
            let mut pick = None;
            let mut over = None;
            let mut back = false;
            theme::panel(MENU_PADDING as i8)
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 1.;
                    let width = panel_width - 2. * MENU_PADDING - 2.;
                    ui.set_width(width);
                    let size = egui::vec2(width, MENU_ROW);
                    if show_back {
                        back = theme::menu_row_toned(
                            ui,
                            size,
                            Some((icons::Icon::Chevron, 1)),
                            false,
                            "Назад",
                            false,
                            None,
                            theme::RowTone::Default,
                            shown,
                        )
                        .clicked();
                    }
                    if let Some(heading) = heading {
                        let (rect, _) = ui.allocate_exact_size(egui::vec2(width, MENU_HEAD), egui::Sense::hover());
                        ui.painter().text(
                            rect.left_top() + egui::vec2(10., 6.),
                            egui::Align2::LEFT_TOP,
                            heading.to_uppercase(),
                            egui::FontId::proportional(10.5),
                            theme::muted().gamma_multiply(0.78 * shown),
                        );
                        ui.painter().hline(
                            (rect.left() + 9.)..=(rect.right() - 9.),
                            rect.bottom() - 3.,
                            egui::Stroke::new(1., theme::hairline().gamma_multiply(shown)),
                        );
                    }
                    let list_height = (max_height - if show_back { MENU_ROW + 1. } else { 0. }).max(MENU_ROW);
                    let content_height = labels.len() as f32 * (MENU_ROW + 1.)
                        + root_ids.map_or(0., |ids| root_menu_rules(ids) as f32 * (MENU_RULE + 1.));
                    let mut render_rows = |ui: &mut egui::Ui| {
                        ui.set_width(width);
                        ui.spacing_mut().item_spacing.y = 1.;
                        for (i, label) in labels.iter().enumerate() {
                            if let Some(ids) = root_ids {
                                if i > 0 && root_menu_section(ids[i]) != root_menu_section(ids[i - 1]) {
                                    theme::menu_rule(ui, width, shown);
                                }
                            }
                            let gid = root_ids.and_then(|ids| ids.get(i).copied()).unwrap_or(i);
                            let opens_submenu = root && gid < ITEMS.len();
                            let mark = if opens_submenu {
                                Some((icons::Icon::Chevron, 3))
                            } else {
                                None
                            };
                            let arrived = theme::appear(ctx, opened, 0.03 * (i.min(4) as f32), 0.22);
                            // The tick of a choice stands before its name.
                            let stop_dance_row = !root && heading == Some("Танцы") && i == 0;
                            let icon = if root {
                                GROUP_ICONS.get(gid).copied().map(|ic| (ic, 0))
                            } else if stop_dance_row {
                                Some((icons::Icon::Close, 0))
                            } else {
                                (checked == Some(i)).then_some((icons::Icon::Check, 0))
                            };
                            let tone = if (root && gid + 1 == GROUPS.len()) || stop_dance_row {
                                theme::RowTone::Danger
                            } else if !root && checked == Some(i) {
                                theme::RowTone::Accent
                            } else {
                                theme::RowTone::Default
                            };
                            let row = theme::menu_row_toned(
                                ui,
                                size,
                                icon,
                                !root,
                                label,
                                Some(i) == selected,
                                mark,
                                tone,
                                arrived,
                            );
                            if row.hovered() {
                                over = Some(i);
                            }
                            if Some(i) == selected
                                && ctx.input(|i| {
                                    [Key::ArrowUp, Key::ArrowDown, Key::Home, Key::End]
                                        .iter()
                                        .any(|k| i.key_pressed(*k))
                                })
                            {
                                row.scroll_to_me(None);
                            }
                            if row.clicked() {
                                pick = Some(i);
                            }
                        }
                    };
                    if content_height <= list_height + 1. {
                        render_rows(ui);
                    } else {
                        egui::ScrollArea::vertical()
                            .id_salt((id, heading, labels.len()))
                            .min_scrolled_height(list_height)
                            .max_height(list_height)
                            .auto_shrink([false, false])
                            .show(ui, render_rows);
                    }
                });
            (pick, over, back)
        });
    (area.inner.0, area.inner.1, area.inner.2, area.response.rect)
}

impl App {
    fn restore(
        &mut self,
        ctx: &egui::Context,
        path: Option<std::path::PathBuf>,
    ) -> Result<(), String> {
        let portable = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("openanimates-profile.json")));
        let avatar = std::env::var_os("OPENANIMATES_AVATAR")
            .filter(|p| !p.is_empty())
            .map(std::path::PathBuf::from);
        let mut p = crate::profile::Profile::layers(portable.as_deref(), path.as_deref(), avatar)?;
        p.apply(&mut self.state, &mut self.chat);
        self.state.hide_censor_bars = p.hide_censor_bars;
        if self.state.model.is_empty() { self.models.open(&self.chat, &self.state); }
        #[cfg(all(feature = "desktop", target_os = "linux"))]
        self.chat.enable_desktop_screen();
        self.chat.dsh_directory = path
            .as_deref()
            .or(portable.as_deref())
            .map(|p| crate::dsh::session_root(p).join("desktop"));
        self.target_zoom = p.zoom.clamp(ZOOM.0, ZOOM.1);
        self.zoom = self.target_zoom;
        self.frame_settings = p.frame.clone();
        self.frame_bg_input = self
            .frame_settings
            .background_image
            .as_ref()
            .map(|path| path.display().to_string())
            .unwrap_or_default();
        self.ledge_settings = p.ledge;
        self.set_window_mode(ctx, p.window_mode);
        self.physics = p.physics;
        self.lighting = p.lighting.normalized();
        self.frame.set_physics(self.physics);
        self.behavior = p.behavior;
        self.theme_preset = p.theme;
        self.ui_language = p.language;
        i18n::set_language(self.ui_language);
        self.last_system_theme = ctx.system_theme();
        theme::apply(ctx, self.theme_preset);
        #[cfg(feature = "desktop")]
        {
            self.speech.settings = p.speech.clone();
            self.global_ptt = p.alt_chat.unwrap_or(true);
        }
        self.profile_path = path;
        if let Err(e) = self.sync_asset(ctx, p.selected_asset(&self.state)) {
            if p.avatar_package.is_none() || p.avatar_error.is_some() {
                self.saved = p;
                return Err(e);
            }
            p.fallback_avatar(&mut self.state, e);
            self.saved = p.clone();
            self.sync_asset(ctx, p.selected_asset(&self.state))?;
        }
        if p.avatar_error.is_none() { self.last_package.clone_from(&p.avatar_package); }
        self.notice = p.avatar_error.clone().unwrap_or_default();
        self.saved = p.clone();
        if let Some(path) = &p.dance_catalog {
            self.dance_path = path.display().to_string();
            self.dance_catalog_path = Some(path.clone());
            self.set_dance_catalog(Some(path))?;
        } else if let Some(catalog) = dance::Catalog::discover() {
            // No library was chosen: use the installed one where it already lives.
            self.chat.dance_names = catalog.names();
            self.catalog = std::sync::Arc::new(catalog);
        }
        #[cfg(not(target_os = "android"))]
        self.chat
            .warmup_dsh(&self.state.harness, &self.state.model, self.mesh.is_some());
        Ok(())
    }
    fn set_dance_catalog(&mut self, path: Option<&Path>) -> Result<(), String> {
        let catalog = path.map(dance::Catalog::load).transpose()?.unwrap_or_default();
        if self.state.activity() == Activity::Dance {
            self.state.stop_dance()?;
        }
        self.requested = None;
        self.loading = None;
        self.playback = None;
        self.chat.requested_dance = None;
        self.chat.dance_names = catalog.names();
        self.catalog = std::sync::Arc::new(catalog);
        self.dance_catalog_path = path.map(Path::to_owned);
        Ok(())
    }
    fn request_dance(&mut self, i: usize) -> Result<(), String> {
        if matches!(self.mesh, Some(Resource::Static(_))) {
            return Err("Внешнему танцу требуется скелет персонажа".into());
        }
        // Keep Idle_Loop / live_pose (or the current dance) running smoothly while the background
        // `dance-loader` thread unpacks the bundle; switch to Activity::Dance atomically when ready.
        self.requested = Some(i);
        self.notice = "Загрузка танца…".into();
        Ok(())
    }
    fn tick_dance(&mut self, ctx: &egui::Context) -> Result<(), String> {
        if let Some(i) = self.chat.requested_dance.take() {
            self.request_dance(i)?;
        }
        if self.state.activity() != Activity::Dance {
            self.playback = None;
        }
        if let Some((i, rx)) = &self.loading {
            let done = match rx.try_recv() {
                Ok(result) => Some(result),
                Err(std::sync::mpsc::TryRecvError::Empty) => None,
                Err(_) => Some(Err("Загрузчик танца остановлен".into())),
            };
            if let Some(result) = done {
                let i = *i;
                let accepted = Some(i) == self.requested;
                self.loading = None;
                if accepted {
                    self.requested = None;
                    let (motion, wav) = result?;
                    if self.state.activity() != Activity::Dance {
                        self.state.dance()?;
                    }
                    #[cfg(feature = "desktop")]
                    let audio = wav
                        .map(|w| audio::Music::play(w, self.speech.reference.clone()))
                        .transpose()?;
                    #[cfg(not(feature = "desktop"))]
                    if wav.is_some() {
                        self.notice = "На этой платформе танец воспроизводится без звука".into();
                    }
                    #[cfg(feature = "desktop")]
                    {
                        self.notice.clear();
                    }
                    self.playback = Some(dance::Playback {
                        index: i,
                        motion,
                        start: Instant::now(),
                        #[cfg(feature = "desktop")]
                        audio,
                    });
                    self.state
                        .log(format!("dance {}", self.catalog.dances[i].id));
                }
            }
        }
        if self.loading.is_none() {
            if let Some(i) = self.requested {
                let catalog = self.catalog.clone();
                let (tx, rx) = std::sync::mpsc::channel();
                let wake = ctx.clone();
                std::thread::Builder::new()
                    .name("dance-loader".into())
                    .spawn(move || {
                        let _ = tx.send(catalog.open(i));
                        wake.request_repaint();
                    })
                    .map_err(|e| e.to_string())?;
                self.loading = Some((i, rx));
            }
        }
        if let Some(p) = &mut self.playback {
            #[cfg(feature = "desktop")]
            if let Some(music) = &p.audio {
                if let Some(result) = music.job.poll() {
                    result?;
                    p.start = Instant::now() - Duration::from_secs_f32(music.elapsed());
                    p.audio = None;
                }
            }
            if p.elapsed() >= p.motion.duration {
                self.playback = None;
                self.state.stop_dance()?;
            }
        }
        Ok(())
    }
    fn sync_asset(&mut self, ctx: &egui::Context, path: Option<&Path>) -> Result<(), String> {
        self.load_asset(ctx, path, false)
    }
    #[cfg(not(target_os="android"))]
    fn apply_avatar_call(&mut self,ctx:&egui::Context,call:crate::dsh::avatar::Call){
        let current=self.state.clone();
        let size = ctx.screen_rect().size();
        #[cfg(all(feature = "desktop", target_os = "linux"))]
        let placement = self.shoji.as_ref().and_then(shoji::Bridge::geometry);
        #[cfg(not(all(feature = "desktop", target_os = "linux")))]
        let placement = None::<serde_json::Value>;
        let requested_gesture = call.requested_gesture();
        #[cfg(all(feature = "desktop", not(target_os = "android")))]
        let openani_active = self.live.is_some();
        #[cfg(not(all(feature = "desktop", not(target_os = "android"))))]
        let openani_active = false;
        let scene = serde_json::json!({
            "mode": self.window_mode,
            "zoom": self.zoom,
            "viewport": [size.x, size.y],
            "imported_avatar": self.mesh.is_some(),
            "character": self.state.wardrobe.name,
            "model_path": self.loaded_path,
            "avatar_package": self.saved.avatar_package.as_ref().map(|p| p.display().to_string()),
            "openani_active": openani_active,
            "openani_gestures": crate::dsh::avatar::OPENANI_GESTURES,
            "placement": placement,
        });
        call.process_in(&current,Some(scene),|next,_,live|{
            let path=self.saved.selected_asset(&next).map(Path::to_owned);
            self.load_asset_if(ctx,path.as_deref(),false,live)?;
            self.state=next;
            #[cfg(all(feature = "desktop", not(target_os = "android")))]
            if let Some(g) = requested_gesture {
                self.live_pending_gesture = Some((g.to_owned(), 4.2));
            }
            ctx.request_repaint();
            Ok(())
        });
    }
    fn load_asset(
        &mut self,
        ctx: &egui::Context,
        path: Option<&Path>,
        force: bool,
    ) -> Result<(), String> {
        self.load_asset_if(ctx,path,force,&||true)
    }
    fn load_asset_if(&mut self,ctx:&egui::Context,path:Option<&Path>,force:bool,live:&dyn Fn()->bool)->Result<(),String>{
        let label = path
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !force && label == self.loaded_path {
            return if live(){Ok(())}else{Err("Ход завершён".into())};
        }
        let mut next = path.map(|p|Resource::open_for_window(p,self.gpu.is_some())).transpose()?;
        if let Some(Resource::Animated(r)) = &mut next {
            r.upload(ctx)?;
        }
        if !live(){return Err("Ход завершён".into());}
        if let Some((gl,renderer))=&self.gpu{
            if let Some(Resource::Animated(r))=&next{
                if let Some(assets)=&r.fragments{unsafe{renderer.install(gl,assets)?;}}
            }else{unsafe{renderer.clear(gl);}}
        }
        #[cfg(all(feature="desktop",not(target_os="android")))]
        {
            self.stop_live();
            self.live_start_pending = true;
        }
        self.answer_knock_at = None;
        self.end_performance();
        if let Some(Resource::Animated(r)) = &mut next {
            // Play a short welcoming mini-dance + spin on character load/switch; on mid-snap
            // outfit swaps of the same character, go straight into calm neutral idle sway.
            let start_t = if self.switching.is_some() { rig::intro::INTRO_DURATION } else { 0.0 };
            r.warmup = Some((start_t, 1.0));
            r.live_blend = 0.0;
        }
        self.mesh = next;
        self.window_press=None;
        self.frame = Default::default();
        self.loaded_path = label;
        self.selected_clip = 0;
        self.releasing = None;
        self.contact = None;
        self.state.foot_grip = None;
        self.nylon.repair();
        self.nylon_contact = false;
        self.nylon_epoch = self.state.nylon_epoch;
        self.nylon_applied = 0;
        self.sync_runtime_capabilities();
        Ok(())
    }
    fn sync_body_sliders(&mut self) {
        let id = self.saved.body_slider_profile_id();
        let overrides = self.saved.body_sliders_by_character.get(&id);
        if let Some(Resource::Animated(rig)) = self.mesh.as_mut() {
            let values = rig
                .body_sliders()
                .iter()
                .map(|slider| {
                    let value = overrides
                        .and_then(|m| m.get(&slider.name))
                        .copied()
                        .unwrap_or(slider.default);
                    (slider.name.clone(), value)
                })
                .collect();
            rig.apply_body_sliders(&values);
        }
    }
    fn sync_runtime_capabilities(&mut self) {
        self.sync_body_sliders();
        let has_orig = matches!(&self.mesh, Some(Resource::Animated(r)) if r.has_original_physics());
        let mut effective = self.physics;
        if effective.mode == crate::profile::PhysicsMode::Author && !has_orig {
            effective.mode = crate::profile::PhysicsMode::Engine;
        }
        self.frame.set_physics(effective);
        self.state.runtime_hem = effective.enabled
            && effective.mode == crate::profile::PhysicsMode::Engine
            && effective.lower_cloth
            && matches!(&self.mesh, Some(Resource::Animated(r)) if r.has_skirt());
        self.state.runtime_stockings =
            matches!(&self.mesh, Some(Resource::Animated(r)) if r.has_nylon());
    }
    fn switch_avatar(&mut self, ctx: &egui::Context, path: Option<&Path>) -> Result<(), String> {
        let (p, state) = self.saved.stage_avatar(&self.state, path)?;
        self.commit_avatar(ctx, p, state)
    }

    fn select_avatar(&mut self, ctx: &egui::Context, selection: AvatarSelection) -> Result<(), String> {
        let (file, manual) = match selection {
            AvatarSelection::Package(path) => return self.switch_avatar(ctx, Some(&path)),
            AvatarSelection::Previous => return self.switch_avatar(ctx, None),
            AvatarSelection::File(path) => {
                // If the chosen GLB/glTF lives inside an OpenANImates package folder (`avatar.json`),
                // load the full package automatically so outfits, surface profiles, and rig-dynamics work.
                if let Some(manifest) = path.parent().map(|d| d.join("avatar.json")).filter(|m| m.is_file()) {
                    if let Ok(pkg) = crate::avatar::Package::open(&manifest) {
                        let fname = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
                        let matched_outfit = pkg.1.wardrobe.outfits.iter().find(|o| {
                            o.asset.as_deref().and_then(|p| Path::new(p).file_name()).and_then(|s| s.to_str()) == Some(fname)
                        }).map(|o| o.id.clone());
                        let (mut p, mut state) = self.saved.stage_avatar(&self.state, Some(&manifest))?;
                        if let Some(oid) = matched_outfit {
                            if let Some(sel) = state.select(&oid) {
                                state.set_outfit(sel);
                                p.capture(&state, &self.chat);
                            }
                        }
                        return self.commit_avatar(ctx, p, state);
                    }
                }
                (Some(path), true)
            }
            AvatarSelection::Outfit => (None, false),
        };
        let (mut profile, mut state) = self.saved.stage_avatar(&self.state, None)?;
        profile.launch_avatar = None;
        profile.manual_override = manual;
        if manual { profile.manual_asset = file; }
        profile.apply_outfit(&mut state);
        self.commit_avatar(ctx, profile, state)
    }

    fn commit_avatar(&mut self, ctx: &egui::Context, mut p: crate::profile::Profile, state: Companion) -> Result<(), String> {
        self.load_asset(ctx, p.selected_asset(&state), true)?;
        self.state = state;
        self.sync_runtime_capabilities();
        if let Some(prev) = self.saved.avatar_package.as_deref() {
            p.remember_character(prev);
        }
        if let Some(prev) = self.saved.manual_asset.as_deref() {
            p.remember_character(prev);
        }
        if let Some(pkg) = p.avatar_package.clone() {
            self.last_package = Some(pkg.clone());
            p.remember_character(&pkg);
        } else if p.manual_override {
            if let Some(file) = p.manual_asset.clone() {
                p.remember_character(&file);
            }
        }
        self.saved = p;
        self.sync_body_sliders();
        self.cached_characters = None;
        self.requested = None;
        self.loading = None;
        self.playback = None;
        self.chat.requested_dance = None;
        self.menu = None;
        self.changed = Some(Instant::now());
        ctx.request_repaint();
        Ok(())
    }

    fn character_entries(&self) -> Vec<(String, Option<AvatarSelection>, Option<PathBuf>)> {
        let mut out: Vec<(String, Option<AvatarSelection>, Option<PathBuf>)> = Vec::new();
        let mut seen: Vec<PathBuf> = Vec::new();
        let label_for = |path: &Path, is_pkg: bool| -> String {
            if is_pkg {
                if let Ok(bytes) = std::fs::read(path) {
                    if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&bytes) {
                        if let Some(name) = v
                            .pointer("/wardrobe/name")
                            .or_else(|| v.get("name"))
                            .and_then(|n| n.as_str())
                            .filter(|s| !s.trim().is_empty())
                        {
                            return name.trim().to_owned();
                        }
                    }
                }
                path.parent()
                    .and_then(Path::file_name)
                    .map(|n| n.to_string_lossy().replace('_', " "))
                    .unwrap_or_else(|| "Персонаж".into())
            } else {
                path.file_stem()
                    .map(|n| n.to_string_lossy().replace('_', " "))
                    .unwrap_or_else(|| "Модель".into())
            }
        };
        let mut push_path = |raw: &Path| {
            let path = std::path::absolute(raw).unwrap_or_else(|_| raw.to_path_buf());
            if !path.is_file() || seen.iter().any(|p| p == &path) {
                return;
            }
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase();
            let is_pkg = ext == "json";
            if !is_pkg && !matches!(ext.as_str(), "vrm" | "glb" | "gltf" | "obj") {
                return;
            }
            let name = label_for(&path, is_pkg);
            let sel = if is_pkg {
                AvatarSelection::Package(path.clone())
            } else {
                AvatarSelection::File(path.clone())
            };
            seen.push(path.clone());
            out.push((name, Some(sel), Some(path)));
        };

        if let Some(pkg) = self.saved.avatar_package.as_deref().or(self.last_package.as_deref()) {
            push_path(pkg);
        }
        if let Some(file) = self.saved.manual_asset.as_deref() {
            push_path(file);
        }
        for p in &self.saved.characters {
            push_path(p);
        }
        // Auto-discover drop-in characters in `<assets>/characters/` and `<exe>/characters/`.
        let mut dirs_to_scan: Vec<PathBuf> = Vec::new();
        if let Some(pkg) = self.saved.avatar_package.as_deref().or(self.last_package.as_deref()) {
            if let Some(root) = pkg.parent().and_then(Path::parent) {
                dirs_to_scan.push(root.join("characters"));
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                dirs_to_scan.push(dir.join("characters"));
            }
        }
        if let Some(custom_chars) = std::env::var_os("OPENANIMATES_CHARACTERS_DIR").map(PathBuf::from) {
            dirs_to_scan.push(custom_chars);
        }
        if let Some(data_dir) = dirs::data_local_dir() {
            dirs_to_scan.push(data_dir.join("OpenANImates/characters"));
        }
        for dir in dirs_to_scan {
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            paths.sort();
            for p in paths {
                if p.is_file() {
                    push_path(&p);
                } else if p.is_dir() {
                    let manifest = p.join("avatar.json");
                    if manifest.is_file() {
                        push_path(&manifest);
                    } else if let Ok(sub) = std::fs::read_dir(&p) {
                        let mut sub_files: Vec<PathBuf> = sub.flatten().map(|e| e.path()).collect();
                        sub_files.sort();
                        for sf in sub_files {
                            if sf.is_file() {
                                push_path(&sf);
                                break;
                            }
                        }
                    }
                }
            }
        }
        out.push(("+ Добавить персонажа…".into(), None, None));
        out
    }
    fn commit_outfit(&mut self, ctx: &egui::Context, previous: Companion) {
        let asset = self.saved.selected_asset(&self.state);
        let installed = match asset {
            Some(path) => path.to_string_lossy() == self.loaded_path,
            None => self.mesh.is_none(),
        };
        if self.state.outfit_id() != previous.outfit_id()
            || self.state.hairstyle != previous.hairstyle
            || !installed
        {
            let path = self.saved.selected_asset(&self.state).map(Path::to_owned);
            if let Err(e) = self.sync_asset(ctx, path.as_deref()) {
                self.state = previous;
                if self.chat.depends_on_outfit() {
                    #[cfg(feature = "desktop")]
                    self.speech.cancel(&mut self.chat);
                    #[cfg(not(feature = "desktop"))]
                    self.chat.cancel();
                }
                self.notice = e;
            }
            ctx.request_repaint();
        }
    }
    fn store_profile(&mut self, ctx: Option<&egui::Context>) {
        let Some(path) = &self.profile_path else {
            return;
        };
        let mut current = self.saved.clone();
        current.capture(&self.state, &self.chat);
        current.hide_censor_bars = self.state.hide_censor_bars;
        current.zoom = self.target_zoom;
        current.window_mode = self.window_mode;
        current.frame = self.frame_settings.clone();
        current.ledge = self.ledge_settings;
        current.physics = self.physics;
        current.lighting = self.lighting;
        current.cloth_physics = self.physics.any();
        current.behavior = self.behavior;
        current.theme = self.theme_preset;
        current.language = self.ui_language;
        current.dance_catalog.clone_from(&self.dance_catalog_path);
        #[cfg(feature = "desktop")]
        {
            current.speech = self.speech.settings.clone();
            if current.alt_chat.unwrap_or(true) != self.global_ptt {
                current.alt_chat = Some(self.global_ptt);
                current.global_ptt = self.global_ptt;
            }
        }
        if current != self.saved {
            self.saved = current;
            self.changed = Some(Instant::now());
        }
        let Some(changed_at) = self.changed else {
            return;
        };
        if let Some(ctx) = ctx {
            let remaining = Duration::from_millis(350).saturating_sub(changed_at.elapsed());
            if !remaining.is_zero() {
                ctx.request_repaint_after(remaining);
                return;
            }
        }
        if let Err(e) = self.saved.save(path) {
            self.notice = e;
        }
        self.changed = None;
    }
    fn open_menu(&mut self, pos: Pos2) {
        self.menu = Some(Menu {
            anchor: pos,
            group: None,
            row: 0,
            keys: false,
            hover: None,
            away: None,
            opened: None,
            last_active: None,
            had_focus: false,
            listed: None,
        });
        self.notice.clear();
    }

    fn pick_model_file() -> Result<Option<PathBuf>, String> {
        #[cfg(target_os = "linux")]
        {
            if let Ok(out) = std::process::Command::new("zenity")
                .args([
                    "--file-selection",
                    "--title=Выберите 3D-модель для конвертации в OpenANI-1",
                    "--file-filter=3D модели | *.blend *.vrm *.fbx *.glb *.gltf",
                ])
                .output()
            {
                if out.status.success() {
                    let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
                    return Ok((!s.is_empty()).then(|| PathBuf::from(s)));
                }
                return Ok(None);
            }
            if let Ok(out) = std::process::Command::new("kdialog")
                .args([
                    "--getopenfilename",
                    ".",
                    "*.blend *.vrm *.fbx *.glb *.gltf | 3D модели",
                ])
                .output()
            {
                if out.status.success() {
                    let s = String::from_utf8_lossy(&out.stdout).trim().to_owned();
                    return Ok((!s.is_empty()).then(|| PathBuf::from(s)));
                }
                return Ok(None);
            }
            Err("Не найден диалог выбора файла (zenity / kdialog)".into())
        }
        #[cfg(not(target_os = "linux"))]
        {
            Err("Используйте CLI: openanimates convert-model <файл> -o <папка>".into())
        }
    }

    fn start_model_conversion(&mut self, ctx: egui::Context) {
        if self.convert_job.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.convert_job = Some(rx);
        self.notice = "Выберите файл модели (.blend / .vrm / .fbx / .glb)…".into();
        std::thread::Builder::new()
            .name("model-converter".into())
            .spawn(move || {
                let res = (|| -> Result<PathBuf, String> {
                    let picked = Self::pick_model_file()?;
                    let Some(input) = picked else {
                        return Err(String::new());
                    };
                    let stem = input
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .filter(|s| !s.is_empty())
                        .unwrap_or("Converted");
                    let base_dir = std::env::var_os("OPENANIMATES_CHARACTERS_DIR")
                        .map(PathBuf::from)
                        .filter(|d| d.is_dir())
                        .or_else(|| {
                            dirs::data_local_dir()
                                .map(|d| d.join("OpenANImates/characters"))
                                .filter(|d| d.is_dir())
                        })
                        .or_else(|| input.parent().map(Path::to_path_buf))
                        .unwrap_or_else(|| PathBuf::from("."));
                    let mut out_dir = base_dir.join(format!("{stem}-OpenANI"));
                    // Never silently overwrite a manually authored package not created by our converter.
                    let is_ours = |dir: &Path| {
                        !dir.join("avatar.json").is_file() || dir.join(".openani-converted").is_file()
                    };
                    if out_dir.exists() && !is_ours(&out_dir) {
                        for idx in 2..=99 {
                            let cand = base_dir.join(format!("{stem}-OpenANI-{idx}"));
                            if !cand.exists() || is_ours(&cand) {
                                out_dir = cand;
                                break;
                            }
                        }
                    }
                    let script = std::env::var_os("OPENANIMATES_CONVERTER")
                        .map(PathBuf::from)
                        .filter(|p| p.is_file())
                        .or_else(|| {
                            let direct = PathBuf::from("tools/convert_to_openani.py");
                            direct.is_file().then_some(direct)
                        })
                        .or_else(|| {
                            std::env::current_exe().ok().and_then(|exe| {
                                exe.ancestors()
                                    .take(5)
                                    .map(|d| d.join("tools/convert_to_openani.py"))
                                    .find(|p| p.is_file())
                            })
                        })
                        .ok_or("Не найден tools/convert_to_openani.py")?;
                    let sibling_config = input.parent().and_then(|dir| {
                        [
                            dir.join(format!("{stem}.openani.json")),
                            dir.join(format!("{stem}.openani.toml")),
                            dir.join("openani.config.json"),
                            dir.join("openani.config.toml"),
                        ]
                        .into_iter()
                        .find(|p| p.is_file())
                    });
                    let mut cmd = std::process::Command::new("blender");
                    cmd.args(["--background", "--factory-startup", "--disable-autoexec", "--python"])
                        .arg(&script)
                        .arg("--")
                        .arg(&input)
                        .arg("-o")
                        .arg(&out_dir);
                    if let Some(cfg_path) = &sibling_config {
                        cmd.arg("--config").arg(cfg_path);
                    }
                    let output = cmd
                        .output()
                        .map_err(|e| format!("Не удалось запустить blender: {e}"))?;
                    if !output.status.success() {
                        let tail = String::from_utf8_lossy(&output.stderr);
                        let msg = tail.lines().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join(" | ");
                        return Err(format!("Ошибка конвертации: {msg}"));
                    }
                    let manifest = out_dir.join("avatar.json");
                    crate::avatar::Package::open(&manifest)?;
                    Ok(manifest)
                })();
                let _ = tx.send(res);
                ctx.request_repaint();
            })
            .ok();
    }

    fn poll_convert_job(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.convert_job else { return };
        let done = match rx.try_recv() {
            Ok(res) => Some(res),
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(_) => Some(Err("Поток конвертации остановлен".into())),
        };
        let Some(result) = done else { return };
        self.convert_job = None;
        match result {
            Ok(manifest) => {
                if !self.saved.characters.contains(&manifest) {
                    self.saved.characters.push(manifest.clone());
                }
                if let Err(e) = self.switch_avatar(ctx, Some(&manifest)) {
                    self.notice = format!("Пакет собран, но не открылся: {e}");
                } else {
                    self.notice = "Модель сконвертирована в OpenANI-1 и загружена".into();
                }
            }
            Err(msg) if msg.is_empty() => {
                self.notice.clear();
            }
            Err(e) => {
                self.notice = e;
            }
        }
    }

    fn open_avatar_files(&mut self, page: SettingsPage) {
        let packages = page == SettingsPage::PackageFiles;
        let location = if packages { self.last_package.as_deref() } else { self.saved.selected_asset(&self.state) };
        let directory = location.and_then(Path::parent).filter(|path| path.is_dir()).map(Path::to_owned)
            .or_else(|| self.avatar_files.directory.is_dir().then(|| self.avatar_files.directory.clone()))
            .or_else(dirs::home_dir).unwrap_or_else(|| PathBuf::from("."));
        self.avatar_files.browse(directory, packages);
        self.settings_page = page;
        self.notice.clear();
    }

    /// True when the framed video-call card is rendered inside the full-screen transparent overlay
    /// so settings, menus, and chat can open freely over the entire desktop.
    fn overlay_framed(&self) -> bool {
        #[cfg(all(feature = "desktop", target_os = "linux"))]
        if self.shoji.is_some() {
            return true;
        }
        #[cfg(feature = "desktop")]
        if self.input_native.enabled() {
            return true;
        }
        false
    }

    fn position_framed_window(&self, ctx: &egui::Context) {
        let size = egui::vec2(self.frame_settings.width, self.frame_settings.height);
        ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
        if let Some(monitor) = ctx.input(|i| i.viewport().monitor_size) {
            let pos = backdrop::corner_position(monitor, size, self.frame_settings.corner);
            ctx.send_viewport_cmd(ViewportCommand::OuterPosition(pos));
            #[cfg(all(feature = "desktop", target_os = "linux"))]
            if let Some(bridge) = &self.shoji {
                bridge.request_move(pos);
            }
        }
    }

    fn set_window_mode(&mut self, ctx: &egui::Context, mode: WindowMode) {
        if cfg!(target_os = "android") || mode == self.window_mode {
            return;
        }
        self.window_mode = mode;
        self.spanned = None;
        self.ledge.clear();
        #[cfg(all(feature = "desktop", target_os = "linux"))]
        if let Some(bridge) = &self.shoji {
            bridge.set_seat(None, None);
        }
        ctx.send_viewport_cmd(ViewportCommand::Decorations(false));
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(egui::WindowLevel::AlwaysOnTop));
        match mode {
            WindowMode::Transparent => {
                #[cfg(all(feature = "desktop", target_os = "linux"))]
                if self.shoji.is_some() {
                    return;
                }
                let target = ctx
                    .input(|i| i.viewport().monitor_size)
                    .map(|m| egui::vec2((m.x - 48.).clamp(480., 900.), (m.y - 48.).clamp(620., 940.)))
                    .unwrap_or(egui::vec2(760., 860.));
                ctx.send_viewport_cmd(ViewportCommand::InnerSize(target));
            }
            WindowMode::Framed => {
                #[cfg(all(feature = "desktop", target_os = "linux"))]
                if self.shoji.is_some() {
                    ctx.request_repaint();
                    return;
                }
                #[cfg(feature = "desktop")]
                if self.input_native.enabled() {
                    ctx.request_repaint();
                    return;
                }
                self.position_framed_window(ctx);
            }
        }
    }

    fn end_contact(&mut self) {
        if let Some((target, start)) = self.contact.take().filter(|_| !self.nylon_contact) {
            self.releasing = Some(Release {
                target, start, at: self.state.now(),
                carry: if target.is_limb() { (self.grab_velocity * 0.07).clamp_length_max(0.08) } else { Vec3::ZERO },
            });
        }
        self.nylon_contact = false;
        self.grab_velocity = Vec3::ZERO;
    }

    fn open_group(&mut self, ctx: &egui::Context, group: usize) {
        match group {
            0..=7 => {
                if let Some(menu) = &mut self.menu {
                    menu.group = Some(group);
                    menu.row = 0;
                    (menu.hover, menu.away) = (None, None);
                }
            }
            8 => {
                self.settings_page = self.settings_page.tab();
                self.settings = true;
                let now = ctx.input(|i| i.time);
                ctx.data_mut(|d| d.insert_temp(egui::Id::new("settings opened"), now));
                self.menu = None;
            }
            9 => {
                self.chatting = true;
                self.focus_draft = true;
                let now = ctx.input(|i| i.time);
                ctx.data_mut(|d| d.insert_temp(egui::Id::new("chat opened"), now));
                self.menu = None;
            }
            10 => ctx.send_viewport_cmd(ViewportCommand::Close),
            _ => {}
        }
    }

    fn harness_fingerprint(&self) -> String {
        format!(
            "{}|{:?}|{}|{}|{}|{}|{}",
            self.state.harness,
            self.chat.dsh.route,
            self.chat.dsh.provider_id(),
            self.chat.dsh.base_url,
            self.chat.endpoint,
            self.chat.executable,
            self.state.model
        )
    }

    fn choose(&mut self, ctx: &egui::Context, group: usize, row: usize) {
        let action = match group {
            0 => {
                let entries = self
                    .cached_characters
                    .take()
                    .unwrap_or_else(|| self.character_entries());
                let Some((_, selection, _)) = entries.into_iter().nth(row) else {
                    return;
                };
                if let Some(sel) = selection {
                    if let Err(e) = self.select_avatar(ctx, sel) {
                        self.notice = e;
                        self.menu = None;
                    }
                } else {
                    self.settings = true;
                    self.open_avatar_files(SettingsPage::ModelFiles);
                    let now = ctx.input(|i| i.time);
                    ctx.data_mut(|d| d.insert_temp(egui::Id::new("settings opened"), now));
                    self.menu = None;
                }
                return;
            }
            1 => {
                self.contact = None;
                self.releasing = None;
                let Some(o) = self.state.entry_at(row) else {
                    return;
                };
                // A rigged model changes with a snap of her fingers.
                if matches!(self.mesh, Some(Resource::Animated(_))) && o != self.state.outfit
                    && self.state.activity() == Activity::Idle
                {
                    if self.switching.is_none() {
                        self.switching = Some(Switch {
                            started: self.state.now(),
                            target: o,
                            first: false,
                            second: false,
                            lower_from: rig::grab::SNAPS.1 + rig::grab::SNAP_LOWER.0,
                        });
                    }
                    self.menu = None;
                    return;
                }
                Action::Wear(o)
            }
            2 => {
                if self.switching.is_some()
                    || self.performing.is_some()
                    || self.state.activity() != Activity::Idle
                    || matches!(self.state.effect(), Some((crate::Effect::Spray, _)))
                {
                    self.menu = None;
                    return;
                }
                Action::Color(COLORS[row])
            }
            3 => Action::Pose(if row == 0 { Pose::Front } else { Pose::Back }),
            4 => {
                if row == 0 {
                    self.frame.reset_physics();
                    Action::StopDance
                } else {
                    let row = row - 1;
                    let count = match &self.mesh {
                        Some(Resource::Animated(r)) => r.clips.len(),
                        Some(Resource::Static(_)) => 0,
                        None => 1,
                    };
                    if row < count {
                        self.playback = None;
                        self.requested = None;
                        if self.state.activity() == Activity::Dance {
                            let _ = self.state.stop_dance();
                        }
                        self.selected_clip = row;
                        self.clip_started = self.state.now();
                        Action::Dance
                    } else if row < count + self.catalog.dances.len() {
                        self.chat.requested_dance = Some(row - count);
                        self.menu = None;
                        return;
                    } else {
                        self.requested = None;
                        Action::StopDance
                    }
                }
            }
            5 => Action::Repair,
            6 => Action::Hammer(row == 0),
            7 => {
                let mode = if row == 0 {
                    WindowMode::Transparent
                } else {
                    WindowMode::Framed
                };
                self.set_window_mode(ctx, mode);
                self.menu = None;
                return;
            }
            _ => return,
        };
        let result = self.state.act(action);
        self.notice = match result {
            Ok(()) => String::new(),
            Err("no active dance") => "Танец уже остановлен".into(),
            Err("no active dress lift") => "Подол уже отпущен".into(),
            Err("stop the current activity first") => "Сначала завершите текущее действие".into(),
            Err(_) => "Действие недоступно для выбранного наряда или края".into(),
        };
        self.menu = None;
    }

    /// How close the view comes during the knock, 0..1: she walks up to the screen and back.
    fn close_up(&self) -> f32 {
        let Some((name, started, _)) = &self.performing else { return 0. };
        if name != "knock" {
            return 0.;
        }
        let duration = match &self.mesh {
            Some(Resource::Animated(rig)) => rig.acts.get(name).map_or(KNOCK_FALLBACK_DURATION, |a| a.seconds()),
            _ => KNOCK_FALLBACK_DURATION,
        };
        let time = self.state.now().saturating_sub(*started) as f32 / 1000.;
        let ease = |t: f32| {
            let t = t.clamp(0., 1.);
            t * t * (3. - 2. * t)
        };
        ease((time - KNOCK.0) / (KNOCK.1 - KNOCK.0)) * (1. - ease((time - KNOCK.2) / (duration - 0.3 - KNOCK.2).max(0.01)))
    }

    fn end_performance(&mut self) {
        self.performing = None;
        self.knock_angry_triggered = false;
        self.knock_anchor = None;
        if let Some(Resource::Animated(rig)) = &mut self.mesh {
            rig.act = None;
            rig.knock_time = None;
        }
        if std::mem::take(&mut self.shaken) { self.signal_desktop("restore", 0.); }
        #[cfg(feature = "desktop")]
        self.knocks.clear();
    }

    fn signal_desktop(&mut self, kind: &str, strength: f32) {
        if cfg!(target_os = "linux") {
            if let Err(e) = shake_desktop(kind, strength) {
                self.notice = format!("Сигнал рабочего стола: {e}");
            }
        }
    }

    fn desktop_impact(&mut self, index: usize) {
        let strength = if index < 4 { 0.55 } else { 0.8 };
        self.signal_desktop("knock", strength);
        self.shaken = true;
        #[cfg(feature = "desktop")]
        if let Ok(sound) = audio::knock(strength, [0.94, 1., 1.07][index % 3], self.speech.reference.clone()) {
            self.knocks.push(sound);
        }
    }

    fn tick_act(&mut self, ctx: &egui::Context) {
        let now = self.state.now();
        let mut command = None;
        let mut head_taps = Vec::new();
        for event in self.state.events().iter().filter(|e| e.seq > self.last_action_event) {
            match event.kind.as_str() {
                "head_tap" if self.performing.is_none() => head_taps.push(event.ms),
                "screen_knock" => { self.answer_knock_at = None; command = Some(true); }
                "stop" => {
                    head_taps.clear();
                    self.head_pokes.clear();
                    self.answer_knock_at = None;
                    command = Some(false);
                }
                _ => {}
            }
        }
        if let Some(last) = self.state.events().back() { self.last_action_event = last.seq; }
        for tap_ms in head_taps {
            if tap_ms < self.poke_count_again_at {
                continue;
            }
            self.head_pokes.push_back(tap_ms);
            while self
                .head_pokes
                .front()
                .is_some_and(|&t| tap_ms.saturating_sub(t) > POKE_MANY_WINDOW_MS)
            {
                self.head_pokes.pop_front();
            }
            let fast = self
                .head_pokes
                .iter()
                .filter(|&&t| tap_ms.saturating_sub(t) <= POKE_FAST_WINDOW_MS)
                .count();
            let total = self.head_pokes.len();
            let progress = (fast as f32 / POKE_FAST_COUNT as f32)
                .max(total as f32 / POKE_MANY_COUNT as f32)
                .clamp(0., 1.);
            if progress > 0.35 {
                let p = ((progress - 0.35) / 0.65).clamp(0., 1.);
                let smooth = p * p * (3. - 2. * p);
                self.state.head_impact.strike(5. * 2.2 * smooth);
            }
            if fast >= POKE_FAST_COUNT || total >= POKE_MANY_COUNT {
                self.head_pokes.clear();
                self.poke_count_again_at = tap_ms.saturating_add(POKE_KNOCK_COOLDOWN_MS);
                self.answer_knock_at = Some(tap_ms.saturating_add(220));
            }
        }
        if let Some(due) = self.answer_knock_at {
            if now >= due && self.state.contact.is_none() && self.switching.is_none() {
                self.answer_knock_at = None;
                let _ = self.state.act(Action::Knock);
                ctx.request_repaint();
            } else { ctx.request_repaint_after(Duration::from_millis(due.saturating_sub(now).clamp(16, 100))); }
        }
        if command == Some(false) {
            self.requested = None;
            self.end_performance();
            return;
        }
        if command == Some(true) {
            self.end_performance();
            if self.state.pose != Pose::Front {
                let _ = self.state.act(Action::Pose(Pose::Front));
            }
            let has_clip = matches!(&self.mesh, Some(Resource::Animated(r)) if r.acts.contains_key("knock"));
            if has_clip && matches!(self.state.effect(), Some((crate::Effect::Knock, _))) {
                self.state.effect = None;
            }
            self.performing = Some(("knock".into(), now, 0));
        }
        let Some((name, started, mut landed)) = self.performing.take() else { return };
        let time = now.saturating_sub(started) as f32 * 0.001;
        let act = match &self.mesh {
            Some(Resource::Animated(rig)) => rig.acts.get(&name),
            _ => None,
        };
        // Match LinuxKnock.cs full 7-impact walk-up/knock/walk-back sequence even on models
        // without an authored `clips/knock.json`.
        let (duration, impacts): (f32, &[f32]) = match act {
            Some(act) => (act.seconds(), &act.impacts),
            None if name == "knock" => (KNOCK_FALLBACK_DURATION, KNOCK_FALLBACK_IMPACTS),
            None => { self.end_performance(); return; }
        };
        if time >= duration { self.end_performance(); return; }
        // Match LinuxKnock.cs: pop the anime anger emotion again right before the 3 harder knocks.
        if name == "knock" && !self.knock_angry_triggered && impacts.len() > 4 && time >= impacts[4] - 0.5 {
            self.knock_angry_triggered = true;
            let _ = self.state.act(Action::React(crate::Reaction::Irritated));
        }
        let crossed = impacts[landed.min(impacts.len())..].partition_point(|at| *at <= time);
        if crossed > 0 {
            landed += crossed;
            if time - impacts[landed - 1] < 0.25 {
                self.desktop_impact(landed - 1);
            }
        }
        if name == "knock" && self.shaken && time >= KNOCK.2 {
            self.shaken = false;
            self.signal_desktop("restore", 0.);
        }
        if let Some(Resource::Animated(rig)) = &mut self.mesh {
            if rig.acts.contains_key(&name) {
                rig.act = Some((name.clone(), time));
                rig.knock_time = None;
            } else if name == "knock" {
                rig.act = None;
                rig.knock_time = Some(time);
            }
        }
        self.performing = Some((name, started, landed));
        ctx.request_repaint();
    }

    /// The first snap puts the outfit on over a bare body; the second shows its garments.
    fn tick_switch(&mut self, ctx: &egui::Context) {
        use rig::grab::{SNAPS, SNAP_LOWER};
        let Some(mut switch) = self.switching.take() else { return };
        let time = self.state.now().saturating_sub(switch.started) as f32 / 1000.;
        if !switch.first && time >= SNAPS.0 {
            switch.first = true;
            let bare = self.state.wardrobe.outfits.iter().position(|outfit| outfit.censor)
                .and_then(|index| self.state.entry_at(index))
                .filter(|bare| *bare != switch.target && *bare != self.state.outfit);
            switch.second = bare.is_none();
            if self.state.act(Action::Wear(bare.unwrap_or(switch.target))).is_err() {
                switch.second = true;
            }
            if switch.second {
                switch.lower_from = time + SNAP_LOWER.0;
            }
            self.state.keep_facing();
        }
        if !switch.second && time >= SNAPS.1 {
            switch.second = true;
            let _ = self.state.act(Action::Wear(switch.target));
            self.state.keep_facing();
        }
        if time < switch.lower_from + SNAP_LOWER.1 {
            self.switching = Some(switch);
            ctx.request_repaint();
        }
    }

    fn can_select_outfit(&self) -> bool {
        self.state.wardrobe.outfits.len() > 1
            && (self.saved.has_avatar_package()
                || !self.saved.manual_override
                || self.mesh.is_none()
                || matches!(&self.mesh, Some(Resource::Animated(r)) if r.has_outfits()))
    }

    fn menu_ui(&mut self, ctx: &egui::Context) {
        if self.menu.is_none() {
            self.cached_characters = None;
            return;
        }
        if self.cached_characters.is_none() {
            self.cached_characters = Some(self.character_entries());
        }
        let characters = self.cached_characters.as_deref().unwrap_or(&[]);
        let char_labels: Vec<&str> = characters.iter().map(|(n, _, _)| n.as_str()).collect();
        let can_outfits = self.can_select_outfit();
        let Some(menu) = &mut self.menu else { return };
        let screen = ctx.screen_rect();
        let mut clips: Vec<_> = vec!["Остановить танец"];
        match &self.mesh {
            Some(Resource::Animated(r)) => clips.extend(r.clips.iter().map(|c| c.name.as_str())),
            Some(Resource::Static(_)) => {}
            None => clips.push("Начать танец"),
        }
        clips.extend(self.catalog.dances.iter().map(|e| e.title.as_str()));
        let outfits: Vec<_> = self
            .state
            .wardrobe
            .outfits
            .iter()
            .map(|o| o.name.as_str())
            .collect();
        let can_hair = match &self.mesh {
            None => true,
            Some(Resource::Animated(r)) => r.has_hair(),
            Some(Resource::Static(_)) => false,
        };
        let can_stockings = match &self.mesh {
            None => self.state.has_stockings(),
            Some(Resource::Animated(r)) => self.state.has_stockings() && r.has_nylon(),
            Some(Resource::Static(_)) => false,
        };
        let visible_groups: Vec<usize> = (0..GROUPS.len())
            .filter(|&gid| match gid {
                1 => can_outfits,
                2 => can_hair,
                5 => self.physics.stockings_tear && can_stockings,
                7 => !cfg!(target_os = "android"),
                _ => true,
            })
            .collect();
        let root_labels: Vec<&str> = visible_groups.iter().map(|&g| GROUPS[g]).collect();
        if let Some(g) = menu.group {
            if !visible_groups.contains(&g) {
                menu.group = None;
                menu.row = 0;
            }
        }
        let labels = if menu.group == Some(0) {
            char_labels.as_slice()
        } else if menu.group == Some(1) {
            outfits.as_slice()
        } else if menu.group == Some(4) {
            clips.as_slice()
        } else {
            menu.group.map_or(root_labels.as_slice(), |g| ITEMS[g])
        };
        if !labels.is_empty() && menu.row >= labels.len() {
            menu.row = labels.len() - 1;
        }
        let (up, down, first, last, back, cancel, enter, right) = ctx.input(|i| {
            (
                i.key_pressed(Key::ArrowUp),
                i.key_pressed(Key::ArrowDown),
                i.key_pressed(Key::Home),
                i.key_pressed(Key::End),
                i.key_pressed(Key::ArrowLeft),
                i.key_pressed(Key::Escape),
                i.key_pressed(Key::Enter) || i.key_pressed(Key::Space),
                i.key_pressed(Key::ArrowRight),
            )
        });
        if cancel {
            self.menu = None;
            if let Some(id) = self.menu_button {
                ctx.memory_mut(|m| m.request_focus(id));
            }
            return;
        }
        if back {
            if let Some(group) = menu.group.take() {
                menu.row = visible_groups.iter().position(|&g| g == group).unwrap_or(0);
            } else {
                self.menu = None;
            }
            ctx.request_repaint();
            return;
        }
        if up || down || first || last {
            menu.keys = true;
        } else if ctx.input(|i| i.pointer.delta() != egui::Vec2::ZERO) {
            menu.keys = false;
        }
        if up && !labels.is_empty() {
            menu.row = (menu.row + labels.len() - 1) % labels.len();
        }
        if down && !labels.is_empty() {
            menu.row = (menu.row + 1) % labels.len();
        }
        if first {
            menu.row = 0;
        }
        if last {
            menu.row = labels.len().saturating_sub(1);
        }
        let compact = cfg!(target_os = "android");
        let panel_width = if compact {
            MENU_WIDTH.min(screen.width())
        } else {
            MENU_WIDTH.min((screen.width() - MENU_GAP) * 0.5)
        };
        let stride = panel_width + MENU_GAP;
        let left = !compact && menu.anchor.x >= screen.left() + stride
            && menu.anchor.x + panel_width + stride > screen.right();
        let min_x = screen.left() + if left { stride } else { 0. };
        let max_x = screen.right() - panel_width - if !compact && !left { stride } else { 0. };
        let max_height = (screen.height() - 2. * MENU_PADDING - 2.).max(1.);
        let row_step = MENU_ROW + 1.;
        let root_rules_h = root_menu_rules(&visible_groups) as f32 * (MENU_RULE + 1.);
        let top = |y: f32, rows: usize, extra: f32| {
            let height = (rows as f32 * row_step + extra).min(max_height) + 2. * MENU_PADDING + 2.;
            y.clamp(screen.top(), (screen.bottom() - height).max(screen.top()))
        };
        let anchor = Pos2::new(
            menu.anchor.x.clamp(min_x, max_x.max(min_x)),
            top(menu.anchor.y, visible_groups.len(), root_rules_h),
        );
        let now = ctx.input(|i| i.time);
        let just_opened = menu.opened.is_none();
        let opened = *menu.opened.get_or_insert(now);
        let last_active = *menu.last_active.get_or_insert(now);
        if let Some(group) = menu.group {
            if menu.listed.is_none_or(|(listed, _)| listed != group) {
                menu.listed = Some((group, now));
            }
        } else {
            menu.listed = None;
        }
        let listed = menu.listed.map_or(now, |(_, at)| at);
        let mut main_rect = None;
        let mut group_pick = None;
        let mut rested = None;
        if menu.group.is_none() || !compact {
            let root_selected = menu
                .group
                .and_then(|g| visible_groups.iter().position(|&id| id == g))
                .or(menu.keys.then_some(menu.row));
            let (pick, over, _, rect) = popup(
                ctx,
                "groups",
                anchor,
                &root_labels,
                root_selected,
                None,
                Some(&visible_groups),
                None,
                false,
                max_height,
                panel_width,
                opened,
            );
            main_rect = Some(rect);
            group_pick = pick.and_then(|r| visible_groups.get(r).copied());
            rested = over.and_then(|r| visible_groups.get(r).copied());
        }
        let mut item_pick = None;
        let mut sub_rect = None;
        if let Some(group) = menu.group {
            let active_char = self
                .saved
                .avatar_package
                .as_deref()
                .or_else(|| self.saved.manual_override.then_some(self.saved.manual_asset.as_deref()).flatten())
                .map(|p| std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()));
            let checked = match group {
                0 => active_char.as_deref().and_then(|cur| {
                    characters.iter().position(|(_, _, path)| path.as_deref() == Some(cur))
                }),
                1 => self.state.wardrobe.outfits.iter()
                    .position(|o| o.id.as_str() == self.state.outfit_id()),
                2 => COLORS.iter().position(|c| *c == self.state.color),
                3 => Some(usize::from(self.state.pose == Pose::Back)),
                4 if self.state.activity() == Activity::Dance => {
                    let embedded = clips.len() - self.catalog.dances.len() - 1;
                    self.requested.or_else(|| self.playback.as_ref().map(|p| p.index)).map_or_else(
                        || (self.playback.is_none() && self.selected_clip < embedded).then_some(1 + self.selected_clip),
                        |index| Some(1 + embedded + index),
                    )
                }
                5 => None,
                6 if self.state.hammer => Some(0),
                7 => Some(usize::from(self.window_mode == WindowMode::Framed)),
                _ => None,
            };
            let x = if compact {
                anchor.x
            } else if left {
                anchor.x - stride
            } else {
                anchor.x + stride
            };
            // The list stands within the height of the menu, its chosen row level with the row
            // that opened it.
            let frame = 2. * MENU_PADDING + 2.;
            let margin = 12.;
            let (pos, room) = if compact {
                (Pos2::new(x, top(anchor.y, labels.len() + 1, 0.)), max_height)
            } else {
                // Scale submenu capacity with screen height (showing at least 10+ items without
                // scrolling whenever they fit on screen, and up to ~85% of viewport height).
                let avail = (screen.height() - 2. * margin - frame - MENU_HEAD).max(10. * row_step);
                let room = avail.min(max_height - MENU_HEAD).max(row_step);
                let height = MENU_HEAD + (labels.len() as f32 * row_step).min(room) + frame;
                let vis_idx = visible_groups.iter().position(|&g| g == group).unwrap_or(0);
                let rules_before = root_menu_rules(&visible_groups[..=vis_idx]) as f32;
                let level = anchor.y + frame * 0.5 + (vis_idx as f32 + 0.5) * row_step + rules_before * (MENU_RULE + 1.);
                let chosen = checked
                    .filter(|&row| (row as f32 + 1.) * row_step <= room)
                    .map_or(frame * 0.5 + MENU_HEAD + 0.5 * row_step, |row| {
                        frame * 0.5 + MENU_HEAD + (row as f32 + 0.5) * row_step
                    });
                let top_bound = screen.top() + margin;
                let low_bound = (screen.bottom() - margin - height).max(top_bound);
                (Pos2::new(x, (level - chosen).clamp(top_bound, low_bound)), room)
            };
            let (pick, _, go_back, rect) = popup(
                ctx, "items", pos, labels, menu.keys.then_some(menu.row), checked, None,
                (!compact).then_some(GROUPS[group]), compact, room, panel_width, listed,
            );
            if go_back {
                menu.group = None;
                menu.row = visible_groups.iter().position(|&g| g == group).unwrap_or(0);
                self.ui_rects.push(rect);
                ctx.request_repaint();
                return;
            }
            sub_rect = Some(rect);
            item_pick = pick;
        }
        let selected_root_gid = visible_groups.get(menu.row).copied();
        if (enter || (right && menu.group.is_none() && selected_root_gid.is_some_and(|g| g < ITEMS.len()))) && !labels.is_empty() {
            if menu.group.is_some() {
                item_pick = Some(menu.row);
            } else {
                group_pick = selected_root_gid;
            }
        }
        // A list opens when the pointer has rested on its row and closes a moment after the pointer
        // has left both the row and the list.
        if !compact && !menu.keys {
            let on_list = ctx.input(|i| i.pointer.hover_pos()).is_some_and(|p| sub_rect.is_some_and(|r| r.contains(p)));
            match rested {
                Some(row) if row < ITEMS.len() && Some(row) != menu.group => {
                    let since = match menu.hover {
                        Some((rested, since)) if rested == row => since,
                        _ => now,
                    };
                    menu.hover = Some((row, since));
                    if now - since >= MENU_OPENS {
                        group_pick = group_pick.or(Some(row));
                    } else {
                        ctx.request_repaint_after(Duration::from_secs_f64(MENU_OPENS - (now - since)));
                    }
                }
                Some(row) if Some(row) == menu.group => (menu.hover, menu.away) = (None, None),
                _ if on_list => (menu.hover, menu.away) = (None, None),
                _ => {
                    menu.hover = None;
                    if menu.group.is_some() {
                        let since = *menu.away.get_or_insert(now);
                        if now - since >= MENU_CLOSES {
                            (menu.group, menu.away) = (None, None);
                            ctx.request_repaint();
                        } else {
                            ctx.request_repaint_after(Duration::from_secs_f64(MENU_CLOSES - (now - since)));
                        }
                    }
                }
            }
        }
        let group = menu.group;
        let pointer_activity = ctx.input(|i| {
            let over_menu = i.pointer.hover_pos().is_some_and(|p| {
                main_rect.is_some_and(|r| r.contains(p)) || sub_rect.is_some_and(|r| r.contains(p))
            });
            over_menu && (i.pointer.delta() != egui::Vec2::ZERO || i.raw_scroll_delta != egui::Vec2::ZERO)
        });
        let key_activity = up || down || first || last || enter || right;
        if pointer_activity || key_activity || group_pick.is_some() || item_pick.is_some() {
            menu.last_active = Some(now);
        }
        let idle = now - menu.last_active.unwrap_or(last_active);
        let clicked_outside = !just_opened
            && now - opened > 0.10
            && ctx.input(|i| {
                i.pointer.any_pressed()
                    && i.pointer.interact_pos().is_none_or(|p| {
                        !main_rect.is_some_and(|r| r.contains(p))
                            && !sub_rect.is_some_and(|r| r.contains(p))
                    })
            });
        let focused = ctx.input(|i| i.focused);
        if focused {
            menu.had_focus = true;
        }
        let lost_focus = !just_opened && menu.had_focus && !focused;
        if let Some(g) = group_pick.filter(|g| Some(*g) != group) {
            self.open_group(ctx, g);
            ctx.request_repaint();
        } else if let (Some(g), Some(i)) = (group, item_pick) {
            self.choose(ctx, g, i);
        } else if clicked_outside || lost_focus || idle >= MENU_IDLE_HIDE {
            self.menu = None;
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(Duration::from_secs_f64((MENU_IDLE_HIDE - idle).clamp(0.05, MENU_IDLE_HIDE)));
        }
        if self.menu.is_some() {
            // The window hears the pointer a little way around the menu: a row is let go as the
            // pointer leaves it, not left lit at the edge.
            self.ui_rects.extend(main_rect.map(|rect| rect.expand(16.)));
            self.ui_rects.extend(sub_rect.map(|rect| rect.expand(16.)));
        }
    }

    /// Root/virtual-desktop cursor position in points, independent of where this window sits, so a
    /// 1:1 window drag never feeds back on itself.
    fn global_cursor(&self, ctx: &egui::Context) -> Option<Pos2> {
        #[cfg(feature = "desktop")]
        {
            self.input_native.global_cursor_root(ctx.pixels_per_point())
        }
        #[cfg(not(feature = "desktop"))]
        {
            let _ = ctx;
            None
        }
    }

    fn settings_ui(&mut self, ctx: &egui::Context) {
        let opened_id = egui::Id::new("settings opened");
        if !self.settings {
            ctx.data_mut(|d| d.remove::<f64>(opened_id));
            // Drag state must never survive the panel closing mid-drag.
            self.panel_drag = None;
            self.panel_press = None;
            return;
        }
        let now = ctx.input(|i| i.time);
        let opened = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(opened_id, || now));
        let shown_in = theme::appear(ctx, opened, 0., theme::OPEN);
        use icons::Icon;
        use SettingsPage::*;
        let mut close = false;
        let mut avatar_choice = None;
        let editing = ctx.memory(|m| m.focused()).is_some_and(|id| egui::TextEdit::load_state(ctx, id).is_some());
        if !editing && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape)) {
            if let Some(parent) = self.settings_page.parent() {
                self.settings_page = parent;
            } else {
                close = true;
            }
        }
        let screen = ctx.screen_rect();
        let total_w = (screen.width() - 32.).clamp(320., 860.);
        let total_h = (screen.height() - 48.).clamp(320., 620.);
        let default_pos = Pos2::new(
            (screen.center().x - total_w * 0.5).clamp(screen.left() + 8., (screen.right() - total_w - 8.).max(screen.left() + 8.)),
            (screen.center().y - total_h * 0.5).clamp(screen.top() + 8., (screen.bottom() - total_h - 8.).max(screen.top() + 8.)),
        );
        let wide = total_w >= 580.;
        let active_tab = self.settings_page.tab();
        let tabs = [
            (Scene, Icon::Window, "Окно и сцена"),
            (Engine, Icon::Sliders, "Опции движка"),
            (Avatar, Icon::User, "Персонаж"),
            (Dialog, Icon::Comment, "Диалог"),
            (Harness, Icon::Book, "Харнесс"),
            (Voice, Icon::Microphone, "Голос"),
            (Dances, Icon::Music, "Танцы"),
        ];
        if let Some(rx) = &self.bg_picker {
            match rx.try_recv() {
                Ok(Some(path)) => {
                    self.frame_bg_input = path.display().to_string();
                    self.frame_settings.background_image = Some(path);
                    self.backdrop.clear();
                    self.bg_picker = None;
                    ctx.request_repaint();
                }
                Ok(None) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.bg_picker = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(120));
                }
            }
        }
        // On Linux/Wayland the transparent window is a fullscreen overlay and the settings panel
        // floats inside it: dragging its title bar must move the egui area, never the OS window,
        // or the whole overlay slides off the output and ledge snapping breaks.
        let monitor = ctx.input(|i| i.viewport().monitor_size);
        let covers_monitor = match monitor {
            Some(m) => screen.width() + 4. >= m.x && screen.height() + 4. >= m.y,
            // Wayland does not always report the monitor size; the overlay is fullscreen there.
            None => cfg!(target_os = "linux"),
        };
        let move_os_window = self.window_mode != WindowMode::Transparent || !covers_monitor;
        // Interactive widgets inside the title strip (EN/RU switcher, search box) keep their own
        // clicks: the OS-window drag never starts under them.
        let mut drag_blockers: Vec<egui::Rect> = Vec::new();
        let shown = egui::Area::new("companion settings".into())
            .order(egui::Order::Foreground)
            .movable(!move_os_window)
            .default_pos(default_pos)
            .constrain_to(screen)
            .show(ctx, |ui| theme::settings_window().show(ui, |ui| {
                ui.set_opacity(shown_in);
                let inner_w = total_w;
                let inner_h = total_h;
                ui.set_width(inner_w);
                ui.set_min_height(inner_h);

                let render_content = |this: &mut Self, ui: &mut egui::Ui, avatar_choice: &mut Option<AvatarSelection>, close: &mut bool| {
                    *close |= theme::header(ui, this.settings_page.title());
                    if let Some(parent) = this.settings_page.parent() {
                        ui.add_space(4.);
                        if theme::quiet(ui, "← Назад").clicked() {
                            this.settings_page = parent;
                        }
                    }
                    ui.add_space(6.);
                    theme::rule(ui);
                    let mut has_subtabs = false;
                    match this.settings_page {
                        Scene if !cfg!(target_os = "android") => {
                            has_subtabs = true;
                            ui.add_space(8.);
                            let items = [
                                (SceneSubtab::General, "Общие"),
                                (SceneSubtab::Portrait, "Портрет"),
                            ];
                            theme::subtabs(ui, "scene_subtabs", &mut this.scene_tab, &items);
                            ui.add_space(6.);
                        }
                        Engine => {
                            has_subtabs = true;
                            ui.add_space(8.);
                            let items = [
                                (EngineSubtab::Physics, "Физика"),
                                (EngineSubtab::Body, "Настройка тела"),
                                (EngineSubtab::Lighting, "Освещение"),
                                (EngineSubtab::Misc, "Прочее"),
                            ];
                            theme::subtabs(ui, "engine_subtabs", &mut this.engine_tab, &items);
                            ui.add_space(6.);
                        }
                        Harness => {
                            has_subtabs = true;
                            ui.add_space(8.);
                            let items = [
                                (HarnessSubtab::Plugins, "Плагины"),
                                (HarnessSubtab::Tools, "Инструменты"),
                                (HarnessSubtab::Providers, "Провайдер"),
                                (HarnessSubtab::Runtime, "Среда"),
                                (HarnessSubtab::Telegram, "Telegram"),
                            ];
                            theme::subtabs(ui, "harness_subtabs", &mut this.harness_tab, &items);
                            ui.add_space(6.);
                        }
                        _ => {
                            ui.add_space(4.);
                        }
                    }
                    let scroll_h = (inner_h - if has_subtabs { 126. } else { 76. }).max(160.);
                    egui::ScrollArea::vertical()
                        .id_salt((this.settings_page, this.scene_tab, this.engine_tab, this.harness_tab))
                        .max_height(scroll_h)
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            match this.settings_page {
                                Scene => {
                                    match this.scene_tab {
                                        SceneSubtab::General => {
                                            theme::card_title(ui, "Оформление");
                                            theme::card(ui, |ui| {
                                                if theme::theme_picker(ui, &mut this.theme_preset) {
                                                    this.last_system_theme = ctx.system_theme();
                                                    theme::apply(ctx, this.theme_preset);
                                                    ctx.request_repaint();
                                                }
                                            });
                                            theme::card_title(ui, "Окно и масштаб");
                                            theme::card(ui, |ui| {
                                                if !cfg!(target_os = "android") {
                                                    let mut mode = this.window_mode;
                                                    theme::choices(ui, "Режим окна", &mut mode, &WINDOW_MODES);
                                                    this.set_window_mode(ctx, mode);
                                                    theme::rule(ui);
                                                }
                                                let zoom = format!("{:.0}%", this.target_zoom * 100.);
                                                theme::slider(ui, "Масштаб персонажа", &mut this.target_zoom, ZOOM.0..=ZOOM.1, &zoom);
                                                if !cfg!(target_os = "android") {
                                                    theme::rule(ui);
                                                    ui.horizontal(|ui| {
                                                        ui.label(egui::RichText::new(i18n::tr("Посадка на окна и хотбар")).color(theme::muted()));
                                                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                            theme::wip_badge(ui, "В РАЗРАБОТКЕ");
                                                        });
                                                    });
                                                }
                                            });
                                        }
                                        SceneSubtab::Portrait => {
                                            if !cfg!(target_os = "android") {
                                                theme::card_title(ui, "Предпросмотр и фон");
                                                theme::card(ui, |ui| {
                                                    ui.horizontal_top(|ui| {
                                                        ui.spacing_mut().item_spacing.x = 18.;
                                                        ui.vertical(|ui| {
                                                            this.backdrop.paint_preview(
                                                                ctx,
                                                                ui,
                                                                egui::vec2(132., 172.),
                                                                &this.frame_settings,
                                                            );
                                                        });
                                                        ui.vertical(|ui| {
                                                            ui.spacing_mut().item_spacing.y = 10.;
                                                            theme::note(
                                                                ui,
                                                                "Крупный портрет на выбранном фоне в углу экрана. Переключается также через ПКМ.",
                                                            );
                                                            // Clickable flat image picker tile with live thumbnail preview.
                                                            let tile_w = ui.available_width().max(180.);
                                                            let (tile_rect, tile_resp) = ui.allocate_exact_size(
                                                                egui::vec2(tile_w, 50.),
                                                                egui::Sense::click(),
                                                            );
                                                            let lit = theme::ease(ctx.animate_bool_with_time(
                                                                tile_resp.id.with("lit"),
                                                                tile_resp.hovered() || tile_resp.has_focus(),
                                                                0.14,
                                                            ));
                                                            let bg_fill = theme::surface().lerp_to_gamma(
                                                                theme::text(),
                                                                if lit > 0.01 { 0.06 * lit } else { 0.0 },
                                                            );
                                                            ui.painter().rect_filled(
                                                                tile_rect,
                                                                egui::CornerRadius::same(10),
                                                                bg_fill,
                                                            );
                                                            let thumb_rect = Rect::from_min_size(
                                                                tile_rect.left_top() + egui::vec2(7., 7.),
                                                                egui::vec2(36., 36.),
                                                            );
                                                            this.backdrop.paint_thumb(ctx, ui, thumb_rect, &this.frame_settings);
                                                            let file_label = this
                                                                .frame_settings
                                                                .background_image
                                                                .as_deref()
                                                                .and_then(Path::file_name)
                                                                .map(|n| n.to_string_lossy().into_owned())
                                                                .unwrap_or_else(|| "Выбрать картинку фона…".into());
                                                            let sub_label = if this.bg_picker.is_some() {
                                                                "Открыт выбор файла…"
                                                            } else if this.frame_settings.background_image.is_some() {
                                                                "Нажмите, чтобы заменить фон"
                                                            } else {
                                                                "PNG, JPG или WebP"
                                                            };
                                                            let text_x = thumb_rect.right() + 12.;
                                                            let main_g = ui.painter().layout_no_wrap(
                                                                file_label,
                                                                egui::FontId::proportional(13.),
                                                                theme::text(),
                                                            );
                                                            ui.painter().galley(
                                                                egui::pos2(text_x, tile_rect.top() + 9.),
                                                                main_g,
                                                                theme::text(),
                                                            );
                                                            let sub_g = ui.painter().layout_no_wrap(
                                                                sub_label.into(),
                                                                egui::FontId::proportional(11.5),
                                                                theme::subtle(),
                                                            );
                                                            ui.painter().galley(
                                                                egui::pos2(text_x, tile_rect.top() + 27.),
                                                                sub_g,
                                                                theme::subtle(),
                                                            );
                                                            if tile_resp.clicked() && this.bg_picker.is_none() {
                                                                this.bg_picker = Some(backdrop::pick_image_async(ctx.clone()));
                                                            }
                                                            ui.horizontal(|ui| {
                                                                ui.label(egui::RichText::new(i18n::tr("Цвет фона")).size(12.5).color(theme::muted()));
                                                                ui.color_edit_button_srgb(&mut this.frame_settings.background_color);
                                                                if this.frame_settings.background_image.is_some()
                                                                    && theme::quiet(ui, "Убрать фон").clicked()
                                                                {
                                                                    this.frame_bg_input.clear();
                                                                    this.frame_settings.background_image = None;
                                                                    this.backdrop.clear();
                                                                }
                                                            });
                                                            if let Some(err) = &this.backdrop.error {
                                                                theme::alert(ui, err);
                                                            }
                                                        });
                                                    });
                                                    if this.frame_settings.background_image.is_some() {
                                                        theme::rule(ui);
                                                        let bz = format!("{:.0}%", this.frame_settings.bg_zoom * 100.);
                                                        theme::slider(ui, "Масштаб фона", &mut this.frame_settings.bg_zoom, 0.4..=3.0, &bz);
                                                        let box_s = format!("{:+.0}%", this.frame_settings.bg_offset_x * 100.);
                                                        let boy_s = format!("{:+.0}%", this.frame_settings.bg_offset_y * 100.);
                                                        theme::two_col(
                                                            ui,
                                                            |ui| {
                                                                theme::slider(ui, "Сдвиг фона по X", &mut this.frame_settings.bg_offset_x, -1.0..=1.0, &box_s);
                                                            },
                                                            |ui| {
                                                                theme::slider(ui, "Сдвиг фона по Y", &mut this.frame_settings.bg_offset_y, -1.0..=1.0, &boy_s);
                                                            },
                                                        );
                                                    }
                                                });
                                                if theme::card_title_action(ui, "Камера и кадрирование", Some("Сбросить кадр")) {
                                                    let bg = this.frame_settings.background_image.clone();
                                                    let col = this.frame_settings.background_color;
                                                    this.frame_settings = FrameSettings {
                                                        background_image: bg,
                                                        background_color: col,
                                                        ..FrameSettings::default()
                                                    };
                                                    if this.window_mode == WindowMode::Framed && !this.overlay_framed() {
                                                        this.position_framed_window(ctx);
                                                    }
                                                    ctx.request_repaint();
                                                }
                                                theme::card(ui, |ui| {
                                                    let prev_corner = this.frame_settings.corner;
                                                    theme::choices(ui, "Угол экрана", &mut this.frame_settings.corner, &FRAME_CORNERS);
                                                    theme::rule(ui);
                                                    let yaw_s = format!("{:+.0}°", this.frame_settings.camera_yaw);
                                                    let pitch_s = format!("{:+.0}°", this.frame_settings.camera_pitch);
                                                    theme::two_col(
                                                        ui,
                                                        |ui| {
                                                            theme::slider(ui, "Поворот камеры", &mut this.frame_settings.camera_yaw, -60.0..=60.0, &yaw_s);
                                                        },
                                                        |ui| {
                                                            theme::slider(ui, "Наклон камеры", &mut this.frame_settings.camera_pitch, -25.0..=25.0, &pitch_s);
                                                        },
                                                    );
                                                    theme::rule(ui);
                                                    let prev_size = (this.frame_settings.width, this.frame_settings.height);
                                                    let fz = format!("{:.0}%", this.frame_settings.zoom * 100.);
                                                    theme::slider(ui, "Масштаб портрета", &mut this.frame_settings.zoom, 0.5..=2.5, &fz);
                                                    let ox = format!("{:+.0}%", this.frame_settings.offset_x * 100.);
                                                    let oy = format!("{:+.0}%", this.frame_settings.offset_y * 100.);
                                                    theme::two_col(
                                                        ui,
                                                        |ui| {
                                                            theme::slider(ui, "Смещение по X", &mut this.frame_settings.offset_x, -1.0..=1.0, &ox);
                                                        },
                                                        |ui| {
                                                            theme::slider(ui, "Смещение по Y", &mut this.frame_settings.offset_y, -1.0..=1.0, &oy);
                                                        },
                                                    );
                                                    theme::rule(ui);
                                                    let fw = format!("{:.0} px", this.frame_settings.width);
                                                    let fh = format!("{:.0} px", this.frame_settings.height);
                                                    theme::two_col(
                                                        ui,
                                                        |ui| {
                                                            theme::slider(ui, "Ширина карточки", &mut this.frame_settings.width, 200.0..=480.0, &fw);
                                                        },
                                                        |ui| {
                                                            theme::slider(ui, "Высота карточки", &mut this.frame_settings.height, 240.0..=640.0, &fh);
                                                        },
                                                    );
                                                    if this.window_mode == WindowMode::Framed
                                                        && (this.frame_settings.corner != prev_corner
                                                            || (this.frame_settings.width - prev_size.0).abs() > 0.5
                                                            || (this.frame_settings.height - prev_size.1).abs() > 0.5)
                                                    {
                                                        if !this.overlay_framed() {
                                                            this.position_framed_window(ctx);
                                                        }
                                                        ctx.request_repaint();
                                                    }
                                                });
                                            }
                                        }
                                    }
                                    if !this.notice.is_empty() {
                                        ui.add_space(6.);
                                        theme::alert(ui, &this.notice);
                                    }
                                }
                                Engine => {
                                    let mut changed = false;
                                    let tuning_sliders = |ui: &mut egui::Ui, t: &mut crate::profile::PhysicsTuning| -> bool {
                                        let g = format!("{:.2}×", t.gravity);
                                        let s = format!("{:.2}×", t.stiffness);
                                        let (c1, c2) = theme::two_col(
                                            ui,
                                            |ui| theme::slider(ui, "Гравитация", &mut t.gravity, 0.2..=2.5, &g).changed(),
                                            |ui| theme::slider(ui, "Жёсткость", &mut t.stiffness, 0.2..=2.5, &s).changed(),
                                        );
                                        let d = format!("{:.2}×", t.damping);
                                        let k = format!("{:.0}%", t.cursor * 100.);
                                        let (c3, c4) = theme::two_col(
                                            ui,
                                            |ui| theme::slider(ui, "Затухание", &mut t.damping, 0.3..=2.5, &d).changed(),
                                            |ui| theme::slider(ui, "Реакция на курсор", &mut t.cursor, 0.0..=2.0, &k).changed(),
                                        );
                                        c1 || c2 || c3 || c4
                                    };
                                    match this.engine_tab {
                                        EngineSubtab::Physics => {
                                            let has_original_physics = this.mesh.as_ref().is_some_and(|r| {
                                                matches!(r, Resource::Animated(rig) if rig.has_original_physics())
                                            });
                                            let effective_mode = if has_original_physics {
                                                this.physics.mode
                                            } else {
                                                crate::profile::PhysicsMode::Engine
                                            };
                                            theme::card_title(ui, "Управление физикой");
                                            theme::card(ui, |ui| {
                                                changed |= theme::toggle(ui, &mut this.physics.enabled, "Симуляция физики").changed();
                                                ui.scope(|ui| {
                                                    if !this.physics.enabled {
                                                        ui.multiply_opacity(0.38);
                                                    }
                                                    ui.add_enabled_ui(this.physics.enabled, |ui| {
                                                        theme::rule(ui);
                                                        theme::caption(ui, "Источник расчёта физики");
                                                        let mut shown_mode = effective_mode;
                                                        let mode_items = [
                                                            (
                                                                crate::profile::PhysicsMode::Engine,
                                                                "Физика OpenANImates",
                                                                true,
                                                                "",
                                                            ),
                                                            (
                                                                crate::profile::PhysicsMode::Author,
                                                                "Авторская (из модели)",
                                                                has_original_physics,
                                                                "В этой модели нет встроенной авторской физики (SpringBone / Wiggle)",
                                                            ),
                                                        ];
                                                        if theme::segmented_modes(
                                                            ui,
                                                            "physics_mode_bar",
                                                            &mut shown_mode,
                                                            &mode_items,
                                                        ) {
                                                            this.physics.mode = shown_mode;
                                                            changed = true;
                                                        }
                                                        if !has_original_physics {
                                                            theme::note(
                                                                ui,
                                                                "В текущей модели нет авторских пружин (SpringBone / Wiggle) — используется физика движка.",
                                                            );
                                                        } else if effective_mode == crate::profile::PhysicsMode::Author {
                                                            theme::note(
                                                                ui,
                                                                "Активна авторская физика из модели. Переключите на «Физика OpenANImates», чтобы включить тканевый солвер и тонкую настройку.",
                                                            );
                                                        }
                                                    });
                                                });
                                            });
                                            let section_enabled = this.physics.enabled;
                                            let engine_tuning_active = section_enabled
                                                && effective_mode == crate::profile::PhysicsMode::Engine;
                                            ui.scope(|ui| {
                                                if !section_enabled {
                                                    ui.multiply_opacity(0.38);
                                                } else if !engine_tuning_active {
                                                    ui.multiply_opacity(0.45);
                                                }
                                                ui.add_enabled_ui(engine_tuning_active, |ui| {
                                                    theme::card_title(ui, "Одежда");
                                                    theme::card(ui, |ui| {
                                                        changed |= theme::toggle(ui, &mut this.physics.upper_cloth, "Верхняя одежда (плащи, рукава, ленты)").changed();
                                                        if this.physics.upper_cloth {
                                                            theme::fold(ui, "Тонкая настройка верха", |ui| {
                                                                changed |= tuning_sliders(ui, &mut this.physics.upper_tuning);
                                                                if this.physics.upper_tuning != Default::default() {
                                                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                                        if theme::quiet(ui, "Сбросить").clicked() {
                                                                            this.physics.upper_tuning = Default::default();
                                                                            changed = true;
                                                                        }
                                                                    });
                                                                }
                                                            });
                                                        }
                                                        theme::rule(ui);
                                                        changed |= theme::toggle(ui, &mut this.physics.lower_cloth, "Нижняя одежда (юбки, подолы, коллизии)").changed();
                                                        if this.physics.lower_cloth {
                                                            theme::fold(ui, "Тонкая настройка низа", |ui| {
                                                                changed |= tuning_sliders(ui, &mut this.physics.lower_tuning);
                                                                if this.physics.lower_tuning != Default::default() {
                                                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                                        if theme::quiet(ui, "Сбросить").clicked() {
                                                                            this.physics.lower_tuning = Default::default();
                                                                            changed = true;
                                                                        }
                                                                    });
                                                                }
                                                            });
                                                        }
                                                    });
                                                    theme::card_title(ui, "Физика груди");
                                                    theme::card(ui, |ui| {
                                                        changed |= theme::toggle(ui, &mut this.physics.breasts, "Физика груди (тряска и инерция)").changed();
                                                        if this.physics.breasts {
                                                            theme::fold(ui, "Тонкая настройка груди", |ui| {
                                                                changed |= tuning_sliders(ui, &mut this.physics.breasts_tuning);
                                                                if this.physics.breasts_tuning != Default::default() {
                                                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                                        if theme::quiet(ui, "Сбросить").clicked() {
                                                                            this.physics.breasts_tuning = Default::default();
                                                                            changed = true;
                                                                        }
                                                                    });
                                                                }
                                                            });
                                                        }
                                                    });
                                                    theme::card_title(ui, "Волосы и детали");
                                                    theme::card(ui, |ui| {
                                                        changed |= theme::toggle(ui, &mut this.physics.hair, "Волосы (чёлка, пряди, хвосты)").changed();
                                                        if this.physics.hair {
                                                            theme::fold(ui, "Тонкая настройка волос", |ui| {
                                                                changed |= tuning_sliders(ui, &mut this.physics.hair_tuning);
                                                                let hang = format!("{:.0}%", this.physics.hair_gravity_hang * 100.);
                                                                changed |= theme::slider(
                                                                    ui,
                                                                    "Свисание при наклоне",
                                                                    &mut this.physics.hair_gravity_hang,
                                                                    0.0..=1.0,
                                                                    &hang,
                                                                )
                                                                .changed();
                                                                let def = crate::profile::PhysicsSettings::default();
                                                                let modified = this.physics.hair_tuning != def.hair_tuning
                                                                    || (this.physics.hair_gravity_hang - def.hair_gravity_hang).abs() > 1e-4;
                                                                if modified {
                                                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                                        if theme::quiet(ui, "Сбросить").clicked() {
                                                                            this.physics.hair_tuning = def.hair_tuning;
                                                                            this.physics.hair_gravity_hang = def.hair_gravity_hang;
                                                                            changed = true;
                                                                        }
                                                                    });
                                                                }
                                                            });
                                                        }
                                                        theme::rule(ui);
                                                        changed |= theme::toggle(ui, &mut this.physics.ears_tails, "Ушки и хвостики").changed();
                                                        if this.physics.ears_tails {
                                                            theme::fold(ui, "Тонкая настройка ушек и хвостиков", |ui| {
                                                                changed |= tuning_sliders(ui, &mut this.physics.ears_tails_tuning);
                                                                if this.physics.ears_tails_tuning != Default::default() {
                                                                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                                        if theme::quiet(ui, "Сбросить").clicked() {
                                                                            this.physics.ears_tails_tuning = Default::default();
                                                                            changed = true;
                                                                        }
                                                                    });
                                                                }
                                                            });
                                                        }
                                                    });
                                                });
                                            });
                                            ui.scope(|ui| {
                                                if !section_enabled {
                                                    ui.multiply_opacity(0.38);
                                                }
                                                ui.add_enabled_ui(section_enabled, |ui| {
                                                    let def = crate::profile::PhysicsSettings::default();
                                                    let cursor_modified = (this.physics.cursor_radius - def.cursor_radius).abs() > 1e-4
                                                        || (this.physics.cursor_turbulence - def.cursor_turbulence).abs() > 1e-4;
                                                    if theme::card_title_action(
                                                        ui,
                                                        "Ветер и касания курсора",
                                                        cursor_modified.then_some("Сбросить"),
                                                    ) {
                                                        this.physics.cursor_radius = def.cursor_radius;
                                                        this.physics.cursor_turbulence = def.cursor_turbulence;
                                                        changed = true;
                                                    }
                                                    theme::card(ui, |ui| {
                                                        let rad = format!("{:.0} см", this.physics.cursor_radius * 100.);
                                                        let turb = format!("{:.0}%", this.physics.cursor_turbulence * 100.);
                                                        let (c1, c2) = theme::two_col(
                                                            ui,
                                                            |ui| {
                                                                theme::slider(
                                                                    ui,
                                                                    "Радиус зоны курсора",
                                                                    &mut this.physics.cursor_radius,
                                                                    0.10..=0.45,
                                                                    &rad,
                                                                )
                                                                .changed()
                                                            },
                                                            |ui| {
                                                                theme::slider(
                                                                    ui,
                                                                    "Турбулентность",
                                                                    &mut this.physics.cursor_turbulence,
                                                                    0.0..=1.0,
                                                                    &turb,
                                                                )
                                                                .changed()
                                                            },
                                                        );
                                                        changed |= c1 || c2;
                                                        theme::note(
                                                            ui,
                                                            "Задаёт радиус и силу завихрений, с которыми движение курсора колышет волосы и ткань.",
                                                        );
                                                    });
                                                });
                                            });
                                        }
                                        EngineSubtab::Body => {
                                            theme::card_title(ui, "Настройка тела");
                                            theme::card(ui, |ui| {
                                                let sliders: Vec<_> = match &this.mesh {
                                                    Some(Resource::Animated(rig)) => rig
                                                        .body_sliders()
                                                        .iter()
                                                        .map(|s| (
                                                            s.name.clone(),
                                                            s.label.clone(),
                                                            rig.body_slider_value(&s.name),
                                                            s.min,
                                                            s.max,
                                                        ))
                                                        .collect(),
                                                    _ => Vec::new(),
                                                };
                                                if sliders.is_empty() {
                                                    theme::note(
                                                        ui,
                                                        "У текущей модели нет перенесённых слайдеров тела (MustardUI / shape keys). Переконвертируйте .blend модель с поддержкой слайдеров фигуры.",
                                                    );
                                                } else {
                                                    let profile_id = this.saved.body_slider_profile_id();
                                                    let tab_id = ui.make_persistent_id(("body_slider_category", profile_id.as_str()));
                                                    let mut category = ui.data(|d| d.get_temp::<BodySliderCategory>(tab_id)).unwrap_or_default();
                                                    theme::subtabs(ui, tab_id.with("tabs"), &mut category, &BODY_SLIDER_TABS);
                                                    ui.data_mut(|d| d.insert_temp(tab_id, category));

                                                    let mut body_changed = false;
                                                    let mut any_visible = false;
                                                    for (name, label, mut val, lo, hi) in sliders {
                                                        if category != BodySliderCategory::All && body_slider_category(&name, &label) != category {
                                                            continue;
                                                        }
                                                        any_visible = true;
                                                        let pct = format!("{:.0}%", val * 100.0);
                                                        ui.push_id((profile_id.as_str(), name.as_str()), |ui| {
                                                            if theme::slider(ui, &label, &mut val, lo..=hi, &pct).changed() {
                                                                this.saved
                                                                    .body_sliders_by_character
                                                                    .entry(profile_id.clone())
                                                                    .or_default()
                                                                    .insert(name.clone(), val);
                                                                body_changed = true;
                                                            }
                                                        });
                                                    }
                                                    if !any_visible {
                                                        theme::note(ui, "В этой категории нет слайдеров.");
                                                    }
                                                    ui.add_space(4.);
                                                    if theme::quiet(ui, "Сбросить по умолчанию").clicked() {
                                                        this.saved.body_sliders_by_character.remove(&profile_id);
                                                        body_changed = true;
                                                    }
                                                    if body_changed {
                                                        this.frame.invalidate();
                                                        changed = true;
                                                    }
                                                }
                                            });
                                            theme::card_title(ui, "Физика груди");
                                            theme::card(ui, |ui| {
                                                changed |= theme::toggle(ui, &mut this.physics.breasts, "Физика груди (тряска и инерция)").changed();
                                                if this.physics.breasts {
                                                    theme::fold(ui, "Тонкая настройка груди", |ui| {
                                                        changed |= tuning_sliders(ui, &mut this.physics.breasts_tuning);
                                                        if this.physics.breasts_tuning != Default::default() {
                                                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                                                if theme::quiet(ui, "Сбросить").clicked() {
                                                                    this.physics.breasts_tuning = Default::default();
                                                                    changed = true;
                                                                }
                                                            });
                                                        }
                                                    });
                                                }
                                            });
                                        }
                                        EngineSubtab::Lighting => {
                                            let mut light_changed = false;
                                            theme::card_title(ui, "Шейдерная сборка и стиль рендера");
                                            theme::card(ui, |ui| {
                                                let prev_preset = this.lighting.shader_preset;
                                                const SHADER_PRESETS: [(crate::profile::ShaderPreset, &str); 3] = [
                                                    (crate::profile::ShaderPreset::Model, "Родной шейдер модели (Auto / MToon)"),
                                                    (crate::profile::ShaderPreset::SoftRim, "Мягкий аниме-градиент (Soft Toon + SSS Rim)"),
                                                    (crate::profile::ShaderPreset::CrispCel, "Чёткий ступенчатый контур (Crisp Cel-Shade)"),
                                                ];
                                                theme::choices(ui, "Шейдерный пайплайн", &mut this.lighting.shader_preset, &SHADER_PRESETS);
                                                if this.lighting.shader_preset != prev_preset {
                                                    light_changed = true;
                                                }
                                                let preset_desc = match this.lighting.shader_preset {
                                                    crate::profile::ShaderPreset::Model => {
                                                        "Использует оригинальные параметры материалов самой модели (OpenANI Toon / VRM MToon) без переопределения."
                                                    }
                                                    crate::profile::ShaderPreset::SoftRim => {
                                                        "Плавный светотеневой переход, тёплое подповерхностное рассеивание кожи (SSS), объёмный контурный Depth-Rim и мягкое свечение."
                                                    }
                                                    crate::profile::ShaderPreset::CrispCel => {
                                                        "Контрастная двухтоновая cel-ступенька, чистое лицо без самозатенения, тонкий графитовый лайн и сдержанный нейтральный свет."
                                                    }
                                                };
                                                theme::note(ui, preset_desc);
                                            });
                                            let light_modified = this.lighting != crate::profile::LightingSettings::default();
                                            if theme::card_title_action(
                                                ui,
                                                "Источник света в сцене",
                                                light_modified.then_some("Сбросить освещение"),
                                            ) {
                                                this.lighting = crate::profile::LightingSettings::default();
                                                light_changed = true;
                                            }
                                            theme::card(ui, |ui| {
                                                ui.horizontal_top(|ui| {
                                                    ui.spacing_mut().item_spacing.x = 16.;
                                                    let pad_w = (ui.available_width() * 0.38).clamp(150., 210.);
                                                    let pad_size = egui::vec2(pad_w, 112.);
                                                    let (pad_rect, pad_resp) =
                                                        ui.allocate_exact_size(pad_size, egui::Sense::click_and_drag());
                                                    let inner = pad_rect.shrink(12.);
                                                    if (pad_resp.dragged() || pad_resp.clicked())
                                                        && pad_resp.interact_pointer_pos().is_some()
                                                    {
                                                        let pos = pad_resp.interact_pointer_pos().unwrap();
                                                        let nx = ((pos.x - inner.left()) / inner.width().max(1.)).clamp(0., 1.);
                                                        let ny = ((inner.bottom() - pos.y) / inner.height().max(1.)).clamp(0., 1.);
                                                        let new_az = nx * 360. - 180.;
                                                        let new_el = ny * 130. - 45.;
                                                        if !this.lighting.custom
                                                            || (new_az - this.lighting.azimuth).abs() > 0.05
                                                            || (new_el - this.lighting.elevation).abs() > 0.05
                                                        {
                                                            this.lighting.azimuth = new_az;
                                                            this.lighting.elevation = new_el;
                                                            this.lighting.custom = true;
                                                            light_changed = true;
                                                        }
                                                    }
                                                    let p = theme::palette();
                                                    let painter = ui.painter_at(pad_rect);
                                                    painter.rect_filled(pad_rect, 8., p.field);
                                                    painter.rect_stroke(
                                                        pad_rect,
                                                        8.0_f32,
                                                        egui::Stroke::new(1.0_f32, p.hairline),
                                                        egui::StrokeKind::Inside,
                                                    );
                                                    let c = inner.center();
                                                    let grid_stroke = egui::Stroke::new(1.0_f32, p.hairline);
                                                    painter.line_segment(
                                                        [Pos2::new(inner.left(), c.y), Pos2::new(inner.right(), c.y)],
                                                        grid_stroke,
                                                    );
                                                    painter.line_segment(
                                                        [Pos2::new(c.x, inner.top()), Pos2::new(c.x, inner.bottom())],
                                                        grid_stroke,
                                                    );
                                                    let dot_x = inner.left()
                                                        + ((this.lighting.azimuth + 180.) / 360.).clamp(0., 1.)
                                                            * inner.width();
                                                    let dot_y = inner.bottom()
                                                        - ((this.lighting.elevation + 45.) / 130.).clamp(0., 1.)
                                                            * inner.height();
                                                    let dot = Pos2::new(dot_x, dot_y);
                                                    painter.circle_filled(dot, 11., p.accent.gamma_multiply(0.22));
                                                    painter.circle_filled(dot, 5.5, p.accent);
                                                    painter.circle_stroke(dot, 5.5, egui::Stroke::new(1.5_f32, p.text));
                                                    ui.vertical(|ui| {
                                                        ui.spacing_mut().item_spacing.y = 8.;
                                                        let az_lbl = format!("{:+.0}°", this.lighting.azimuth);
                                                        if theme::slider(ui, "Горизонталь (азимут)", &mut this.lighting.azimuth, -180.0..=180.0, &az_lbl).changed() {
                                                            this.lighting.custom = true;
                                                            light_changed = true;
                                                        }
                                                        let el_lbl = format!("{:+.0}°", this.lighting.elevation);
                                                        if theme::slider(ui, "Высота источника", &mut this.lighting.elevation, -45.0..=85.0, &el_lbl).changed() {
                                                            this.lighting.custom = true;
                                                            light_changed = true;
                                                        }
                                                        theme::caption(ui, "Перетащите точку слева, чтобы повернуть свет вокруг персонажа.");
                                                    });
                                                });
                                            });
                                            theme::card_title(ui, "Яркость и тени");
                                            theme::card(ui, |ui| {
                                                let int_lbl = format!("{:.0}%", this.lighting.intensity * 100.);
                                                let amb_lbl = format!("{:.0}%", this.lighting.ambient * 100.);
                                                let (c1, c2) = theme::two_col(
                                                    ui,
                                                    |ui| theme::slider(ui, "Яркость света", &mut this.lighting.intensity, 0.25..=2.0, &int_lbl).changed(),
                                                    |ui| theme::slider(ui, "Фоновый свет", &mut this.lighting.ambient, 0.25..=2.0, &amb_lbl).changed(),
                                                );
                                                if c1 || c2 {
                                                    this.lighting.custom = true;
                                                    light_changed = true;
                                                }
                                                let sh_lbl = format!("{:.0}%", this.lighting.shadow_strength * 100.);
                                                let soft_lbl = format!("{:.0}%", this.lighting.shadow_softness * 100.);
                                                let (c3, c4) = theme::two_col(
                                                    ui,
                                                    |ui| theme::slider(ui, "Сила теней", &mut this.lighting.shadow_strength, 0.0..=2.0, &sh_lbl).changed(),
                                                    |ui| theme::slider(ui, "Мягкость теней", &mut this.lighting.shadow_softness, 0.25..=2.5, &soft_lbl).changed(),
                                                );
                                                if c3 || c4 {
                                                    this.lighting.custom = true;
                                                    light_changed = true;
                                                }
                                                let rim_lbl = format!("{:.0}%", this.lighting.rim_intensity * 100.);
                                                if theme::slider(ui, "Контурный свет (Rim)", &mut this.lighting.rim_intensity, 0.0..=2.0, &rim_lbl).changed() {
                                                    this.lighting.custom = true;
                                                    light_changed = true;
                                                }
                                                theme::rule(ui);
                                                if theme::toggle(ui, &mut this.lighting.wall_shadow, "Стена для тени сзади").changed() {
                                                    light_changed = true;
                                                }
                                                if this.lighting.wall_shadow {
                                                    let wd_lbl = format!("{:.2} м", this.lighting.wall_distance);
                                                    if theme::slider(ui, "Расстояние до стены", &mut this.lighting.wall_distance, 0.15..=2.50, &wd_lbl).changed() {
                                                        light_changed = true;
                                                    }
                                                }
                                            });
                                            if light_changed {
                                                this.frame.invalidate();
                                                changed = true;
                                            }
                                        }
                                        EngineSubtab::Misc => {
                                            theme::card_title(ui, "Контент и 18+");
                                            theme::card(ui, |ui| {
                                                let mut censor_filter = !this.state.hide_censor_bars;
                                                if theme::toggle(ui, &mut censor_filter, "Фильтр 18+ (плашки цензуры)").changed() {
                                                    this.state.hide_censor_bars = !censor_filter;
                                                    ctx.request_repaint();
                                                }
                                                theme::note(
                                                    ui,
                                                    "Когда включено, откровенные зоны на поддерживаемых нарядах закрываются плашками цензуры. Выключите, чтобы убрать плашки.",
                                                );
                                            });
                                            theme::card_title(ui, "Интерактивные элементы");
                                            theme::card(ui, |ui| {
                                                changed |= theme::toggle(
                                                    ui,
                                                    &mut this.physics.stockings_tear,
                                                    "Интерактивные колготки",
                                                )
                                                .changed();
                                                theme::note(
                                                    ui,
                                                    "Включает раздел «Колготки» (кнопка «Восстановить») в контекстном меню и интерактивный разрыв колготок касанием. По умолчанию отключено.",
                                                );
                                            });
                                        }
                                    }
                                    if changed {
                                        this.sync_runtime_capabilities();
                                        ctx.request_repaint();
                                    }
                                }
                                Avatar => {
                                    theme::card_title(ui, "Активный персонаж");
                                    theme::card(ui, |ui| {
                                        let active = this.saved.selected_asset(&this.state);
                                        let name = if this.saved.avatar_package.is_some() {
                                            this.state.wardrobe.name.clone()
                                        } else {
                                            active.and_then(Path::file_stem)
                                                .map_or_else(|| i18n::tr("Модель не загружена").into_owned(), |stem| stem.to_string_lossy().into_owned())
                                        };
                                        let kind_tag = if this.saved.avatar_package.is_some() {
                                            "Пакет персонажа"
                                        } else if active.is_some() {
                                            "Отдельная 3D-модель"
                                        } else {
                                            "Первый запуск"
                                        };
                                        ui.horizontal(|ui| {
                                            ui.label(egui::RichText::new(name).size(15.).strong().color(theme::text()));
                                            ui.add_space(6.);
                                            ui.label(egui::RichText::new(i18n::tr(kind_tag)).size(11.5).color(theme::subtle()));
                                        });
                                        if !this.loaded_path.is_empty() {
                                            theme::caption(ui, &this.loaded_path);
                                        } else {
                                            theme::note(ui, "Загрузите свою первую 3D-модель (VRM / GLB / FBX / .blend) или пакет персонажа.");
                                        }
                                    });

                                    if this.can_select_outfit() {
                                        theme::card_title(ui, "Одежда и наряды");
                                        theme::card(ui, |ui| {
                                            let cur_id = this.state.outfit_id().to_owned();
                                            let list: Vec<(String, String)> = this
                                                .state
                                                .wardrobe
                                                .outfits
                                                .iter()
                                                .map(|o| (o.id.clone(), o.name.clone()))
                                                .collect();
                                            let mut picked_row = None;
                                            for (idx, (oid, oname)) in list.iter().enumerate() {
                                                if theme::choice(ui, oname, oid == &cur_id).clicked() && oid != &cur_id {
                                                    picked_row = Some(idx);
                                                }
                                            }
                                            if let Some(row) = picked_row {
                                                this.choose(ctx, 1, row);
                                            }
                                        });
                                    }

                                    theme::card_title(ui, "Источник модели");
                                    theme::card(ui, |ui| {
                                        let busy = this.convert_job.is_some();
                                        ui.horizontal_wrapped(|ui| {
                                            if ui.add(theme::primary("Выбрать пакет…")).clicked() {
                                                this.open_avatar_files(PackageFiles);
                                            }
                                            if theme::button(ui, "Файл VRM / GLB…").clicked() {
                                                this.open_avatar_files(ModelFiles);
                                            }
                                            ui.add_enabled_ui(!busy, |ui| {
                                                if theme::button(
                                                    ui,
                                                    if busy { "Конвертация…" } else { "Конвертировать модель…" },
                                                )
                                                .clicked()
                                                {
                                                    this.start_model_conversion(ctx.clone());
                                                }
                                            });
                                        });
                                        if this.saved.avatar_package.is_some() {
                                            if theme::quiet(ui, "Отключить текущий пакет").clicked() {
                                                *avatar_choice = Some(AvatarSelection::Previous);
                                            }
                                        } else if let Some(path) = &this.last_package {
                                            if theme::quiet(ui, "Вернуть прошлый пакет")
                                                .on_hover_text(path.display().to_string())
                                                .clicked()
                                            {
                                                *avatar_choice = Some(AvatarSelection::Package(path.clone()));
                                            }
                                        }
                                        theme::note(
                                            ui,
                                            "Поддерживаются пакеты OpenANImates (.zip / папка), одиночные файлы VRM / GLB и автоконвертация .blend / .vrm / .fbx / .glb в OpenANI-1.",
                                        );
                                        if this.saved.avatar_package.is_none() && this.saved.launch_avatar.is_none() && this.saved.manual_override {
                                            theme::rule(ui);
                                            if theme::choice(ui, "Модель по текущему наряду", false).clicked() {
                                                *avatar_choice = Some(AvatarSelection::Outfit);
                                            }
                                        }
                                    });

                                    theme::card_title(ui, "Поведение");
                                    theme::card(ui, |ui| {
                                        theme::toggle(ui, &mut this.behavior.follow_cursor, "Следить взглядом за курсором");
                                        theme::note(ui, "Когда включено, персонаж следит глазами и головой за курсором при наведении.");
                                    });

                                    if !this.notice.is_empty() {
                                        ui.add_space(6.);
                                        theme::alert(ui, &this.notice);
                                    }
                                }
                                ModelFiles | PackageFiles => {
                                    let packages = this.settings_page == PackageFiles;
                                    theme::card(ui, |ui| {
                                        if let Some(path) = this.avatar_files.pick(ui, packages) {
                                            *avatar_choice = Some(if packages { AvatarSelection::Package(path) } else { AvatarSelection::File(path) });
                                        }
                                    });
                                    if !this.notice.is_empty() {
                                        ui.add_space(6.);
                                        theme::alert(ui, &this.notice);
                                    }
                                }
                                Dances => {
                                    theme::card_title(ui, "Источник библиотеки");
                                    theme::card(ui, |ui| {
                                        theme::caption(ui, if cfg!(feature = "packages") {
                                            "Каталог JSON, папка танцев или файл .me, .unity3d, .bundle"
                                        } else {
                                            "Каталог танцев · JSON"
                                        });
                                        theme::field(ui, &mut this.dance_path);
                                        ui.horizontal_wrapped(|ui| {
                                            if ui.add(theme::primary("Подключить")).clicked() {
                                                let result = std::path::absolute(this.dance_path.trim()).map_err(|e| e.to_string())
                                                    .and_then(|path| this.set_dance_catalog(Some(&path)));
                                                this.notice = result.err().unwrap_or_default();
                                            }
                                            if this.dance_catalog_path.is_some() && theme::button(ui, "Отключить").clicked() {
                                                this.notice = this.set_dance_catalog(None).err().unwrap_or_default();
                                            }
                                        });
                                        theme::rule(ui);
                                        theme::value_row(ui, "Танцев в библиотеке", |ui| {
                                            ui.label(egui::RichText::new(this.catalog.dances.len().to_string()).strong().color(theme::accent()));
                                        });
                                    });
                                    if !this.notice.is_empty() {
                                        ui.add_space(6.);
                                        theme::alert(ui, &this.notice);
                                    }
                                }
                                Dialog => {
                                    theme::card_title(ui, "Модель диалога");
                                    theme::card(ui, |ui| {
                                        this.models.dialog(ui, &this.chat, &mut this.state);
                                    });
                                    let has_instructions = !this.chat.dsh.system_instructions.trim().is_empty();
                                    if theme::card_title_action(
                                        ui,
                                        "Системные инструкции DSH",
                                        has_instructions.then_some("Очистить"),
                                    ) {
                                        this.chat.dsh.system_instructions.clear();
                                    }
                                    theme::card(ui, |ui| {
                                        theme::multiline(
                                            ui,
                                            &mut this.chat.dsh.system_instructions,
                                            "Например: Отвечай кратко, по-дружески, на русском. Перед правкой файлов уточняй план.",
                                            6,
                                        );
                                        theme::note(
                                            ui,
                                            "Передаются агенту DSH в каждом диалоге — задают стиль общения, характер и правила выполнения задач.",
                                        );
                                    });
                                }
                                Harness => {
                                    match this.harness_tab {
                                        HarnessSubtab::Providers => {
                                            theme::card_title(ui, "Подключение и провайдер");
                                            theme::card(ui, |ui| {
                                                #[cfg(target_os="android")]
                                                theme::caption(ui, "На Android доступен HTTP(S).");
                                                theme::choices(ui, "Тип харнесса", &mut this.state.harness, &[
                                                    #[cfg(not(target_os = "android"))]
                                                    ("dsh".into(), "DSH SDK"),
                                                    ("http".into(), "HTTP(S)"),
                                                    #[cfg(not(target_os = "android"))]
                                                    ("stdio".into(), "Программа"),
                                                ]);
                                                theme::rule(ui);
                                                if this.state.harness == "dsh" {
                                                    let cfg = &mut this.chat.dsh;
                                                    use crate::dsh::Route;
                                                    let previous_route = cfg.route;
                                                    theme::choices(ui, "Маршрут DSH", &mut cfg.route, &[
                                                        (Route::Registered, "Провайдер SDK"),
                                                        (Route::Compatible, "Совместимый API"),
                                                        (Route::Gpt, "GPT · OpenAI Codex"),
                                                    ]);
                                                    if previous_route != cfg.route {
                                                        cfg.api_key.clear();
                                                    }
                                                    match cfg.route {
                                                        Route::Registered => {
                                                            this.providers.providers(ui, cfg);
                                                        }
                                                        Route::Compatible => {
                                                            theme::caption(ui, "Базовый URL API (например, http://localhost:11434/v1)");
                                                            if theme::field(ui, &mut cfg.base_url).changed() {
                                                                cfg.api_key.clear();
                                                            }
                                                            theme::value_row(ui, "Окно контекста, токены", |ui| {
                                                                ui.add(egui::DragValue::new(&mut cfg.context_window).range(1..=u32::MAX));
                                                            });
                                                            theme::caption(ui, "API-ключ на этот запуск");
                                                            theme::secret(ui, &mut cfg.api_key);
                                                            theme::note(ui, "Для постоянного ключа задайте переменную OPENANIMATES_DSH_API_KEY перед запуском.");
                                                        }
                                                        Route::Gpt => {
                                                            theme::note(ui, "В официальной панели DSH выберите «Модели → openai-login».");
                                                            #[cfg(not(target_os = "android"))]
                                                            if this.account_panel.is_none() && theme::button(ui, "Открыть управление аккаунтом DSH").clicked() {
                                                                match crate::dsh::account::Panel::open(cfg.clone()) {
                                                                    Ok(panel) => this.account_panel = Some(panel),
                                                                    Err(e) => this.notice = e,
                                                                }
                                                            }
                                                        }
                                                    }
                                                    if cfg.route != Route::Registered && !cfg.stock() {
                                                        theme::alert(ui, "Для выбранного маршрута требуется штатный профиль DSH.");
                                                    }
                                                } else if this.state.harness == "stdio" {
                                                    theme::caption(ui, "Путь к программе JSON Lines");
                                                    theme::field(ui, &mut this.chat.executable);
                                                } else {
                                                    theme::caption(ui, "URL Chat Completions");
                                                    theme::field(ui, &mut this.chat.endpoint);
                                                    theme::toggle(ui, &mut this.chat.streaming, "Запрашивать поток ответа");
                                                }
                                                // Effective harness connection status
                                                theme::rule(ui);
                                                let harness_fp = this.harness_fingerprint();
                                                let validation_err = if this.state.harness == "dsh" {
                                                    this.chat.dsh.validate(&this.state.model)
                                                        .and_then(|_| this.chat.dsh.selection().map(|_| ()))
                                                        .err()
                                                } else if this.state.harness == "stdio" {
                                                    this.chat.executable.trim().is_empty()
                                                        .then(|| "Укажите путь к программе".to_owned())
                                                } else {
                                                    crate::chat::endpoint(&this.chat.endpoint).err()
                                                };
                                                let (h_label, h_color) = if let Some(err) = &validation_err {
                                                    (format!("Не настроено: {err}"), egui::Color32::from_rgb(220, 90, 90))
                                                } else if this.chat.busy() {
                                                    ("Запрос к модели выполняется…".to_owned(), theme::accent())
                                                } else if let Some((fp, res)) = &this.harness_reply_status {
                                                    if *fp == harness_fp {
                                                        match res {
                                                            Ok(()) => ("Последний ответ получен".to_owned(), theme::accent()),
                                                            Err(e) => (format!("Ошибка запроса: {e}"), egui::Color32::from_rgb(220, 90, 90)),
                                                        }
                                                    } else {
                                                        ("Настроено · не проверялось".to_owned(), theme::subtle())
                                                    }
                                                } else {
                                                    ("Настроено · не проверялось".to_owned(), theme::subtle())
                                                };
                                                theme::value_row(ui, "Статус харнесса", |ui| {
                                                    ui.label(egui::RichText::new(h_label).strong().color(h_color));
                                                });
                                                #[cfg(not(target_os = "android"))]
                                                if this.state.harness == "dsh" {
                                                    let probing = this.dsh_probe.is_some();
                                                    let probe_text = if probing {
                                                        ("Проверка DSH SDK…".to_owned(), theme::subtle())
                                                    } else if let Some((fp, res)) = &this.dsh_probe_result {
                                                        if *fp == harness_fp {
                                                            match res {
                                                                Ok(info) => (format!("DSH handshake ОК · {info}"), theme::accent()),
                                                                Err(e) => (format!("Ошибка DSH: {e}"), egui::Color32::from_rgb(220, 90, 90)),
                                                            }
                                                        } else {
                                                            ("Handshake не проверялся для текущих настроек".to_owned(), theme::subtle())
                                                        }
                                                    } else {
                                                        ("Handshake не проверялся".to_owned(), theme::subtle())
                                                    };
                                                    theme::value_row(ui, "DSH SDK", |ui| {
                                                        ui.label(egui::RichText::new(probe_text.0).strong().color(probe_text.1));
                                                        if !probing && validation_err.is_none() && theme::button(ui, "Проверить DSH").clicked() {
                                                            let cfg = this.chat.dsh.clone();
                                                            let model = this.state.model.clone();
                                                            let fp = harness_fp.clone();
                                                            let (tx, rx) = std::sync::mpsc::channel();
                                                            std::thread::Builder::new().name("dsh-probe".into()).spawn(move || {
                                                                let res = tokio::runtime::Builder::new_current_thread()
                                                                    .enable_all()
                                                                    .build()
                                                                    .map_err(|e| e.to_string())
                                                                    .and_then(|rt| rt.block_on(crate::dsh::probe(&cfg, &model)))
                                                                    .map(|v| {
                                                                        let rt_name = v["runtime"].as_str().unwrap_or("dsh");
                                                                        let prov = v["provider"].as_str().unwrap_or("");
                                                                        format!("{rt_name} / {prov}")
                                                                    });
                                                                let _ = tx.send(res);
                                                            }).ok();
                                                            this.dsh_probe = Some((fp, rx));
                                                        }
                                                    });
                                                }
                                                #[cfg(not(target_os = "android"))]
                                                if let Some(panel) = &mut this.account_panel {
                                                    use crate::dsh::account::Status;
                                                    let prefix = match panel.status() {
                                                        Status::Starting => "Запуск панели DSH…".into(),
                                                        Status::Ready(origin) => format!("Панель DSH доступна: {origin}"),
                                                        Status::Finished(_) => "Панель DSH закрыта".into(),
                                                    };
                                                    theme::rule(ui);
                                                    theme::caption(ui, if panel.stopping() { "Остановка панели DSH…" } else { &prefix });
                                                    if !panel.stopping() && theme::button(ui, "Закрыть панель DSH").clicked() { panel.stop(); }
                                                }
                                            });
                                        }
                                        HarnessSubtab::Runtime => {
                                            let cfg = &mut this.chat.dsh;
                                            theme::card_title(ui, "Среда запуска DSH");
                                            theme::card(ui, |ui| {
                                                if cfg.stock() {
                                                    use crate::dsh::Runtime;
                                                    theme::choices(ui, "Среда запуска", &mut cfg.runtime, &[
                                                        (Runtime::Auto, "Автоматически"),
                                                        (Runtime::Portable, "Комплект приложения"),
                                                        (Runtime::Path, "Внешний dsh (PATH)"),
                                                    ]);
                                                    if cfg.runtime != Runtime::Path {
                                                        theme::caption(ui, "Каталог runtime DSH (пусто для комплекта рядом с приложением)");
                                                        let mut path = cfg.runtime_dir.as_deref()
                                                            .map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                                                        if theme::field(ui, &mut path).changed() {
                                                            cfg.runtime_dir = (!path.trim().is_empty()).then(|| path.trim().into());
                                                        }
                                                    }
                                                }
                                                match cfg.selection() {
                                                    Ok(launch) => {
                                                        theme::caption(ui, &format!("Запуск: {}", launch.program.display()));
                                                        if let Some(js) = launch.entrypoint {
                                                            theme::caption(ui, &js.display().to_string());
                                                        }
                                                    }
                                                    Err(e) => { theme::alert(ui, &e.to_string()); }
                                                }
                                                if let Some(dir) = &this.chat.dsh_directory {
                                                    theme::caption(ui, &format!("Локальная сессия DSH: {}", dir.display()));
                                                }
                                                #[cfg(all(feature = "desktop", target_os = "linux"))]
                                                theme::fold(ui, "Каналы агентских сессий", |ui| {
                                                    theme::caption(ui, "Приватный сокет из профиля DSH · /агенты, /агент ИМЯ, /передай ИМЯ: текст");
                                                    for (id, path) in &cfg.agent_channels {
                                                        theme::caption(ui, &format!("{id} · {}", path.display()));
                                                    }
                                                });
                                            });
                                            theme::card_title(ui, "Программа и профиль DSH");
                                            theme::card(ui, |ui| {
                                                theme::caption(ui, "Программа DSH");
                                                theme::field(ui, &mut cfg.program);
                                                theme::caption(ui, "Аргументы запуска");
                                                let mut remove = None;
                                                for (i, arg) in cfg.args.iter_mut().enumerate() {
                                                    if theme::removable(ui, "Удалить аргумент", |ui| { theme::field(ui, arg); }) { remove = Some(i); }
                                                }
                                                if let Some(i) = remove { cfg.args.remove(i); }
                                                if theme::quiet(ui, "+ Добавить аргумент").clicked() { cfg.args.push(String::new()); }
                                                theme::rule(ui);
                                                theme::toggle(ui, &mut cfg.custom, "Использовать свой профиль без патча компаньона");
                                                theme::note(ui, if cfg.stock() {
                                                    "Штатный профиль изолирует DSH_HOME рядом с профилем пользователя и управляет плагинами через вкладки «Плагины» и «Инструменты»."
                                                } else {
                                                    "Своя программа запускается с выбранными аргументами, собственным DSH_HOME и правами пользователя. Опции MCP доступны во вкладке «Инструменты»."
                                                });
                                            });
                                        }
                                        HarnessSubtab::Plugins => {
                                            let is_dsh = this.state.harness == "dsh";
                                            let dsh_stock = this.chat.dsh.stock();
                                            let custom_mcp = this.chat.dsh.custom_memory_mcp;

                                            theme::card(ui, |ui| {
                                                theme::note(
                                                    ui,
                                                    "Плагины компаньона касаются самой 3D-модельки: она знает, что её трогают, знает своего персонажа, наряд, позу и ведёт личную память.\nПлагины агента — общие инструменты: управление ПК, файлы, терминал, MCP и агентская LLM Wiki.",
                                                );
                                            });

                                            theme::card_title(ui, "Плагины компаньона");
                                            theme::card(ui, |ui| {
                                                let model_name = this.state.wardrobe.name.as_str();
                                                theme::value_row(ui, "Моделька, наряд и касания (avatar-state)", |ui| {
                                                    ui.label(egui::RichText::new(i18n::tr("Включён")).strong().color(theme::accent()));
                                                });
                                                theme::note(
                                                    ui,
                                                    &format!("Активная модель: {model_name}. Передаёт агенту имя персонажа, путь к модели, текущий наряд, позу, эмоции и недавние касания."),
                                                );
                                                theme::rule(ui);
                                                let cfg = &mut this.chat.memory;
                                                theme::toggle(ui, &mut cfg.companion_enabled, "Память компаньона (личная)");
                                                theme::note(
                                                    ui,
                                                    "Отдельная память персонажа (scope='companion'): личные события, касания, предпочтения и история общения с ней.",
                                                );
                                                if cfg.companion_enabled {
                                                    theme::rule(ui);
                                                    theme::toggle(ui, &mut cfg.desktop, "Разрешить доступ к памяти в этом клиенте и CLI");
                                                    theme::rule(ui);
                                                    theme::caption(ui, "Абсолютный путь к папке памяти компаньона");
                                                    let mut cpath = cfg.companion_repo.to_string_lossy().into_owned();
                                                    if theme::field(ui, &mut cpath).changed() { cfg.companion_repo = cpath.into(); }
                                                    if cfg.desktop && cfg.companion_repo.as_os_str().is_empty() {
                                                        theme::alert(ui, "Укажите абсолютный путь к папке для памяти компаньона.");
                                                    }
                                                }
                                            });

                                            theme::card_title(ui, "Плагины агента");
                                            theme::card(ui, |ui| {
                                                let cfg = &mut this.chat.memory;
                                                theme::toggle(ui, &mut cfg.enabled, "Память агента · LLM Wiki (ani-memory)");
                                                theme::note(
                                                    ui,
                                                    "Отдельная база знаний агента (scope='agent'): Markdown-вики, проекты и общие рабочие заметки между сессиями.",
                                                );
                                                if cfg.enabled {
                                                    theme::rule(ui);
                                                    theme::toggle(ui, &mut cfg.desktop, "Разрешить доступ к памяти в этом клиенте и CLI");
                                                    theme::rule(ui);
                                                    theme::caption(ui, "Абсолютный путь к папке LLM Wiki агента");
                                                    let mut path = cfg.repo.to_string_lossy().into_owned();
                                                    if theme::field(ui, &mut path).changed() { cfg.repo = path.into(); }
                                                    if cfg.desktop && cfg.repo.as_os_str().is_empty() {
                                                        theme::alert(ui, "Укажите абсолютный путь к папке Markdown-вики агента.");
                                                    }
                                                    if is_dsh && !dsh_stock && cfg.desktop && !custom_mcp {
                                                        theme::alert(ui, "В «Инструменты → MCP» включите «Профиль подключает MCP личной памяти», чтобы DSH получал инструменты вики.");
                                                    }
                                                }
                                                #[cfg(target_os = "linux")]
                                                {
                                                    theme::rule(ui);
                                                    theme::toggle(
                                                        ui,
                                                        &mut this.chat.dsh.desktop_launcher,
                                                        "Запуск приложений ПК (desktop_launcher)",
                                                    );
                                                    let cfg_path = crate::dsh::desktop::config_path();
                                                    theme::note(
                                                        ui,
                                                        &format!(
                                                            "MCP-инструмент запуска программ Linux (терминал, браузер и любые назначенные приложения). Агент может сам спрашивать путь и сохранять их в {}.",
                                                            cfg_path.display()
                                                        ),
                                                    );
                                                }
                                                if !is_dsh {
                                                    theme::rule(ui);
                                                    theme::note(ui, "Харнесс DSH не выбран — агентские плагины DSH сейчас не используются.");
                                                } else if !dsh_stock {
                                                    theme::rule(ui);
                                                    theme::value_row(ui, "Агентские плагины DSH", |ui| {
                                                        ui.label(egui::RichText::new(i18n::tr("Управляется вашим профилем DSH")).strong().color(theme::accent()));
                                                    });
                                                    theme::note(ui, "Подключён свой профиль DSH: активные плагины определяются самим DSH и не переопределяются списком OpenANImates.");
                                                } else {
                                                    theme::rule(ui);
                                                    theme::note(ui, "Общие тулы агента (управление ПК, файлы, терминал, MCP). Детальные опции кода и MCP также доступны во вкладке «Инструменты».");
                                                    if theme::quiet(ui, "Сбросить всё к настройкам DSH").clicked() {
                                                        this.chat.dsh.reset_plugin_overrides();
                                                    }
                                                    for &(id, label, desc) in crate::dsh::PLUGINS.iter() {
                                                        theme::rule(ui);
                                                        let current = this.chat.dsh.plugin_override(id);
                                                        let mut enabled = current.unwrap_or(true);
                                                        if theme::toggle(ui, &mut enabled, label).changed() {
                                                            this.chat.dsh.set_plugin_override(id, Some(enabled));
                                                        }
                                                        let state_hint = match current {
                                                            None => "по умолчанию DSH",
                                                            Some(true) => "включён вручную",
                                                            Some(false) => "выключен вручную",
                                                        };
                                                        theme::note(ui, &format!("{desc} ({id} · {state_hint})"));
                                                    }
                                                }
                                            });
                                        }
                                        HarnessSubtab::Tools => {
                                            let is_dsh = this.state.harness == "dsh";
                                            let dsh_stock = this.chat.dsh.stock();
                                            let is_mcp_plugin = |id: &str| id.starts_with("mcp-");

                                            theme::card_title(ui, "Код и терминал");
                                            theme::card(ui, |ui| {
                                                if !is_dsh {
                                                    theme::note(ui, "Харнесс DSH не выбран — инструменты кода и терминала сейчас не используются.");
                                                } else if !dsh_stock {
                                                    theme::value_row(ui, "Инструменты кода", |ui| {
                                                        ui.label(egui::RichText::new(i18n::tr("Управляется профилем DSH")).strong().color(theme::accent()));
                                                    });
                                                    theme::note(ui, "В своём профиле DSH набор инструментов файловой системы и терминала задаётся самим профилем.");
                                                } else {
                                                    theme::note(ui, "Управление доступом агента к файлам, рабочей директории и терминалу.");
                                                    if theme::quiet(ui, "Сбросить всё к настройкам DSH").clicked() {
                                                        this.chat.dsh.reset_plugin_overrides();
                                                    }
                                                    for &(id, label, desc) in crate::dsh::PLUGINS.iter().filter(|(id, _, _)| !is_mcp_plugin(id)) {
                                                        theme::rule(ui);
                                                        let current = this.chat.dsh.plugin_override(id);
                                                        let mut next = current;
                                                        theme::choices(ui, label, &mut next, &[
                                                            (None, "По умолчанию DSH"),
                                                            (Some(true), "Вкл"),
                                                            (Some(false), "Выкл"),
                                                        ]);
                                                        if next != current {
                                                            this.chat.dsh.set_plugin_override(id, next);
                                                        }
                                                        theme::note(ui, &format!("{desc} ({id})"));
                                                    }
                                                }
                                            });

                                            theme::card_title(ui, "MCP");
                                            theme::card(ui, |ui| {
                                                let agent_mem = this.chat.memory.enabled && this.chat.memory.desktop;
                                                let comp_mem = this.chat.memory.companion_enabled && this.chat.memory.desktop;
                                                theme::value_row(ui, "avatar-state (моделька, наряд, касания)", |ui| {
                                                    ui.label(egui::RichText::new(i18n::tr("Включён")).strong().color(theme::accent()));
                                                });
                                                #[cfg(target_os = "linux")]
                                                {
                                                    theme::rule(ui);
                                                    theme::value_row(ui, "desktop_launcher (запуск приложений ПК)", |ui| {
                                                        let (txt, col) = if this.chat.dsh.desktop_launcher {
                                                            ("Включён", theme::accent())
                                                        } else {
                                                            ("Выключен", theme::subtle())
                                                        };
                                                        ui.label(egui::RichText::new(txt).strong().color(col));
                                                    });
                                                    theme::note(
                                                        ui,
                                                        &format!(
                                                            "Конфиг приложений: {} (переключается в «Плагины → Плагины агента»).",
                                                            crate::dsh::desktop::config_path().display()
                                                        ),
                                                    );
                                                }
                                                theme::rule(ui);
                                                theme::value_row(ui, "ani-memory · Память компаньона (companion)", |ui| {
                                                    let (txt, col) = if comp_mem {
                                                        ("Включён", theme::accent())
                                                    } else {
                                                        ("Выключен", theme::subtle())
                                                    };
                                                    ui.label(egui::RichText::new(txt).strong().color(col));
                                                });
                                                theme::rule(ui);
                                                theme::value_row(ui, "ani-memory · Память агента / LLM Wiki (agent)", |ui| {
                                                    let (txt, col) = if agent_mem {
                                                        ("Включён", theme::accent())
                                                    } else {
                                                        ("Выключен", theme::subtle())
                                                    };
                                                    ui.label(egui::RichText::new(txt).strong().color(col));
                                                });
                                                theme::note(ui, "Включение и пути папок для обеих систем памяти настраиваются на вкладке «Плагины».");
                                                if is_dsh && !dsh_stock {
                                                    theme::rule(ui);
                                                    theme::toggle(ui, &mut this.chat.dsh.custom_memory_mcp, "Профиль подключает MCP личной памяти");
                                                }
                                                if is_dsh && dsh_stock {
                                                    for &(id, label, desc) in crate::dsh::PLUGINS.iter().filter(|(id, _, _)| is_mcp_plugin(id)) {
                                                        theme::rule(ui);
                                                        let current = this.chat.dsh.plugin_override(id);
                                                        let mut next = current;
                                                        theme::choices(ui, label, &mut next, &[
                                                            (None, "По умолчанию DSH"),
                                                            (Some(true), "Вкл"),
                                                            (Some(false), "Выкл"),
                                                        ]);
                                                        if next != current {
                                                            this.chat.dsh.set_plugin_override(id, next);
                                                        }
                                                        theme::note(ui, &format!("{desc} ({id})"));
                                                    }
                                                }
                                            });
                                        }
                                        HarnessSubtab::Telegram => {
                                            let cfg = &mut this.chat.memory;
                                            theme::card_title(ui, "Telegram-шлюз");
                                            theme::card(ui, |ui| {
                                                theme::toggle(ui, &mut cfg.telegram_enabled, "Включить Telegram-шлюз");
                                                theme::note(
                                                    ui,
                                                    "Шлюз позволяет общаться с персонажем прямо внутри Telegram.",
                                                );
                                                if cfg.telegram_enabled {
                                                    theme::rule(ui);
                                                    theme::caption(ui, "Разрешённые Telegram ID с доступом к боту");
                                                    let mut remove = None;
                                                    for (i, id) in cfg.telegram_ids.iter_mut().enumerate() {
                                                        if theme::removable(ui, "Убрать аккаунт", |ui| {
                                                            ui.add(egui::DragValue::new(id).range(1..=i64::MAX));
                                                        }) { remove = Some(i); }
                                                    }
                                                    if let Some(i) = remove { cfg.telegram_ids.remove(i); }
                                                    if theme::quiet(ui, "+ Добавить мой Telegram ID").clicked() { cfg.telegram_ids.push(0); }
                                                }
                                            });
                                        }
                                    }
                                    if !this.notice.is_empty() {
                                        ui.add_space(6.);
                                        theme::alert(ui, &this.notice);
                                    }
                                }
                                Voice => {
                                    #[cfg(feature = "desktop")]
                                    {
                                        theme::card_title(ui, "Управление");
                                        theme::card(ui, |ui| {
                                            theme::toggle(ui, &mut this.global_ptt, "Правый Alt для чата и микрофона");
                                            theme::caption(ui, "Нажмите для текста, удерживайте для записи голоса. В активном окне также работает F9.");
                                            theme::rule(ui);
                                            theme::toggle(ui, &mut this.speech.hands_free, "Разговор без кнопки");
                                            theme::rule(ui);
                                            theme::toggle(ui, &mut this.speech.settings.speak_replies, "Озвучивать ответы");
                                        });
                                        theme::card_title(ui, "Актуальное состояние аудио");
                                        theme::card(ui, |ui| {
                                            this.speech.status_ui(ui);
                                        });
                                        theme::card_title(ui, "Распознавание речи (STT)");
                                        theme::card(ui, |ui| {
                                            this.speech.recognition_ui(ui);
                                        });
                                        theme::card_title(ui, "Озвучка (TTS)");
                                        theme::card(ui, |ui| {
                                            this.speech.synthesis_ui(ui);
                                            this.speech.timings_ui(ui);
                                        });
                                        theme::card_title(ui, "OpenANI-1 · анимация в реальном времени");
                                        theme::card(ui, |ui| {
                                            this.live_settings(ui);
                                        });
                                    }
                                    #[cfg(not(feature = "desktop"))]
                                    theme::card(ui, |ui| {
                                        theme::caption(ui, "Голос доступен в настольной сборке.");
                                    });
                                }
                            }
                        });
                };

                let search_words: Vec<String> = self
                    .settings_search
                    .split_whitespace()
                    .map(|w| w.to_lowercase())
                    .collect();
                let searching = !search_words.is_empty();
                let mut picked_entry: Option<&SettingsSearchEntry> = None;
                if wide {
                    let sidebar_w = 212.;
                    let content_w = (inner_w - sidebar_w - 1.).max(280.);
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.;
                        let side_resp = theme::sidebar_frame().show(ui, |ui| {
                            ui.set_width(sidebar_w - 20.);
                            ui.set_min_height(inner_h - 24.);
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 4.;
                                ui.add_space(2.);
                                ui.horizontal(|ui| {
                                    ui.add_space(8.);
                                    ui.label(egui::RichText::new("OpenANImates").size(15.).strong().color(theme::text()));
                                });
                                ui.add_space(6.);
                                let search_resp = theme::search_field(ui, &mut self.settings_search, "Поиск настроек…");
                                drag_blockers.push(search_resp.rect);
                                ui.add_space(4.);
                                theme::rule(ui);
                                ui.add_space(4.);

                                let list_h = (inner_h - 166.).max(140.);
                                egui::ScrollArea::vertical()
                                    .id_salt("settings_sidebar_scroll")
                                    .max_height(list_h)
                                    .auto_shrink([false, false])
                                    .show(ui, |ui| {
                                        ui.spacing_mut().item_spacing.y = 4.;
                                        if searching {
                                            let matches: Vec<&SettingsSearchEntry> = SETTINGS_SEARCH
                                                .iter()
                                                .filter(|e| e.matches(&search_words))
                                                .collect();
                                            if search_resp.lost_focus()
                                                && ui.input(|i| i.key_pressed(Key::Enter))
                                            {
                                                if let Some(first) = matches.first() {
                                                    picked_entry = Some(first);
                                                }
                                            }
                                            if matches.is_empty() {
                                                ui.add_space(8.);
                                                ui.horizontal(|ui| {
                                                    ui.add_space(8.);
                                                    ui.label(
                                                        egui::RichText::new(i18n::tr("Ничего не найдено"))
                                                            .size(12.)
                                                            .color(theme::muted()),
                                                    );
                                                });
                                            } else {
                                                for entry in matches {
                                                    let is_active = self.settings_page == entry.page
                                                        && entry.scene.is_none_or(|s| self.scene_tab == s)
                                                        && entry.engine.is_none_or(|e| self.engine_tab == e)
                                                        && entry.harness.is_none_or(|h| self.harness_tab == h);
                                                    if theme::search_result_row(
                                                        ui,
                                                        entry.title,
                                                        entry.section,
                                                        is_active,
                                                    )
                                                    .clicked()
                                                    {
                                                        picked_entry = Some(entry);
                                                    }
                                                }
                                            }
                                        } else {
                                            for (page, icon, label) in tabs {
                                                if theme::sidebar_tab(ui, icon, label, active_tab == page).clicked() {
                                                    self.settings_page = page;
                                                }
                                            }
                                        }
                                    });

                                ui.add_space(4.);
                                theme::rule(ui);
                                ui.add_space(4.);
                                let (lang_changed, lang_rect) = theme::language_switcher(ui, &mut self.ui_language);
                                drag_blockers.push(lang_rect);
                                if lang_changed {
                                    i18n::set_language(self.ui_language);
                                    ctx.request_repaint();
                                }
                            });
                        }).response;
                        if let Some(entry) = picked_entry.take() {
                            self.settings_page = entry.page;
                            if let Some(sub) = entry.scene {
                                self.scene_tab = sub;
                            }
                            if let Some(sub) = entry.engine {
                                self.engine_tab = sub;
                            }
                            if let Some(sub) = entry.harness {
                                self.harness_tab = sub;
                            }
                        }
                        let div_x = side_resp.rect.right();
                        ui.painter().vline(
                            div_x,
                            side_resp.rect.y_range(),
                            egui::Stroke::new(1_f32, theme::hairline()),
                        );
                        egui::Frame::NONE
                            .inner_margin(egui::Margin::symmetric(20, 14))
                            .show(ui, |ui| {
                                ui.set_width((content_w - 40.).max(240.));
                                ui.set_min_height((inner_h - 28.).max(200.));
                                ui.vertical(|ui| {
                                    render_content(self, ui, &mut avatar_choice, &mut close);
                                });
                            });
                    });
                } else {
                    egui::Frame::NONE
                        .inner_margin(egui::Margin::symmetric(14, 12))
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                let (lang_changed, lang_rect) = theme::language_switcher(ui, &mut self.ui_language);
                                drag_blockers.push(lang_rect);
                                if lang_changed {
                                    i18n::set_language(self.ui_language);
                                    ctx.request_repaint();
                                }
                                ui.add_space(4.);
                                let search_resp = theme::search_field(ui, &mut self.settings_search, "Поиск настроек…");
                                drag_blockers.push(search_resp.rect);
                                ui.add_space(4.);
                                if searching {
                                    let matches: Vec<&SettingsSearchEntry> = SETTINGS_SEARCH
                                        .iter()
                                        .filter(|e| e.matches(&search_words))
                                        .collect();
                                    if search_resp.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                                        if let Some(first) = matches.first() {
                                            picked_entry = Some(first);
                                        }
                                    }
                                    ui.horizontal_wrapped(|ui| {
                                        if matches.is_empty() {
                                            ui.label(
                                                egui::RichText::new(i18n::tr("Ничего не найдено"))
                                                    .size(12.)
                                                    .color(theme::muted()),
                                            );
                                        } else {
                                            for entry in matches {
                                                let label = i18n::tr(entry.title);
                                                if ui.selectable_label(self.settings_page == entry.page, label.as_ref()).clicked() {
                                                    picked_entry = Some(entry);
                                                }
                                            }
                                        }
                                    });
                                } else {
                                    ui.horizontal_wrapped(|ui| {
                                        for (page, _, label) in tabs {
                                            if ui.selectable_label(active_tab == page, i18n::tr(label).as_ref()).clicked() {
                                                self.settings_page = page;
                                            }
                                        }
                                    });
                                }
                                if let Some(entry) = picked_entry.take() {
                                    self.settings_page = entry.page;
                                    if let Some(sub) = entry.scene {
                                        self.scene_tab = sub;
                                    }
                                    if let Some(sub) = entry.engine {
                                        self.engine_tab = sub;
                                    }
                                    if let Some(sub) = entry.harness {
                                        self.harness_tab = sub;
                                    }
                                }
                                ui.add_space(6.);
                                render_content(self, ui, &mut avatar_choice, &mut close);
                            });
                        });
                }
            }));
        // The panel is clamped to this viewport, so dragging it only slides a few centimetres
        // inside the window. A drag on its title bar therefore moves the whole OS window — but
        // only when the panel really sits inside a small window. In a fullscreen transparent
        // overlay the OS window *is* the screen, so the egui area moves instead (see `movable`
        // above) and this path stays off.
        if move_os_window {
            let header = Rect::from_min_size(
                shown.response.rect.min,
                egui::vec2(
                    (shown.response.rect.width() - PANEL_DRAG_CLOSE_GUARD).max(24.),
                    PANEL_DRAG_STRIP_H,
                ),
            );
            let pointer = ctx.input(|i| i.pointer.interact_pos());
            let primary_down = ctx.input(|i| i.pointer.primary_down());
            let over_control = pointer.is_some_and(|p| {
                drag_blockers.iter().any(|r| r.expand(2.).contains(p))
            });
            let on_header = pointer.is_some_and(|p| header.contains(p)) && !over_control;

            if !primary_down {
                self.panel_drag = None;
                self.panel_press = None;
            } else if self.panel_drag.is_none()
                && self.panel_press.is_none()
                && on_header
                && !editing
                && ctx.input(|i| i.pointer.primary_pressed())
            {
                match (
                    ctx.input(|i| i.viewport().outer_rect),
                    self.global_cursor(ctx),
                ) {
                    // Root-cursor move: sampled in virtual-desktop coordinates, so the window crosses
                    // monitors 1:1 without feeding its own motion back into the sample.
                    (Some(outer), Some(origin)) => self.panel_drag = Some((outer.min, origin)),
                    // No root-cursor backend (Wayland, macOS): arm the drag and let the pointer move
                    // first, so a plain click in the strip is never swallowed by the compositor.
                    _ => self.panel_press = pointer,
                }
            } else if let (Some(press), Some(p), None) =
                (self.panel_press, pointer, self.wayland_drag_started)
            {
                if press.distance(p) >= 4. {
                    self.wayland_drag_started = Some(Instant::now());
                    ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                    ctx.request_repaint();
                }
            } else if let (Some((origin, start)), Some(cursor)) =
                (self.panel_drag, self.global_cursor(ctx))
            {
                ctx.send_viewport_cmd(ViewportCommand::OuterPosition(origin + (cursor - start)));
                ctx.request_repaint();
            }
        } else {
            self.panel_drag = None;
            self.panel_press = None;
        }
        if let Some(choice) = avatar_choice {
            match self.select_avatar(ctx, choice) {
                Ok(()) => { self.settings_page = Avatar; self.notice.clear(); }
                Err(error) => self.notice = error,
            }
        }
        let outside_click = now - opened > 0.15
            && ctx.input(|i| i.pointer.primary_pressed() && i.pointer.interact_pos().is_some_and(|p| !shown.response.rect.contains(p)));
        if self.mesh.is_none() {
            if close {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
        } else if close || outside_click {
            self.settings = false;
        }
        if self.settings {
            self.ui_rects.push(shown.response.rect.expand(4.));
        }
    }

    fn chat_ui(&mut self, ctx: &egui::Context, alt_down: bool, release_tap: Option<bool>) {
        self.models.poll(ctx, &self.chat, &mut self.state);
        if self.state.harness != "dsh" { self.chat_screen = false; }
        let mut send = false;
        let now = Instant::now();
        if alt_down && !self.settings {
            let start = *self.alt_started.get_or_insert(now);
            if now - start >= ALT_HOLD {
                #[cfg(feature = "desktop")]
                { self.alt_recording = !self.speech.hands_free; }
            } else {
                ctx.request_repaint_after(ALT_HOLD - (now - start));
            }
        } else {
            let start = self.alt_started.take();
            let tapped = release_tap.unwrap_or_else(|| start.is_some_and(|at| now - at < ALT_HOLD));
            if !self.settings && !self.alt_recording && tapped {
                if self.chatting && (!self.draft.trim().is_empty() || self.chat_screen) {
                    send = true;
                } else {
                    self.chatting = !self.chatting;
                }
                if self.chatting {
                    self.menu = None;
                    self.focus_draft = true;
                    let t = ctx.input(|i| i.time);
                    ctx.data_mut(|d| d.insert_temp(egui::Id::new("chat opened"), t));
                }
            }
            if self.alt_recording && self.chatting { self.focus_draft = true; }
            self.alt_recording = false;
        }
        #[cfg(feature = "desktop")]
        let allow_event = !self.speech.active();
        #[cfg(not(feature = "desktop"))]
        let allow_event = true;
        if allow_event {
            match self.chat.notify_events(&self.state) {
                Err(e) => eprintln!("[chat] event error: {e}"),
                #[cfg(feature = "desktop")]
                Ok(true) => {
                    self.speech.turn.reset("interaction");
                    self.speech.turn.metrics.request_ms = Some(0);
                }
                _ => {}
            }
            if let Some(delay) = self.chat.wardrobe_delay(&self.state) {
                ctx.request_repaint_after(delay);
            }
        }
        #[cfg(feature = "desktop")]
        let completed = self
            .speech
            .advance(ctx, &mut self.chat, &mut self.state, self.chatting, self.alt_recording);
        #[cfg(feature = "desktop")]
        if let Some(error) = self.speech.input_error.take() {
            eprintln!("[speech] {error}");
        }
        #[cfg(not(feature = "desktop"))]
        let completed = self.chat.poll();
        #[cfg(not(target_os = "android"))]
        if let Some((fp, rx)) = &self.dsh_probe {
            match rx.try_recv() {
                Ok(res) => {
                    self.dsh_probe_result = Some((fp.clone(), res));
                    self.dsh_probe = None;
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.dsh_probe_result = Some((fp.clone(), Err("Поток проверки DSH завершился".into())));
                    self.dsh_probe = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ctx.request_repaint_after(Duration::from_millis(80));
                }
            }
        }
        if let Some(result) = completed {
            let harness_fp = self.harness_fingerprint();
            match result {
                Ok(text) => {
                    eprintln!("[chat] reply received ({} chars)", text.chars().count());
                    self.harness_reply_status = Some((harness_fp, Ok(())));
                    self.chat_status.clear();
                }
                Err(e) => {
                    eprintln!("[chat] turn error: {e}");
                    self.harness_reply_status = Some((harness_fp, Err(e.clone())));
                    self.notice = e;
                    self.chat_status.clear();
                }
            }
        }
        if self.chat.busy() {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
        #[cfg(feature = "desktop")]
        let listening = self.speech.recording();
        #[cfg(not(feature = "desktop"))]
        let listening = false;
        if !self.chatting && !self.alt_recording && !listening { return; }
        // Render the floating composer directly inside the main transparent overlay window rather
        // than spawning a secondary fullscreen viewport (which blacks out Linux compositors and
        // traps input). Registering only the pill/card rects in `ui_rects` keeps the desktop clear.
        if self.chatting && self.focus_draft {
            ctx.send_viewport_cmd(ViewportCommand::Focus);
        }
        self.compose(ctx, listening, send);
    }

    fn compose(&mut self, ctx: &egui::Context, listening: bool, mut send: bool) {
        let screen = ctx.screen_rect();
        let now = ctx.input(|i| i.time);
        let opened = ctx.data_mut(|d| *d.get_temp_mut_or_insert_with(egui::Id::new("chat opened"), || now));
        let width = (screen.width() - 32.).clamp(200., 460.);
        let draft_id = egui::Id::new("companion draft");
        let focused = ctx.memory(|m| m.has_focus(draft_id));
        let field = egui::Area::new("message input".into())
            .anchor(egui::Align2::CENTER_CENTER, egui::Vec2::ZERO)
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                theme::composer_pill(listening, focused).show(ui, |ui| {
                    ui.set_width(width);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.;
                        let right_reserve = 40.;
                        if listening {
                            ui.allocate_ui(egui::vec2((ui.available_width() - right_reserve).max(40.), 32.), |ui| {
                                ui.horizontal_centered(|ui| {
                                    ui.add_space(6.);
                                    let (dot, _) = ui.allocate_exact_size(egui::vec2(8., 8.), egui::Sense::hover());
                                    ui.painter().circle_filled(dot.center(), 4., theme::accent());
                                    ui.label(egui::RichText::new(i18n::tr("Слушаю…")).color(theme::text()));
                                });
                            });
                        } else {
                            if self.focus_draft {
                                ui.memory_mut(|m| m.request_focus(draft_id));
                                self.focus_draft = false;
                            }
                            if ui.memory(|m| m.has_focus(draft_id)) {
                                send |= ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter));
                            }
                            ui.allocate_ui(egui::vec2((ui.available_width() - right_reserve).max(40.), 32.), |ui| {
                                ui.horizontal_centered(|ui| {
                                    ui.add_space(6.);
                                    ui.add(egui::TextEdit::singleline(&mut self.draft).id(draft_id).frame(false)
                                        .hint_text(egui::RichText::new(i18n::tr("Сообщение…")).color(theme::muted()))
                                        .text_color(theme::text())
                                        .desired_width(f32::INFINITY));
                                });
                            });
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if !listening && (!self.draft.trim().is_empty() || self.chat_screen) {
                                send |= theme::send(ui, "Отправить · Enter").clicked();
                            } else {
                                #[cfg(feature = "desktop")]
                                self.speech.button(ui, &mut self.chat);
                            }
                        });
                    });
                });
            });
        let pill_rect = field.response.rect.expand(4.);
        if send && (!self.draft.trim().is_empty() || self.chat_screen) {
            #[cfg(feature = "desktop")]
            let submitted = {
                let phrase = if self.chat_screen { format!("/экран {}", self.draft.trim()) } else { self.draft.clone() };
                self.speech.submit_text(&mut self.chat, &mut self.state, &phrase)
            };
            #[cfg(not(feature = "desktop"))]
            let submitted = {
                self.chat.cancel();
                self.chat
                    .handle_phrase(&mut self.state, &self.draft)
                    .map(|_| ())
            };
            if let Err(e) = submitted {
                eprintln!("[chat] submit error: {e}");
            }
            self.draft.clear();
            self.chat_screen = false;
            self.chatting = false;
            self.chat_status.clear();
            ctx.request_repaint();
        }
        let outside_click = self.chatting && now - opened > 0.15
            && ctx.input(|i| i.pointer.primary_pressed()
                && i.pointer.interact_pos().is_some_and(|p| !pill_rect.contains(p)));
        let dismiss = ctx.input(|i| i.key_pressed(Key::Escape)) || outside_click;
        if dismiss {
            self.chatting = false;
        }
        if self.chatting || listening {
            self.ui_rects.push(pill_rect);
        }
    }
}

impl eframe::App for App {
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        // Every window of the app is cleared with this, the fullscreen input layer too: a card's
        // own backdrop is painted by its panel instead, or it would black out the whole screen.
        if cfg!(target_os = "android") { [0.035, 0.045, 0.055, 1.] } else { [0.; 4] }
    }
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.theme_preset == crate::profile::ThemePreset::System {
            let sys = ctx.system_theme();
            if sys != self.last_system_theme {
                self.last_system_theme = sys;
                theme::apply(ctx, self.theme_preset);
            }
        }
        #[cfg(not(target_os = "android"))]
        while let Some(call)=self.chat.next_avatar_call(){
            self.apply_avatar_call(ctx,call);
        }
        #[cfg(not(target_os = "android"))]
        if let Some(panel)=&self.account_panel {
            if let crate::dsh::account::Status::Finished(result)=panel.status(){
                if let Err(e)=result{self.notice=e;}
                self.account_panel=None;
            } else {ctx.request_repaint_after(Duration::from_millis(200));}
        }
        #[cfg(all(feature="desktop",not(target_os="android")))]
        self.tick_live(ctx);
        #[cfg(feature = "desktop")]
        let mut body = std::sync::Arc::<[Rect]>::default();
        #[cfg(feature = "desktop")]
        let drag = ctx.input(|i| i.pointer.any_down());
        let now = Instant::now();
        let ms = now.duration_since(self.last).as_millis() as u64;
        self.last += Duration::from_millis(ms);
        self.state.advance(ms);
        self.tick_switch(ctx);
        if let Some(Resource::Animated(rig)) = &mut self.mesh {
            let dt = (ms as f32 / 1000.).min(0.1);
            let interrupted = self.state.activity() != Activity::Idle
                || self.contact.is_some_and(|(target, _)| !matches!(target, Target::Hem(_)))
                || self.breast_grab.is_some()
                || self.performing.is_some()
                || self.switching.is_some()
                || rig.act.is_some()
                || rig.speech != SpeechPose::default();
            if rig.live_pose.is_some() {
                let dancing_intro = !interrupted
                    && rig.warmup.is_some_and(|(t, _)| t < rig::intro::INTRO_DURATION);
                if dancing_intro {
                    rig.live_blend = 0.0;
                    if let Some((t, _)) = rig.warmup {
                        rig.warmup = Some((t + dt, 1.0));
                    }
                } else {
                    rig.live_blend = (rig.live_blend + dt / 0.70).min(1.0);
                    if let Some((t, _)) = rig.warmup {
                        if rig.live_blend >= 1.0 || interrupted {
                            rig.warmup = None;
                        } else {
                            rig.warmup = Some((t + dt, 1.0));
                        }
                    }
                }
            } else {
                rig.live_blend = 0.0;
                if let Some((t, w)) = rig.warmup {
                    let next_t = t + dt;
                    let fade_out = interrupted || next_t >= rig::intro::INTRO_DURATION;
                    let next_w = if fade_out {
                        (w - dt / if interrupted { 0.25 } else { 0.45 }).max(0.0)
                    } else {
                        (w + dt / 0.35).min(1.0)
                    };
                    rig.warmup = (next_w > 1e-3).then_some((next_t, next_w));
                }
            }
        }
        // Apply wardrobe snap and hair spray timings BEFORE rendering the scene so there is no 1-frame lag.
        self.frame.snapping(self.switching.as_ref().map(|switch| (
            self.state.now().saturating_sub(switch.started) as f32 / 1000.,
            switch.lower_from,
        )));
        self.frame.painting(match self.state.effect() {
            Some((crate::Effect::Spray, progress)) => Some(progress * rig::grab::PAINT.0),
            _ => None,
        });
        if self.contact.is_none() && self.state.contact.as_ref().is_some_and(|c| c.target == Target::Torso) {
            let _ = self.state.release();
        }
        self.tick_act(ctx);
        if self.contact.is_some() && self.state.contact.is_none() {
            self.contact = None;
            self.nylon_contact = false;
            self.state.foot_grip = None;
        }
        if self.nylon_epoch != self.state.nylon_epoch {
            self.nylon.repair();
            self.nylon_epoch = self.state.nylon_epoch;
            self.nylon_applied = 0;
            if self.nylon_contact {
                let _ = self.state.release();
                self.end_contact();
            }
        }
        if let Some(Resource::Animated(rig)) = &self.mesh {
            for &target in self.state.holes.iter().skip(self.nylon_applied) {
                rig.damage_nylon(&self.state, &mut self.nylon, target);
            }
            self.nylon_applied = self.state.holes.len();
        }
        #[cfg(all(feature = "desktop", target_os = "linux"))]
        let (bridge_menu, bridge_wheel, global_ptt, bridge_ready, release_tap) = self.shoji.as_ref()
            .map_or((None, 0, false, false, None), |b| b.input(ctx.screen_rect()));
        #[cfg(not(all(feature = "desktop", target_os = "linux")))]
        let (bridge_menu, bridge_wheel, global_ptt, bridge_ready, release_tap) = (None::<Pos2>, 0i32, false, false, None);
        #[cfg(feature = "desktop")]
        let global_ptt = self.global_ptt
            && (global_ptt || (!bridge_ready && self.input_native.global_ptt(ctx)));
        #[cfg(feature = "desktop")]
        let release_tap = if self.global_ptt { release_tap } else { Some(false) };
        if !self.chatting && !self.settings && self.contact.is_none() {
            if let Some(position) = bridge_menu {
                if !self.ui_rects.iter().any(|r| r.contains(position)) {
                    self.open_menu(position);
                }
            }
        }
        self.ui_rects.clear();
        // Over other windows she has the whole monitor to herself, so nothing crops her when she is
        // brought closer. Only with input passing through around her: otherwise the window would
        // take every click on the desktop.
        #[cfg(all(feature = "desktop", not(target_os = "android")))]
        #[cfg(target_os = "linux")]
        let placed = self.shoji.is_some(); // ShojiWM sizes the enlarged transparent overlay to the full output
        #[cfg(not(all(feature = "desktop", target_os = "linux")))]
        let placed = false;
        // Keep transparent overlay strictly smaller than a single monitor on non-Shoji WMs so they
        // never lock/pin it to one output, allowing free multi-monitor dragging without clipping.
        // Only framed-overlay backdrop spans the full monitor.
        if (self.window_mode == WindowMode::Transparent || self.overlay_framed()) && self.input_native.enabled() && !placed {
            let (asked, tries) = self.spanned.map_or((None, 0), |(at, tries)| (Some(at), tries));
            let due = asked.is_none_or(|at| at.elapsed() > Duration::from_millis(400));
            if let Some(size) = ctx.input(|i| i.viewport().monitor_size).filter(|_| due && tries < 12) {
                if self.window_mode == WindowMode::Framed && self.overlay_framed() {
                    if (ctx.screen_rect().size() - size).abs().max_elem() > 2. {
                        ctx.send_viewport_cmd(ViewportCommand::OuterPosition(Pos2::ZERO));
                        ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
                        self.spanned = Some((Instant::now(), tries + 1));
                        ctx.request_repaint_after(Duration::from_millis(450));
                    }
                } else {
                    let target = egui::vec2(
                        (size.x - 48.).clamp(480., 900.),
                        (size.y - 48.).clamp(620., 940.),
                    );
                    if (ctx.screen_rect().size() - target).abs().max_elem() > 2. {
                        ctx.send_viewport_cmd(ViewportCommand::InnerSize(target));
                        self.spanned = Some((Instant::now(), tries + 1));
                        ctx.request_repaint_after(Duration::from_millis(450));
                    }
                }
            }
        }
        let blocked = self.menu.is_some() || self.settings || self.chatting;
        egui::CentralPanel::default()
            .frame(egui::Frame::NONE.fill(egui::Color32::TRANSPARENT))
            .show(ctx, |ui| {
                let screen_rect = ui.max_rect();
                let rect = if self.window_mode == WindowMode::Framed && self.overlay_framed() {
                    backdrop::card_rect(screen_rect, &self.frame_settings)
                } else {
                    screen_rect
                };
                if self.window_mode == WindowMode::Framed {
                    self.backdrop.paint(ctx, ui, rect, &self.frame_settings);
                }
                let menu_rect = Rect::from_min_size(
                    rect.left_top() + egui::vec2(12., 12.),
                    egui::vec2(83., 32.),
                );
                let show_button = cfg!(target_os="android");
                if show_button {
                    let button = ui
                    .push_id("stage", |ui| {
                        ui.put(menu_rect, egui::Button::new(i18n::tr("≡  Меню")))
                    })
                    .inner;
                self.menu_button = Some(button.id);
                self.ui_rects.push(button.rect);
                if button.clicked() {
                    self.open_menu(menu_rect.left_bottom() + egui::vec2(0., 4.));
                }
                }
                let pointer = ctx.input(|i| i.pointer.interact_pos());
                #[cfg(feature = "desktop")]
                let (native_cursor_pos, native_lmb) = {
                    let physical = ctx.pixels_per_point();
                    let logical = physical / ctx.native_pixels_per_point().unwrap_or(1.);
                    match self.input_native.global_cursor(_frame, screen_rect, physical, logical) {
                        Some((p, lmb)) => (Some(p), lmb),
                        None => (None, None),
                    }
                };
                #[cfg(not(feature = "desktop"))]
                let (native_cursor_pos, native_lmb): (Option<Pos2>, Option<bool>) = (None, None);
                #[cfg(all(feature = "desktop", target_os = "linux"))]
                let shoji_cursor_pos = self.shoji.as_ref().and_then(|b| b.global_pointer(screen_rect));
                #[cfg(not(all(feature = "desktop", target_os = "linux")))]
                let shoji_cursor_pos: Option<Pos2> = None;
                let global_pointer = shoji_cursor_pos.or(native_cursor_pos);
                let egui_primary_down = ctx.input(|i| i.pointer.primary_down());
                let explicit_primary_release = ctx.input(|i| {
                    i.events.iter().any(|e| {
                        matches!(
                            e,
                            egui::Event::PointerButton {
                                button: egui::PointerButton::Primary,
                                pressed: false,
                                ..
                            } | egui::Event::WindowFocused(false)
                        )
                    })
                });
                let primary_down = match native_lmb {
                    Some(down) => down && !explicit_primary_release,
                    None => egui_primary_down && !explicit_primary_release,
                };
                #[cfg(feature = "desktop")]
                if self.behavior.follow_cursor
                    && self.contact.is_none()
                    && self.performing.is_none()
                    && shoji_cursor_pos.is_none()
                    && native_cursor_pos.is_some()
                {
                    ctx.request_repaint_after(Duration::from_millis(25));
                }
                let press = ctx.input(|i| i.events.iter().find_map(|event| match event {
                    egui::Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed: true, .. } => Some(*pos),
                    _ => None,
                })).or_else(|| pointer.filter(|_| ctx.input(|i| i.pointer.primary_pressed())));
                if !blocked && ctx.input(|i|i.key_pressed(Key::F10)){
                    self.open_menu(pointer.unwrap_or(rect.center()));
                }
                let over_button = show_button && pointer.is_some_and(|p| menu_rect.contains(p));
                #[cfg(feature = "desktop")]
                let over_button = if self.speech.hands_free {
                    let mic_rect = Rect::from_min_size(
                        if show_button {menu_rect.right_top()+egui::vec2(4.,0.)}else{menu_rect.left_top()},
                        egui::vec2(167., 32.),
                    );
                    self.ui_rects.push(mic_rect);
                    if ui
                        .put(mic_rect, egui::Button::new(i18n::tr("Выключить микрофон")))
                        .clicked()
                    {
                        self.speech.hands_free = false;
                    }
                    over_button || pointer.is_some_and(|p| mic_rect.contains(p))
                } else {
                    over_button
                };
                let clear = !blocked && !over_button;
                if bridge_ready && !clear && bridge_wheel != 0 {
                    // The compositor hands the wheel over apart from the pointer: an open list takes it.
                    ctx.input_mut(|i| i.smooth_scroll_delta.y += bridge_wheel as f32 * MENU_ROW);
                }
                if clear {
                    // One notch of the wheel is a tenth, at most four notches a frame.
                    let notches = if bridge_ready {
                        bridge_wheel as f32
                    } else {
                        ctx.input(|i| i.raw_scroll_delta.y) * 0.0015 / 1.1_f32.ln()
                    };
                    let pinch = ctx.input(|i| i.multi_touch().map_or(1., |touch| touch.zoom_delta));
                    self.target_zoom = (self.target_zoom * 1.1_f32.powf(notches.clamp(-4., 4.)) * pinch)
                        .clamp(ZOOM.0, ZOOM.1);
                }
                self.zoom += (self.target_zoom - self.zoom) * (1. - (-14. * ms as f32 / 1000.).exp());
                if (self.target_zoom - self.zoom).abs() > 1e-4 {
                    ctx.request_repaint();
                } else {
                    self.zoom = self.target_zoom;
                }
                // The portrait frame keeps its own zoom and offset.
                let zoom = if self.window_mode == WindowMode::Framed {
                    self.frame_settings.zoom
                } else {
                    self.zoom
                };
                let mut view = View::for_state(rect, zoom * self.state.distance_scale(), &self.state);
                if self.window_mode == WindowMode::Framed {
                    backdrop::apply_view(&mut view, rect, &self.frame_settings);
                } else {
                    view.center += self.stage_offset;
                }
                // Match LinuxKnock.cs: cubic smoothstep `weight`, SmoothDamp hips anchor (`0.15s`),
                // `LookHeight = 0.47m`, `CloseDistance = 1.75m`, and ShojiWM `lower` + vertical shift compensation.
                let dt_knock = (ms as f32 / 1000.).clamp(1e-4, 0.1);
                let knock_close = self.performing.as_ref().is_some_and(|(name, started, _)| {
                    if name != "knock" { return false; }
                    let t = self.state.now().saturating_sub(*started) as f32 / 1000.;
                    let dur = match &self.mesh {
                        Some(Resource::Animated(rig)) => rig.acts.get(name).map_or(KNOCK_FALLBACK_DURATION, |a| a.seconds()),
                        _ => KNOCK_FALLBACK_DURATION,
                    };
                    t >= KNOCK.0 && t < dur - 0.35
                });
                #[cfg(all(feature = "desktop", target_os = "linux"))]
                let shoji_top = self.shoji.as_ref().and_then(shoji::Bridge::window_rect).map(|r| r.top());
                #[cfg(not(all(feature = "desktop", target_os = "linux")))]
                let shoji_top: Option<f32> = None;
                if knock_close && !self.knock_lowered && self.knock_lowering <= 0. {
                    if let Some(top) = shoji_top {
                        self.knock_from_y = top;
                        self.knock_lowered = true;
                    }
                }
                let target_lower = if knock_close && self.knock_lowered { 1. } else { 0. };
                let step = dt_knock / 0.4;
                if self.knock_lowering < target_lower {
                    self.knock_lowering = (self.knock_lowering + step).min(target_lower);
                } else {
                    self.knock_lowering = (self.knock_lowering - step).max(target_lower);
                }
                self.knock_shift = if self.knock_lowered {
                    shoji_top.map_or(0., |top| top - self.knock_from_y)
                } else {
                    0.
                };
                if self.knock_lowered && !knock_close && self.knock_lowering <= 0. {
                    self.knock_settle += dt_knock;
                    if self.knock_shift.abs() < 0.5 || self.knock_settle > 1.0 {
                        self.knock_lowered = false;
                        self.knock_shift = 0.;
                        self.knock_settle = 0.;
                    }
                } else {
                    self.knock_settle = 0.;
                }
                if self.knock_shift != 0. {
                    view.center.y -= self.knock_shift;
                }
                let close = self.close_up();
                let knocking = self.performing.as_ref().is_some_and(|(name, _, _)| name == "knock");
                if !knocking {
                    self.knock_anchor = None;
                }
                if let (true, Some(Resource::Animated(rig))) = (knocking && close > 0., &self.mesh) {
                    let rest_mid = rig.middle();
                    let cur_mid = rig.act_middle();
                    let anchor = match &mut self.knock_anchor {
                        Some((pos, vel)) => {
                            let omega = 2.0 / KNOCK_SMOOTH_TIME;
                            let x = omega * dt_knock;
                            let exp = 1.0 / (1.0 + x + 0.48 * x * x + 0.235 * x * x * x);
                            let change = *pos - cur_mid;
                            let temp = (*vel + omega * change) * dt_knock;
                            *vel = (*vel - omega * temp) * exp;
                            *pos = cur_mid + (change + temp) * exp;
                            *pos
                        }
                        None => {
                            self.knock_anchor = Some((cur_mid, Vec3::ZERO));
                            cur_mid
                        }
                    };
                    let base_dist = KNOCK_CLOSE_DISTANCE * KNOCK_VIEW.0;
                    let dist = base_dist + (KNOCK_CLOSE_DISTANCE - base_dist) * close;
                    let zoom_factor = base_dist / dist.max(0.25);
                    let base_scale = view.scale;
                    let base_center = view.center;
                    let base_pitch = view.pitch();
                    let base_rot = view.rot();
                    let rest_q = base_rot * rig.scaled(rest_mid + Vec3::Y * KNOCK_VIEW.1);
                    let p0 = base_center + egui::vec2(rest_q.x, -rest_q.y) * base_scale;
                    let p1 = rect.center() - egui::vec2(0., self.knock_shift);
                    view.set_pitch(base_pitch * (1. - close));
                    view.scale = base_scale * zoom_factor;
                    let q = view.rot() * rig.scaled(anchor + Vec3::Y * KNOCK_VIEW.1);
                    let target = p0.lerp(p1, close);
                    view.center = target - egui::vec2(q.x, -q.y) * view.scale;
                }
                let view = view;
                let sample = self.playback.as_ref().map(|p| p.motion.sample(p.elapsed()));
                #[cfg(feature = "desktop")]
                let speech = if self.state.activity() == Activity::Dance {
                    SpeechPose::default()
                } else {
                    self.speech.pose(Instant::now())
                };
                #[cfg(not(feature = "desktop"))]
                let speech = SpeechPose::default();
                // Limb grabs track the posed 3D bone in rig.rs; hem/stocking grabs track the pull point.
                let seconds = (ms as f32 / 1000.).min(0.1);
                let look_contact = self.contact.is_some_and(|(t, _)| {
                    matches!(t, Target::Hem(_) | Target::Stocking { .. })
                });
                let look_hover = self.behavior.follow_cursor && self.contact.is_none();
                let gaze_pointer = pointer.or(global_pointer);
                let led = if look_contact {
                    pointer
                } else if look_hover {
                    gaze_pointer
                } else {
                    None
                }
                .filter(|_| !blocked && self.performing.is_none());
                if let (Some(p), Some(Resource::Animated(r))) = (led, &self.mesh) {
                    let depth = (r.scaled(Vec3::Z * LOOK_DEPTH) - r.scaled(Vec3::ZERO)).z;
                    let point = view.world(p) + view.rot().inverse() * Vec3::Z * depth;
                    self.look.0 = if self.look.1 > 0. { self.look.0.lerp(point, 1. - (-12. * seconds).exp()) } else { point };
                }
                let wanted = if led.is_some() { 1. } else { 0. };
                self.look.1 += (wanted - self.look.1).clamp(-3. * seconds, 3. * seconds);
                if self.look.1 > 0. && self.look.1 < 1. {
                    ctx.request_repaint();
                }
                if let Some(Resource::Animated(r)) = &mut self.mesh {
                    r.speech = speech;
                    r.look = (self.look.1 > 0.).then_some(self.look);
                    r.hide_shadow = close > 0.;
                    r.dance_index = self.playback.as_ref().map(|p| p.index);
                }
                let clip = (self.state.activity() == Activity::Dance
                    && self.playback.is_none()
                    && self.requested.is_none())
                .then_some((
                    self.selected_clip,
                    self.state.now().saturating_sub(self.clip_started) as f32 / 1000.,
                ));
                if let (Some((target, point)), Some(p)) = (&mut self.contact, pointer) {
                    if target.is_limb() && matches!(self.mesh, Some(Resource::Animated(_)))
                        && ctx.input(|i| i.pointer.primary_down()) {
                        *point = view.world(p);
                    }
                }
                let mut reach = self.contact.filter(|(target, _)| !self.nylon_contact && *target != Target::Torso);
                if let Some(Release { target, start, at, carry }) = self.releasing {
                    let since_release = self.state.now().saturating_sub(at) as f32;
                    let foot = self.state.foot_grip.as_mut().filter(|grip| grip.target == target);
                    let duration = if foot.is_some() { 1000. / 4.5 } else if target.is_limb() { 420. } else { 280. };
                    let elapsed = since_release / duration;
                    if let Some(foot) = foot.filter(|_| reach.is_none()) {
                        foot.engage = (foot.engage - ms as f32 * 0.0045).max(0.);
                        if foot.engage > 0. {
                            reach = Some((target, start));
                        } else {
                            self.state.foot_grip = None;
                            self.releasing = None;
                        }
                    } else if reach.is_some() || elapsed >= 1. {
                        self.releasing = None;
                    } else {
                        let rest = match &self.mesh {
                            Some(Resource::Animated(r)) => {
                                r.rest_anchor(clip, &self.state, sample.as_ref(), target)
                            }
                            _ => None,
                        };
                        if let Some(rest) = rest {
                            let blend = elapsed * elapsed * elapsed * (elapsed * (elapsed * 6. - 15.) + 10.);
                            let momentum = carry * (3. * elapsed * (1. - elapsed).powi(2));
                            reach = Some((target, start.lerp(rest, blend) + momentum));
                        } else {
                            self.releasing = None;
                        }
                    }
                }
                if self.contact.is_some() {
                    if let Some(grip) = &mut self.state.foot_grip {
                        grip.engage = (grip.engage + ms as f32 * 0.009).min(1.);
                    }
                }
                let nylon_pointer = pointer.filter(|_| clear && self.nylon_contact
                    && ctx.input(|i| i.pointer.primary_down() || i.pointer.primary_released()));
                self.nylon.input(nylon_pointer.map(|p| view.world(p)), ms);
                if !clear || !primary_down || self.state.hammer {
                    self.breast_grab = None;
                }
                if let Some(Resource::Animated(r)) = &self.mesh {
                    let over_ui = self.menu.is_some()
                        || (blocked && pointer.is_some_and(|p| self.ui_rects.iter().any(|r| r.contains(p))));
                    if over_ui || matches!(self.state.effect(), Some((crate::Effect::Spray, _))) {
                        self.frame.pause_stir(r);
                        self.frame.hold_chest(r, view, None, None);
                    } else {
                        self.frame.stir(r, view, pointer.or(global_pointer), ms);
                        self.frame.hold_chest(r, view, self.breast_grab, pointer);
                    }
                }
                let mut head_circle = None;
                let mut head_anchor = None;
                let (hit, anchor, nylon_hit, foot_grip) = if let Some(Resource::Animated(r)) = &self.mesh {
                    // A hand or a foot is taken before anything else under the pointer, even from
                    // behind cloth.
                    let hand = press.filter(|_| clear && !self.state.hammer && self.contact.is_none()
                        && !matches!(self.state.effect(), Some((crate::Effect::Spray, _))))
                        .filter(|_| !matches!(self.state.activity(), Activity::Lift(_)))
                        .and_then(|p| self.frame.pick_limb(r, view, p));
                    let (frame, hit, _) = self.frame.prepare_nylon(
                        r,
                        &self.state,
                        clip,
                        reach,
                        sample.as_ref(),
                        view,
                        press.or(pointer),
                        Some(&mut self.nylon),
                    );
                    if let Some(head) = frame.model.anchor(Target::Head) {
                        let q = view.rot() * frame.model.head_axes.unwrap_or(glam::Quat::IDENTITY);
                        let middle = view.rot() * head + (q * Vec3::Y) * (0.08 * frame.model.metre);
                        let center = view.center + egui::vec2(middle.x, -middle.y) * view.scale;
                        let radius = (0.13 * frame.model.metre * view.scale).max(1.);
                        head_circle = Some((center, radius));
                        let r3 = q * Vec3::X;
                        let u3 = q * Vec3::Y;
                        let f3 = q * Vec3::Z;
                        head_anchor = Some(emotions::HeadAnchor {
                            center,
                            right: egui::vec2(r3.x, -r3.y) * radius,
                            up: egui::vec2(u3.x, -u3.y) * radius,
                            forward: egui::vec2(f3.x, -f3.y) * radius,
                            facing_z: f3.z,
                            radius,
                        });
                    }
                    let on_head = press.or(pointer).zip(head_circle).is_some_and(|(p, (center, radius))| {
                        let d = (p - center) / radius;
                        (d.x / 1.2).powi(2) + (d.y / 1.55).powi(2) <= 1.
                    });
                    let hit = if let Some(h) = hand {
                        Some(Some(h))
                    } else {
                        match hit {
                            // Some hairstyles extend down to the waist although every vertex follows the head.
                            Some(Some(Target::Head)) if head_circle.is_some() && !on_head => Some(None),
                            Some(None | Some(Target::Head)) if on_head => Some(Some(Target::Head)),
                            _ => hit,
                        }
                    };
                    let stage_painter = ui.painter().with_clip_rect(rect);
                    if let (Some((_,renderer)),Some(assets))=(&self.gpu,&r.fragments){
                        let corner_radius = if self.window_mode == WindowMode::Framed {
                            backdrop::FRAME_RADIUS as f32
                        } else {
                            0.
                        };
                        frame.paint_gl(&stage_painter,renderer,assets,view,rect,corner_radius,self.lighting);
                    }else{frame.paint(&stage_painter);}
                    #[cfg(feature = "desktop")]
                    if self.window_mode == WindowMode::Framed {
                        body = std::sync::Arc::from([rect]);
                        self.last_input_region = None;
                    } else if !drag && self.input_native.enabled() {
                        let now_inst = Instant::now();
                        let reuse_region = self
                            .last_input_region
                            .as_ref()
                            .filter(|(at, prev_rect, prev_zoom, _)| {
                                *prev_rect == rect
                                    && (*prev_zoom - zoom).abs() < 1e-4
                                    && now_inst.saturating_duration_since(*at) < Duration::from_millis(160)
                            })
                            .map(|(_, _, _, cached)| cached.clone());
                        if let Some(cached) = reuse_region {
                            body = cached;
                        } else {
                            let mut region = frame.input_region(rect, r).clone();
                            if let Some((center, radius)) = head_circle {
                                let crown = Rect::from_center_size(
                                    center - egui::vec2(0., radius * 0.35),
                                    egui::vec2(radius * 2.5, radius * 2.1),
                                )
                                .intersect(rect);
                                if crown.is_positive() {
                                    let mut rects = region.to_vec();
                                    rects.push(crown);
                                    region = rects.into();
                                }
                            }
                            self.last_input_region = Some((now_inst, rect, zoom, region.clone()));
                            body = region;
                        }
                    }
                    // The hold lifts a foot of a rigged model by itself.
                    let foot_grip: Option<FootGrip> = None;
                    let nylon_hit = press.filter(|_| self.physics.stockings_tear && clear && foot_grip.is_none() && hand.is_none())
                        .and_then(|p| input_mask::nylon_hit(&frame.faces, &frame.model, r, p, view, ctx.pixels_per_point(), &self.nylon));
                    let hit = if hand.is_some() { hit } else { nylon_hit.map_or(hit, |(target, _)| Some(Some(target))) };
                    let hit = foot_grip.map_or(hit, |grip| Some(Some(grip.target)));
                    let anchor = foot_grip.map(|grip| grip.start)
                        .or_else(|| hit.flatten().and_then(|t| frame.model.anchor(t)));
                    (hit, anchor, nylon_hit, foot_grip)
                } else if let Some(Resource::Static(model)) = &self.mesh {
                    ui.painter().add(egui::Shape::mesh(view.shadow_mesh(model)));
                    let faces = view.project(model);
                    let hit = view.paint(ui.painter(), model, &faces, press.or(pointer));
                    #[cfg(feature = "desktop")]
                    if !drag && self.input_native.enabled() {
                        body = self.frame.static_region(
                            &self.state,
                            view,
                            clip.is_some()
                                || reach.is_some()
                                || sample.is_some()
                                || speech != SpeechPose::default(),
                            rect,
                            &faces,
                            model,
                        );
                    }
                    (hit, hit.flatten().and_then(|t| model.anchor(t)), None, None)
                } else {
                    if !self.settings {
                        self.settings = true;
                        self.settings_page = SettingsPage::Avatar;
                    }
                    (None, None, None, None)
                };
                self.state.nylon_torn = self.nylon.damaged();
                if self.breast_grab.is_some() {
                    ctx.request_repaint_after(Duration::from_millis(16));
                }
                if self.nylon.ruptured {
                    self.state.log("stocking_tear".into());
                    let _ = self.state.release();
                    self.end_contact();
                }
                if self.state.hammer && clear {
                    if let Some(p) = pointer {
                        scene::paint_hammer(ui.painter(), p, self.state.effect());
                    }
                }
                emotions::paint(ui.painter(), &self.state, head_anchor, ctx.input(|i| i.time));
                if self.state.reaction() != crate::Reaction::Neutral || self.state.affection > 0. {
                    ctx.request_repaint_after(Duration::from_millis(16));
                }
                if clear {
                    let touch_wait = ctx.input(|i| {
                        i.any_touches() && i.pointer.primary_down() && i.multi_touch().is_none()
                    }) && self.contact.is_none()
                        && hit.flatten().is_none();
                    let long_touch = touch_wait
                        && ctx.input(|i| {
                            i.pointer
                                .press_origin()
                                .zip(pointer)
                                .is_some_and(|(a, b)| a.distance(b) < 8.)
                                && i.pointer
                                    .press_start_time()
                                    .is_some_and(|t| i.time - t >= 0.55)
                        });
                    if touch_wait {
                        ctx.request_repaint_after(Duration::from_millis(30));
                    }
                    let framed_hit = self.window_mode == WindowMode::Framed
                        && pointer.is_some_and(|p| rect.contains(p));
                    if (!bridge_ready && (hit.is_some() || framed_hit) && ctx.input(|i| i.pointer.secondary_clicked())) || long_touch {
                        if let Some(p) = pointer {
                            self.open_menu(p);
                        }
                    }
                    if press.is_some() {
                        self.window_press=None;
                        match (press, hit) {
                            (Some(p), Some(Some(Target::Torso))) if !self.state.hammer && !ctx.input(|i| i.any_touches())
                                && self.state.press(Target::Torso).is_ok() => {
                                self.window_press = Some((p, true));
                                self.contact = Some((Target::Torso, Vec3::ZERO));
                                self.releasing = None;
                            }
                            (Some(p), Some(Some(target @ Target::Breast { .. })))
                                if !self.state.hammer && self.state.permits_target(target) =>
                            {
                                self.breast_grab = Some((target, p));
                                self.releasing = None;
                                ctx.request_repaint();
                            }
                            (_, Some(Some(Target::Breast { .. } | Target::Torso))) => {}
                            (Some(p), Some(Some(part))) => {
                                let imported_stocking = matches!(part, Target::Stocking { .. })
                                    && matches!(
                                        (&self.mesh, nylon_hit),
                                        (Some(Resource::Animated(rig)), Some((_, hit))) if rig.nylon(hit.part).is_some()
                                    );
                                let nylon = if let (Some(Resource::Animated(rig)), Some((_, hit)), None) =
                                    (&self.mesh, nylon_hit, &self.state.contact)
                                {
                                    rig.nylon(hit.part).is_some_and(|mesh| self.nylon.grab(mesh, hit, view.world(p)))
                                } else { false };
                                if part == Target::Head {
                                    self.state.head_impact.side = head_circle.map_or(0., |(center, radius)| ((p.x - center.x) / radius).clamp(-1., 1.));
                                    self.head_press_origin = Some(p);
                                } else {
                                    self.head_press_origin = None;
                                }
                                let pressed = (!imported_stocking || nylon)
                                    && self.state.press(part).is_ok();
                                if nylon && !pressed {
                                    self.nylon.release();
                                }
                                if pressed {
                                    self.stroke_sample = press.filter(|_| part == Target::Head && !self.state.hammer)
                                        .filter(|p| head_circle.is_none_or(|(center, radius)| {
                                            let offset = (*p - center) / radius;
                                            offset.y <= 0.25 && offset.x.powi(2) + offset.y.powi(2) / 1.69 <= 1.25
                                        }));
                                    self.releasing = None;
                                    self.state.foot_grip = foot_grip;
                                    self.nylon_contact = nylon;
                                    self.grab_origin = anchor.unwrap_or(view.world(p));
                                    self.grab_offset =
                                        view.rot() * (self.grab_origin - view.world(p));
                                    self.contact = Some((part, if part.is_limb()
                                        && matches!(self.mesh, Some(Resource::Animated(_))) { view.world(p) } else { self.grab_origin }));
                                    self.grab_velocity = Vec3::ZERO;
                                    #[cfg(feature = "desktop")]
                                    if part == Target::Head && self.state.hammer {
                                        self.prop_audio = audio::hammer_squeak(self.speech.reference.clone()).ok();
                                    }
                                }
                            }
                            (Some(p), None)
                                if self.window_mode == WindowMode::Framed && !ctx.input(|i| i.any_touches()) =>
                            {
                                self.window_press = Some((p, false));
                            }
                            _ => {}
                        }
                    }
                }
                if !clear || self.contact.is_some_and(|(t, _)| t != Target::Torso) || !primary_down {
                    self.window_press = None;
                    self.torso_drag_last = None;
                    self.drag_win_origin = None;
                } else if let Some((start, torso)) = self.window_press {
                    let mut moved_window = false;
                    #[cfg(feature = "desktop")]
                    let root_cursor = self.input_native.global_cursor_root(ctx.pixels_per_point());
                    #[cfg(not(feature = "desktop"))]
                    let root_cursor: Option<Pos2> = None;
                    #[cfg(feature = "desktop")]
                    let is_wayland = self.input_native.is_wayland();
                    #[cfg(not(feature = "desktop"))]
                    let is_wayland = false;

                    if is_wayland && root_cursor.is_none() {
                        // Native Wayland compositor drag (`xdg_toplevel_move`): smooth 1:1
                        // compositor-driven motion across all outputs with zero IPC-poll jitter.
                        let drag_pos = pointer.or(global_pointer);
                        if let Some(now) = drag_pos {
                            if self.torso_drag_last.is_none() && start.distance(now) >= 4. {
                                self.torso_drag_last = Some(now);
                                self.stage_offset = egui::Vec2::ZERO;
                                self.wayland_drag_started = Some(Instant::now());
                                ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                                ctx.request_repaint();
                            }
                        }
                        moved_window = true;
                    }
                    #[cfg(all(feature = "desktop", target_os = "linux"))]
                    if !moved_window {
                        if let Some(bridge) = &self.shoji {
                            // Fallback for XWayland / non-native Wayland where compositor IPC moves the window.
                            if bridge.can_move() {
                                if let (Some(win_rect), Some(gnow)) =
                                    (bridge.window_rect(), bridge.global_pointer_raw())
                                {
                                    let (win_origin, gstart) =
                                        *self.drag_win_origin.get_or_insert((win_rect.min, gnow));
                                    let total = gnow - gstart;
                                    let prev = self.torso_drag_last.unwrap_or(gstart);
                                    let step = gnow - prev;
                                    if self.torso_drag_last.is_some() || total.length() >= 4. {
                                        self.torso_drag_last = Some(gnow);
                                        if torso && step.x != 0. {
                                            self.state.torso_intent = (step.x / 18.).clamp(-1., 1.);
                                        }
                                        self.stage_offset = egui::Vec2::ZERO;
                                        bridge.request_move(win_origin + total);
                                        ctx.request_repaint();
                                    }
                                    moved_window = true;
                                }
                            }
                        }
                    }
                    if !moved_window {
                        #[cfg(all(feature = "desktop", target_os = "linux"))]
                        let shoji_full = self.shoji.as_ref().is_some_and(shoji::Bridge::is_full_output);
                        #[cfg(not(all(feature = "desktop", target_os = "linux")))]
                        let shoji_full = false;

                        if !shoji_full {
                            if let (Some(gnow), Some(outer)) =
                                (root_cursor, ctx.input(|i| i.viewport().outer_rect))
                            {
                                // 1:1 multi-monitor window move using root/virtual-desktop cursor
                                // coordinates so there is zero feedback loop and zero monitor walls.
                                let (win_origin, gstart) =
                                    *self.drag_win_origin.get_or_insert((outer.min, gnow));
                                let total = gnow - gstart;
                                let prev = self.torso_drag_last.unwrap_or(gstart);
                                let step = gnow - prev;
                                if self.torso_drag_last.is_some() || total.length() >= 4. {
                                    self.torso_drag_last = Some(gnow);
                                    if torso && step.x != 0. {
                                        self.state.torso_intent = (step.x / 18.).clamp(-1., 1.);
                                    }
                                    self.stage_offset = egui::Vec2::ZERO;
                                    ctx.send_viewport_cmd(ViewportCommand::OuterPosition(
                                        win_origin + total,
                                    ));
                                    ctx.request_repaint();
                                }
                                moved_window = true;
                            }
                        }
                    }
                    if !moved_window {
                        let drag_pos = pointer.or(global_pointer);
                        if let Some(now) = drag_pos {
                            let prev = self.torso_drag_last.unwrap_or(start);
                            let delta = now - prev;
                            if self.torso_drag_last.is_some() || start.distance(now) >= 4. {
                                self.torso_drag_last = Some(now);
                                if torso && delta.x != 0. {
                                    self.state.torso_intent = (delta.x / 18.).clamp(-1., 1.);
                                }
                                if delta.length_sq() > 0.01 {
                                    #[cfg(all(feature = "desktop", target_os = "linux"))]
                                    let shoji_full = self.shoji.as_ref().is_some_and(shoji::Bridge::is_full_output);
                                    #[cfg(not(all(feature = "desktop", target_os = "linux")))]
                                    let shoji_full = false;
                                    if self.window_mode == WindowMode::Transparent && shoji_full {
                                        let max_x = (screen_rect.width() * 0.50).max(80.);
                                        let max_y = (screen_rect.height() * 0.48).max(80.);
                                        self.stage_offset.x = (self.stage_offset.x + delta.x).clamp(-max_x, max_x);
                                        self.stage_offset.y = (self.stage_offset.y + delta.y).clamp(-max_y, max_y);
                                        ctx.request_repaint();
                                    } else if let Some(outer) = ctx.input(|i| i.viewport().outer_rect) {
                                        self.stage_offset = egui::Vec2::ZERO;
                                        ctx.send_viewport_cmd(ViewportCommand::OuterPosition(
                                            outer.min + delta,
                                        ));
                                    }
                                }
                            }
                        }
                    }
                }
                // A hand of a rigged model is posed by the hold itself, straight from the pointer.
                let held_hand = matches!(self.mesh, Some(Resource::Animated(_)))
                    && self.contact.is_some_and(|(target, _)| target.is_limb());
                if held_hand
                    && primary_down
                    && ctx.input(|i| i.pointer.delta().length_sq() > 0.25)
                {
                    self.state.hand_moved();
                }
                // Allow head petting only while holding LMB (dragging her hand over her head
                // or sweeping across her crown with LMB held).
                let hand_held = self.contact.is_some_and(|(t, _)| matches!(t, Target::LeftHand | Target::RightHand));
                if primary_down && clear && !self.state.hammer && (hand_held || self.contact.is_none()) {
                    let now = self.state.now();
                    if let (Some(p), Some((center, radius))) = (pointer, head_circle) {
                        let offset = (p - center) / radius;
                        let in_zone = if hand_held {
                            offset.x.abs() <= 1.38 && (-1.60..=0.22).contains(&offset.y)
                        } else {
                            offset.x.abs() <= 1.28 && (-1.55..=0.16).contains(&offset.y)
                        };
                        if in_zone {
                            match self.hover_stroke {
                                Some((last, mut travel, last_ms)) => {
                                    let motion = (p - last) / radius;
                                    if now.saturating_sub(last_ms) > 520 {
                                        travel = 0.;
                                    }
                                    let step = motion.length();
                                    if step >= 0.025 {
                                        // Smoothly accumulate horizontal and curved crown sweeps while LMB is held.
                                        let weight = if motion.x.abs() >= motion.y.abs() * 0.45 { 1.0 } else { 0.55 };
                                        travel += step * weight;
                                        self.hover_stroke = Some((p, travel, now));
                                        if hand_held || travel >= 0.24 {
                                            self.state.stroke_head(travel, offset.x.clamp(-1., 1.));
                                        }
                                    }
                                }
                                None => {
                                    self.hover_stroke = Some((p, 0., now));
                                }
                            }
                        } else if let Some((_, _, last_ms)) = self.hover_stroke {
                            if now.saturating_sub(last_ms) > 350 {
                                self.hover_stroke = None;
                                self.state.stop_head_stroke();
                            }
                        } else if self.state.reaction() == crate::Reaction::HeadStroke {
                            self.state.stop_head_stroke();
                        }
                    } else if let Some((_, _, last_ms)) = self.hover_stroke {
                        if now.saturating_sub(last_ms) > 350 {
                            self.hover_stroke = None;
                            self.state.stop_head_stroke();
                        }
                    } else if self.state.reaction() == crate::Reaction::HeadStroke {
                        self.state.stop_head_stroke();
                    }
                } else if self.hover_stroke.take().is_some() {
                    if !self.contact.is_some_and(|(t, _)| t == Target::Head) {
                        self.state.stop_head_stroke();
                    }
                }
                for event in self.frame.grab_events().collect::<Vec<_>>() {
                    use crate::Reaction;
                    use rig::grab::{Event, Mood};
                    match event {
                        Event::Move | Event::Tug => self.state.hand_moved(),
                        Event::Mood(mood) => self.state.hand_mood(match mood {
                            Mood::Attentive | Mood::Wary | Mood::Startled => Reaction::LookAtHand,
                            Mood::Angry => Reaction::Irritated,
                            Mood::Playful => Reaction::Happy,
                            Mood::Puzzled => Reaction::Puzzled,
                            Mood::Relaxing => continue,
                        }),
                        Event::BreakFree => {
                            self.state.hand_broke_free();
                            self.contact = None;
                        }
                        Event::Press | Event::Click | Event::Swing | Event::Release => {}
                    }
                }
                if self.contact.is_some_and(|(t, _)| t == Target::Head) && pointer.is_none() {
                    self.stroke_sample = None;
                    self.state.stop_head_stroke();
                }
                if let (Some((target, last)), Some(p)) = (self.contact, pointer) {
                    if target == Target::Torso {
                        let dx = ctx.input(|i| i.pointer.delta().x);
                        if dx != 0. { self.state.torso_intent = (dx / 24.).clamp(-1., 1.); }
                    } else if !held_hand && !self.nylon_contact && ctx.input(|i| i.pointer.primary_down()) {
                        let delta = ctx.input(|i| {
                            let d = i.pointer.delta();
                            if target.is_limb() && d.y.abs() > d.x.abs() {
                                d.y.round() as i32
                            } else {
                                d.x.round() as i32
                            }
                        });
                        if target == Target::Head {
                            let now = self.state.now();
                            let mut left_head = false;
                            if let Some((center, radius)) = head_circle {
                                let offset = (p - center) / radius;
                                if offset.x.abs() > 1.35 || !(-1.55..=0.28).contains(&offset.y) {
                                    left_head = true;
                                }
                            }
                            if let Some(c) = self.state.contact.as_mut() {
                                if ctx.input(|i| i.pointer.press_origin()).is_some_and(|start| start.distance(p) > 8.) {
                                    c.tap_possible = false;
                                }
                                if left_head {
                                    self.stroke_sample = None;
                                    c.stroke_travel = 0.;
                                } else {
                                    if self.stroke_sample.is_none() {
                                        if let Some((center, radius)) = head_circle {
                                            let offset = (p - center) / radius;
                                            if offset.x.abs() <= 1.28 && (-1.48..=0.22).contains(&offset.y) {
                                                self.stroke_sample = Some(p);
                                            }
                                        }
                                    }
                                    if let Some(last) = self.stroke_sample {
                                        let (center, radius) = head_circle.unwrap_or((last, 0.13 * view.scale));
                                        let offset = (p - center) / radius;
                                        let motion = (p - last) / radius;
                                        if motion.x.abs() >= 0.05 && motion.x.abs() > motion.y.abs() {
                                            if now - c.last_motion > 450 { c.stroke_travel = 0.; }
                                            c.stroke_travel += motion.x.abs();
                                            c.stroke_side = offset.x.clamp(-1., 1.);
                                            c.last_motion = now;
                                            c.tap_possible = false;
                                            self.stroke_sample = Some(p);
                                        } else if motion.y.abs() > 0.15 {
                                            c.tap_possible = false;
                                            self.stroke_sample = Some(p);
                                        }
                                    }
                                }
                            }
                            if left_head {
                                self.state.stop_head_stroke();
                            }
                        } else if delta != 0 {
                            let _ = self.state.move_by(delta);
                        }
                        if self.state.reaction() == crate::Reaction::BrokeFree {
                            self.end_contact();
                        } else {
                            let pos = view.world(p) + view.rot().inverse() * self.grab_offset;
                            let delta = pos - self.grab_origin;
                            input_mask::pull_stocking(&mut self.state, target, delta.length());
                            let pos = if target.is_limb() {
                                let dt = (ms.max(1) as f32 / 1000.).min(0.05);
                                let next = last.lerp(pos, 1. - (-24. * dt).exp());
                                self.grab_velocity = self.grab_velocity.lerp((next - last) / dt, 1. - (-14. * dt).exp());
                                next
                            } else {
                                pos
                            };
                            self.contact = Some((target, pos));
                        }
                    }
                }
                let wayland_drag_ended = self
                    .wayland_drag_started
                    .is_some_and(|at| at.elapsed() >= Duration::from_millis(80))
                    && ctx.input(|i| {
                        !i.pointer.primary_down()
                            || i.events.iter().any(|ev| {
                                matches!(
                                    ev,
                                    egui::Event::PointerMoved(_)
                                        | egui::Event::PointerButton { pressed: false, .. }
                                )
                            })
                    });
                if self.contact.is_some()
                    && (!primary_down || wayland_drag_ended || self.nylon_contact && !clear)
                {
                    if let Some(c) = self.state.contact.as_mut().filter(|c| c.target == Target::Head) {
                        let moved_far = self
                            .head_press_origin
                            .or_else(|| ctx.input(|i| i.pointer.press_origin()))
                            .zip(pointer)
                            .is_some_and(|(start, p)| start.distance(p) > 8.);
                        if moved_far || c.stroke_travel > 0. || self.hover_stroke.is_some() {
                            c.tap_possible = false;
                        }
                    }
                    self.head_press_origin = None;
                    self.window_press = None;
                    self.torso_drag_last = None;
                    self.drag_win_origin = None;
                    self.wayland_drag_started = None;
                    let _ = self.state.release();
                    if held_hand || self.contact.is_some_and(|(t, _)| t == Target::Torso) {
                        // These holds ease back in the rig.
                        self.contact = None;
                    } else {
                        self.end_contact();
                    }
                }
                if self.window_mode == WindowMode::Framed {
                    self.backdrop.paint_border(ui.painter(), rect);
                }
            });
        let previous = (self.saved.avatar_package.is_some()
            || ((!self.saved.outfit_assets.is_empty()
                || matches!(
                    self.saved.wardrobe,
                    crate::profile::WardrobeSetting::Catalog(_)
                ))
                && !self.saved.manual_override
                && self.saved.launch_avatar.is_none()))
        .then(|| self.state.clone());
        self.menu_ui(ctx);
        self.settings_ui(ctx);
        self.chat_ui(ctx, global_ptt, release_tap);
        #[cfg(all(feature = "desktop", target_os = "linux"))]
        if let Some(bridge) = &self.shoji {
            if self.window_mode == WindowMode::Transparent
                && self.ledge_settings.enabled
                && !bridge.is_full_output()
            {
                if let Some(win_rect) = bridge.window_rect() {
                    let surfaces = bridge.surfaces();
                    let dragging_window = self.window_press.is_some()
                        || self.contact.is_some_and(|(t, _)| t == Target::Torso);
                    if let Some(snap) = self.ledge.update(
                        self.ledge_settings,
                        win_rect,
                        dragging_window,
                        0.84,
                        &surfaces,
                    ) {
                        bridge.set_seat(Some(snap.surface_id), Some(snap.probe));
                        if (win_rect.min - snap.target_pos).length() > 1.5 {
                            bridge.request_move(snap.target_pos);
                        }
                    } else {
                        bridge.set_seat(None, None);
                    }
                }
            } else {
                self.ledge.clear();
                bridge.set_seat(None, None);
            }
            let l = self.knock_lowering.clamp(0., 1.);
            let knock_lower = l * l * (3. - 2. * l);
            let solid_input = drag
                || self.contact.is_some()
                || self.window_press.is_some()
                || self.breast_grab.is_some()
                || self.menu.is_some();
            bridge.update(
                self.window_mode,
                self.global_ptt,
                knock_lower,
                solid_input,
                self.behavior.follow_cursor,
                ctx.screen_rect(),
                &body,
            );
        }
        #[cfg(feature = "desktop")]
        if let Err(e) = self
            .input_native
            .update(
                ctx,
                _frame,
                &body,
                &self.ui_rects,
                drag
                    || self.contact.is_some()
                    || self.window_press.is_some()
                    || self.breast_grab.is_some()
                    || self.menu.is_some()
                    || (self.window_mode != WindowMode::Transparent && !self.overlay_framed()),
            )
        {
            self.notice = format!("Сквозной ввод недоступен: {e}");
            self.input_native = Default::default();
            ctx.send_viewport_cmd(ViewportCommand::MousePassthrough(false));
        }
        if let Some(previous) = previous {
            self.commit_outfit(ctx, previous);
        }
        self.poll_convert_job(ctx);
        if let Err(e) = self.tick_dance(ctx) {
            self.notice = e;
            self.playback = None;
            self.requested = None;
            let _ = self.state.stop_dance();
        }
        self.store_profile(Some(ctx));
        if self.contact.is_some()
            || self.breast_grab.is_some()
            || self.nylon.active()
            || self.frame.grab_active()
            || self.releasing.is_some()
            || self.switching.is_some()
            || self.performing.is_some()
            || self.state.activity() != Activity::Idle
            || self.state.animated()
            || matches!(
                &self.mesh,
                Some(Resource::Animated(r))
                    if r.warmup.is_some() || (r.live_pose.is_some() && r.live_blend < 0.999)
            )
        {
            // Active interaction or dance: smooth 60 FPS pacing without pegging a CPU core at 100%.
            ctx.request_repaint_after(Duration::from_millis(16));
        } else if self.frame.skirt_active() {
            ctx.request_repaint_after(Duration::from_millis(16));
        }
    }
    fn on_exit(&mut self, _: Option<&eframe::glow::Context>) {
        self.end_performance();
        if let Some((gl,renderer))=self.gpu.take(){unsafe{renderer.destroy(&gl);}}
        #[cfg(not(target_os = "android"))]
        drop(self.account_panel.take());
        #[cfg(all(feature="desktop",not(target_os="android")))]
        if let Some(mut process)=self.live.take(){process.finish();}
        #[cfg(feature = "desktop")]
        {
            self.input_native = Default::default();
        }
        self.store_profile(None);
    }
}

pub fn launch(options: eframe::NativeOptions) -> eframe::Result {
    #[cfg(target_os = "android")]
    let dir = options
        .android_app
        .as_ref()
        .and_then(|app| app.internal_data_path());
    #[cfg(not(target_os = "android"))]
    let dir = dirs::config_dir().map(|p| p.join("OpenANImates"));
    let path = std::env::var_os("OPENANIMATES_PROFILE")
        .map(std::path::PathBuf::from)
        .or_else(|| dir.map(|p| p.join("profile.json")));
    eframe::run_native(
        "OpenANImates",
        options,
        Box::new(move |cc| {
            let mut app = App::default();
            #[cfg(all(feature = "desktop", target_os = "linux"))]
            {
                app.shoji = shoji::Bridge::start(&cc.egui_ctx);
            }
            theme::apply(&cc.egui_ctx, app.theme_preset);
            i18n::set_language(app.ui_language);
            if !cfg!(target_os="android"){
                if let Some(gl)=&cc.gl{
                    match unsafe{surface_gl::Renderer::new(gl)}{
                        Ok(renderer)=>app.gpu=Some((gl.clone(),std::sync::Arc::new(renderer))),
                        Err(e)=>{
                            eprintln!("OpenANImates surface=egui reason=fragment-program-unavailable");
                            app.notice=format!("Шейдер поверхности недоступен: {e}");
                        },
                    }
                }
            }
            app.state
                .install_wardrobe(crate::wardrobe::Wardrobe::preset(false), false);
            if let Err(e) = app.restore(&cc.egui_ctx, path) {
                app.notice = e;
            }
            if app.mesh.is_none() {
                app.settings = true;
                app.settings_page = SettingsPage::Avatar;
            }
            #[cfg(feature = "desktop")]
            if let Err(e) = app.input_native.open(cc) {
                app.notice = format!("{} Сквозной ввод недоступен: {e}", app.notice)
                    .trim()
                    .into();
            }
            Ok(Box::new(app))
        }),
    )
}
