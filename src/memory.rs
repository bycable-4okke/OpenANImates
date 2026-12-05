//! Explicit, host-authorized companion notes shared across selected identities.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};
mod files;
#[cfg(not(target_os = "android"))]
pub mod mcp;
use files::Store;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    #[default]
    Agent,
    Companion,
}

#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub enabled: bool,
    pub desktop: bool,
    pub telegram_enabled: bool,
    pub telegram_ids: Vec<i64>,
    pub repo: PathBuf,
    /// Separate personal memory plugin for the 3D companion (events, touches, relationship).
    pub companion_enabled: bool,
    pub companion_repo: PathBuf,
}
#[derive(Clone, Copy, Default)]
pub enum Channel {
    #[default]
    Desktop,
    Telegram(i64),
    Cli,
}
impl Channel {
    fn name(self) -> String {
        match self {
            Self::Desktop => "desktop".into(),
            Self::Cli => "cli".into(),
            Self::Telegram(id) => format!("telegram-{id}"),
        }
    }
}
impl Settings {
    pub fn channel_allowed(&self, channel: Channel) -> bool {
        match channel {
            Channel::Desktop | Channel::Cli => self.desktop,
            Channel::Telegram(id) => {
                self.telegram_enabled && id > 0 && self.telegram_ids.contains(&id)
            }
        }
    }

    pub fn allows_scope(&self, channel: Channel, scope: Scope) -> bool {
        let on = match scope {
            Scope::Agent => self.enabled,
            Scope::Companion => self.companion_enabled,
        };
        on && self.channel_allowed(channel)
    }

    pub fn allows(&self, channel: Channel) -> bool {
        self.allows_scope(channel, Scope::Agent) || self.allows_scope(channel, Scope::Companion)
    }

    pub fn default_scope(&self, channel: Channel) -> Scope {
        if self.allows_scope(channel, Scope::Agent) {
            Scope::Agent
        } else {
            Scope::Companion
        }
    }

    pub fn repo_for(&self, scope: Scope) -> &std::path::Path {
        match scope {
            Scope::Agent => &self.repo,
            Scope::Companion => &self.companion_repo,
        }
    }
}
#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Operation {
    Note {
        title: Option<String>,
        body: Option<String>,
        quote: Option<String>,
    },
    Search {
        query: String,
    },
    List {
        #[serde(default)]
        offset: usize,
    },
    Read {
        id: String,
        #[serde(default)]
        offset: usize,
    },
    Topic {
        slug: String,
        body: String,
        previous_revision: Option<String>,
        sources: Vec<String>,
    },
}
fn words(s: &str) -> Vec<String> {
    s.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase().replace('ё', "е"))
        .collect()
}
pub fn forbidden(phrase: &str) -> bool {
    words(phrase)
        .windows(2)
        .any(|w| w == ["не", "запоминай"] || w == ["не", "сохраняй"] || w == ["не", "записывай"])
}
fn after_command<'a>(phrase: &'a str, command: &str) -> Option<&'a str> {
    let s = phrase.trim();
    let end = s
        .char_indices()
        .nth(command.chars().count())
        .map_or(s.len(), |(i, _)| i);
    if s[..end].to_lowercase() != command {
        return None;
    }
    let rest = &s[end..];
    if rest
        .chars()
        .next()
        .is_some_and(|c| !c.is_whitespace() && c != ':' && c != ',')
    {
        return None;
    }
    Some(rest.trim_start_matches(|c: char| c.is_whitespace() || c == ':' || c == ','))
}
pub fn command(phrase: &str) -> Option<Result<Operation, String>> {
    if let Some(quote) = after_command(phrase, "запомни") {
        return Some(Ok(Operation::Note {
            title: None,
            body: None,
            quote: Some(quote.to_owned()),
        }));
    }
    if let Some(query) = after_command(phrase, "вспомни") {
        return Some(Ok(Operation::Search {
            query: query.to_owned(),
        }));
    }
    if let Some(tail) = after_command(phrase.trim_end_matches(['.', '!', '?']), "покажи заметки")
    {
        return Some(if tail.is_empty() {
            Ok(Operation::List { offset: 0 })
        } else {
            tail.parse::<usize>()
                .map(|offset| Operation::List { offset })
                .map_err(|_| "Укажите смещение списка целым числом".into())
        });
    }
    if let Some(id) = after_command(phrase, "прочитай заметку") {
        let mut parts = id.trim_end_matches(['.', '!', '?']).split_whitespace();
        let id = parts.next().unwrap_or("").to_owned();
        let offset = parts.next().unwrap_or("0").parse::<usize>();
        return Some(if parts.next().is_some() {
            Err("Прочитай заметку ID [СМЕЩЕНИЕ]".into())
        } else {
            offset
                .map(|offset| Operation::Read { id, offset })
                .map_err(|_| "Некорректное смещение текста".into())
        });
    }
    after_command(phrase, "/memory")
        .map(|s| serde_json::from_str(s).map_err(|_| "Неверная операция /memory".into()))
}
fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn random() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| "Не удалось создать ID записи")?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
fn hex(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn slug(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.chars()
            .all(|c| c.is_alphanumeric() || c == '-' || c == '_')
}
fn valid_id(id: &str) -> bool {
    id.strip_prefix("raw-").is_some_and(hex)
        || id.strip_prefix("topic-").is_some_and(slug)
        || id
            .strip_prefix("archive-")
            .and_then(|s| s.rsplit_once('-'))
            .is_some_and(|(s, r)| slug(s) && hex(r))
}
const HEADER: &str = "<!-- openanimates ";
fn markdown(meta: &Value, body: &str) -> String {
    let metadata = meta
        .to_string()
        .replace('>', "\\u003e")
        .replace('<', "\\u003c");
    format!("{HEADER}{metadata} -->\n\n{body}")
}
fn decode(id: &str, bytes: &str) -> Result<Value, String> {
    let (head, body) = bytes
        .split_once("\n\n")
        .ok_or("Повреждён заголовок Markdown")?;
    let info = head
        .strip_prefix(HEADER)
        .and_then(|s| s.strip_suffix(" -->"))
        .ok_or("Неверный формат Markdown")?;
    let meta: Value = serde_json::from_str(info).map_err(|_| "Неверные метаданные Markdown")?;
    let rev = sha(bytes.as_bytes());
    if id.strip_prefix("raw-").is_some_and(|want| want != rev)
        || (id.starts_with("archive-") && !id.ends_with(&rev))
    {
        return Err("Нарушена целостность неизменяемого источника или архива".into());
    }
    Ok(json!({"id":id,"revision":rev,"body":body,"meta":meta}))
}
fn read(store: &Store, id: &str) -> Result<Value, String> {
    if !valid_id(id) {
        return Err("Неверный идентификатор заметки".into());
    }
    let bytes = store
        .read(&format!("{id}.md"))?
        .ok_or("Запись не найдена")?;
    decode(id, &bytes)
}
pub fn run(cfg: &Settings, channel: Channel, phrase: &str, op: Operation) -> Result<Value, String> {
    run_bound(cfg, channel, phrase, op, None, &|| true)
}
struct Origin {
    session: String,
    turn: String,
    time: u64,
}
fn run_bound(
    cfg: &Settings,
    channel: Channel,
    phrase: &str,
    op: Operation,
    origin: Option<&Origin>,
    live: &dyn Fn() -> bool,
) -> Result<Value, String> {
    run_bound_scoped(cfg, channel, phrase, op, cfg.default_scope(channel), origin, live)
}
fn run_bound_scoped(
    cfg: &Settings,
    channel: Channel,
    phrase: &str,
    op: Operation,
    scope: Scope,
    origin: Option<&Origin>,
    live: &dyn Fn() -> bool,
) -> Result<Value, String> {
    if !cfg.allows_scope(channel, scope) {
        return Err(match scope {
            Scope::Agent => "Память агента (LLM Wiki) выключена для этого канала.".into(),
            Scope::Companion => "Память компаньона выключена для этого канала.".into(),
        });
    }
    if matches!(op, Operation::Note { .. } | Operation::Topic { .. }) && forbidden(phrase) {
        return Err("Эта реплика не записана в память.".into());
    }
    let store = Store::open(cfg.repo_for(scope))?;
    if !live() {
        return Err("Ход памяти завершён".into());
    }
    match op {
        Operation::Read { id, offset } => {
            let mut v = read(&store, &id)?;
            let text = v["body"].as_str().unwrap();
            let mut chars = text.chars().skip(offset);
            let part: String = chars.by_ref().take(10_000).collect();
            v["next_offset"] = if chars.next().is_some() {
                json!(offset + 10_000)
            } else {
                Value::Null
            };
            v["body"] = part.into();
            Ok(v)
        }
        Operation::Note { title, body, quote } => {
            if phrase.trim().is_empty() || phrase.len() > 32768 {
                return Err("Нужна текущая реплика (до 32 КиБ) для привязки заметки".into());
            }
            if quote
                .as_ref()
                .is_some_and(|q| q.trim().is_empty() || q.len() > 8192 || !phrase.contains(q))
            {
                return Err(
                    "Цитата должна дословно входить в текущую реплику и занимать до 8 КиБ".into(),
                );
            }
            let summary = body
                .as_deref()
                .or(quote.as_deref())
                .ok_or("Нужен конспект или цитата")?;
            if summary.trim().is_empty()
                || summary.len() > 16384
                || title
                    .as_ref()
                    .is_some_and(|s| s.trim().is_empty() || s.len() > 512)
            {
                return Err(
                    "Нужен непустой конспект до 16 КиБ и краткий заголовок до 512 байт".into(),
                );
            }
            let time = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_err(|_| "Ошибка системных часов")?
                .as_millis() as u64;
            let mut meta = json!({"channel":channel.name(),"turn_id":random()?,"unix_ms":time,"title":title,"quote":quote});
            if let Some(source) = origin {
                meta["session_id"] = json!(source.session);
                meta["turn_id"] = json!(source.turn);
                meta["unix_ms"] = json!(source.time);
            }
            let doc = markdown(&meta, summary);
            let id = format!("raw-{}", sha(doc.as_bytes()));
            if !live() {
                return Err("Ход памяти завершён".into());
            }
            let name = format!("{id}.md");
            match store.read(&name)? {
                Some(existing) if existing == doc => {}
                Some(_) => return Err("Конфликт источника памяти".into()),
                None => store.create(&name, doc.as_bytes())?,
            }
            decode(&id, &doc)
        }
        Operation::Topic {
            slug: name,
            body,
            previous_revision,
            sources,
        } => {
            if !slug(&name)
                || body.trim().is_empty()
                || body.len() > 16384
                || sources.is_empty()
                || sources.len() > 8
            {
                return Err("Нужны короткое имя темы, текст до 16 КиБ и 1–8 источников".into());
            }
            let id = format!("topic-{name}");
            let file = format!("{id}.md");
            let old = store.read(&file)?;
            let rev = old.as_deref().map(|s| sha(s.as_bytes()));
            if previous_revision != rev {
                return Err("Конфликт ревизии темы. Прочитайте текущее состояние.".into());
            }
            let mut refs: BTreeSet<String> = sources.into_iter().collect();
            if let Some(text) = &old {
                let v = decode(&id, text)?;
                let prior = v["meta"]["sources"]
                    .as_array()
                    .ok_or("Тема потеряла список источников")?;
                for s in prior {
                    refs.insert(s.as_str().ok_or("Неверный источник темы")?.into());
                }
            }
            for s in &refs {
                if !s.strip_prefix("raw-").is_some_and(hex) {
                    return Err("Источником служит ID сырой заметки".into());
                }
                read(&store, s)?;
            }
            let archive = rev.as_ref().map(|r| format!("archive-{name}-{r}"));
            if let (Some(archive), Some(old)) = (&archive, &old) {
                let filename = format!("{archive}.md");
                match store.read(&filename)? {
                    Some(saved) if saved != *old => return Err("Конфликт архивной версии".into()),
                    Some(_) => {}
                    None => store.create(&filename, old.as_bytes())?,
                }
            }
            let mut links = refs
                .iter()
                .map(|s| format!("[{s}]({s}.md)"))
                .collect::<Vec<_>>();
            if let Some(a) = &archive {
                links.push(format!("[Предыдущая версия]({a}.md)"));
            }
            let mut meta = json!({"sources":refs,"previous":archive});
            if let Some(source) = origin {
                meta["session_id"] = json!(source.session);
                meta["turn_id"] = json!(source.turn);
                meta["unix_ms"] = json!(source.time);
                meta["channel"] = json!(channel.name());
            }
            let doc = markdown(
                &meta,
                &format!("{}\n\nИсточники: {}", body.trim_end(), links.join(" · ")),
            );
            if !live() {
                return Err("Ход памяти завершён".into());
            }
            store.replace(&file, doc.as_bytes(), old.as_deref())?;
            decode(&id, &doc)
        }
        Operation::List { offset } => {
            let ids = store.ids()?;
            let results = ids
                .iter()
                .skip(offset)
                .take(100)
                .map(|id| read(&store, id).map(|v| entry(&v)))
                .collect::<Result<Vec<_>, _>>()?;
            let next = offset.saturating_add(100);
            Ok(json!({"results":results,"next_offset":(next<ids.len()).then_some(next)}))
        }
        Operation::Search { query } => {
            let terms = words(&query).into_iter().collect::<BTreeSet<_>>();
            if terms.is_empty() || terms.len() > 32 {
                return Err("Введите от 1 до 32 слов для поиска".into());
            }
            let mut hits = vec![];
            for id in store.ids()? {
                let v = read(&store, &id)?;
                let body = v["body"]
                    .as_str()
                    .unwrap_or_default()
                    .split("\n\nИсточники: ")
                    .next()
                    .unwrap_or("");
                let title = words(
                    v["meta"]["title"]
                        .as_str()
                        .or_else(|| id.strip_prefix("topic-"))
                        .unwrap_or(""),
                );
                let mut tokens = words(body);
                if let Some(q) = v["meta"]["quote"].as_str() {
                    tokens.extend(words(q));
                }
                let title_hits = terms
                    .iter()
                    .filter(|t| title.iter().any(|w| w.starts_with(t.as_str())))
                    .count();
                let matched = terms
                    .iter()
                    .filter(|t| {
                        tokens
                            .iter()
                            .chain(&title)
                            .any(|w| w.starts_with(t.as_str()))
                    })
                    .count();
                if matched > 0 {
                    hits.push((matched, title_hits, id, entry(&v)));
                }
            }
            hits.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)).then(a.2.cmp(&b.2)));
            Ok(
                json!({"results":hits.into_iter().take(10).map(|(_,_,_,entry)|entry).collect::<Vec<_>>()}),
            )
        }
    }
}
fn entry(v: &Value) -> Value {
    json!({"id":v["id"],"revision":v["revision"],"title":v["meta"]["title"],"excerpt":v["body"].as_str().unwrap_or("").chars().take(180).collect::<String>()})
}
pub fn cli(args: &[String]) -> Result<Value, String> {
    let (path, operation, phrase) = match args {
        [path, op] => (path, op, ""),
        [path, op, flag, text] if flag == "--text" => (path, op, text.as_str()),
        _ => return Err("memory PROFILE JSON [--text ТЕКУЩАЯ_РЕПЛИКА]".into()),
    };
    let cfg = crate::profile::Profile::load(std::path::Path::new(path))?;
    let op = serde_json::from_str(operation).map_err(|e| format!("Неверный запрос памяти: {e}"))?;
    run(&cfg.memory, Channel::Cli, phrase, op)
}
pub fn reply(
    cfg: &Settings,
    channel: Channel,
    phrase: &str,
    op: Operation,
) -> Result<String, String> {
    let saved = matches!(op, Operation::Note { .. } | Operation::Topic { .. });
    let v = run(cfg, channel, phrase, op)?;
    if let Some(results) = v["results"].as_array() {
        if results.is_empty() {
            return Ok("В заметках ничего не найдено.".into());
        }
        let mut text = results
            .iter()
            .map(|r| {
                format!(
                    "{}\n{}",
                    r["excerpt"].as_str().unwrap(),
                    r["id"].as_str().unwrap()
                )
            })
            .collect::<Vec<_>>()
            .join("\n\n");
        if let Some(next) = v["next_offset"].as_u64() {
            text.push_str(&format!("\n\nПродолжение: Покажи заметки {next}"));
        }
        return Ok(text);
    }
    let id = v["id"].as_str().unwrap();
    let meta = &v["meta"];
    let heading = meta["title"]
        .as_str()
        .map_or_else(String::new, |t| format!("{t}\n"));
    let quote = meta["quote"]
        .as_str()
        .filter(|q| Some(*q) != v["body"].as_str())
        .map_or_else(String::new, |q| format!("\nЦитата: «{q}»"));
    let provenance = meta["turn_id"].as_str().map_or_else(String::new, |turn| {
        format!(
            "\nКанал: {} · ход: {turn} · время Unix (мс): {}",
            meta["channel"].as_str().unwrap_or(""),
            meta["unix_ms"]
        )
    });
    let more = v["next_offset"].as_u64().map_or_else(String::new, |n| {
        format!("\nПродолжение: Прочитай заметку {id} {n}")
    });
    Ok(if saved {
        format!("Записано. Источник: {id}")
    } else {
        format!(
            "{heading}{}{quote}\n\n{id}{provenance}{more}",
            v["body"].as_str().unwrap()
        )
    })
}
