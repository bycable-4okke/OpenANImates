//! Foreground, loopback-only owner panel. The SDK owns login and credential storage.
use super::{
    rpc::{atomic, lock_file, prepare_directory, private_directory},
    Settings,
};
use serde_json::json;
use std::{
    future::Future,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, BufReader},
    net::TcpStream,
    process::{Child, Command},
    sync::{mpsc, oneshot},
    time::{timeout, Instant},
};

pub(super) fn credentials_path(scope: &Path) -> Result<PathBuf, String> {
    prepare_directory(scope)?;
    let dir = std::fs::canonicalize(scope)
        .map_err(|_| "Не удалось определить каталог учётной записи DSH")?;
    Ok(dir.join(".credentials.yaml"))
}

fn announced(line: &[u8]) -> Option<(u16, String)> {
    let line = std::str::from_utf8(line).ok()?.trim();
    let value = line.strip_prefix("dsh web: ")?;
    let url = reqwest::Url::parse(value).ok()?;
    if url.scheme() != "http"
        || !matches!(url.host_str(), Some("localhost" | "127.0.0.1"))
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let port = url.port().filter(|p| *p != 0)?;
    Some((port, format!("http://127.0.0.1:{port}")))
}
async fn watch_output(stream: impl AsyncRead + Unpin, tx: mpsc::Sender<(u16, String)>) {
    let mut stream = BufReader::new(stream);
    let mut line = Vec::new();
    let mut interested = true;
    let mut partial = false;
    loop {
        line.clear();
        let Ok(n) = (&mut stream).take(8192).read_until(b'\n', &mut line).await else {
            return;
        };
        if n == 0 {
            return;
        }
        let complete = line.last() == Some(&b'\n');
        if interested && !partial && complete {
            if let Some(origin) = announced(&line) {
                let _ = tx.send(origin).await;
                interested = false;
            }
        }
        partial = !complete;
    }
}

async fn terminate(child: &mut Child) {
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        // Process is a live unreaped child. DSH can close its own listener before exit.
        unsafe {
            libc::kill(pid as libc::pid_t, libc::SIGTERM);
        }
        if matches!(
            timeout(Duration::from_millis(900), child.wait()).await,
            Ok(Ok(_))
        ) {
            return;
        }
    }
    let _ = child.start_kill();
    let _ = child.wait().await;
}

pub async fn serve(
    cfg: &Settings,
    no_open: bool,
    on_ready: impl FnOnce(String),
    stop: impl Future<Output = ()>,
) -> Result<(), String> {
    if !cfg.stock() {
        return Err("Для управления аккаунтом выберите штатный DSH".into());
    }
    let scope = cfg
        .account_dir
        .as_deref()
        .ok_or("Для учётной записи нужен путь к профилю агента")?;
    let launch = cfg.selection()?;
    let credentials = credentials_path(scope)?;
    let scope = credentials.parent().expect("file in scope");
    let lock = lock_file(&scope.join("panel.lock"))?;
    lock.try_lock().map_err(|e| match e {
        std::fs::TryLockError::WouldBlock => "Панель DSH этого агента уже открыта".to_owned(),
        std::fs::TryLockError::Error(_) => "Не удалось заблокировать панель DSH".to_owned(),
    })?;
    let home = scope.join("web-home");
    let work = scope.join("workspace");
    private_directory(&home)?;
    private_directory(&work)?;
    let patch = scope.join("web-credentials.json");
    let options = json!([{"id":"credentials","config":{"path":credentials}}]);
    atomic(
        &patch,
        &serde_json::to_vec(&options).map_err(|e| e.to_string())?,
    )?;
    let mut command = Command::new(launch.program);
    #[cfg(windows)]
    command.creation_flags(0x08000000); // Keep the background web service out of a console window.
    if let Some(script) = launch.entrypoint {
        command.arg(script);
    }
    command.args(["--profile", "web","--patch"]).arg(patch)
        .args(["--host", "127.0.0.1", "--port", "0"]);
    if no_open {
        command.arg("--no-open");
    }
    command
        .env("DSH_HOME", home)
        .current_dir(work)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for key in [
        "OPENANIMATES_DSH_API_KEY",
        "OPENANIMATES_API_KEY",
        "OPENANIMATES_STT_KEY",
        "OPENANIMATES_TTS_KEY",
        "OPENANIMATES_TELEGRAM_TOKEN",
        "OPENANIMATES_MEMORY_BRIDGE",
        "OPENANIMATES_AVATAR_BRIDGE",
        "OPENANIMATES_MEMORY_COMMAND",
    ] {
        command.env_remove(key);
    }
    let mut child = command
        .spawn()
        .map_err(|e| format!("Не удалось запустить панель DSH: {}", e.kind()))?;
    let (tx, mut rx) = mpsc::channel(2);
    let stdout = tokio::spawn(watch_output(child.stdout.take().unwrap(), tx.clone()));
    let stderr = tokio::spawn(watch_output(child.stderr.take().unwrap(), tx));
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut ready = Some(on_ready);
    tokio::pin!(stop);
    let result = loop {
        tokio::select! {biased;
            _=&mut stop=>break Ok(()),
            status=child.wait()=>break match status {
                Ok(code) if code.success()&&ready.is_none()=>Ok(()),
                _=>Err("Панель DSH завершилась. Проверьте комплект и профиль web.".into()),
            },
            _=tokio::time::sleep_until(deadline),if ready.is_some()=>break Err("Панель DSH не сообщила о готовности за 30 секунд".into()),
            event=rx.recv(),if ready.is_some()=>match event{
                Some((port,origin))=>{
                    if !matches!(timeout(Duration::from_secs(1),TcpStream::connect((std::net::Ipv4Addr::LOCALHOST,port))).await,Ok(Ok(_))){
                        break Err("Объявленная панель DSH недоступна на loopback".into());
                    }
                    if let Some(callback)=ready.take(){callback(origin);}
                }
                None=>break Err("Панель DSH закрыла вывод до готовности".into()),
            }
        }
    };
    terminate(&mut child).await;
    stdout.abort();
    stderr.abort();
    result
}

#[derive(Clone)]
pub enum Status {
    Starting,
    Ready(String),
    Finished(Result<(), String>),
}
pub struct Panel {
    status: Arc<Mutex<Status>>,
    cancel: Option<oneshot::Sender<()>>,
    worker: Option<std::thread::JoinHandle<()>>,
}
impl Panel {
    pub fn open(cfg: Settings) -> Result<Self, String> {
        let (tx, rx) = oneshot::channel();
        let status = Arc::new(Mutex::new(Status::Starting));
        let shared = status.clone();
        let worker = std::thread::Builder::new()
            .name("dsh-account".into())
            .spawn(move || {
                let result = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .map_err(|e| e.to_string())
                    .and_then(|rt| {
                        rt.block_on(serve(
                            &cfg,
                            false,
                            |origin| *shared.lock().unwrap() = Status::Ready(origin),
                            async {
                                let _ = rx.await;
                            },
                        ))
                    });
                *shared.lock().unwrap() = Status::Finished(result);
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            status,
            cancel: Some(tx),
            worker: Some(worker),
        })
    }
    pub fn status(&self) -> Status {
        self.status.lock().unwrap().clone()
    }
    pub fn stopping(&self) -> bool {
        self.cancel.is_none()
    }
    pub fn stop(&mut self) {
        if let Some(tx) = self.cancel.take() {
            let _ = tx.send(());
        }
    }
}
impl Drop for Panel {
    fn drop(&mut self) {
        self.stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
