//! SDK configuration shared by the profile, native settings and Telegram.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Runtime {
    Portable,
    Path,
    Auto,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Route {
    #[default]
    Registered,
    Compatible,
    Gpt,
}

/// Built-in DSH plugins toggleable from the OpenANImates Harness UI.
pub const PLUGINS: &[(&str, &str, &str)] = &[
    ("tool-fs", "Файловая система", "Чтение, поиск и редактирование файлов в рабочей папке."),
    ("tool-working-directory", "Рабочая директория", "Смена и проверка текущей рабочей директории агента."),
    ("terminal-bash", "Терминал (Bash)", "Запуск разовых команд в оболочке Bash."),
    ("persistent-bash", "Постоянный терминал (Bash)", "Интерактивная постоянная сессия Bash."),
    ("terminal-pwsh", "Терминал (PowerShell)", "Запуск разовых команд в PowerShell."),
    ("persistent-pwsh", "Постоянный терминал (PowerShell)", "Интерактивная постоянная сессия PowerShell."),
    ("mcp-resources", "MCP-ресурсы", "Чтение и подписка на ресурсы внешних MCP-серверов."),
];

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub program: String,
    pub args: Vec<String>,
    pub provider: String,
    pub route: Route,
    pub base_url: String,
    #[serde(skip)]
    pub api_key: String,
    pub context_window: u32,
    #[serde(skip)]
    pub account_dir: Option<PathBuf>,
    pub custom: bool,
    pub custom_memory_mcp: bool,
    pub agent_channels: std::collections::BTreeMap<String, PathBuf>,
    /// Legacy allow-list kept for migration; empty/missing now inherits DSH defaults.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub enabled_plugins: std::collections::BTreeSet<String>,
    /// Explicit per-plugin overrides for stock DSH: absent = inherit DSH default,
    /// `true` = force enable, `false` = force disable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_overrides: Option<std::collections::BTreeMap<String, bool>>,
    #[serde(default)]
    pub system_instructions: String,
    #[serde(default = "default_true")]
    pub desktop_launcher: bool,
    pub runtime: Runtime,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub runtime_dir: Option<PathBuf>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            program: "dsh".into(),
            args: vec!["--profile".into(), "sdk-minimal".into()],
            provider: "deepseek-official".into(),
            route: Route::Registered,
            base_url: String::new(),
            api_key: String::new(),
            context_window: 8192,
            account_dir: None,
            runtime: Runtime::Portable,
            runtime_dir: None,
            custom: false,
            custom_memory_mcp: false,
            agent_channels: Default::default(),
            enabled_plugins: Default::default(),
            plugin_overrides: None,
            system_instructions: String::new(),
            desktop_launcher: true,
        }
    }
}
fn default_true() -> bool {
    true
}
impl Settings {
    /// Returns the effective stock override for a catalog plugin:
    /// `None` = inherit DSH default, `Some(true)` = force on, `Some(false)` = force off.
    pub fn plugin_override(&self, id: &str) -> Option<bool> {
        if let Some(map) = &self.plugin_overrides {
            return map.get(id).copied();
        }
        if self.enabled_plugins.is_empty() {
            return None;
        }
        PLUGINS
            .iter()
            .any(|&(known, _, _)| known == id)
            .then(|| self.enabled_plugins.contains(id))
    }
    /// Sets or clears an explicit stock plugin override, materializing legacy state on first edit.
    pub fn set_plugin_override(&mut self, id: &str, value: Option<bool>) {
        if self.plugin_overrides.is_none() {
            let mut map = std::collections::BTreeMap::new();
            if !self.enabled_plugins.is_empty() {
                for &(known, _, _) in PLUGINS {
                    map.insert(known.to_owned(), self.enabled_plugins.contains(known));
                }
            }
            self.plugin_overrides = Some(map);
            self.enabled_plugins.clear();
        }
        if let Some(map) = &mut self.plugin_overrides {
            match value {
                Some(enabled) => {
                    map.insert(id.to_owned(), enabled);
                }
                None => {
                    map.remove(id);
                }
            }
        }
    }
    /// Clears all stock overrides so every plugin inherits DSH's own profile defaults.
    pub fn reset_plugin_overrides(&mut self) {
        self.plugin_overrides = Some(Default::default());
        self.enabled_plugins.clear();
    }
    /// Generates the YAML plugin patch for stock DSH containing only explicit overrides.
    pub fn companion_patch(&self) -> String {
        let mut out = String::new();
        for &(id, _, _) in PLUGINS {
            if let Some(enabled) = self.plugin_override(id) {
                let disabled = !enabled;
                out.push_str(&format!("- id: {id}\n  disabled: {disabled}\n"));
            }
        }
        out
    }
    pub fn provider_id(&self) -> &str {
        match self.route {
            Route::Registered => &self.provider,
            Route::Compatible => "openanimates-compatible",
            Route::Gpt => "openai-codex",
        }
    }
    pub fn stock(&self) -> bool {
        !self.custom && self.program == "dsh" && self.args == ["--profile", "sdk-minimal"]
    }
    pub fn selection(&self) -> Result<Launch, String> {
        let exe =
            std::env::current_exe().map_err(|_| "Не удалось определить папку OpenANImates")?;
        self.resolve_at(exe.parent().ok_or("Нет папки программы")?)
    }
    fn resolve_at(&self, dir: &Path) -> Result<Launch, String> {
        if !self.stock() {
            return Ok(Launch {
                runtime: "custom",
                program: self.program.clone().into(),
                entrypoint: None,
            });
        }
        let root = self.runtime_dir.clone().unwrap_or_else(|| dir.join("runtime"));
        if self.runtime != Runtime::Path && !root.is_absolute() {
            return Err("Укажите абсолютный путь к каталогу runtime DSH".into());
        }
        if self.runtime == Runtime::Path
            || (self.runtime == Runtime::Auto && !root.try_exists().map_err(|e| e.to_string())?)
        {
            return Ok(Launch {
                runtime: "path",
                program: "dsh".into(),
                entrypoint: None,
            });
        }
        let node = root.join(if cfg!(windows) {
            "node/node.exe"
        } else {
            "node/bin/node"
        });
        let sdk = root.join("dsh/node_modules/@deepseek-ai/dsh/lib/bin.js");
        if !node.is_file() || !sdk.is_file() {
            return Err(format!("Для комплекта DSH нужны оба файла: {} и {}. В настройках можно выбрать внешний dsh из PATH.",node.display(),sdk.display()));
        }
        Ok(Launch {
            runtime: "portable",
            program: node,
            entrypoint: Some(sdk),
        })
    }
    pub fn validate(&self, model: &str) -> Result<(), String> {
        if self.provider_id().trim().is_empty() || model.trim().is_empty() {
            return Err(
                "Укажите провайдера DSH и имя диалоговой модели в настройках профиля".into(),
            );
        }
        if self.program.trim().is_empty() {
            return Err("Укажите программу DSH".into());
        }
        self.validate_route()
    }
    pub fn validate_route(&self) -> Result<(), String> {
        if self.route != Route::Registered && !self.stock() {
            return Err("Выберите штатный DSH для этого маршрута или укажите провайдера своего профиля".into());
        }
        if self.route == Route::Compatible {
            crate::chat::endpoint(&self.base_url)?;
            if self.context_window == 0 {
                return Err("Окно контекста модели должно быть положительным".into());
            }
        }
        Ok(())
    }
}
#[derive(Serialize)]
pub struct Launch {
    pub runtime: &'static str,
    pub program: PathBuf,
    pub entrypoint: Option<PathBuf>,
}
pub fn session_root(profile: &Path) -> PathBuf {
    let mut sidecar = profile.as_os_str().to_owned();
    sidecar.push(".dsh");
    sidecar.into()
}
#[cfg(not(target_os = "android"))]
mod rpc;
#[cfg(not(target_os = "android"))]
pub mod account;
#[cfg(not(target_os = "android"))]
pub mod avatar;
#[cfg(all(feature = "desktop", target_os = "linux"))]
pub(crate) mod screen;
#[cfg(all(feature = "desktop", target_os = "linux"))]
pub(crate) mod desktop;
#[cfg(not(target_os = "android"))]
pub use rpc::probe;
#[cfg(not(target_os = "android"))]
pub(crate) use rpc::{turn, Daemon, DaemonHandle};

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compatible_routes_validate_before_sdk_launch() {
        let mut cfg = Settings {route: Route::Compatible, ..Settings::default()};
        for url in ["http://example.invalid/v1", "https://name:secret@example.invalid/v1",
            "https://example.invalid/v1?token=sensitive", "file:///tmp/model", ""] {
            cfg.base_url=url.into();
            assert!(cfg.validate("unit-test").is_err());
        }
        for url in ["http://localhost:7070/v1","http://[::1]:1234/v1","https://example.invalid/v1"] {
            cfg.base_url=url.into();
            assert!(cfg.validate("unit-test").is_ok());
        }
        cfg.context_window=0;
        assert!(cfg.validate("unit-test").is_err());
        cfg.route=Route::Gpt;
        assert_eq!(cfg.provider_id(),"openai-codex");
        assert!(cfg.validate("").is_err());
        cfg.custom=true;
        assert!(cfg.validate("unit-test").is_err());
        cfg.route=Route::Registered;
        assert!(cfg.validate("unit-test").is_ok());
    }
    #[test]
    fn portable_is_a_pair_and_partial_installs_never_use_path() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = Settings::default();
        assert!(cfg.resolve_at(tmp.path()).is_err());
        let old = Settings {
            runtime: Runtime::Auto,
            ..cfg.clone()
        };
        assert_eq!(old.resolve_at(tmp.path()).unwrap().runtime, "path");
        let sdk = tmp
            .path()
            .join("runtime/dsh/node_modules/@deepseek-ai/dsh/lib/bin.js");
        std::fs::create_dir_all(sdk.parent().unwrap()).unwrap();
        std::fs::write(&sdk, "test").unwrap();
        assert!(old.resolve_at(tmp.path()).is_err());
        let node = tmp.path().join(if cfg!(windows) {
            "runtime/node/node.exe"
        } else {
            "runtime/node/bin/node"
        });
        std::fs::create_dir_all(node.parent().unwrap()).unwrap();
        std::fs::write(&node, "test").unwrap();
        let result = cfg.resolve_at(tmp.path()).unwrap();
        assert_eq!(result.program, node);
        assert_eq!(result.entrypoint.as_ref(), Some(&sdk));
        let external = Settings {
            runtime: Runtime::Path,
            ..cfg
        };
        assert_eq!(external.resolve_at(tmp.path()).unwrap().runtime, "path");
    }
}
