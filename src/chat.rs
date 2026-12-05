//! A turn is committed to history only after the selected adapter returns a valid reply.
use serde::{Deserialize, Serialize};
use std::sync::mpsc;
use std::time::Duration;
#[cfg(not(target_os = "android"))]
use std::{io, process::Stdio};
#[cfg(not(target_os = "android"))]
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::oneshot;

const MAX_REPLY: usize = 1024 * 1024;

#[derive(Clone, Serialize, Deserialize)]
pub struct Message {
    pub role: String,
    pub content: String,
}

#[derive(Clone, Serialize)]
struct Request {
    #[serde(skip)]
    optional: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream: Option<bool>,
    model: String,
    messages: Vec<Message>,
}

#[derive(Deserialize)]
struct Completion {
    choices: Vec<Choice>,
}
#[derive(Deserialize)]
struct Choice {
    message: Message,
}

pub struct Chat {
    pub streaming: bool,
    pub partial: String,
    pub dance_names: Vec<(String, usize)>,
    pub requested_dance: Option<usize>,
    pub endpoint: String,
    pub executable: String,
    pub dsh: crate::dsh::Settings,
    pub memory: crate::memory::Settings,
    pub channel: crate::memory::Channel,
    pub dsh_directory: Option<std::path::PathBuf>,
    pub history: Vec<Message>,
    pending: Option<Pending>,
    private_rows: std::collections::BTreeSet<usize>,
    dsh_workers: Vec<std::thread::JoinHandle<()>>,
    #[cfg(not(target_os = "android"))]
    dsh_daemon: Option<crate::dsh::Daemon>,
    delivered_event: u64,
    wardrobe_topic: Option<(u64, u64)>,
    #[cfg(all(feature = "desktop", target_os = "linux"))]
    desktop_screen: bool,
}

struct Pending {
    #[cfg(not(target_os="android"))]
    avatar: Option<crate::dsh::avatar::Owner>,
    private: bool,
    depends_on_outfit: bool,
    optional: bool,
    question: String,
    result: mpsc::Receiver<Update>,
    stop: oneshot::Sender<()>,
}
pub enum Update {
    Delta(String),
    Final(Result<String, String>),
}

impl Default for Chat {
    fn default() -> Self {
        Self {
            streaming: true,
            partial: String::new(),
            dance_names: vec![],
            requested_dance: None,
            endpoint: "http://127.0.0.1:8080/v1/chat/completions".into(),
            executable: String::new(),
            dsh: Default::default(),
            memory: Default::default(),
            channel: Default::default(),
            dsh_directory: dirs::data_local_dir().map(|p| p.join("OpenANImates/dsh/cli")),
            history: vec![],
            pending: None,
            private_rows: Default::default(),
            dsh_workers: Vec::new(),
            #[cfg(not(target_os = "android"))]
            dsh_daemon: None,
            delivered_event: 0,
            wardrobe_topic: None,
            #[cfg(all(feature = "desktop", target_os = "linux"))]
            desktop_screen: false,
        }
    }
}

fn impression(s: &str) -> bool {
    let s = s.trim_start_matches([' ', ',']);
    [
        "как тебе",
        "тебе нравится",
        "что думаешь",
        "что ты думаешь",
        "что скажешь",
        "поделись впечатлением",
        "как я выгляжу",
        "давай обсудим",
        "поговорим об",
    ]
    .iter()
    .any(|pre| s.starts_with(pre))
}
pub fn outfit_impression(phrase: &str) -> Option<crate::Outfit> {
    outfit_impression_for(&crate::Companion::default(), phrase)
}
pub fn outfit_impression_for(state: &crate::Companion, phrase: &str) -> Option<crate::Outfit> {
    let text = phrase.trim().to_lowercase().replace('ё', "е");
    [" и скажи", " и расскажи", ", ", ". ", " и "]
        .iter()
        .find_map(|sep| {
            text.rmatch_indices(sep).find_map(|(i, _)| {
                if !impression(state.wardrobe.unaddress(text[i + sep.len()..].trim())) {
                    return None;
                }
                state.outfit_phrase(&text[..i]).ok().flatten()
            })
        })
}
impl Chat {
    pub fn depends_on_outfit(&self) -> bool {
        self.pending.as_ref().is_some_and(|p| p.depends_on_outfit)
    }
    pub fn pending_question(&self) -> Option<&str> {
        self.pending
            .as_ref()
            .filter(|p| !p.optional)
            .map(|p| p.question.as_str())
    }
    pub fn busy(&self) -> bool {
        self.pending.is_some()
    }
    pub fn ask(&mut self, adapter: &str, model: &str, question: &str) -> Result<(), String> {
        self.ask_context(adapter, model, question, None, false, true,None)
    }
    pub fn ask_with_context(
        &mut self,
        adapter: &str,
        model: &str,
        question: &str,
        context: String,
    ) -> Result<(), String> {
        self.ask_context(adapter, model, question, Some(context), false, true,None)
    }
    pub fn ask_for_avatar(&mut self,adapter:&str,model:&str,question:&str,context:String,state:&crate::Companion)->Result<(),String>{
        self.ask_context(adapter,model,question,Some(context),false,true,Some(state))
    }
    #[cfg(not(target_os="android"))]
    #[cfg(not(target_os = "android"))]
    fn ensure_dsh_daemon(&mut self) -> Result<crate::dsh::DaemonHandle, String> {
        if self.dsh_daemon.is_none() {
            self.dsh_daemon = Some(crate::dsh::Daemon::new()?);
        }
        Ok(self.dsh_daemon.as_ref().unwrap().handle())
    }

    /// Start and warm up the persistent DSH harness process in the background at app launch.
    #[cfg(not(target_os = "android"))]
    pub fn warmup_dsh(&mut self, adapter: &str, model: &str, has_avatar: bool) {
        if adapter != "dsh" || model.trim().is_empty() {
            return;
        }
        let Some(dir) = self.dsh_directory.clone() else {
            return;
        };
        let Ok(handle) = self.ensure_dsh_daemon() else {
            return;
        };
        let has_memory = self.memory.allows(self.channel)
            && (self.dsh.stock() || self.dsh.custom_memory_mcp);
        let has_avatar = has_avatar && self.dsh.stock();
        handle.warmup(
            self.dsh.clone(),
            dir,
            model.trim().to_owned(),
            has_memory,
            has_avatar,
        );
    }

    pub fn next_avatar_call(&self)->Option<crate::dsh::avatar::Call>{
        self.pending.as_ref()?.avatar.as_ref()?.queue.try_recv().ok()
    }
    pub fn pump_profile_avatar(&mut self,state:&mut crate::Companion,profile:&crate::profile::Profile){
        #[cfg(not(target_os="android"))]
        while let Some(call)=self.next_avatar_call(){
            let current=state.clone();
            call.process(&current,|next,action,live|{
                if matches!(action,crate::Action::Wear(_)){
                    if let Some(path)=profile.selected_asset(&next){crate::avatar::validate_model(path)?;}
                }
                if !live(){return Err("Ход завершён".into());}
                *state=next;Ok(())
            });
        }
        #[cfg(target_os="android")]
        let _=(state,profile);
    }
    pub fn handle_phrase(
        &mut self,
        state: &mut crate::Companion,
        phrase: &str,
    ) -> Result<bool, String> {
        let text = phrase.trim().to_lowercase().replace('ё', "е");
        let combined = outfit_impression_for(state, &text);
        if let Some(o) = combined {
            state.act(crate::Action::Wear(o))?;
        }
        if !self.dance_names.is_empty() {
            let text = phrase
                .trim()
                .trim_end_matches(['?', '!', '.'])
                .to_lowercase()
                .replace('ё', "е");
            let text = state.wardrobe.unaddress(&text);
            if let Some(name) = ["станцуй ", "потанцуй ", "включи танец ", "покажи танец "]
                .into_iter()
                .find_map(|pre| text.strip_prefix(pre))
            {
                let id = self
                    .dance_names
                    .iter()
                    .find(|(n, _)| n == name.trim())
                    .map(|(_, id)| *id)
                    .ok_or("Танец отсутствует в каталоге")?;
                self.requested_dance = Some(id);
                return Ok(false);
            }
        }
        if combined.is_none() {
            if let Some(action) = state.action_for(phrase)? {
                state.act(action)?;
                return Ok(false);
            }
        }
        self.ask_for_avatar(&state.harness, &state.model, phrase, state.context(),state)?;
        if let Some(p) = &mut self.pending {
            p.depends_on_outfit = combined.is_some();
        }
        let refers_to_clothes = text.split(|c: char| !c.is_alphabetic()).any(|w| {
            matches!(
                w,
                "наряд"
                    | "наряде"
                    | "наряды"
                    | "образ"
                    | "образе"
                    | "одежда"
                    | "одежду"
                    | "платье"
                    | "кимоно"
            )
        });
        self.wardrobe_topic = (combined.is_some() || (impression(&text) && refers_to_clothes))
            .then(|| {
                (
                    state.events().back().map_or(0, |e| e.seq),
                    state.now().saturating_add(60_000),
                )
            });
        Ok(true)
    }
    pub fn notify_events(&mut self, state: &crate::Companion) -> Result<bool, String> {
        if self.busy() {
            return Ok(false);
        }
        let Some(e) = state
            .events()
            .iter()
            .find(|e| e.seq > self.delivered_event && e.kind == "hammer_complaint")
        else {
            let Some((after, until)) = self.wardrobe_topic else {
                return Ok(false);
            };
            if state.now() > until {
                self.wardrobe_topic = None;
                return Ok(false);
            }
            let Some(wear) = state
                .events()
                .iter()
                .rev()
                .find(|e| e.seq > after && e.kind.starts_with("wear "))
            else {
                return Ok(false);
            };
            if state.wardrobe_changes() > 1 {
                self.wardrobe_topic = None;
                return Ok(false);
            }
            if state.now().saturating_sub(wear.ms) < 750 {
                return Ok(false);
            }
            self.wardrobe_topic = None;
            self.ask_context(&state.harness,&state.model,
                "Разговор был о наряде. Если хочется, продолжи его коротким впечатлением от новой одежды. Можно промолчать, вернув пустой текст.",
                Some(state.context()),true,false,None)?;
            return Ok(true);
        };
        if state.harness == "dsh" && state.model.trim().is_empty() {
            // A desktop profile can still be resolving its model from the SDK catalogue.
            return Ok(false);
        }
        let mut context = state.context();
        let message = if state.harness == "dsh" {
            context.push_str("\n[OpenANImates: hammer_complaint] Пользователь нажал игрушечным молотком и сигнализирует о проблеме. Сверь его последнюю просьбу с фактическим ответом или действием. Назови найденное расхождение и исправь ответ в пределах этой просьбы. Если причина по истории неясна, задай один конкретный вопрос.");
            "Жалоба на предыдущий ответ или действие."
        } else {
            "Ты получила удар игрушечным молотком. Коротко вырази недовольство."
        };
        self.delivered_event = e.seq;
        self.ask_context(
            &state.harness,
            &state.model,
            message,
            Some(context),
            false,
            false,
            None,
        )?;
        Ok(true)
    }
    pub fn wardrobe_delay(&self, state: &crate::Companion) -> Option<Duration> {
        let (after, until) = self.wardrobe_topic?;
        if self.busy() || state.now() > until {
            return None;
        }
        let wear = state
            .events()
            .iter()
            .rev()
            .find(|e| e.seq > after && e.kind.starts_with("wear "))?;
        Some(Duration::from_millis(
            750u64.saturating_sub(state.now().saturating_sub(wear.ms)),
        ))
    }
    fn ask_context(
        &mut self,
        adapter: &str,
        model: &str,
        question: &str,
        context: Option<String>,
        optional: bool,
        user_turn: bool,
        body: Option<&crate::Companion>,
    ) -> Result<(), String> {
        if self.busy() {
            return Err("Запрос уже выполняется".into());
        }
        #[cfg(all(feature = "desktop", target_os = "linux"))]
        let capture_screen = self.desktop_screen && adapter == "dsh" && user_turn && !optional
            && crate::dsh::screen::requested(question);
        let memory = (!optional)
            .then(|| crate::memory::command(question))
            .flatten()
            .transpose()?;
        let private = memory.is_some() || crate::memory::forbidden(question);
        if adapter == "dsh" && memory.is_none() {
            self.dsh.validate(model)?;
        }
        if question.trim().is_empty() || (memory.is_none() && model.trim().is_empty()) {
            return Err("Введите модель и сообщение".into());
        }
        #[cfg(not(target_os="android"))]
        let (body_client,body_queue)=body.filter(|_| user_turn && adapter=="dsh" && self.dsh.stock() && memory.is_none())
            .map(crate::dsh::avatar::connect).unzip();
        #[cfg(target_os="android")]
        let _=body;
        let transport = if let Some(op) = memory {
            Transport::Memory(self.memory.clone(), self.channel, op, question.to_owned())
        } else {
            match adapter {
                "http" => Transport::Http(endpoint(&self.endpoint)?),
                #[cfg(not(target_os = "android"))]
                "stdio" if !self.executable.trim().is_empty() => {
                    Transport::Stdio(self.executable.clone())
                }
                #[cfg(not(target_os = "android"))]
                "stdio" => return Err("Не указан путь к программе харнесса".into()),
                #[cfg(not(target_os = "android"))]
                "dsh" => Transport::Dsh(
                    self.dsh.clone(),
                    self.dsh_directory
                        .clone()
                        .ok_or("Укажите профиль с путём для сессии DSH")?,
                    (body_client.is_some() || (user_turn
                        && self.memory.allows(self.channel)
                        && (self.dsh.stock() || self.dsh.custom_memory_mcp)))
                        .then(|| crate::memory::mcp::Input {
                            settings: self.memory.clone(),
                            channel: self.channel,
                            phrase: question.to_owned(),
                            avatar: body_client,
                            #[cfg(all(feature = "desktop", target_os = "linux"))]
                            desktop: (self.desktop_screen && self.dsh.stock() && user_turn && !optional)
                                .then(|| crate::dsh::desktop::Request::parse(question, &self.dsh.agent_channels))
                                .flatten(),
                            #[cfg(all(feature = "desktop", target_os = "linux"))]
                            launcher_enabled: self.dsh.desktop_launcher,
                        }),
                ),
                #[cfg(target_os = "android")]
                _ => return Err("В Android доступен харнесс HTTP(S)".into()),
                #[cfg(not(target_os = "android"))]
                _ => return Err("Выберите харнесс http, stdio или dsh".into()),
            }
        };
        let mut messages = if adapter == "dsh" || matches!(transport, Transport::Memory(..)) {
            Vec::new()
        } else {
            self.history
                .iter()
                .enumerate()
                .filter(|(i, _)| !self.private_rows.contains(i))
                .map(|(_, m)| m.clone())
                .collect()
        };
        if let Some(mut content) = context {
            if crate::memory::forbidden(question) {
                content.push_str("\nХост запретил запись этой реплики в личную память. Ответь на вопрос пользователя.");
            } else if self.memory.enabled {
                content.push_str("\nЛичные заметки ведёт хост. Не подтверждай сохранение факта без результата операции записи.");
            }
            messages.insert(
                0,
                Message {
                    role: "system".into(),
                    content,
                },
            );
        }
        messages.push(Message {
            role: "user".into(),
            content: question.into(),
        });
        let request = Request {
            optional,
            stream: (self.streaming && adapter == "http").then_some(true),
            model: model.into(),
            messages,
        };
        let (stop, mut cancelled) = oneshot::channel();
        let (tx, result) = mpsc::channel();
        #[cfg(not(target_os = "android"))]
        let dsh_handle = if matches!(transport, Transport::Dsh(..)) {
            Some(self.ensure_dsh_daemon()?)
        } else {
            None
        };
        let worker = std::thread::Builder::new().name("companion-chat".into()).spawn(move||{
            let response=tokio::runtime::Builder::new_current_thread().enable_all().build()
                .map_err(|_|"Не удалось создать исполнитель запросов".to_string()).and_then(|rt|rt.block_on(async {
                    #[cfg(not(target_os = "android"))]
                    if let Transport::Dsh(cfg, dir, memory) = transport {
                        #[allow(unused_mut)]
                        let mut blocks: Vec<_> = request.messages.iter().map(|m| serde_json::json!({"type":"text","text":m.content})).collect();
                        #[cfg(all(feature = "desktop", target_os = "linux"))]
                        if capture_screen {
                            let screen = tokio::select! {
                                biased;
                                _ = &mut cancelled => return Err("Запрос отменён".into()),
                                image = crate::dsh::screen::capture() => image,
                            };
                            blocks.push(screen.unwrap_or_else(|_| serde_json::json!({
                                "type":"text",
                                "text":"Снимок экрана недоступен. Сообщи об этом пользователю."
                            })));
                        }
                        if let Some(handle) = dsh_handle {
                            return handle.turn(cfg, dir, &request.model, blocks, request.optional, memory, cancelled).await;
                        }
                        return crate::dsh::turn(cfg, dir, &request.model, blocks, request.optional, memory, cancelled).await;
                    }
                    tokio::select! {
                        biased;
                        _=&mut cancelled=>Err("Запрос отменён".into()),
                        answer=tokio::time::timeout(Duration::from_secs(90),transport.send(&request,&tx))=>
                            answer.unwrap_or_else(|_|Err("Время ожидания ответа истекло".into())),
                    }
                }));
            let _=tx.send(Update::Final(response));
        }).map_err(|_|"Не удалось запустить поток диалога")?;
        self.dsh_workers.retain(|w| !w.is_finished());
        if adapter == "dsh" {
            self.dsh_workers.push(worker);
        }
        self.partial.clear();
        self.pending = Some(Pending {
            #[cfg(not(target_os="android"))]
            avatar:body_queue,
            private,
            depends_on_outfit: false,
            optional,
            question: question.into(),
            result,
            stop,
        });
        Ok(())
    }
    pub fn cancel(&mut self) -> bool {
        self.partial.clear();
        if let Some(p) = self.pending.take() {
            let _ = p.stop.send(());
            true
        } else {
            false
        }
    }
    #[cfg(all(feature = "desktop", target_os = "linux"))]
    pub(crate) fn enable_desktop_screen(&mut self) {
        self.desktop_screen = true;
    }
    pub fn poll(&mut self) -> Option<Result<String, String>> {
        loop {
            if let Update::Final(result) = self.next_update()? {
                return Some(result);
            }
        }
    }
    pub fn next_update(&mut self) -> Option<Update> {
        let result = match self.pending.as_ref()?.result.try_recv() {
            Ok(value) => value,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Update::Final(Err("Связь с харнессом потеряна".into()))
            }
        };
        Some(match result {
            Update::Delta(delta) => {
                self.partial.push_str(&delta);
                Update::Delta(delta)
            }
            Update::Final(result) => Update::Final(self.finish(result)),
        })
    }
    pub fn wait(&mut self) -> Result<String, String> {
        loop {
            let result = self
                .pending
                .as_ref()
                .ok_or("Нет активного запроса")?
                .result
                .recv()
                .unwrap_or_else(|_| Update::Final(Err("Связь с харнессом потеряна".into())));
            match result {
                Update::Delta(delta) => self.partial.push_str(&delta),
                Update::Final(result) => return self.finish(result),
            }
        }
    }
    fn finish(&mut self, result: Result<String, String>) -> Result<String, String> {
        let pending = self.pending.take().expect("called only for a pending turn");
        self.partial.clear();
        let reply = result?;
        if pending.optional && reply.trim().is_empty() {
            return Ok(String::new());
        }
        if !pending.optional {
            if pending.private {
                self.private_rows.insert(self.history.len());
            }
            self.history.push(Message {
                role: "user".into(),
                content: pending.question,
            });
        }
        if pending.private {
            self.private_rows.insert(self.history.len());
        }
        self.history.push(Message {
            role: "assistant".into(),
            content: reply.clone(),
        });
        Ok(reply)
    }
}

impl Drop for Chat {
    fn drop(&mut self) {
        self.cancel();
        for worker in self.dsh_workers.drain(..) {
            let _ = worker.join();
        }
    }
}

enum Transport {
    Memory(
        crate::memory::Settings,
        crate::memory::Channel,
        crate::memory::Operation,
        String,
    ),
    Http(reqwest::Url),
    #[cfg(not(target_os = "android"))]
    Stdio(String),
    #[cfg(not(target_os = "android"))]
    Dsh(
        crate::dsh::Settings,
        std::path::PathBuf,
        Option<crate::memory::mcp::Input>,
    ),
}

pub(crate) fn endpoint(input: &str) -> Result<reqwest::Url, String> {
    let url = reqwest::Url::parse(input).map_err(|_| "Некорректный URL провайдера")?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err("Укажите URL без реквизитов, параметров и фрагмента".into());
    }
    if url.scheme() != "https" && !(url.scheme() == "http" && loopback(&url)) {
        return Err("Удалённому провайдеру нужен HTTPS, локальному доступен HTTP".into());
    }
    Ok(url)
}

pub(crate) fn loopback(url: &reqwest::Url) -> bool {
    matches!(url.host_str(), Some("localhost" | "[::1]"))
        || url.host_str().and_then(|s| s.parse::<std::net::IpAddr>().ok()).is_some_and(|ip| ip.is_loopback())
}

impl Transport {
    async fn send(self, request: &Request, tx: &mpsc::Sender<Update>) -> Result<String, String> {
        let bytes = match self {
            Self::Memory(cfg, channel, op, text) => {
                return crate::memory::reply(&cfg, channel, &text, op)
            }
            #[cfg(not(target_os = "android"))]
            Self::Dsh(..) => unreachable!("DSH supervises its own cancellation and shutdown"),
            Self::Http(url) => {
                let client = reqwest::Client::builder()
                    .redirect(reqwest::redirect::Policy::none())
                    .build()
                    .map_err(|_| "Не удалось создать HTTP-клиент")?;
                let mut post = client.post(url).json(request);
                if let Ok(key) = std::env::var("OPENANIMATES_API_KEY") {
                    if !key.is_empty() {
                        post = post.bearer_auth(key);
                    }
                }
                let mut response = post
                    .send()
                    .await
                    .map_err(|_| "Провайдер недоступен: проверьте адрес, TLS и соединение")?;
                if !response.status().is_success() {
                    return Err(format!(
                        "Провайдер вернул HTTP {}",
                        response.status().as_u16()
                    ));
                }
                if response
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .is_some_and(|v| {
                        v.split(';')
                            .next()
                            .unwrap_or("")
                            .trim()
                            .eq_ignore_ascii_case("text/event-stream")
                    })
                {
                    return read_sse(response, tx, request.optional).await;
                }
                let mut bytes = Vec::new();
                while let Some(chunk) = response
                    .chunk()
                    .await
                    .map_err(|_| "Не удалось получить ответ")?
                {
                    if chunk.len() > MAX_REPLY - bytes.len() {
                        return Err("Ответ превышает 1 МиБ".into());
                    }
                    bytes.extend_from_slice(&chunk);
                }
                bytes
            }
            #[cfg(not(target_os = "android"))]
            Self::Stdio(path) => {
                let mut child = tokio::process::Command::new(path)
                    .kill_on_drop(true)
                    .env_remove("OPENANIMATES_API_KEY")
                    .env_remove("OPENANIMATES_STT_KEY")
                    .env_remove("OPENANIMATES_DSH_API_KEY")
                    .env_remove("OPENANIMATES_AVATAR_BRIDGE")
                    .env_remove("OPENANIMATES_TTS_KEY")
                    .env_remove("OPENANIMATES_TELEGRAM_TOKEN")
                    .stdin(Stdio::piped())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::null())
                    .spawn()
                    .map_err(|e| format!("Не удалось запустить харнесс ({})", e.kind()))?;
                let mut input = child.stdin.take().ok_or("Нет stdin харнесса")?;
                let mut data =
                    serde_json::to_vec(request).map_err(|_| "Ошибка сериализации запроса")?;
                data.push(b'\n');
                input
                    .write_all(&data)
                    .await
                    .map_err(|_| "Харнесс закрыл stdin")?;
                drop(input);
                let pipe = child.stdout.take().ok_or("Нет stdout харнесса")?;
                let mut reader = BufReader::new(pipe.take(MAX_REPLY as u64 + 1));
                let mut answer = String::new();
                let mut total = 0;
                loop {
                    let mut line = vec![];
                    let n = reader
                        .read_until(b'\n', &mut line)
                        .await
                        .map_err(|_: io::Error| "Не удалось прочитать stdout")?;
                    total += n;
                    if total > MAX_REPLY {
                        return Err("Ответ превышает 1 МиБ".into());
                    }
                    if line.last() != Some(&b'\n') {
                        return Err("Харнесс не завершил строку ответа".into());
                    }
                    if serde_json::from_slice::<Completion>(&line).is_ok() {
                        break line;
                    }
                    if stream_event(&line, &mut answer, tx)? {
                        return nonempty(answer, request.optional);
                    }
                }
            }
        };
        let completion: Completion =
            serde_json::from_slice(&bytes).map_err(|_| "Неверный формат ответа харнесса")?;
        completion
            .choices
            .into_iter()
            .next()
            .map(|c| c.message)
            .filter(|m| m.role == "assistant" && (request.optional || !m.content.trim().is_empty()))
            .map(|m| m.content)
            .ok_or_else(|| "В ответе нет сообщения ассистента".into())
    }
}

fn nonempty(text: String, optional: bool) -> Result<String, String> {
    if !optional && text.trim().is_empty() {
        Err("В ответе нет текста ассистента".into())
    } else {
        Ok(text)
    }
}
fn stream_event(
    data: &[u8],
    answer: &mut String,
    tx: &mpsc::Sender<Update>,
) -> Result<bool, String> {
    let data = std::str::from_utf8(data)
        .map_err(|_| "Некорректная кодировка потока")?
        .trim();
    if data == "[DONE]" {
        return Ok(true);
    }
    let value: serde_json::Value =
        serde_json::from_str(data).map_err(|_| "Некорректный JSON в потоке ответа")?;
    let choices = value["choices"]
        .as_array()
        .ok_or("В потоке отсутствуют choices")?;
    if let Some(choice) = choices
        .iter()
        .find(|c| c["index"].as_u64().unwrap_or(0) == 0)
    {
        if let Some(chunk) = choice["delta"]["content"]
            .as_str()
            .filter(|v| !v.is_empty())
        {
            if chunk.len() > MAX_REPLY - answer.len() {
                return Err("Ответ превышает 1 МиБ".into());
            }
            answer.push_str(chunk);
            tx.send(Update::Delta(chunk.into()))
                .map_err(|_| "Запрос отменён")?;
        }
        return Ok(choice["finish_reason"].as_str().is_some());
    }
    Ok(false)
}
async fn read_sse(
    mut response: reqwest::Response,
    tx: &mpsc::Sender<Update>,
    optional: bool,
) -> Result<String, String> {
    let mut line = Vec::new();
    let mut event = Vec::new();
    let mut answer = String::new();
    let mut received = 0usize;
    while let Some(chunk) = response.chunk().await.map_err(|_| "Прерван поток ответа")?
    {
        received = received.saturating_add(chunk.len());
        if received > MAX_REPLY * 8 {
            return Err("Поток ответа слишком велик".into());
        }
        for &b in &chunk {
            if b != b'\n' {
                line.push(b);
                continue;
            }
            if line.last() == Some(&b'\r') {
                line.pop();
            }
            if line.is_empty() && !event.is_empty() {
                if stream_event(&event, &mut answer, tx)? {
                    return nonempty(answer, optional);
                }
                event.clear();
            } else if let Some(data) = line.strip_prefix(b"data:") {
                if !event.is_empty() {
                    event.push(b'\n');
                }
                event.extend_from_slice(data.strip_prefix(b" ").unwrap_or(data));
            }
            line.clear();
        }
    }
    Err("Поток ответа закончился без финального события".into())
}
