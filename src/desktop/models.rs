use super::theme;
use crate::{chat::Chat, dsh::{Route, Settings}, voice::Job, Companion};
use eframe::egui;
use serde::Deserialize;
use std::{path::PathBuf, time::Duration};

#[derive(Clone, Copy, PartialEq, Hash)]
pub(super) enum HttpList { Chat, Dsh, Transcription, Speech, Voices }

impl HttpList {
    fn key(self) -> &'static str {
        match self {
            Self::Chat => "OPENANIMATES_API_KEY", Self::Dsh => "OPENANIMATES_DSH_API_KEY",
            Self::Transcription => "OPENANIMATES_STT_KEY", Self::Speech | Self::Voices => "OPENANIMATES_TTS_KEY",
        }
    }
}

#[derive(Clone, PartialEq, Hash)]
enum Source {
    Sdk(PathBuf, PathBuf, Option<String>),
    Http(String, HttpList),
    Manual,
}

impl Source {
    fn current(chat: &Chat, state: &Companion) -> Self {
        match state.harness.as_str() {
            "http" => Self::Http(chat.endpoint.clone(), HttpList::Chat),
            "dsh" if chat.dsh.route == Route::Compatible => Self::Http(chat.dsh.base_url.clone(), HttpList::Dsh),
            "dsh" => Self::sdk(&chat.dsh, Some(chat.dsh.provider_id().into())),
            _ => Self::Manual,
        }
    }

    fn sdk(cfg: &Settings, provider: Option<String>) -> Self {
        if !cfg.stock() { return Self::Manual; }
        let Ok(launch) = cfg.selection() else { return Self::Manual };
        if let Some(entry) = launch.entrypoint { return Self::Sdk(launch.program, entry, provider); }
        // PATH installs expose the JS entry point via a symlink.
        let entry = std::env::var_os("PATH").and_then(|paths| std::env::split_paths(&paths)
            .map(|dir| dir.join(&launch.program)).find_map(|p| p.canonicalize().ok().filter(|p| p.is_file())));
        entry.map_or(Self::Manual, |entry| Self::Sdk("node".into(), entry, provider))
    }
}

#[derive(Deserialize)]
struct Model {
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default, alias="pipeline_tag")]
    task: Option<String>,
}

#[derive(Default)]
pub(super) struct Catalog {
    source: Option<Source>,
    pending: Option<Job<Vec<Model>>>,
    rows: Vec<Model>,
    status: String,
}

impl Catalog {
    pub fn open(&mut self, chat: &Chat, state: &Companion) {
        let source = Source::current(chat, state);
        if self.set_source(source) && matches!(self.source, Some(Source::Sdk(..))) { self.refresh(""); }
    }

    fn set_source(&mut self, source: Source) -> bool {
        if self.source.as_ref() == Some(&source) { return false; }
        self.rows.clear();
        self.status.clear();
        self.pending = None;
        self.source = Some(source);
        true
    }

    fn refresh(&mut self, session_key: &str) {
        let Some(source) = self.source.clone() else { return };
        let session_key = session_key.to_owned();
        let job = Job::start(async move {
            let rows: Vec<Model> = match source {
                Source::Sdk(node, entry, provider) => {
                    const READ: &str = r#"
                        const {createRequire} = require('node:module');
                        const {pathToFileURL} = require('node:url');
                        const sdk = createRequire(process.argv[1]);
                        const provider = process.argv[2];
                        async function list() {
                            if (!provider) {
                                const {default: yaml} = await import(pathToFileURL(sdk.resolve('js-yaml')));
                                const patch = sdk.resolve('@deepseek-ai/dsh-sdk-minimal/cordis.patch.yml');
                                // Provider IDs are literals. Skip runtime expressions in unrelated settings.
                                const schema = yaml.DEFAULT_SCHEMA.extend([new yaml.Type('tag:yaml.org,2002:js', {
                                    kind: 'scalar', construct: () => null,
                                })]);
                                const entries = yaml.load(require('node:fs').readFileSync(patch, 'utf8'), {schema})
                                    .flatMap(op => op.insert ?? []);
                                const providers = new Set();
                                for (const {name,config} of entries) {
                                    if (name === '@deepseek-ai/dsh-llm-deepseek-api-key') providers.add('deepseek-official');
                                    if (name === '@deepseek-ai/dsh-llm-deepseek-account') providers.add('deepseek-account');
                                    if (name === '@deepseek-ai/dsh-llm-pi-ai') {
                                        for (const id of Object.keys(config?.providers ?? {})) providers.add(id);
                                    }
                                }
                                return [...providers].map(id => ({id}));
                            }
                            if (['deepseek-official','deepseek-account'].includes(provider)) {
                                const d = await import(pathToFileURL(sdk.resolve('@deepseek-ai/dsh-llm-deepseek')));
                                return d.resolveAdapterOptions({}).models;
                            }
                            const pi = createRequire(sdk.resolve('@deepseek-ai/dsh-llm-pi-ai'));
                            const catalog = await import(pathToFileURL(pi.resolve('@earendil-works/pi-ai/providers/all')));
                            return catalog.getBuiltinModels(provider);
                        }
                        list().then(rows => process.stdout.write(JSON.stringify(rows.map(({id,name}) => ({id,name})))))
                              .catch(() => process.exitCode = 1);
                    "#;
                    // pi-ai exposes its catalogue through an import-only package export.
                    let out = tokio::process::Command::new(node).args(["--conditions=import", "-e", READ]).arg(entry).arg(provider.unwrap_or_default())
                        .kill_on_drop(true).output().await.map_err(|_| "Не удалось открыть каталог установленного DSH")?;
                    if !out.status.success() { return Err("Каталог моделей этого комплекта DSH недоступен".into()) }
                    serde_json::from_slice(&out.stdout).map_err(|_| "Некорректный каталог моделей DSH")?
                }
                Source::Http(raw, list) => {
                    let mut url = crate::chat::endpoint(&raw)?;
                    let path = url.path().trim_end_matches('/');
                    let base = ["/chat/completions", "/audio/transcriptions", "/audio/speech"].iter()
                        .find_map(|suffix| path.strip_suffix(*suffix)).unwrap_or(path);
                    let resource = if list == HttpList::Voices { "audio/voices" } else { "models" };
                    url.set_path(&format!("{base}/{resource}"));
                    let mut req = reqwest::Client::builder().timeout(Duration::from_secs(10))
                        .redirect(reqwest::redirect::Policy::none()).build().map_err(|_| "HTTP-клиент недоступен")?.get(url);
                    let key = if list == HttpList::Dsh && !session_key.is_empty() { session_key }
                        else { std::env::var(list.key()).unwrap_or_default() };
                    if !key.is_empty() { req = req.bearer_auth(key); }
                    let mut res = req.send().await.map_err(|_| "Сервер моделей недоступен")?;
                    if !res.status().is_success() { return Err(format!("Сервис вернул HTTP {}", res.status())); }
                    let mut bytes = Vec::new();
                    while let Some(chunk) = res.chunk().await.map_err(|_| "Соединение с каталогом прервано")? {
                        if bytes.len() + chunk.len() > 1024 * 1024 { return Err("Каталог моделей слишком велик".into()); }
                        bytes.extend_from_slice(&chunk);
                    }
                    #[derive(Deserialize)]
                    #[serde(untagged)]
                    enum Entry { Full(Model), Id(String) }
                    #[derive(Deserialize)]
                    struct Listing { #[serde(alias="voices")] data: Vec<Entry> }
                    let entries = serde_json::from_slice::<Listing>(&bytes).map_err(|_| "Сервис не предоставил список")?.data;
                    let mut rows: Vec<_> = entries.into_iter().map(|entry| match entry {
                        Entry::Full(model) => model, Entry::Id(id) => Model { id, name: String::new(), task: None },
                    }).collect();
                    rows.retain(|model| match model.task.as_deref() {
                        Some("automatic-speech-recognition" | "transcription") => list == HttpList::Transcription,
                        Some("text-to-speech" | "speech-synthesis") => matches!(list, HttpList::Speech | HttpList::Voices),
                        Some("text-generation" | "chat") => matches!(list, HttpList::Chat | HttpList::Dsh),
                        _ => true,
                    });
                    rows
                }
                Source::Manual => return Err("У этого подключения нет каталога моделей".into()),
            };
            Ok(rows.into_iter().filter(|m| !m.id.trim().is_empty()).collect())
        });
        match job {
            Ok(job) => { self.pending = Some(job); self.status.clear(); }
            Err(error) => self.status = error,
        }
    }

    pub fn poll(&mut self, ctx: &egui::Context, chat: &Chat, state: &mut Companion) {
        if self.pending.is_none() { return; }
        if self.source != Some(Source::current(chat, state)) { self.pending = None; return; }
        self.receive(ctx);
        self.default_dialog(state);
    }

    fn default_dialog(&self, state: &mut Companion) {
        if state.model.is_empty() && matches!(&self.source, Some(Source::Sdk(_, _, Some(p))) if p == "deepseek-official") {
            if let Some(first) = self.rows.first() { state.model.clone_from(&first.id); }
        }
    }

    fn receive(&mut self, ctx: &egui::Context) {
        let Some(job) = &self.pending else { return };
        let Some(result) = job.poll() else { ctx.request_repaint_after(Duration::from_millis(60)); return };
        self.pending = None;
        match result {
            Ok(rows) if !rows.is_empty() => self.rows = rows,
            Ok(_) => self.status = "В каталоге нет подходящих вариантов".into(),
            Err(error) => self.status = error,
        }
    }

    pub fn dialog(&mut self, ui: &mut egui::Ui, chat: &Chat, state: &mut Companion) {
        self.open(chat, state);
        let key = if state.harness == "dsh" && chat.dsh.route == Route::Compatible { &chat.dsh.api_key[..] } else { "" };
        self.list(ui, "Диалоговая модель", &mut state.model, key);
        self.default_dialog(state);
    }

    pub fn providers(&mut self, ui: &mut egui::Ui, cfg: &mut Settings) {
        self.set_source(Source::sdk(cfg, None));
        self.list(ui, "Провайдер SDK", &mut cfg.provider, "");
    }

    #[cfg(feature = "desktop")]
    pub fn speech(&mut self, ui: &mut egui::Ui, label: &str, url: &str, list: HttpList, selected: &mut String) {
        self.set_source(Source::Http(url.to_owned(), list));
        self.list(ui, label, selected, "");
    }

    fn list(&mut self, ui: &mut egui::Ui, label: &str, current: &mut String, key: &str) {
        self.receive(ui.ctx());
        let title = self.rows.iter().find(|m| m.id == *current).filter(|m| !m.name.is_empty())
            .map(|m| m.name.clone()).unwrap_or_else(|| if current.is_empty() { "Выберите".into() } else { current.clone() });
        let source_id = egui::Id::new(&self.source);
        ui.push_id(source_id, |ui| theme::setting_list(ui, label, &title, |ui| {
            if !current.is_empty() && !self.rows.iter().any(|m| m.id == *current) {
                if theme::choice(ui, current, true).on_hover_text("Сохранено в профиле").clicked() { return true; }
            }
            if matches!(self.source, Some(Source::Manual)) {
                theme::caption(ui, if current.is_empty() { "У подключения нет каталога и в профиле нет сохранённого выбора." }
                    else { "У подключения нет каталога. Используется значение из профиля." });
                return false;
            }
            if self.rows.is_empty() && self.pending.is_none() && self.status.is_empty() { self.refresh(key); }
            let mut chosen = None;
            egui::ScrollArea::vertical().id_salt("catalog entries").max_height(235.).show(ui, |ui| {
                for model in &self.rows {
                    let text = if model.name.is_empty() { &model.id } else { &model.name };
                    if theme::choice(ui, text, model.id == *current).on_hover_text(&model.id).clicked() {
                        chosen = Some(model.id.clone());
                    }
                }
            });
            if let Some(id) = chosen { *current = id; return true; }
            if self.pending.is_some() {
                ui.spinner();
                ui.ctx().request_repaint_after(Duration::from_millis(60));
            } else {
                if !self.status.is_empty() { theme::caption(ui, &self.status); }
                if theme::setting_row(ui, "Обновить список", None, None, false).clicked() { self.refresh(key); }
            }
            false
        }));
    }
}
