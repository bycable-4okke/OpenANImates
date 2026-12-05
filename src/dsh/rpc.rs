use super::Settings;
use crate::memory::mcp::{Bridge, Input};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, ChildStdout, Command};
use tokio::sync::oneshot;
use tokio::time::{sleep, timeout, Instant};

const LINE: usize = 1024 * 1024;
const TOTAL: usize = 4 * LINE;
const DEADLINE: Duration = Duration::from_secs(90);

#[derive(Serialize, Deserialize)]
struct Identity {
    id: String,
    prompted: bool,
    unfinished: bool,
    seq: Option<u64>,
}
pub(super) fn atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap()).map_err(io_err)?;
    tmp.write_all(bytes)
        .and_then(|_| tmp.as_file().sync_all())
        .map_err(io_err)?;
    tmp.persist(path).map_err(|e| io_err(e.error))?;
    Ok(())
}
fn io_err(e: std::io::Error) -> String {
    format!("Хранилище DSH: {}", e.kind())
}
pub(super) fn private_directory(path: &Path) -> Result<(), String> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    builder.mode(0o700);
    builder.create(path).map_err(io_err)?;
    let info = fs::symlink_metadata(path).map_err(io_err)?;
    if !info.is_dir() {
        return Err("Каталог сессии DSH должен быть обычным каталогом".into());
    }
    #[cfg(unix)]
    if info.permissions().mode() & 0o7777 != 0o700 {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700)).map_err(io_err)?;
    }
    Ok(())
}
pub(super) fn prepare_directory(dir: &Path) -> Result<(), String> {
    // Migrate only the application-owned sidecar and its children.
    let root = dir
        .ancestors()
        .find(|p| p.extension().is_some_and(|ext| ext == "dsh") || p.ends_with("OpenANImates/dsh"));
    let mut managed = root.unwrap_or(dir).to_owned();
    private_directory(&managed)?;
    for component in dir.strip_prefix(&managed).unwrap().components() {
        if !matches!(component, std::path::Component::Normal(_)) {
            return Err("Некорректный каталог сессии DSH".into());
        }
        managed.push(component);
        private_directory(&managed)?;
    }
    Ok(())
}
fn regular_or_missing(path: &Path) -> Result<(), String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() => Err("Хранилищу DSH нужен обычный файл".into()),
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(io_err(e)),
        _ => Ok(()),
    }
}
#[cfg(unix)]
fn private_file(file: &File) -> Result<(), String> {
    if file.metadata().map_err(io_err)?.permissions().mode() & 0o7777 != 0o600 {
        file.set_permissions(fs::Permissions::from_mode(0o600))
            .map_err(io_err)?;
    }
    Ok(())
}
fn identity(path: &Path) -> Result<Identity, String> {
    regular_or_missing(path)?;
    match File::open(path) {
        Ok(file) => {
            #[cfg(unix)]
            private_file(&file)?;
            let mut v = Vec::new();
            file.take(4097).read_to_end(&mut v).map_err(io_err)?;
            if v.len() > 4096 {
                return Err("Слишком большой файл сессии DSH".into());
            }
            serde_json::from_slice(&v).map_err(|_| "Повреждён файл сессии DSH".into())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut bytes = [0; 16];
            getrandom::fill(&mut bytes).map_err(|_| "Не удалось создать ID сессии DSH")?;
            bytes[6] = (bytes[6] & 15) | 64;
            bytes[8] = (bytes[8] & 63) | 128;
            let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
            Ok(Identity {
                id: format!(
                    "{}-{}-{}-{}-{}",
                    &hex[..8],
                    &hex[8..12],
                    &hex[12..16],
                    &hex[16..20],
                    &hex[20..]
                ),
                prompted: false,
                unfinished: false,
                seq: None,
            })
        }
        Err(e) => Err(io_err(e)),
    }
}
fn save(path: &Path, s: &Identity) -> Result<(), String> {
    atomic(path, &serde_json::to_vec(s).map_err(|e| e.to_string())?)
}
async fn lock(dir: &Path) -> Result<File, String> {
    let file = lock_file(&dir.join("session.lock"))?;
    let limit = Instant::now() + Duration::from_secs(2);
    loop {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(fs::TryLockError::WouldBlock) if Instant::now() < limit => {
                sleep(Duration::from_millis(20)).await
            }
            Err(fs::TryLockError::WouldBlock) => return Err("Эта сессия DSH уже занята".into()),
            Err(fs::TryLockError::Error(e)) => return Err(io_err(e)),
        }
    }
}
pub(super) fn lock_file(path: &Path) -> Result<File, String> {
    regular_or_missing(path)?;
    let mut options = File::options();
    #[cfg(unix)]
    options.mode(0o600);
    let file = options.create(true).truncate(false).read(true).write(true).open(path).map_err(io_err)?;
    #[cfg(unix)]
    private_file(&file)?;
    Ok(file)
}
fn private_existing_file(path: &Path) -> Option<PathBuf> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    #[cfg(unix)]
    if meta.permissions().mode() & 0o077 != 0 {
        return None;
    }
    fs::canonicalize(path).ok()
}

fn registered_credentials(cfg: &Settings) -> Option<PathBuf> {
    if let Some(scope) = &cfg.account_dir {
        if let Some(path) = private_existing_file(&scope.join(".credentials.yaml")) {
            return Some(path);
        }
    }
    dirs::home_dir().and_then(|home| private_existing_file(&home.join(".dsh/.credentials.yaml")))
}

fn command(
    cfg: &Settings,
    model: &str,
    launch: &super::Launch,
    dir: &Path,
    memory: Option<&Bridge>,
) -> Result<(Command, PathBuf), String> {
    cfg.validate(model)?;
    let mut cmd = Command::new(&launch.program);
    if let Some(script) = &launch.entrypoint {
        cmd.arg(script);
    }
    cmd.args(&cfg.args);
    cmd.env_remove("OPENANIMATES_MEMORY_BRIDGE")
        .env_remove("OPENANIMATES_AVATAR_BRIDGE")
        .env_remove("OPENANIMATES_DSH_API_KEY")
        .env_remove("OPENANIMATES_MEMORY_COMMAND");
    if let Some(bridge) = memory {
        if bridge.has_memory(){cmd.env("OPENANIMATES_MEMORY_BRIDGE", &bridge.descriptor)
            .env("OPENANIMATES_MEMORY_COMMAND", &bridge.cli);}
        if bridge.has_avatar(){cmd.env("OPENANIMATES_AVATAR_BRIDGE",&bridge.descriptor);}
    }
    let cwd = if cfg.stock() {
        let dir = fs::canonicalize(dir).map_err(io_err)?;
        let home = dir.join("home");
        let work = dir.join("workspace");
        private_directory(&home)?;
        private_directory(&work)?;
        let patch_yaml = cfg.companion_patch();
        let patch = if let Some(bridge) = memory {
            Some(bridge.patch(&patch_yaml)?)
        } else if !patch_yaml.is_empty() {
            let patch = dir.join("companion.yaml");
            atomic(&patch, patch_yaml.as_bytes())?;
            Some(patch)
        } else {
            None
        };
        if let Some(patch) = patch {
            cmd.arg("--patch").arg(patch);
        }
        cmd.env("DSH_HOME", home).current_dir(&work);
        if cfg.route == super::Route::Registered {
            if let Some(path) = registered_credentials(cfg) {
                let overlay = json!([{"insert":[{"id":"credentials","name":"@deepseek-ai/dsh-credentials-local","config":{"path":path,"watch":false}}]}]);
                let overlay_path = dir.join("credentials-route.json");
                atomic(&overlay_path, &serde_json::to_vec(&overlay).map_err(|e| e.to_string())?)?;
                cmd.arg("--patch").arg(overlay_path);
            }
        } else {
            let provider = cfg.provider_id();
            let options = if cfg.route == super::Route::Compatible {
                let url = crate::chat::endpoint(&cfg.base_url)?;
                let key = if cfg.api_key.trim().is_empty() {
                    std::env::var_os("OPENANIMATES_DSH_API_KEY").filter(|k| !k.is_empty())
                } else {
                    Some(cfg.api_key.trim().into())
                };
                if let Some(key) = key {
                    cmd.env("OPENANIMATES_DSH_API_KEY", key);
                } else if crate::chat::loopback(&url) {
                    cmd.env("OPENANIMATES_DSH_API_KEY", "local-no-auth");
                }
                json!({"api":"openai-completions","baseURL":url.as_str().trim_end_matches('/'),
                    "apiKeyEnv":"OPENANIMATES_DSH_API_KEY","models":[{"id":model,"contextWindow":cfg.context_window}]})
            } else {
                json!({})
            };
            let mut entries = Vec::new();
            if cfg.route == super::Route::Gpt {
                let scope = cfg.account_dir.clone().unwrap_or_else(|| dir.join("account"));
                let path = super::account::credentials_path(&scope)?;
                entries.push(json!({"id":"credentials","name":"@deepseek-ai/dsh-credentials-local","config":{"path":path}}));
            }
            entries.push(json!({"id":"llm-pi-ai","name":"@deepseek-ai/dsh-llm-pi-ai",
                "config":{"providers":{(provider):options}}}));
            let overlay=json!([{"insert":entries}]);
            let path=dir.join("provider-route.json");
            atomic(&path,&serde_json::to_vec(&overlay).map_err(|e| e.to_string())?)?;
            cmd.arg("--patch").arg(path);
        }
        work
    } else {
        std::env::current_dir().map_err(io_err)?
    };
    for key in [
        "OPENANIMATES_API_KEY",
        "OPENANIMATES_STT_KEY",
        "OPENANIMATES_TTS_KEY",
        "OPENANIMATES_TELEGRAM_TOKEN",
    ] {
        cmd.env_remove(key);
    }
    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    Ok((cmd, cwd))
}
struct Peer {
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    received: usize,
    lines: usize,
    next_id: u64,
    session: String,
    floor: Option<u64>,
    highest: Option<u64>,
    prompt_rejected: bool,
    replies: BTreeMap<u64, String>,
    turn_error: Option<String>,
}
impl Peer {
    async fn write(&mut self, value: Value) -> Result<(), String> {
        let mut bytes = serde_json::to_vec(&value).map_err(|e| e.to_string())?;
        if bytes.len() >= LINE {
            return Err("Сообщение DSH превышает 1 МиБ".into());
        }
        bytes.push(b'\n');
        self.input
            .write_all(&bytes)
            .await
            .map_err(|_| "DSH закрыл stdin".to_string())
    }
    fn event(&mut self, params: &Value, collect: bool) {
        if params["sessionId"].as_str() != Some(&self.session) {
            return;
        }
        let event = &params["event"];
        let Some(seq) = event["seq"].as_u64() else {
            return;
        };
        self.highest = Some(self.highest.map_or(seq, |old| old.max(seq)));
        if !collect || self.floor.is_some_and(|old| seq <= old) {
            return;
        }
        if event["type"] == "turn/end"
            && event.pointer("/data/reason/kind").and_then(Value::as_str) == Some("error")
        {
            let code = event
                .pointer("/data/reason/error/code")
                .and_then(Value::as_str)
                .unwrap_or("ERROR");
            let message = event
                .pointer("/data/reason/error/message")
                .and_then(Value::as_str)
                .unwrap_or("DSH error");
            eprintln!("[dsh] turn/end error ({code}): {message}");
            self.turn_error = Some(format!("DSH ({code}): {message}"));
            return;
        }
        if event["type"] != "assistant/message"
            || event.pointer("/data/interrupted").and_then(Value::as_bool) == Some(true)
        {
            return;
        }
        let Some(blocks) = event
            .pointer("/data/message/content")
            .and_then(Value::as_array)
        else {
            return;
        };
        let text: String = blocks
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect();
        if !text.is_empty() {
            self.replies.entry(seq).or_insert(text);
        }
    }
    async fn call(&mut self, method: &str, params: Value, collect: bool) -> Result<Value, String> {
        self.next_id += 1;
        let id = self.next_id;
        self.write(json!({"jsonrpc":"2.0","id":id,"method":method,"params":params}))
            .await?;
        loop {
            let mut line = Vec::new();
            let n = (&mut self.output)
                .take((LINE + 1) as u64)
                .read_until(b'\n', &mut line)
                .await
                .map_err(|_| "Ошибка чтения stdout DSH")?;
            self.received += n;
            self.lines += 1;
            if n > LINE || self.received > TOTAL || self.lines > 16384 {
                return Err("Превышен лимит данных DSH".into());
            }
            if line.last() != Some(&b'\n') {
                return Err(format!("DSH закрыл stdout в {method}"));
            }
            let v: Value = serde_json::from_slice(&line).map_err(|_| "DSH вернул неверный JSON")?;
            if v["jsonrpc"] != "2.0" {
                return Err("DSH вернул неверную версию JSON-RPC".into());
            }
            if let Some(name) = v["method"].as_str() {
                if let Some(id) = v.get("id") {
                    let answer = match name {
                        "approval/request" => json!({"result":{"outcome":"rejected"}}),
                        "user-question/ask" => json!({"result":{"cancelled":true}}),
                        _ => json!({"error":{"code":-32601,"message":"Method not found"}}),
                    };
                    let mut out = answer;
                    out["jsonrpc"] = "2.0".into();
                    out["id"] = id.clone();
                    self.write(out).await?;
                } else if name == "session.event" {
                    self.event(&v["params"], collect);
                }
                continue;
            }
            if v["id"].as_u64() != Some(id) {
                continue;
            }
            if let Some(err) = v.get("error") {
                if method == "session/prompt" {
                    self.prompt_rejected = true;
                }
                return Err(format!(
                    "DSH {method}: ошибка JSON-RPC {}",
                    err["code"].as_i64().unwrap_or(-1)
                ));
            }
            return v
                .get("result")
                .cloned()
                .ok_or_else(|| format!("DSH {method}: отсутствует result"));
        }
    }
    async fn dialogue(
        &mut self,
        cwd: &Path,
        cfg: &Settings,
        model: &str,
        state: &mut Identity,
        path: &Path,
        blocks: Vec<Value>,
        optional: bool,
        memory: Option<&Bridge>,
    ) -> Result<String, String> {
        self.initialize(cwd, cfg, model).await?;
        let session = json!({"sessionId":state.id});
        if state.prompted {
            self.call("session/resume", session.clone(), false).await?;
            if state.unfinished {
                self.call("session/wait", session, false).await?;
            }
        }
        self.send_prompt(cfg, state, path, blocks, optional, memory)
            .await
    }
    async fn send_prompt(
        &mut self,
        cfg: &Settings,
        state: &mut Identity,
        path: &Path,
        mut blocks: Vec<Value>,
        optional: bool,
        memory: Option<&Bridge>,
    ) -> Result<String, String> {
        // Reset per-turn transfer counters so a persistent session never hits cumulative limits.
        self.received = 0;
        self.lines = 0;
        self.prompt_rejected = false;
        self.turn_error = None;
        self.replies.clear();
        let session = json!({"sessionId":state.id});
        self.floor = self.highest;
        state.seq = self.floor;
        if !cfg.system_instructions.trim().is_empty() {
            blocks.insert(
                0,
                json!({"type":"text","text":format!("Системные инструкции пользователя:\n{}", cfg.system_instructions.trim())}),
            );
        }
        if let Some(bridge) = memory {
            blocks.insert(0, json!({"type":"text","text":bridge.instruction()}));
        }
        let prompt = json!({"sessionId":state.id,"contentBlocks":blocks});
        let serialized = serde_json::to_vec(&prompt).map_err(|e| e.to_string())?;
        if serialized.len() + 128 >= LINE {
            return Err("Сообщение DSH превышает лимит строки".into());
        }
        let existing = state.prompted;
        state.prompted = true;
        state.unfinished = true;
        save(path, state)?;
        if let Some(bridge) = memory {
            bridge.activate();
        }
        let receipt = match self.call("session/prompt", prompt, true).await {
            Err(e) if self.prompt_rejected && self.highest == self.floor => {
                state.prompted = existing;
                state.unfinished = false;
                save(path, state)?;
                return Err(e);
            }
            result => result?,
        };
        if receipt["messageId"].as_str().is_none_or(str::is_empty) {
            return Err("DSH session/prompt: отсутствует messageId".into());
        }
        self.call("session/wait", session, true).await?;
        if let Some(bridge) = memory {
            bridge.revoke();
        }
        state.unfinished = false;
        state.seq = self.highest;
        save(path, state)?;
        if memory.is_some_and(|bridge| !bridge.listed()) {
            return Err(
                "DSH не запросил инструменты личной памяти. Проверьте подключение MCP в профиле."
                    .into(),
            );
        }
        let mut text = std::mem::take(&mut self.replies)
            .into_values()
            .collect::<Vec<_>>()
            .join("\n");
        if let Some((confirmed,error))=memory.and_then(Bridge::avatar_error){
            let notice=format!("Действие аватара не подтверждено: {error}");
            if !confirmed{return Err(notice);}
            text.push_str("\n\n");
            text.push_str(&notice);
        }
        if !optional && text.trim().is_empty() {
            if let Some(err) = self.turn_error.take() {
                return Err(err);
            }
            return Err("DSH: в ответе нет текста ассистента".into());
        }
        Ok(text)
    }
    async fn initialize(
        &mut self,
        cwd: &Path,
        cfg: &Settings,
        model: &str,
    ) -> Result<Value, String> {
        let mut params = json!({"cwd":cwd,"provider":cfg.provider_id(),"model":model,"approvalRequests":true,"capabilities":{"userQuestions":true}});
        if cfg.provider_id() == "deepseek-official" {
            params["reasoningEffort"] = json!("off");
            params["maxTokens"] = json!(1024);
        }
        let result = self.call("initialize", params, false).await?;
        let info = &result["serverInfo"];
        if info["name"] != "deepseek-harness-sdk-runtime"
            || info["version"].as_str().is_none_or(str::is_empty)
        {
            return Err("DSH initialize: неподдерживаемый SDK runtime".into());
        }
        Ok(json!({"name":info["name"],"version":info["version"]}))
    }
    fn from_child(child: &mut tokio::process::Child, session: String, seq: Option<u64>) -> Self {
        Self {
            input: child.stdin.take().expect("piped stdin"),
            output: BufReader::new(child.stdout.take().expect("piped stdout")),
            received: 0,
            lines: 0,
            next_id: 0,
            session,
            floor: seq,
            highest: seq,
            prompt_rejected: false,
            replies: Default::default(),
            turn_error: None,
        }
    }
}
pub async fn probe(cfg: &Settings, model: &str) -> Result<Value, String> {
    cfg.validate(model)?;
    let launch = cfg.selection()?;
    let dir = tempfile::tempdir().map_err(io_err)?;
    let mut disposable = cfg.clone();
    disposable.account_dir = Some(dir.path().join("account"));
    let (mut cmd, cwd) = command(&disposable, model, &launch, dir.path(), None)?;
    // Keep the probe's SDK state disposable, including for an explicitly selected peer.
    if !cfg.stock() {
        let home = dir.path().join("home");
        private_directory(&home)?;
        cmd.env("DSH_HOME", home);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Не удалось запустить DSH: {}", e.kind()))?;
    let mut peer = Peer::from_child(&mut child, String::new(), None);
    let result=timeout(Duration::from_secs(25),async {
        let info=peer.initialize(&cwd,cfg,model).await?;
        peer.call("shutdown",json!({}),false).await?;
        Ok::<_,String>(json!({"runtime":launch.runtime,"program":launch.program,"entrypoint":launch.entrypoint,"route":cfg.route,"provider":cfg.provider_id(),"model":model,"serverInfo":info}))
    }).await.map_err(|_|"Время диагностики DSH истекло".to_owned()).and_then(|v|v);
    drop(peer);
    if result.is_ok() {
        if let Ok(Ok(exit)) = timeout(Duration::from_secs(3), child.wait()).await {
            return if exit.success() {
                result
            } else {
                Err(format!("DSH завершился с ошибкой: {exit}"))
            };
        }
    }
    let _ = child.start_kill();
    child
        .wait()
        .await
        .map_err(|_| "Не удалось дождаться завершения DSH")?;
    result.and_then(|_| Err("DSH не завершился после shutdown".into()))
}
pub(crate) async fn turn(
    cfg: Settings,
    dir: PathBuf,
    model: &str,
    blocks: Vec<Value>,
    optional: bool,
    memory: Option<Input>,
    mut cancelled: oneshot::Receiver<()>,
) -> Result<String, String> {
    let deadline = Instant::now() + DEADLINE;
    cfg.validate(model)?;
    let launch = cfg.selection()?;
    prepare_directory(&dir)?;
    let _guard = tokio::select! {biased; _=&mut cancelled=>return Err("Запрос отменён".into()), g=lock(&dir)=>g?};
    let path = dir.join("session.json");
    let mut state = identity(&path)?;
    let bridge = memory
        .map(|input| Bridge::new(input, &state.id, &dir))
        .transpose()?;
    let (mut cmd, cwd) = command(&cfg, model, &launch, &dir, bridge.as_ref())?;
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Не удалось запустить DSH: {}", e.kind()))?;
    let mut peer = Peer::from_child(&mut child, state.id.clone(), state.seq);
    let result = tokio::select! {biased; _=&mut cancelled=>Err("Запрос отменён".into()),
    answer=tokio::time::timeout_at(deadline,peer.dialogue(&cwd,&cfg,model,&mut state,&path,blocks,optional,bridge.as_ref()))=>
        answer.unwrap_or_else(|_|Err("Время ожидания DSH истекло".into()))};
    drop(bridge);
    if state.unfinished && state.seq != peer.highest {
        state.seq = peer.highest;
        // A failed save leaves the unfinished marker in place for recovery.
        let _ = save(&path, &state);
    }
    let mut graceful = result.is_ok();
    if graceful {
        tokio::select! {
            _=&mut cancelled=>graceful=false,
            _=timeout(Duration::from_secs(3),peer.call("shutdown",json!({}),false))=>{}
        }
    } else {
        let _ = timeout(
            Duration::from_millis(150),
            peer.call("shutdown", json!({}), false),
        )
        .await;
    }
    drop(peer);
    let exited = if graceful {
        tokio::select! {
            _=&mut cancelled=>false,
            status=timeout(Duration::from_secs(3), child.wait())=>matches!(status,Ok(Ok(_))),
        }
    } else {
        matches!(
            timeout(Duration::from_millis(250), child.wait()).await,
            Ok(Ok(_))
        )
    };
    if !exited {
        let _ = child.start_kill();
        child
            .wait()
            .await
            .map_err(|_| "Не удалось дождаться завершения DSH")?;
    }
    result
}

#[derive(Clone, PartialEq)]
struct SessionKey {
    cfg: Settings,
    dir: PathBuf,
    model: String,
    has_memory: bool,
    has_avatar: bool,
    has_desktop: bool,
}

struct LiveSession {
    key: SessionKey,
    _guard: fs::File,
    state_path: PathBuf,
    state: Identity,
    bridge: Option<Bridge>,
    child: tokio::process::Child,
    peer: Peer,
}

impl LiveSession {
    async fn start(key: SessionKey, initial_input: Option<Input>) -> Result<Self, String> {
        key.cfg.validate(&key.model)?;
        let launch = key.cfg.selection()?;
        prepare_directory(&key.dir)?;
        let _guard = lock(&key.dir).await?;
        let state_path = key.dir.join("session.json");
        let mut state = identity(&state_path)?;
        let bridge = (key.has_memory || key.has_avatar)
            .then(|| {
                Bridge::persistent(
                    &key.dir,
                    key.has_memory,
                    key.has_avatar,
                    key.cfg.desktop_launcher,
                )
            })
            .transpose()?;
        if let (Some(b), Some(input)) = (&bridge, initial_input) {
            b.begin_turn(input, &state.id)?;
        }
        let (mut cmd, cwd) = command(&key.cfg, &key.model, &launch, &key.dir, bridge.as_ref())?;
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Не удалось запустить DSH: {}", e.kind()))?;
        let mut peer = Peer::from_child(&mut child, state.id.clone(), state.seq);
        let init_res: Result<(), String> = timeout(Duration::from_secs(30), async {
            peer.initialize(&cwd, &key.cfg, &key.model).await?;
            if state.prompted {
                let session = json!({"sessionId": state.id});
                peer.call("session/resume", session.clone(), false).await?;
                if state.unfinished {
                    peer.call("session/wait", session, false).await?;
                    state.unfinished = false;
                    state.seq = peer.highest;
                    let _ = save(&state_path, &state);
                }
            }
            Ok(())
        })
        .await
        .unwrap_or_else(|_| Err("Время инициализации DSH истекло".into()));
        if let Err(err) = init_res {
            let _ = timeout(
                Duration::from_millis(200),
                peer.call("shutdown", json!({}), false),
            )
            .await;
            drop(peer);
            drop(bridge);
            let _ = child.start_kill();
            let _ = child.wait().await;
            return Err(err);
        }
        Ok(Self {
            key,
            _guard,
            state_path,
            state,
            bridge,
            child,
            peer,
        })
    }

    fn is_alive(&mut self) -> bool {
        matches!(self.child.try_wait(), Ok(None))
    }

    async fn shutdown(mut self) {
        if let Some(b) = &self.bridge {
            b.end_turn();
        }
        let _ = timeout(
            Duration::from_secs(2),
            self.peer.call("shutdown", json!({}), false),
        )
        .await;
        drop(self.peer);
        drop(self.bridge);
        let exited = matches!(
            timeout(Duration::from_secs(2), self.child.wait()).await,
            Ok(Ok(_))
        );
        if !exited {
            let _ = self.child.start_kill();
            let _ = self.child.wait().await;
        }
    }
}

enum DaemonMsg {
    Warmup {
        key: SessionKey,
    },
    Turn {
        key: SessionKey,
        blocks: Vec<Value>,
        optional: bool,
        memory: Option<Input>,
        cancelled: oneshot::Receiver<()>,
        reply: oneshot::Sender<Result<String, String>>,
    },
    Shutdown,
}

#[derive(Clone)]
pub(crate) struct DaemonHandle {
    tx: tokio::sync::mpsc::UnboundedSender<DaemonMsg>,
}

impl DaemonHandle {
    pub fn warmup(
        &self,
        cfg: Settings,
        dir: PathBuf,
        model: String,
        has_memory: bool,
        has_avatar: bool,
    ) {
        let key = SessionKey {
            cfg,
            dir,
            model,
            has_memory,
            has_avatar,
            has_desktop: false,
        };
        let _ = self.tx.send(DaemonMsg::Warmup { key });
    }

    pub async fn turn(
        &self,
        cfg: Settings,
        dir: PathBuf,
        model: &str,
        blocks: Vec<Value>,
        optional: bool,
        memory: Option<Input>,
        cancelled: oneshot::Receiver<()>,
    ) -> Result<String, String> {
        let has_memory = memory
            .as_ref()
            .is_some_and(|m| m.settings.allows(m.channel));
        let has_avatar = memory.as_ref().is_some_and(|m| m.avatar.is_some());
        #[cfg(all(feature = "desktop", target_os = "linux"))]
        let has_desktop = memory.as_ref().is_some_and(|m| m.desktop.is_some());
        #[cfg(not(all(feature = "desktop", target_os = "linux")))]
        let has_desktop = false;
        let key = SessionKey {
            cfg,
            dir,
            model: model.to_owned(),
            has_memory,
            has_avatar,
            has_desktop,
        };
        let (reply_tx, reply_rx) = oneshot::channel();
        self.tx
            .send(DaemonMsg::Turn {
                key,
                blocks,
                optional,
                memory,
                cancelled,
                reply: reply_tx,
            })
            .map_err(|_| "Фоновый процесс DSH остановлен".to_string())?;
        reply_rx
            .await
            .map_err(|_| "Фоновый процесс DSH не вернул ответ".to_string())?
    }
}

pub(crate) struct Daemon {
    tx: tokio::sync::mpsc::UnboundedSender<DaemonMsg>,
    worker: Option<std::thread::JoinHandle<()>>,
}

impl Daemon {
    pub fn new() -> Result<Self, String> {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<DaemonMsg>();
        let worker = std::thread::Builder::new()
            .name("dsh-daemon".into())
            .spawn(move || {
                let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    return;
                };
                rt.block_on(async move {
                    let mut live: Option<LiveSession> = None;
                    while let Some(msg) = rx.recv().await {
                        match msg {
                            DaemonMsg::Shutdown => {
                                if let Some(s) = live.take() {
                                    s.shutdown().await;
                                }
                                break;
                            }
                            DaemonMsg::Warmup { key } => {
                                let reuse = live
                                    .as_mut()
                                    .is_some_and(|s| s.key == key && s.is_alive());
                                if reuse {
                                    continue;
                                }
                                if let Some(old) = live.take() {
                                    old.shutdown().await;
                                }
                                match LiveSession::start(key, None).await {
                                    Ok(s) => live = Some(s),
                                    Err(e) => eprintln!("[dsh-daemon] warmup skipped: {e}"),
                                }
                            }
                            DaemonMsg::Turn {
                                key,
                                blocks,
                                optional,
                                mut memory,
                                mut cancelled,
                                reply,
                            } => {
                                let deadline = Instant::now() + DEADLINE;
                                let reuse = live
                                    .as_mut()
                                    .is_some_and(|s| s.key == key && s.is_alive());
                                if !reuse {
                                    if let Some(old) = live.take() {
                                        old.shutdown().await;
                                    }
                                    let init_input = memory.take();
                                    let started = tokio::select! {
                                        biased;
                                        _ = &mut cancelled => Err("Запрос отменён".into()),
                                        res = LiveSession::start(key, init_input) => res,
                                    };
                                    match started {
                                        Ok(s) => live = Some(s),
                                        Err(e) => {
                                            let _ = reply.send(Err(e));
                                            continue;
                                        }
                                    }
                                }
                                let Some(session) = live.as_mut() else {
                                    let _ = reply.send(Err("Сессия DSH не запущена".into()));
                                    continue;
                                };
                                if let (Some(bridge), Some(input)) = (&session.bridge, memory) {
                                    if let Err(e) = bridge.begin_turn(input, &session.state.id) {
                                        let _ = reply.send(Err(e));
                                        continue;
                                    }
                                }
                                let result = tokio::select! {
                                    biased;
                                    _ = &mut cancelled => Err("Запрос отменён".into()),
                                    answer = tokio::time::timeout_at(
                                        deadline,
                                        session.peer.send_prompt(
                                            &session.key.cfg,
                                            &mut session.state,
                                            &session.state_path,
                                            blocks,
                                            optional,
                                            session.bridge.as_ref(),
                                        ),
                                    ) => answer.unwrap_or_else(|_| Err("Время ожидания DSH истекло".into())),
                                };
                                if let Some(bridge) = &session.bridge {
                                    bridge.end_turn();
                                }
                                if session.state.unfinished && session.state.seq != session.peer.highest {
                                    session.state.seq = session.peer.highest;
                                    let _ = save(&session.state_path, &session.state);
                                }
                                // Keep the persistent DSH process alive unless cancelled, timed out,
                                // or the child exited / broke stdio.
                                let keep = result.is_ok() && session.is_alive();
                                if !keep {
                                    if let Some(old) = live.take() {
                                        old.shutdown().await;
                                    }
                                }
                                let _ = reply.send(result);
                            }
                        }
                    }
                    if let Some(s) = live.take() {
                        s.shutdown().await;
                    }
                });
            })
            .map_err(|_| "Не удалось запустить поток DSH".to_string())?;
        Ok(Self {
            tx,
            worker: Some(worker),
        })
    }

    pub fn handle(&self) -> DaemonHandle {
        DaemonHandle {
            tx: self.tx.clone(),
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.tx.send(DaemonMsg::Shutdown);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)]
    #[test]
    fn migrate_permissions_within_owned_tree_only() {
        let tmp = tempfile::tempdir().unwrap();
        let user = tmp.path().join("user");
        let root = user.join("preferences.json.dsh");
        let bot = root.join("bot-23");
        let scope = bot.join("telegram-42");
        let home = scope.join("home");
        let work = scope.join("workspace");
        for p in [&user, &root, &bot, &scope, &home, &work] {
            fs::create_dir(p).unwrap();
            fs::set_permissions(p, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let session = scope.join("session.json");
        let lockfile = scope.join("session.lock");
        let state = identity(&session).unwrap();
        save(&session, &state).unwrap();
        fs::write(&lockfile, b"").unwrap();
        for p in [&session, &lockfile] {
            fs::set_permissions(p, fs::Permissions::from_mode(0o644)).unwrap();
        }
        prepare_directory(&scope).unwrap();
        let _guard = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap()
            .block_on(lock(&scope))
            .unwrap();
        assert_eq!(identity(&session).unwrap().id, state.id);
        let mut cfg = Settings {
            runtime: super::super::Runtime::Path,
            ..Settings::default()
        };
        cfg.set_plugin_override("tool-fs", Some(false));
        let _ = command(&cfg, "test", &cfg.selection().unwrap(), &scope, None).unwrap();
        let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode(&user), 0o755);
        for p in [&root, &bot, &scope, &home, &work] {
            assert_eq!(mode(p), 0o700);
        }
        for p in [&session, &lockfile, &scope.join("companion.yaml")] {
            assert_eq!(mode(p), 0o600);
        }
    }
    #[test]
    fn stock_command_owns_home_patch_and_working_directory() {
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = Settings {
            runtime: super::super::Runtime::Path,
            ..Settings::default()
        };
        // Default stock config has no plugin overrides -> inherits DSH defaults (no companion patch).
        let (cmd, cwd) = command(&cfg, "test", &cfg.selection().unwrap(), dir.path(), None).unwrap();
        let cmd = cmd.as_std();
        assert_eq!(cmd.get_program(), "dsh");
        let args = cmd.get_args().collect::<Vec<_>>();
        assert_eq!(args, &["--profile", "sdk-minimal"]);
        assert_eq!(cmd.get_current_dir(), Some(cwd.as_path()));
        assert!(cmd
            .get_envs()
            .any(|(k, v)| k == "DSH_HOME" && v.is_some_and(|v| Path::new(v).ends_with("home"))));

        // Mixed explicit overrides emit only those plugin IDs with exact disabled booleans.
        cfg.set_plugin_override("tool-fs", Some(true));
        cfg.set_plugin_override("terminal-bash", Some(false));
        let (cmd, _) = command(&cfg, "test", &cfg.selection().unwrap(), dir.path(), None).unwrap();
        let args = cmd.as_std().get_args().collect::<Vec<_>>();
        assert_eq!(&args[..3], &["--profile", "sdk-minimal", "--patch"]);
        let patch = Path::new(args[3]);
        assert!(patch.is_absolute());
        let contents = fs::read_to_string(patch).unwrap();
        assert_eq!(
            contents,
            "- id: tool-fs\n  disabled: false\n- id: terminal-bash\n  disabled: true\n"
        );

        let mut custom = cfg;
        custom.args = vec!["unmodified argument".into()];
        let (cmd, _) = command(&custom, "test", &custom.selection().unwrap(), dir.path(), None).unwrap();
        assert_eq!(
            cmd.as_std().get_args().collect::<Vec<_>>(),
            ["unmodified argument"]
        );
    }
    #[test]
    fn stock_provider_overlay_selects_one_sdk_route_and_keeps_policy_patch() {
        use super::super::{Route, Runtime};
        let dir = tempfile::tempdir().unwrap();
        let mut cfg = Settings {
            route: Route::Compatible, runtime: Runtime::Path,
            base_url: "http://127.0.0.1:1234/v1/".into(), context_window: 12345,
            ..Settings::default()
        };
        cfg.set_plugin_override("tool-fs", Some(true));
        cfg.set_plugin_override("terminal-bash", Some(false));
        for route in [Route::Compatible,Route::Gpt] {
            cfg.route=route;
            let (cmd, _) = command(&cfg, "my model", &cfg.selection().unwrap(),dir.path(),None).unwrap();
            let cmd=cmd.as_std();
            let args=cmd.get_args().collect::<Vec<_>>();
            assert_eq!(args.len(),6);
            assert_eq!((args[2],args[4]),("--patch".as_ref(),"--patch".as_ref()));
            let policy = fs::read_to_string(args[3]).unwrap();
            assert!(policy.contains("- id: tool-fs\n  disabled: false\n"));
            assert!(policy.contains("- id: terminal-bash\n  disabled: true\n"));
            assert!(!policy.contains("mcp-resources"));
            let data=fs::read_to_string(args[5]).unwrap();
            assert!(!data.contains("local-no-auth"));
            let patch:Value=serde_json::from_str(&data).unwrap();
            let entries=patch[0]["insert"].as_array().unwrap();
            if route == Route::Gpt {
                assert_eq!(entries[0]["name"],"@deepseek-ai/dsh-credentials-local");
                assert_eq!(entries.len(),2);
            } else {
                assert_eq!(entries.len(),1);
            }
            let entry=entries.last().unwrap();
            assert_eq!(entry["name"],"@deepseek-ai/dsh-llm-pi-ai");
            let providers=entry["config"]["providers"].as_object().unwrap();
            assert_eq!(providers.len(),1);
            let options=&providers[cfg.provider_id()];
            let key=cmd.get_envs().find(|(k,_)|*k=="OPENANIMATES_DSH_API_KEY").unwrap().1;
            if route==Route::Gpt {
                assert_eq!(*options,json!({}));
                assert!(key.is_none());
            } else {
                assert_eq!(options,&json!({"api":"openai-completions","baseURL":"http://127.0.0.1:1234/v1",
                    "apiKeyEnv":"OPENANIMATES_DSH_API_KEY","models":[{"id":"my model","contextWindow":12345}]}));
                assert!(key.is_some());
            }
        }
    }
    #[test]
    fn gpt_turns_share_the_selected_agent_backend_across_channels() {
        let dir=tempfile::tempdir().unwrap();
        let mut previous=None;
        for agent in ["one.json","two.json"] {
            let path=dir.path().join(agent);
            fs::write(&path,r#"{"dsh":{"route":"gpt","runtime":"path","account_dir":"/ignored"}}"#).unwrap();
            let cfg=crate::profile::Profile::load(&path).unwrap().dsh;
            let scope=cfg.account_dir.as_ref().unwrap();
            assert_eq!(scope, &crate::dsh::session_root(&path).join("account"));
            let expected=crate::dsh::account::credentials_path(scope).unwrap();
            assert_ne!(previous.as_ref(),Some(&expected));
            previous=Some(expected.clone());
            for channel in ["desktop", "cli","telegram-17"] {
                let session=dir.path().join(agent.to_owned()+".dsh").join(channel);
                prepare_directory(&session).unwrap();
                let (cmd,_)=command(&cfg,"test-model",&cfg.selection().unwrap(),&session,None).unwrap();
                let patch=cmd.as_std().get_args().last().unwrap();
                let v:Value=serde_json::from_slice(&fs::read(patch).unwrap()).unwrap();
                let row=&v[0]["insert"][0];
                assert_eq!(row["id"],"credentials");
                assert_eq!(row["config"]["path"],json!(expected));
            }
            assert!(!expected.exists());
        }
    }
    #[test]
    fn registered_route_mounts_existing_private_credentials_store() {
        let dir = tempfile::tempdir().unwrap();
        let account = dir.path().join("account");
        fs::create_dir(&account).unwrap();
        let creds = account.join(".credentials.yaml");
        fs::write(&creds, "version: 1\nrefs: {}\n").unwrap();
        #[cfg(unix)]
        fs::set_permissions(&creds, fs::Permissions::from_mode(0o600)).unwrap();
        let session = dir.path().join("session");
        prepare_directory(&session).unwrap();
        let cfg = Settings {
            runtime: super::super::Runtime::Path,
            account_dir: Some(account),
            ..Settings::default()
        };
        let (cmd, _) = command(&cfg, "deepseek-flash", &cfg.selection().unwrap(), &session, None).unwrap();
        let args = cmd.as_std().get_args().collect::<Vec<_>>();
        assert_eq!(args.len(), 4);
        assert_eq!(args[2], "--patch");
        let overlay: Value = serde_json::from_slice(&fs::read(args[3]).unwrap()).unwrap();
        let row = &overlay[0]["insert"][0];
        assert_eq!(row["id"], "credentials");
        assert_eq!(row["name"], "@deepseek-ai/dsh-credentials-local");
        assert_eq!(row["config"]["path"], json!(fs::canonicalize(&creds).unwrap()));
        assert_eq!(row["config"]["watch"], json!(false));
    }
}
