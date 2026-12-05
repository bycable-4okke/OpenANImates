use crate::{chat::Chat, voice::Settings, Companion, HairColor, HairStyle, Outfit, Pose};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum OutfitAsset {
    File(PathBuf),
    Hairstyles(BTreeMap<String, PathBuf>),
}
#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum WardrobeSetting {
    Preset(String),
    Catalog(std::sync::Arc<crate::wardrobe::Wardrobe>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WindowMode {
    #[default]
    #[serde(alias = "enlarged", alias = "holographic")]
    Transparent,
    #[serde(alias = "pip", alias = "background")]
    Framed,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum FrameCorner {
    #[default]
    TopRight,
    TopLeft,
    BottomRight,
    BottomLeft,
}

fn default_frame_color() -> [u8; 3] {
    [18, 20, 28]
}
fn default_frame_offset_y() -> f32 {
    0.0
}
fn default_frame_zoom() -> f32 {
    1.0
}
fn default_frame_width() -> f32 {
    280.
}
fn default_frame_height() -> f32 {
    360.
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct FrameSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub background_image: Option<PathBuf>,
    #[serde(default = "default_frame_color")]
    pub background_color: [u8; 3],
    #[serde(default = "default_bg_zoom")]
    pub bg_zoom: f32,
    pub bg_offset_x: f32,
    pub bg_offset_y: f32,
    pub camera_yaw: f32,
    #[serde(default = "default_camera_pitch")]
    pub camera_pitch: f32,
    pub offset_x: f32,
    #[serde(default = "default_frame_offset_y")]
    pub offset_y: f32,
    #[serde(default = "default_frame_zoom")]
    pub zoom: f32,
    pub corner: FrameCorner,
    #[serde(default = "default_frame_width")]
    pub width: f32,
    #[serde(default = "default_frame_height")]
    pub height: f32,
}

fn default_bg_zoom() -> f32 {
    1.0
}

fn default_camera_pitch() -> f32 {
    3.5
}

impl Default for FrameSettings {
    fn default() -> Self {
        Self {
            background_image: None,
            background_color: default_frame_color(),
            bg_zoom: default_bg_zoom(),
            bg_offset_x: 0.,
            bg_offset_y: 0.,
            camera_yaw: 0.,
            camera_pitch: default_camera_pitch(),
            offset_x: 0.,
            offset_y: default_frame_offset_y(),
            zoom: default_frame_zoom(),
            corner: FrameCorner::default(),
            width: default_frame_width(),
            height: default_frame_height(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LedgeSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub snap_to_windows: bool,
    #[serde(default = "default_true")]
    pub snap_to_dock: bool,
}

impl Default for LedgeSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            snap_to_windows: true,
            snap_to_dock: true,
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BehaviorSettings {
    pub follow_cursor: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Profile {
    pub avatar_package: Option<PathBuf>,
    #[serde(skip)]
    package: Option<crate::avatar::Package>,
    #[serde(skip)]
    pub avatar_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    package_outfit: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    package_hairstyle: Option<String>,
    pub wardrobe: WardrobeSetting,
    pub selected_outfit: Option<String>,
    pub active_hairstyle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    outfit: Option<Outfit>,
    #[serde(skip)]
    inherited_wardrobe: bool,
    style: HairStyle,
    color: HairColor,
    pose: Pose,
    stepped_back: bool,
    model: String,
    harness: String,
    endpoint: String,
    executable: String,
    pub dsh: crate::dsh::Settings,
    pub memory: crate::memory::Settings,
    streaming: bool,
    pub asset: Option<PathBuf>,
    pub dance_catalog: Option<PathBuf>,
    pub outfit_assets: BTreeMap<String, OutfitAsset>,
    pub manual_override: bool,
    pub hide_censor_bars: bool,
    pub manual_asset: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub characters: Vec<PathBuf>,
    #[serde(skip)]
    pub launch_avatar: Option<PathBuf>,
    pub zoom: f32,
    pub window_mode: WindowMode,
    #[serde(default)]
    pub frame: FrameSettings,
    #[serde(default)]
    pub ledge: LedgeSettings,
    #[serde(default)]
    pub behavior: BehaviorSettings,
    pub global_ptt: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alt_chat: Option<bool>,
    pub speech: Settings,
    pub openani: crate::openani::Settings,
    pub openani_auto_start: bool,
    #[serde(default = "default_true")]
    pub cloth_physics: bool,
    #[serde(default)]
    pub physics: PhysicsSettings,
    #[serde(default)]
    pub lighting: LightingSettings,
    #[serde(default)]
    pub theme: ThemePreset,
    #[serde(default)]
    pub language: UiLanguage,
    #[serde(default)]
    pub body_sliders_by_character: BTreeMap<String, BTreeMap<String, f32>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ShaderPreset {
    #[default]
    #[serde(alias = "auto")]
    Model,
    #[serde(alias = "ani")]
    SoftRim,
    #[serde(alias = "miyabi")]
    CrispCel,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct LightingSettings {
    pub custom: bool,
    /// Visual shader & lighting preset applied on the fly.
    pub shader_preset: ShaderPreset,
    /// Horizontal light angle in degrees (-180..=180; 0 = straight front, + = right, - = left).
    pub azimuth: f32,
    /// Vertical light elevation in degrees (-45..=85).
    pub elevation: f32,
    /// Key light intensity multiplier (0.2..=2.0).
    pub intensity: f32,
    /// Ambient fill multiplier (0.2..=2.0).
    pub ambient: f32,
    /// Shadow strength multiplier (0.0..=2.0).
    pub shadow_strength: f32,
    /// Self-shadow softness / filter radius multiplier (0.25..=2.5).
    pub shadow_softness: f32,
    /// Rim light intensity multiplier (0.0..=2.0).
    pub rim_intensity: f32,
    /// Project shadow onto an invisible vertical wall behind the character.
    pub wall_shadow: bool,
    /// Distance of the shadow wall behind the character in metres (0.15..=2.50).
    pub wall_distance: f32,
}
impl LightingSettings {
    pub fn normalized(mut self) -> Self {
        let def = Self::default();
        let norm = |v: f32, lo: f32, hi: f32, d: f32| if v.is_finite() { v.clamp(lo, hi) } else { d };
        self.azimuth = norm(self.azimuth, -180.0, 180.0, def.azimuth);
        self.elevation = norm(self.elevation, -45.0, 85.0, def.elevation);
        self.intensity = norm(self.intensity, 0.25, 2.0, def.intensity);
        self.ambient = norm(self.ambient, 0.25, 2.0, def.ambient);
        self.shadow_strength = norm(self.shadow_strength, 0.0, 2.0, def.shadow_strength);
        self.shadow_softness = norm(self.shadow_softness, 0.25, 2.5, def.shadow_softness);
        self.rim_intensity = norm(self.rim_intensity, 0.0, 2.0, def.rim_intensity);
        self.wall_distance = norm(self.wall_distance, 0.15, 2.50, def.wall_distance);
        self
    }
}
impl Default for LightingSettings {
    fn default() -> Self {
        Self {
            custom: false,
            shader_preset: ShaderPreset::Model,
            azimuth: 30.0,
            elevation: 33.0,
            intensity: 1.0,
            ambient: 1.0,
            shadow_strength: 1.0,
            shadow_softness: 1.0,
            rim_intensity: 1.0,
            wall_shadow: true,
            wall_distance: 0.50,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ThemePreset {
    #[default]
    System,
    Graphite,
    Obsidian,
    Nord,
    Paper,
    Sand,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum UiLanguage {
    En,
    Ru,
}

impl UiLanguage {
    pub fn system_default() -> Self {
        for var in ["LC_ALL", "LC_MESSAGES", "LANGUAGE", "LANG"] {
            if let Ok(raw) = std::env::var(var) {
                let first = raw.split(':').next().unwrap_or("").trim();
                if first.is_empty() || first.eq_ignore_ascii_case("C") || first.eq_ignore_ascii_case("POSIX") {
                    continue;
                }
                let lower = first.to_ascii_lowercase();
                if lower == "ru" || lower.starts_with("ru_") || lower.starts_with("ru-") {
                    return Self::Ru;
                }
                return Self::En;
            }
        }
        Self::En
    }
}

impl Default for UiLanguage {
    fn default() -> Self {
        Self::system_default()
    }
}

fn default_one() -> f32 {
    1.0
}
fn default_cursor_radius() -> f32 {
    0.22
}
fn default_cursor_turbulence() -> f32 {
    0.25
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct PhysicsTuning {
    pub gravity: f32,
    pub stiffness: f32,
    pub damping: f32,
    pub cursor: f32,
}
impl Default for PhysicsTuning {
    fn default() -> Self {
        Self {
            gravity: 1.0,
            stiffness: 1.0,
            damping: 1.0,
            cursor: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PhysicsMode {
    #[default]
    #[serde(alias = "our", alias = "open-ani", alias = "openani")]
    Engine,
    #[serde(alias = "original")]
    Author,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StockingsTearMode {
    #[default]
    Procedural,
    AuthoredMesh,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct PhysicsSettings {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub mode: PhysicsMode,
    #[serde(default = "default_true")]
    pub upper_cloth: bool,
    #[serde(default = "default_true")]
    pub lower_cloth: bool,
    #[serde(default = "default_true")]
    pub ears_tails: bool,
    #[serde(default = "default_true")]
    pub breasts: bool,
    #[serde(default = "default_true")]
    pub hair: bool,
    #[serde(default)]
    pub upper_tuning: PhysicsTuning,
    #[serde(default)]
    pub lower_tuning: PhysicsTuning,
    #[serde(default)]
    pub ears_tails_tuning: PhysicsTuning,
    #[serde(default)]
    pub breasts_tuning: PhysicsTuning,
    #[serde(default)]
    pub hair_tuning: PhysicsTuning,
    #[serde(default = "default_one")]
    pub hair_gravity_hang: f32,
    #[serde(default = "default_cursor_radius")]
    pub cursor_radius: f32,
    #[serde(default = "default_cursor_turbulence")]
    pub cursor_turbulence: f32,
    #[serde(default)]
    pub stockings_tear: bool,
    #[serde(default)]
    pub stockings_tear_mode: StockingsTearMode,
}
impl Default for PhysicsSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: PhysicsMode::Engine,
            upper_cloth: true,
            lower_cloth: true,
            ears_tails: true,
            breasts: true,
            hair: true,
            upper_tuning: PhysicsTuning::default(),
            lower_tuning: PhysicsTuning::default(),
            ears_tails_tuning: PhysicsTuning::default(),
            breasts_tuning: PhysicsTuning::default(),
            hair_tuning: PhysicsTuning::default(),
            hair_gravity_hang: default_one(),
            cursor_radius: default_cursor_radius(),
            cursor_turbulence: default_cursor_turbulence(),
            stockings_tear: false,
            stockings_tear_mode: StockingsTearMode::Procedural,
        }
    }
}
impl PhysicsSettings {
    pub fn all(enabled: bool) -> Self {
        Self {
            enabled,
            mode: PhysicsMode::Engine,
            upper_cloth: enabled,
            lower_cloth: enabled,
            ears_tails: enabled,
            breasts: enabled,
            hair: enabled,
            ..Self::default()
        }
    }
    pub fn any(self) -> bool {
        self.enabled
            && (self.mode == PhysicsMode::Author
                || self.upper_cloth
                || self.lower_cloth
                || self.ears_tails
                || self.breasts
                || self.hair)
    }
    pub fn toggles_eq(self, other: Self) -> bool {
        self.enabled == other.enabled
            && self.mode == other.mode
            && self.upper_cloth == other.upper_cloth
            && self.lower_cloth == other.lower_cloth
            && self.ears_tails == other.ears_tails
            && self.breasts == other.breasts
            && self.hair == other.hair
    }
}
impl Default for Profile {
    fn default() -> Self {
        let c = Companion::default();
        let chat = Chat::default();
        Self {
            avatar_package: None,
            package: None,
            package_outfit: None,
            package_hairstyle: None,
            avatar_error: None,
            wardrobe: WardrobeSetting::Preset("neutral".into()),
            selected_outfit: None,
            active_hairstyle: None,
            outfit: None,
            inherited_wardrobe: false,
            style: c.style,
            color: c.color,
            pose: c.pose,
            stepped_back: false,
            model: if cfg!(target_os = "android") {
                c.model
            } else {
                String::new()
            },
            harness: if cfg!(target_os = "android") {
                "http"
            } else {
                "dsh"
            }
            .into(),
            endpoint: chat.endpoint.clone(),
            executable: chat.executable.clone(),
            dsh: chat.dsh.clone(),
            memory: Default::default(),
            streaming: chat.streaming,
            asset: None,
            dance_catalog: None,
            outfit_assets: Default::default(),
            manual_override: false,
            hide_censor_bars: false,
            manual_asset: None,
            characters: Vec::new(),
            launch_avatar: None,
            zoom: 1.,
            window_mode: WindowMode::default(),
            frame: FrameSettings::default(),
            ledge: LedgeSettings::default(),
            behavior: BehaviorSettings::default(),
            global_ptt: false,
            alt_chat: None,
            speech: Settings::default(),
            openani: Default::default(),
            openani_auto_start: false,
            cloth_physics: true,
            physics: PhysicsSettings::default(),
            lighting: LightingSettings::default(),
            theme: ThemePreset::default(),
            language: UiLanguage::default(),
            body_sliders_by_character: BTreeMap::new(),
        }
    }
}
impl Profile {
    pub fn remember_character(&mut self, path: &Path) {
        let normalized = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        if !self.characters.iter().any(|p| p == &normalized) {
            self.characters.push(normalized);
            if self.characters.len() > 64 {
                self.characters.remove(0);
            }
        }
    }

    #[cfg(feature = "ui")]
    pub(crate) fn has_avatar_package(&self) -> bool {
        self.package.is_some()
    }

    fn body_slider_path_id(kind: &str, path: &Path) -> String {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        format!("{kind}:{}", path.to_string_lossy())
    }

    pub fn body_slider_profile_id(&self) -> String {
        if let Some(path) = self.avatar_package.as_deref().filter(|_| self.package.is_some()) {
            return Self::body_slider_path_id("package", path);
        }
        let model = self.launch_avatar.as_deref().or_else(|| {
            if self.manual_override {
                self.manual_asset.as_deref()
            } else {
                self.asset.as_deref()
            }
        });
        model.map_or_else(
            || "builtin".to_owned(),
            |path| Self::body_slider_path_id("model", path),
        )
    }

    pub fn selected_asset(&self, s: &Companion) -> Option<&Path> {
        if let Some(package) = &self.package {
            return catalog_asset(&package.wardrobe, s).or(package.asset.as_deref());
        }
        if let Some(p) = &self.launch_avatar {
            return Some(p);
        }
        if self.manual_override {
            return self.manual_asset.as_deref();
        }
        if let WardrobeSetting::Catalog(catalog) = &self.wardrobe {
            return catalog_asset(catalog, s).or(self.asset.as_deref());
        }
        let variant = self.outfit_assets.get(s.outfit_id()).and_then(|v| match v {
            OutfitAsset::File(p) => Some(p),
            OutfitAsset::Hairstyles(map) => map
                .get(match s.style {
                    HairStyle::TwinTails => "twin_tails",
                    HairStyle::Ponytail => "ponytail",
                    HairStyle::Bun => "bun",
                })
                .or_else(|| map.get("default")),
        });
        variant.map(PathBuf::as_path).or(self.asset.as_deref())
    }
    fn capture_outfit(&mut self, s: &Companion) {
        if self.package.is_some() {
            self.package_outfit = Some(s.outfit_id().into());
            self.package_hairstyle = Some(s.hairstyle.clone());
            return;
        }
        self.selected_outfit = Some(s.outfit_id().into());
        self.active_hairstyle = Some(s.hairstyle.clone());
        self.outfit = s.legacy.then_some(s.outfit);
        self.style = s.style;
    }
    pub fn capture(&mut self, s: &Companion, c: &Chat) {
        self.capture_outfit(s);
        self.color = s.color;
        self.pose = s.pose;
        self.stepped_back = s.stepped_back;
        self.model.clone_from(&s.model);
        self.harness.clone_from(&s.harness);
        self.endpoint.clone_from(&c.endpoint);
        self.executable.clone_from(&c.executable);
        self.dsh.clone_from(&c.dsh);
        self.dsh.api_key.clear();
        self.memory.clone_from(&c.memory);
        self.streaming = c.streaming;
    }
    pub(crate) fn apply_outfit(&self, s: &mut Companion) {
        if let Some(package) = &self.package {
            let mut wardrobe = package.wardrobe.clone();
            if wardrobe.name.trim().is_empty() || wardrobe.name.trim().eq_ignore_ascii_case("Компаньон") {
                if let Some(dir_name) = self
                    .avatar_package
                    .as_deref()
                    .and_then(|p| p.parent())
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .map(|n| n.replace(['_', '-'], " ").trim().to_owned())
                    .filter(|n| !n.is_empty())
                {
                    let mut owned = (*wardrobe).clone();
                    owned.name = dir_name.clone();
                    if owned.aliases.is_empty() {
                        owned.aliases.push(dir_name);
                    }
                    wardrobe = owned.into();
                }
            }
            s.install_wardrobe(wardrobe, false);
            if let Some(h) = &self.package_hairstyle {
                s.set_hairstyle(h.clone());
            }
            if let Some(o) = self.package_outfit.as_ref().and_then(|id| s.select(id)) {
                s.set_outfit(o);
            }
            return;
        }
        let legacy = matches!(&self.wardrobe,WardrobeSetting::Preset(p) if p=="ani");
        let source_asset = self
            .launch_avatar
            .as_deref()
            .or_else(|| self.manual_override.then_some(self.manual_asset.as_deref()).flatten())
            .or(self.asset.as_deref());
        let catalog = match &self.wardrobe {
            WardrobeSetting::Catalog(cat) => cat.clone(),
            _ => {
                let mut cat = crate::wardrobe::Wardrobe::preset(legacy);
                if !legacy {
                    if let Some(stem) = source_asset
                        .and_then(|p| p.file_stem())
                        .and_then(|s| s.to_str())
                        .map(|s| s.replace(['_', '-'], " ").trim().to_owned())
                        .filter(|s| !s.is_empty())
                    {
                        cat.name = stem.clone();
                        cat.aliases = vec![stem];
                    }
                }
                cat.into()
            }
        };
        s.install_wardrobe(catalog, legacy);
        if legacy {
            s.style = self.style;
            s.hairstyle = match self.style {
                HairStyle::TwinTails => "twin_tails",
                HairStyle::Ponytail => "ponytail",
                HairStyle::Bun => "bun",
            }
            .into();
        }
        if let Some(h) = &self.active_hairstyle {
            s.set_hairstyle(h.clone());
        }
        if let Some(o) = self
            .selected_outfit
            .as_deref()
            .and_then(|id| s.select(id))
            .or_else(|| self.outfit.filter(|o| legacy && s.entry(*o).is_some()))
        {
            s.set_outfit(o);
        }
    }
    pub fn apply(&self, s: &mut Companion, c: &mut Chat) {
        self.apply_outfit(s);
        s.color = self.color;
        s.pose = self.pose;
        s.stepped_back = self.stepped_back;
        s.model.clone_from(&self.model);
        s.harness.clone_from(&self.harness);
        c.endpoint.clone_from(&self.endpoint);
        c.executable.clone_from(&self.executable);
        c.dsh.clone_from(&self.dsh);
        c.memory.clone_from(&self.memory);
        c.streaming = self.streaming;
    }
    /// Prepare a replacement without touching the live conversation, model or interaction state.
    pub fn stage_avatar(
        &self,
        s: &Companion,
        path: Option<&Path>,
    ) -> Result<(Self, Companion), String> {
        let mut p = self.clone();
        p.capture_outfit(s);
        let package = path.map(crate::avatar::Package::open).transpose()?;
        (p.avatar_package, p.package) = package.unzip();
        p.avatar_error = None;
        p.package_outfit = None;
        p.package_hairstyle = None;
        let mut next = s.clone();
        p.apply_outfit(&mut next);
        next.changed_body();
        Ok((p, next))
    }
    pub fn avatar_status(&self, s: &Companion) -> serde_json::Value {
        serde_json::json!({"package":self.package.as_ref().and(self.avatar_package.as_ref()),"requested_package":self.avatar_package,"error":self.avatar_error,"asset":self.selected_asset(s),"name":s.wardrobe.name,
            "outfit":s.outfit_id(),"hairstyle":s.hairstyle,"pose":s.pose,"model":s.model,"harness":s.harness})
    }
    pub fn fallback_avatar(&mut self, s: &mut Companion, error: String) {
        self.package = None;
        self.avatar_error = Some(format!(
            "Пакет аватара недоступен. Выбран базовый аватар. {error}"
        ));
        self.apply_outfit(s);
    }
    pub fn load(path: &Path) -> Result<Self, String> {
        Self::layers(None, Some(path), None)
    }
    pub fn layers(
        portable: Option<&Path>,
        user: Option<&Path>,
        avatar: Option<PathBuf>,
    ) -> Result<Self, String> {
        let mut merged = serde_json::to_value(Self::default()).map_err(|e| e.to_string())?;
        let mut inherited_wardrobe = false;
        let mut model_set = false;
        for (source, path) in [portable, user]
            .into_iter()
            .enumerate()
            .filter_map(|(i, p)| p.map(|p| (i, p)))
        {
            let f = match std::fs::File::open(path) {
                Ok(f) => f,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
                Err(e) => return Err(e.to_string()),
            };
            let mut bytes = vec![];
            f.take(65537)
                .read_to_end(&mut bytes)
                .map_err(|e| e.to_string())?;
            if bytes.len() > 65536 {
                return Err("Слишком большой файл профиля".into());
            }
            let mut layer: serde_json::Value =
                serde_json::from_slice(&bytes).map_err(|e| format!("Некорректный профиль: {e}"))?;
            model_set |= layer.get("model").is_some();
            if layer.get("physics").is_none() {
                if let Some(enabled) = layer.get("cloth_physics").and_then(|v| v.as_bool()) {
                    layer["physics"] = serde_json::json!({
                        "upper_cloth": enabled,
                        "lower_cloth": enabled,
                        "ears_tails": enabled,
                        "hair": enabled,
                    });
                }
            }
            if layer.pointer("/dsh/runtime").is_none()
                && (layer["harness"] == "dsh"
                    || layer.pointer("/dsh/program").is_some()
                    || layer.pointer("/dsh/args").is_some())
            {
                let old = &mut layer["dsh"];
                if old.is_null() {
                    *old = serde_json::json!({});
                }
                if !old.is_object() {
                    return Err("Настройки dsh должны быть объектом".into());
                }
                old["runtime"] = "auto".into();
                if old["custom"] != true
                    && (old["program"].is_null() || old["program"] == "dsh")
                    && (old["args"].is_null()
                        || old["args"] == serde_json::json!(["--profile", "sdk-minimal"]))
                    && old["provider"] == "deepseek"
                {
                    old["provider"] = "deepseek-official".into();
                }
            }
            if layer.get("wardrobe").is_none()
                && (layer["outfit"].is_string()
                    || layer
                        .get("outfit_assets")
                        .and_then(|v| v.as_object())
                        .is_some_and(|o| !o.is_empty()))
                && !merged["wardrobe"].is_object()
            {
                layer["wardrobe"] = "ani".into();
            }
            if layer.get("wardrobe").is_some() {
                inherited_wardrobe = source == 0;
                merged["selected_outfit"] = serde_json::Value::Null;
                merged["active_hairstyle"] = serde_json::Value::Null;
            }
            let resolve = |v: &serde_json::Value| -> Result<serde_json::Value, String> {
                let s = v
                    .as_str()
                    .filter(|s| !s.is_empty())
                    .ok_or("Нужен непустой путь к модели")?;
                let p = std::path::absolute(path.parent().unwrap_or(Path::new(".")).join(s))
                    .map_err(|e| e.to_string())?;
                serde_json::to_value(p).map_err(|e| e.to_string())
            };
            for key in ["asset", "manual_asset", "dance_catalog", "avatar_package"] {
                if let Some(v) = layer.get_mut(key).filter(|v| !v.is_null()) {
                    *v = resolve(v)?;
                }
            }
            if let Some(chars) = layer.get_mut("characters").and_then(|v| v.as_array_mut()) {
                for entry in chars {
                    if !entry.is_null() {
                        *entry = resolve(entry)?;
                    }
                }
            }
            if let Some(outfits) = layer
                .pointer_mut("/wardrobe/outfits")
                .and_then(|v| v.as_array_mut())
            {
                for o in outfits {
                    if let Some(v) = o.get_mut("asset").filter(|v| !v.is_null()) {
                        *v = resolve(v)?;
                    }
                    if let Some(paths) = o.get_mut("hair_assets") {
                        for (style, file) in paths
                            .as_object_mut()
                            .ok_or("hair_assets должен быть объектом")?
                        {
                            if style.trim().is_empty() {
                                return Err("Пустой ID причёски".into());
                            }
                            *file = resolve(file)?;
                        }
                    }
                }
            }
            if let Some(entries) = layer.get("outfit_assets") {
                let mut normalized = serde_json::Map::new();
                for (k, v) in entries
                    .as_object()
                    .ok_or("outfit_assets должен быть объектом")?
                {
                    let outfit = Outfit::parse(k).ok_or("Неизвестный ключ outfit_assets")?;
                    let mut value = v.clone();
                    if let Some(styles) = value.as_object_mut() {
                        if outfit != Outfit::Bare {
                            return Err("Варианты причёсок разрешены только для 00".into());
                        }
                        for (style, path) in styles {
                            if !matches!(
                                style.as_str(),
                                "twin_tails" | "ponytail" | "bun" | "default"
                            ) {
                                return Err("Неизвестная причёска в outfit_assets".into());
                            }
                            *path = resolve(path)?;
                        }
                    } else {
                        value = resolve(v)?;
                    }
                    if normalized.insert(outfit.id().into(), value).is_some() {
                        return Err("Повтор ключа outfit_assets".into());
                    }
                }
                layer["outfit_assets"] = normalized.into();
            }
            let fields = layer
                .as_object()
                .ok_or("Профиль должен быть объектом JSON")?;
            if fields.contains_key("body_sliders_by_character") || fields.contains_key("body_sliders") {
                let merged = merged.as_object_mut().unwrap();
                merged.remove("body_sliders_by_character");
                merged.remove("body_sliders");
            }
            for (k, v) in fields {
                if matches!(k.as_str(), "speech" | "outfit_assets" | "dsh" | "openani") && v.is_object() {
                    for (key, val) in v.as_object().unwrap() {
                        merged[k][key] = val.clone();
                    }
                } else {
                    merged[k] = v.clone();
                }
            }
        }
        let legacy_body_sliders = if merged.get("body_sliders_by_character").is_none() {
            merged
                .as_object_mut()
                .unwrap()
                .remove("body_sliders")
                .map(serde_json::from_value::<BTreeMap<String, f32>>)
                .transpose()
                .map_err(|e| format!("Некорректный профиль: {e}"))?
        } else {
            None
        };
        let mut profile: Self =
            serde_json::from_value(merged).map_err(|e| format!("Некорректный профиль: {e}"))?;
        profile.inherited_wardrobe = inherited_wardrobe;
        profile.dsh.account_dir = user.or(portable.filter(|p| p.is_file()))
            .map(|p| crate::dsh::session_root(p).join("account"));
        if let Some(path) = &profile.avatar_package {
            match crate::avatar::Package::open(path) {
                Ok((path, package)) => {
                    profile.avatar_package = Some(path);
                    profile.package = Some(package);
                }
                Err(e) => {
                    profile.avatar_error = Some(format!(
                        "Пакет аватара недоступен. Выбран базовый аватар. {e}"
                    ))
                }
            }
        }
        if !model_set && matches!(profile.harness.as_str(), "http" | "stdio") {
            profile.model = "default".into();
        }
        match &profile.wardrobe {
            WardrobeSetting::Catalog(c) => c.validate()?,
            WardrobeSetting::Preset(p) if p == "ani" || p == "neutral" => {}
            _ => return Err("Неизвестный встроенный гардероб".into()),
        }
        if let Some(values) = legacy_body_sliders.filter(|values| !values.is_empty()) {
            let id = profile.avatar_package.as_deref().map_or_else(
                || profile.body_slider_profile_id(),
                |path| Self::body_slider_path_id("package", path),
            );
            profile.body_sliders_by_character.insert(id, values);
        }
        if let Some(avatar) = avatar {
            profile.launch_avatar = Some(std::path::absolute(avatar).map_err(|e| e.to_string())?);
        }
        Ok(profile)
    }
    pub fn save(&self, path: &Path) -> Result<(), String> {
        for url in [&self.endpoint, &self.speech.stt_url, &self.speech.tts_url, &self.dsh.base_url] {
            if let Ok(parsed) = reqwest::Url::parse(url) {
                if !parsed.username().is_empty()
                    || parsed.password().is_some()
                    || parsed.query().is_some()
                    || parsed.fragment().is_some()
                {
                    return Err("Перед сохранением уберите реквизиты, параметры и фрагмент из URL провайдера".into());
                }
            }
        }
        let dir = path
            .parent()
            .filter(|v| !v.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let mut f = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        let mut data = serde_json::to_value(self).map_err(|e| e.to_string())?;
        if self.inherited_wardrobe {
            data.as_object_mut().unwrap().remove("wardrobe");
        }
        serde_json::to_writer_pretty(&mut f, &data).map_err(|e| e.to_string())?;
        f.flush()
            .and_then(|_| f.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        f.persist(path).map_err(|e| e.error.to_string())?;
        Ok(())
    }
}
fn catalog_asset<'a>(catalog: &'a crate::wardrobe::Wardrobe, s: &Companion) -> Option<&'a Path> {
    catalog
        .outfits
        .iter()
        .find(|o| o.id == s.outfit_id())
        .and_then(|o| o.hair_assets.get(&s.hairstyle).or(o.asset.as_ref()))
        .map(PathBuf::as_path)
}
