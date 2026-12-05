mod format;
mod media;
use openanimates::{
    chat::Chat,
    voice::{self, Settings},
    Companion, HairColor, Outfit,
};
use reqwest::multipart::{Form, Part};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

const HAIR: &[(&str, &str, HairColor)] = &[
    ("default", "стандартный", HairColor::Default),
    ("blond", "блонд", HairColor::Blond),
    ("dark-green", "тёмно-зелёный", HairColor::DarkGreen),
    ("acid-green", "кислотно-зелёный", HairColor::AcidGreen),
    ("purple", "фиолетовый", HairColor::Purple),
    ("pink", "розовый", HairColor::Pink),
];

#[derive(Serialize, Deserialize, Clone)]
struct Profile {
    outfit: String,
    clothed: String,
    hair: String,
    #[serde(default)]
    back_pose: Option<bool>,
}
impl Default for Profile {
    fn default() -> Self {
        Self {
            outfit: String::new(),
            clothed: String::new(),
            hair: String::new(),
            back_pose: None,
        }
    }
}
impl Profile {
    fn validate_outfit(&self, state: &Companion, outfit: Outfit) -> Result<(), String> {
        let path = std::env::var_os("OPENANIMATES_TELEGRAM_PROFILE").map(PathBuf::from);
        let mut next = state.clone();
        next.wear(outfit);
        openanimates::ui::VideoAvatar::open(path.as_deref(), &next)?;
        Ok(())
    }
    fn state(&self, initial: &Companion) -> Companion {
        let mut s = initial.clone();
        if let Some(back) = self.back_pose {
            s.pose = if back {
                openanimates::Pose::Back
            } else {
                openanimates::Pose::Front
            };
        }
        if let Some(o) = s.select(&self.clothed) {
            s.wear(o);
        }
        if let Some(o) = s.select(&self.outfit) {
            s.wear(o);
        }
        if let Some((_, _, color)) = HAIR.iter().find(|(id, _, _)| *id == self.hair) {
            s.color = *color;
        }
        s
    }
    fn wear(&mut self, state: &Companion) {
        self.outfit = state.outfit_id().into();
        if state
            .entry(state.outfit)
            .is_some_and(|e| e.hairstyle.is_some())
        {
            self.clothed = self.outfit.clone();
        }
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Saved {
    offset: i64,
    users: BTreeMap<i64, Profile>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pending: BTreeMap<i64, Value>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    replies: BTreeMap<i64, Reply>,
}

#[derive(Clone, Serialize, Deserialize)]
enum Delivery {
    Text(String),
    Audio { note: bool, speech: Option<String> },
}

#[derive(Clone, Default, Serialize, Deserialize)]
struct Reply {
    parts: Vec<Delivery>,
    next: usize,
    sending: bool,
}

impl Reply {
    fn text(text: impl Into<String>) -> Self {
        let text = text.into();
        let mut parts = Vec::new();
        let mut start = 0;
        let mut units = 0;
        for (index, ch) in text.char_indices() {
            if units + ch.len_utf16() > 4000 {
                parts.push(Delivery::Text(text[start..index].into()));
                start = index;
                units = 0;
            }
            units += ch.len_utf16();
        }
        if start < text.len() {
            parts.push(Delivery::Text(text[start..].into()));
        }
        Self { parts, ..Self::default() }
    }

    fn media(note: bool, speech: Option<String>) -> Self {
        Self {
            parts: vec![Delivery::Audio { note, speech }],
            ..Self::default()
        }
    }
}
impl Saved {
    fn save(&self, path: &Path) -> Result<(), String> {
        let dir = path
            .parent()
            .filter(|d| !d.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(|e| e.to_string())?;
        serde_json::to_writer(&mut tmp, self).map_err(|e| e.to_string())?;
        tmp.flush()
            .and_then(|_| tmp.as_file().sync_all())
            .map_err(|e| e.to_string())?;
        tmp.persist(path).map_err(|e| e.error.to_string())?;
        #[cfg(unix)]
        std::fs::File::open(dir)
            .and_then(|directory| directory.sync_all())
            .map_err(|e| e.to_string())?;
        Ok(())
    }
}

struct Bot {
    base: String,
    token: String,
    client: reqwest::Client,
    allowed: HashSet<i64>,
    path: PathBuf,
    saved: Saved,
    chats: HashMap<i64, Chat>,
    states: HashMap<i64, Companion>,
    initial: Companion,
    started: std::time::Instant,
    model: String,
    harness: String,
    endpoint: String,
    executable: String,
    dsh: openanimates::dsh::Settings,
    memory: openanimates::memory::Settings,
    dsh_root: PathBuf,
    voice: Settings,
    _lock: std::fs::File,
}

#[derive(Deserialize)]
struct BotConfig {
    bot_token: String,
    chat_id: i64,
    #[serde(default)]
    additional_chat_ids: Vec<i64>,
}

fn load_bot_config(path: &Path) -> Result<BotConfig, String> {
    let meta = std::fs::symlink_metadata(path).map_err(|_| "Не удалось прочитать конфиг Telegram")?;
    if !meta.file_type().is_file() || meta.len() > 8192 {
        return Err("Конфиг Telegram должен быть обычным файлом до 8 КБ".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if meta.mode() & 0o077 != 0 {
            return Err("Конфиг Telegram должен иметь права 600 (только для владельца)".into());
        }
    }
    let bytes = std::fs::read(path).map_err(|_| "Не удалось прочитать конфиг Telegram")?;
    let cfg: BotConfig = serde_json::from_slice(&bytes).map_err(|_| "Некорректный JSON конфига Telegram")?;
    if cfg.chat_id < 0 || cfg.additional_chat_ids.iter().any(|&id| id <= 0) {
        return Err("Некорректный chat_id в конфиге Telegram".into());
    }
    Ok(cfg)
}

fn opt(k: &str, default: &str) -> String {
    std::env::var(k).unwrap_or_else(|_| default.into())
}
impl Bot {
    fn new(config_path: Option<&Path>, inspect_only: bool) -> Result<Self, String> {
        let config_path = config_path
            .map(Path::to_path_buf)
            .or_else(|| std::env::var_os("OPENANIMATES_TELEGRAM_CONFIG").map(PathBuf::from));
        let (token, allowed, default_state) = if let Some(cfg_path) = &config_path {
            let cfg = load_bot_config(cfg_path)?;
            let mut ids = HashSet::new();
            if cfg.chat_id > 0 {
                ids.insert(cfg.chat_id);
            }
            ids.extend(cfg.additional_chat_ids);
            if !inspect_only && ids.is_empty() {
                return Err("Укажите chat_id после --inspect перед запуском шлюза".into());
            }
            let state_path = cfg_path
                .parent()
                .unwrap_or_else(|| Path::new("."))
                .join("openanimates-telegram-state.json");
            (cfg.bot_token, ids, state_path)
        } else {
            let token = std::env::var("OPENANIMATES_TELEGRAM_TOKEN")
                .map_err(|_| "Не задан токен Telegram (OPENANIMATES_TELEGRAM_TOKEN или --config)")?;
            let allowed: HashSet<i64> = if inspect_only {
                std::env::var("OPENANIMATES_TELEGRAM_ALLOWED")
                    .ok()
                    .map(|raw| {
                        raw.split(',')
                            .filter_map(|s| s.trim().parse::<i64>().ok().filter(|v| *v > 0))
                            .collect()
                    })
                    .unwrap_or_default()
            } else {
                let raw = std::env::var("OPENANIMATES_TELEGRAM_ALLOWED")
                    .map_err(|_| "Не заданы разрешённые ID (OPENANIMATES_TELEGRAM_ALLOWED)")?;
                raw.split(',')
                    .map(|s| {
                        s.trim()
                            .parse::<i64>()
                            .ok()
                            .filter(|v| *v > 0)
                            .ok_or("Некорректный ID")
                    })
                    .collect::<Result<_, _>>()?
            };
            (token, allowed, PathBuf::from("openanimates-telegram-state.json"))
        };
        if token.is_empty()
            || !token
                .bytes()
                .all(|v| v.is_ascii_alphanumeric() || b":-_".contains(&v))
        {
            return Err("Некорректный токен".into());
        }
        let raw = opt("OPENANIMATES_TELEGRAM_BASE", "https://api.telegram.org");
        let base = reqwest::Url::parse(&raw).map_err(|_| "Некорректный адрес Bot API")?;
        let local = matches!(base.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if !(base.scheme() == "https" || (local && base.scheme() == "http"))
            || !base.username().is_empty()
            || base.password().is_some()
            || base.query().is_some()
            || base.fragment().is_some()
        {
            return Err("Нужен адрес Bot API HTTPS либо loopback HTTP".into());
        }
        let path = std::env::var_os("OPENANIMATES_TELEGRAM_STATE")
            .map(PathBuf::from)
            .unwrap_or(default_state);
        let mut lock = path.as_os_str().to_owned();
        lock.push(".lock");
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(lock)
            .map_err(|e| e.to_string())?;
        lock.try_lock()
            .map_err(|_| "Хранилище уже занято другим шлюзом")?;
        let saved = match std::fs::read(&path) {
            Ok(b) => serde_json::from_slice(&b).map_err(|_| "Некорректное хранилище Telegram")?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Saved::default(),
            Err(e) => return Err(e.to_string()),
        };
        let explicit = std::env::var_os("OPENANIMATES_TELEGRAM_PROFILE").map(PathBuf::from);
        let portable = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|dir| dir.join("openanimates-profile.json")));
        let config =
            openanimates::profile::Profile::layers(portable.as_deref(), explicit.as_deref(), None)?;
        let mut state = Companion::default();
        let mut chat = Chat::default();
        config.apply(&mut state, &mut chat);
        let harness = opt("OPENANIMATES_CHAT_HARNESS", &state.harness);
        let mut dsh = config.dsh;
        if harness == "dsh" {
            dsh.program = opt("OPENANIMATES_DSH_PROGRAM", &dsh.program);
            dsh.provider = opt("OPENANIMATES_DSH_PROVIDER", &dsh.provider);
            if let Ok(value) = std::env::var("OPENANIMATES_DSH_ARGS") {
                dsh.args = serde_json::from_str(&value)
                    .map_err(|_| "OPENANIMATES_DSH_ARGS должен содержать JSON-массив строк")?;
            }
        }
        let model = opt(
            "OPENANIMATES_CHAT_MODEL",
            if harness != "dsh" && state.model.is_empty() {
                "default"
            } else {
                &state.model
            },
        );
        let bot_id = token
            .split_once(':')
            .and_then(|(id, _)| id.parse::<u64>().ok())
            .map_or_else(|| "local".into(), |n| n.to_string());
        let dsh_root = openanimates::dsh::session_root(&path).join(format!("bot-{bot_id}"));
        Ok(Self {
            base: base.to_string().trim_end_matches('/').into(),
            token,
            allowed,
            path,
            saved,
            chats: HashMap::new(),
            states: HashMap::new(),
            initial: state,
            started: std::time::Instant::now(),
            model,
            harness,
            endpoint: opt("OPENANIMATES_CHAT_URL", &chat.endpoint),
            executable: opt("OPENANIMATES_CHAT_EXECUTABLE", &chat.executable),
            dsh,
            memory: config.memory,
            dsh_root,
            voice: config.speech,
            _lock: lock,
            client: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .retry(reqwest::retry::never())
                .timeout(Duration::from_secs(45))
                .build()
                .map_err(|_| "Ошибка HTTP-клиента")?,
        })
    }
    fn url(&self, method: &str) -> String {
        format!("{}/bot{}/{}", self.base, self.token, method)
    }
    async fn body(
        &self,
        request: reqwest::RequestBuilder,
        limit: usize,
    ) -> Result<Vec<u8>, String> {
        let mut response = request.send().await.map_err(|_| "Bot API недоступен")?;
        if !response.status().is_success() {
            return Err(format!(
                "Bot API вернул HTTP {}",
                response.status().as_u16()
            ));
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| "Ошибка чтения Bot API")?
        {
            if chunk.len() > limit - bytes.len() {
                return Err("Превышен допустимый размер ответа".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        Ok(bytes)
    }
    async fn result(&self, request: reqwest::RequestBuilder) -> Result<Value, String> {
        let data = self.body(request, 8 * 1024 * 1024).await?;
        let v: Value = serde_json::from_slice(&data).map_err(|_| "Некорректный JSON Bot API")?;
        if v["ok"] != true {
            return Err(format!(
                "Отказ Bot API ({})",
                v["error_code"].as_i64().unwrap_or(0)
            ));
        }
        Ok(v["result"].clone())
    }
    async fn call(&self, method: &str, data: Value) -> Result<Value, String> {
        self.result(self.client.post(self.url(method)).json(&data))
            .await
    }
    fn media_request(&self, id: i64, note: bool, bytes: Vec<u8>) -> Result<reqwest::RequestBuilder, String> {
        let (field, method, name, mime) = if note {
            ("video_note", "sendVideoNote", "circle.mp4", "video/mp4")
        } else {
            ("voice", "sendVoice", "reply.ogg", "audio/ogg")
        };
        let part = Part::bytes(bytes)
            .file_name(name)
            .mime_str(mime)
            .map_err(|_| "Некорректный MIME")?;
        let form = Form::new()
            .text("chat_id", id.to_string())
            .part(field, part);
        Ok(self.client.post(self.url(method)).multipart(form))
    }
    async fn voice_text(&self, file: &str) -> Result<String, String> {
        let info = self.call("getFile", json!({"file_id":file})).await?;
        let path = info["file_path"]
            .as_str()
            .filter(|s| media::safe_file_path(s))
            .ok_or("Некорректный путь голосового файла")?;
        let bytes = self
            .body(
                self.client
                    .get(format!("{}/file/bot{}/{}", self.base, self.token, path)),
                8 * 1024 * 1024,
            )
            .await?;
        await_job(self.voice.transcribe(media::decode_voice(&bytes).await?)?).await
    }
    fn allowed_sender(&self, u: &Value) -> Option<i64> {
        let msg = &u["message"];
        let id = msg["from"]["id"].as_i64()?;
        (self.allowed.contains(&id)
            && msg["chat"]["type"] == "private"
            && msg["chat"]["id"].as_i64() == Some(id)
            && msg["from"]["is_bot"] != true)
            .then_some(id)
    }

    async fn prepare(&mut self, u: &Value) -> Result<Reply, String> {
        let msg = &u["message"];
        let Some(id) = self.allowed_sender(u) else {
            return Ok(Reply::default());
        };
        let voice = msg["voice"]["file_id"].as_str();
        let text = if let Some(t) = msg["text"].as_str() {
            t.to_owned()
        } else if let Some(file) = voice {
            self.voice_text(file).await?
        } else {
            return Ok(Reply::default());
        };
        let text = text.trim();
        let (cmd, arg) = text
            .split_once(char::is_whitespace)
            .map_or((text, ""), |(c, a)| (c, a.trim()));
        let profile = self.saved.users.entry(id).or_default();
        let state = self
            .states
            .entry(id)
            .or_insert_with(|| profile.state(&self.initial));
        if profile.hair.is_empty() {
            if let Some((id, _, _)) = HAIR.iter().find(|(_, _, color)| *color == state.color) {
                profile.hair = (*id).into();
            }
        }
        state.advance((self.started.elapsed().as_millis() as u64).saturating_sub(state.now()));
        if cmd == "/outfit" {
            if arg.is_empty() {
                let list = state
                    .wardrobe
                    .outfits
                    .iter()
                    .map(|e| format!("{} · {}", e.id, e.name))
                    .collect::<Vec<_>>()
                    .join("\n");
                let text = format!("{list}\nСейчас: {}", state.outfit_id());
                return Ok(Reply::text(text));
            }
            let Some(outfit) = state.select(arg) else {
                return Ok(Reply::text("Наряд отсутствует в гардеробе. Список: /outfit"));
            };
            profile.validate_outfit(state, outfit)?;
            state.act(openanimates::Action::Wear(outfit))?;
            profile.wear(state);
            let selected = state.outfit_id().to_owned();
            return Ok(Reply::text(selected));
        }
        if cmd == "/hair" {
            if arg.is_empty() {
                let text = format!(
                    "{}\nСейчас: {}",
                    HAIR.iter()
                        .map(|(id, name, _)| format!("{id} · {name}"))
                        .collect::<Vec<_>>()
                        .join("\n"),
                    profile.hair
                );
                return Ok(Reply::text(text));
            }
            let arg = arg.to_lowercase().replace('ё', "е");
            let Some((key, name, color)) = HAIR
                .iter()
                .find(|(k, n, _)| *k == arg || n.replace('ё', "е") == arg)
            else {
                return Ok(Reply::text("Цвет не найден. Список: /hair"));
            };
            profile.hair = (*key).into();
            state.act(openanimates::Action::Color(*color))?;
            return Ok(Reply::text(*name));
        }
        let feedback = openanimates::chat::outfit_impression_for(state, text);
        let request = format::parse_for(state, text);
        let direct =
            if feedback.is_none() && (request.appearance.is_none() || request.format.is_none()) {
                match state.action_for(text) {
                    Ok(action) => action,
                    Err(e) => return Ok(Reply::text(e)),
                }
            } else {
                None
            };
        if let Some(a) = feedback
            .map(openanimates::Action::Wear)
            .or(direct)
            .or(request.appearance)
        {
            if let openanimates::Action::Wear(o) = a {
                profile.validate_outfit(state, o)?;
            }
            if let Err(e) = state.act(a) {
                return Ok(Reply::text(e));
            }
            match a {
                openanimates::Action::Wear(_) => profile.wear(state),
                openanimates::Action::Pose(p) => {
                    profile.back_pose = Some(p == openanimates::Pose::Back)
                }
                openanimates::Action::Color(color) => {
                    if let Some((id, _, _)) = HAIR.iter().find(|(_, _, c)| *c == color) {
                        profile.hair = (*id).into();
                    }
                }
                _ => {}
            }
            if feedback.is_none() && (request.appearance.is_none() || request.format.is_none()) {
                return Ok(Reply::default());
            }
        }
        let hair = profile.hair.clone();
        if feedback.is_some() || request.appearance.is_some() {
            self.saved.save(&self.path)?;
        }
        let slash_circle = matches!(cmd, "/circle" | "/video");
        let delivery = match cmd {
            "/circle" | "/video" => format::Reply::Circle,
            "/voice" => format::Reply::Voice,
            "/text" => format::Reply::Text,
            _ => request
                .format
                .unwrap_or(if voice.is_some() && !request.avoid_voice {
                    format::Reply::Voice
                } else {
                    format::Reply::Text
                }),
        };
        let mut state = state.clone();
        if (slash_circle && arg.is_empty()) || request.preview {
            return Ok(Reply::media(true, None));
        }
        let prompt = if slash_circle || matches!(cmd, "/voice" | "/text") {
            arg
        } else {
            text
        };
        if prompt.is_empty() {
            return Ok(Reply::text("Добавьте текст после команды"));
        }
        let profile_context = format!(
            "Текущий наряд: {}. Цвет волос: {}.\n{}",
            state.outfit_id(),
            hair,
            state.context()
        );
        let c = self.chats.entry(id).or_insert_with(|| {
            let mut c = Chat::default();
            c.endpoint.clone_from(&self.endpoint);
            c.executable.clone_from(&self.executable);
            c.dsh = self.dsh.clone();
            c.memory = self.memory.clone();
            c.channel = openanimates::memory::Channel::Telegram(id);
            c.dsh_directory = Some(self.dsh_root.join(format!("telegram-{id}")));
            c
        });
        let response = match c.ask_for_avatar(&self.harness, &self.model, prompt, profile_context,&state)
        {
            Ok(()) => loop {
                while let Some(call)=c.next_avatar_call(){
                    let current=state.clone();
                    call.process(&current,|next,action,live|{
                        let owner=self.saved.users.get_mut(&id).ok_or("Нет профиля канала")?;
                        let previous=owner.clone();
                        match action{
                            openanimates::Action::Wear(outfit)=>{
                                owner.validate_outfit(&current,outfit)?;
                                if !live(){return Err("Ход завершён".into());}
                                owner.wear(&next);
                            }
                            openanimates::Action::Color(color)=>{
                                if let Some((key,_,_))=HAIR.iter().find(|(_,_,v)| *v==color){owner.hair=(*key).into();}
                            }
                            openanimates::Action::Pose(p)=>owner.back_pose=Some(p==openanimates::Pose::Back),
                            _=>return Err("Неподдерживаемое действие".into()),
                        }
                        if let Err(e)=self.saved.save(&self.path){
                            self.saved.users.insert(id,previous);return Err(e);
                        }
                        self.states.insert(id,next.clone());state=next;
                        Ok(())
                    });
                }
                if let Some(result) = c.poll() {
                    break result;
                }
                tokio::time::sleep(Duration::from_millis(15)).await;
            },
            Err(e) => Err(e),
        };
        let answer = response?;
        Ok(match delivery {
            format::Reply::Text => Reply::text(answer),
            format::Reply::Voice => Reply::media(false, Some(answer)),
            format::Reply::Circle => Reply::media(true, Some(answer)),
        })
    }

    async fn deliver(&mut self, seq: i64, id: i64) -> Result<(), String> {
        while let Some(part) = self.saved.replies[&seq].parts.get(self.saved.replies[&seq].next).cloned() {
            if self.saved.replies[&seq].sending {
                return Err(format!("Неизвестен исход отправки Telegram {seq}. Проверьте чат и используйте --resolve {seq} sent|retry"));
            }
            let request = match part {
                Delivery::Text(text) => self.client.post(self.url("sendMessage"))
                    .json(&json!({"chat_id":id,"text":text})),
                Delivery::Audio { note, speech } => {
                    let wav = match speech {
                        Some(text) => Some(await_job(self.voice.synthesize(&text)?).await?),
                        None => None,
                    };
                    let bytes = if note {
                        let state = self.saved.users[&id].state(&self.initial);
                        media::circle(state, wav.as_deref()).await?
                    } else {
                        media::encode_voice(wav.as_ref().ok_or("Нет звука для ответа")?).await?
                    };
                    self.media_request(id, note, bytes)?
                }
            };
            self.saved.replies.get_mut(&seq).unwrap().sending = true;
            self.saved.save(&self.path)?;
            let result = match request.send().await {
                Ok(response) => {
                    let value = read_delivery_response(response).await;
                    match value.as_ref().and_then(|v| v["ok"].as_bool()) {
                        Some(true) => Ok(()),
                        Some(false) => Err(("Bot API отклонил отправку", true)),
                        None => Err(("Неизвестен исход отправки", false)),
                    }
                }
                Err(e) if e.is_connect() => Err(("Bot API недоступен", true)),
                Err(_) => Err(("Неизвестен исход отправки", false)),
            };
            let reply = self.saved.replies.get_mut(&seq).unwrap();
            match result {
                Ok(()) => {
                    reply.next += 1;
                    reply.sending = false;
                }
                Err((message, retry)) => {
                    reply.sending = !retry;
                    self.saved.save(&self.path)?;
                    return Err(format!("Telegram {seq}: {message}"));
                }
            }
            self.saved.save(&self.path)?;
        }
        Ok(())
    }

    async fn inspect(&self) -> Result<(), String> {
        let me = self.call("getMe", json!({})).await?;
        let webhook = self.call("getWebhookInfo", json!({})).await?;
        if webhook["url"].as_str().is_some_and(|u| !u.is_empty()) {
            return Err("У бота настроен webhook; для polling нужен выделенный бот без webhook".into());
        }
        let updates = self
            .call(
                "getUpdates",
                json!({"timeout": 0, "limit": 100, "allowed_updates": ["message"]}),
            )
            .await?;
        let mut ids: Vec<i64> = updates
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|item| {
                let chat = &item["message"]["chat"];
                (chat["type"] == "private").then(|| chat["id"].as_i64()).flatten()
            })
            .collect();
        ids.sort_unstable();
        ids.dedup();
        println!(
            "{}",
            json!({
                "bot_username": me["username"],
                "pending_private_chat_ids": ids,
            })
        );
        Ok(())
    }

    fn resolve(&mut self, seq: i64, sent: bool) -> Result<(), String> {
        let update = self.saved.pending.get(&seq).ok_or("Запроса нет в очереди")?;
        self.allowed_sender(update).ok_or("Отправитель больше не разрешён")?;
        let reply = self.saved.replies.get_mut(&seq).filter(|r| r.sending)
            .ok_or("У отправки есть известный исход")?;
        reply.next += usize::from(sent);
        reply.sending = false;
        self.saved.save(&self.path)
    }
    async fn run(&mut self, once: bool) -> Result<(), String> {
        const MAX_PENDING: usize = 200;
        loop {
            let mut failure = None;
            let capacity = MAX_PENDING.saturating_sub(self.saved.pending.len());
            if capacity > 0 {
                let timeout = if once || !self.saved.pending.is_empty() { 0 } else { 25 };
                match self.call("getUpdates", json!({
                    "offset": self.saved.offset, "timeout": timeout,
                    "limit": capacity.min(20), "allowed_updates": ["message"],
                })).await {
                    Ok(list) => {
                        let mut updates: Vec<_> = list.as_array()
                            .ok_or("Нет списка обновлений")?
                            .iter()
                            .filter_map(|u| Some((u["update_id"].as_i64()?, u)))
                            .collect();
                        updates.sort_unstable_by_key(|(id, _)| *id);
                        let previous = self.saved.offset;
                        for (seq, update) in updates {
                            if seq < self.saved.offset {
                                continue;
                            }
                            if self.allowed_sender(update).is_some() {
                                self.saved.pending.insert(seq, update.clone());
                            }
                            self.saved.offset = seq.checked_add(1).ok_or("Некорректный update ID")?;
                        }
                        if previous != self.saved.offset {
                            self.saved.save(&self.path)?;
                        }
                    }
                    Err(e) => {
                        eprintln!("{e}");
                        failure = Some(e);
                    }
                }
            }
            let mut retry_chats = HashSet::new();
            let pending = self.saved.pending.clone();
            for (seq, update) in &pending {
                let sender = self.allowed_sender(update);
                if sender.is_some_and(|id| retry_chats.contains(&id)) {
                    continue;
                }
                if let Some(id) = sender {
                    if !self.saved.replies.contains_key(seq) {
                        match self.prepare(update).await {
                            Ok(reply) => {
                                self.saved.replies.insert(*seq, reply);
                                self.saved.save(&self.path)?;
                            }
                            Err(e) => {
                                eprintln!("{e}");
                                failure = Some(e);
                                retry_chats.insert(id);
                                continue;
                            }
                        }
                    }
                    if let Err(e) = self.deliver(*seq, id).await {
                        eprintln!("{e}");
                        failure = Some(e);
                        retry_chats.insert(id);
                        continue;
                    }
                }
                self.saved.pending.remove(seq);
                self.saved.replies.remove(seq);
                self.saved.save(&self.path)?;
            }
            if once {
                return failure.map_or(Ok(()), Err);
            }
            if failure.is_some() {
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
        }
    }
}
async fn read_delivery_response(mut response: reqwest::Response) -> Option<Value> {
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > 8 * 1024 * 1024 - body.len() {
            return None;
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).ok()
}
async fn await_job<T: Send + 'static>(job: voice::Job<T>) -> Result<T, String> {
    loop {
        if let Some(v) = job.poll() {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(15)).await;
    }
}
#[tokio::main(flavor = "current_thread")]
async fn main() -> std::process::ExitCode {
    let mut args = std::env::args().skip(1).collect::<Vec<_>>();
    if args.iter().any(|a| a == "--help" || a == "-h") {
        println!(
            "openanimates-telegram [--config FILE] [--inspect | --once | --resolve UPDATE_ID sent|retry]\n\
             /outfit [ID], /hair [COLOR], /voice TEXT, /circle [TEXT]"
        );
        return std::process::ExitCode::SUCCESS;
    }
    let mut config_path = None;
    if args.first().map(String::as_str) == Some("--config") {
        if args.len() < 2 {
            eprintln!("Укажите путь после --config");
            return std::process::ExitCode::FAILURE;
        }
        config_path = Some(PathBuf::from(args[1].clone()));
        args.drain(0..2);
    }
    let inspect = args == ["--inspect"];
    let once = args == ["--once"];
    let resolution = match args.as_slice() {
        [flag, id, decision]
            if flag == "--resolve" && matches!(decision.as_str(), "sent" | "retry") =>
        {
            id.parse::<i64>().ok().map(|id| (id, decision == "sent"))
        }
        _ => None,
    };
    if !args.is_empty() && !inspect && !once && resolution.is_none() {
        eprintln!("Неизвестные аргументы");
        return std::process::ExitCode::FAILURE;
    }
    let result = async {
        let mut bot = Bot::new(config_path.as_deref(), inspect)?;
        if inspect {
            return bot.inspect().await;
        }
        if let Some((id, sent)) = resolution {
            return bot.resolve(id, sent);
        }
        tokio::select! {r=bot.run(once)=>r,_=tokio::signal::ctrl_c()=>Ok(())}
    }
    .await;
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            std::process::ExitCode::FAILURE
        }
    }
}
