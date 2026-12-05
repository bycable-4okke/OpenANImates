//! Local humanoid motion input. Configuration belongs to the trusted agent profile.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Default, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub program: String,
    pub args: Vec<String>,
}

#[cfg(all(feature = "desktop", not(target_os = "android")))]
impl Settings {
    pub(crate) fn for_avatar(mut self, avatar: &str) -> Self {
        for arg in &mut self.args {
            if arg.as_str() == "{avatar}" {
                *arg = avatar.to_owned();
            }
        }
        self
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pose {
    #[serde(rename = "type")]
    kind: String,
    pub time_ms: u64,
    pub rotations: BTreeMap<String, [f32; 4]>,
    #[serde(default)]
    pub standing_arms: bool,
    #[serde(default)]
    pub face: BTreeMap<String, f32>,
}
#[cfg(feature = "ui")]
pub(crate) fn standing_arm(name: &str) -> bool {
    matches!(name.strip_prefix("left").or_else(|| name.strip_prefix("right")),
        Some("Shoulder" | "UpperArm" | "LowerArm" | "Hand"))
}
pub fn supported(name: &str) -> bool {
    if matches!(
        name,
        "hips" | "spine" | "chest" | "upperChest" | "neck" | "head"
    ) {
        return true;
    }
    let Some(part) = name
        .strip_prefix("left")
        .or_else(|| name.strip_prefix("right"))
    else {
        return false;
    };
    if matches!(
        part,
        "Shoulder" | "UpperArm" | "LowerArm" | "Hand" | "UpperLeg" | "LowerLeg" | "Foot" | "Toes"
    ) {
        return true;
    }
    if let Some(joint) = part.strip_prefix("Thumb") {
        return matches!(joint, "Metacarpal" | "Proximal" | "Intermediate" | "Distal");
    }
    ["Index", "Middle", "Ring", "Little"].into_iter().any(|f| {
        part.strip_prefix(f)
            .is_some_and(|joint| matches!(joint, "Proximal" | "Intermediate" | "Distal"))
    })
}
impl Pose {
    pub fn decode(bytes: &[u8], expected: u64) -> Result<Self, String> {
        let mut pose: Self =
            serde_json::from_slice(bytes).map_err(|e| format!("OpenANI-1: неверный кадр ({e})"))?;
        if pose.kind != "pose" || pose.time_ms != expected || pose.rotations.len() > 55 {
            return Err("OpenANI-1: неверный тип, время или число костей кадра".into());
        }
        for (name, q) in &mut pose.rotations {
            let norm = q.iter().map(|x| x * x).sum::<f32>().sqrt();
            if !supported(name) || !(0.99..=1.01).contains(&norm) {
                return Err("OpenANI-1: неизвестная кость или неединичный кватернион".into());
            }
            for x in q {
                *x /= norm;
            }
        }
        if pose.face.len() > 64 {
            return Err("OpenANI-1: слишком много мимических каналов".into());
        }
        for w in pose.face.values_mut() {
            if !w.is_finite() {
                return Err("OpenANI-1: некорректный вес мимики".into());
            }
            *w = w.clamp(0., 1.);
        }
        Ok(pose)
    }
}

#[cfg(all(feature = "desktop", not(target_os = "android")))]
pub(crate) mod producer {
    use super::{Pose, Settings};
    use crate::{Companion, Target};
    use serde_json::{json, Value};
    use std::path::PathBuf;
    use std::process::Stdio;
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
    use tokio::process::{ChildStdin, ChildStdout, Command};
    use tokio::sync::{mpsc, oneshot, watch};
    use tokio::time::timeout;

    pub enum CommandMsg {
        Speech { start_ms: u64, wav_path: PathBuf },
        ClearSpeech,
        Gesture { name: String, start_ms: u64, duration_sec: f32 },
    }

    pub fn context(s: &Companion, held: Option<Target>) -> Value {
        let target = held
            .or(s.contact.as_ref().map(|c| c.target))
            .map(|t| match t {
                Target::Head => "head",
                Target::Torso => "torso",
                Target::Breast { left: true } => "left-chest",
                Target::Breast { left: false } => "right-chest",
                Target::Backside => "backside",
                Target::LeftHand => "left-hand",
                Target::RightHand => "right-hand",
                Target::LeftFoot => "left-foot",
                Target::RightFoot => "right-foot",
                Target::Hem(_) => "hem",
                Target::Stocking { .. } => "stocking",
            });
        json!({"pose":s.pose,"activity":format!("{:?}",s.activity()),"reaction":format!("{:?}",s.reaction()),"contact":target})
    }
    #[derive(Clone)]
    pub enum Status {
        Starting,
        Ready {
            start: Instant,
            latest: Option<(Instant, Arc<Pose>)>,
        },
        Finished(Result<(), String>),
    }
    pub struct Session {
        requested: watch::Sender<Option<(u64, Value)>>,
        commands: mpsc::UnboundedSender<CommandMsg>,
        cancel: Option<oneshot::Sender<()>>,
        shared: Arc<Mutex<Status>>,
        worker: Option<JoinHandle<()>>,
        last: Option<u64>,
    }
    impl Session {
        pub fn start(cfg: Settings, bones: Vec<String>) -> Result<Self, String> {
            Self::start_with_wake(cfg, bones, None)
        }
        pub fn start_with_wake(
            cfg: Settings,
            bones: Vec<String>,
            wake: Option<Arc<dyn Fn() + Send + Sync>>,
        ) -> Result<Self, String> {
            if cfg.program.trim().is_empty() {
                return Err("Укажите программу OpenANI-1 в настройках".into());
            }
            if bones.is_empty() {
                return Err("У модели нет сопоставленных humanoid-костей".into());
            }
            let (requested, rx) = watch::channel(None);
            let (commands, cmd_rx) = mpsc::unbounded_channel();
            let (cancel, stop) = oneshot::channel();
            let shared = Arc::new(Mutex::new(Status::Starting));
            let status = shared.clone();
            let worker = std::thread::Builder::new()
                .name("openani-motion".into())
                .spawn(move || {
                    let result = tokio::runtime::Builder::new_current_thread()
                        .enable_all()
                        .build()
                        .map_err(|e| e.to_string())
                        .and_then(|rt| {
                            rt.block_on(run(cfg, bones, rx, cmd_rx, stop, &status, wake.as_deref()))
                        });
                    *status.lock().unwrap() = Status::Finished(result);
                    if let Some(w) = wake {
                        w();
                    }
                })
                .map_err(|e| format!("Не удалось создать поток OpenANI-1: {e}"))?;
            Ok(Self {
                requested,
                commands,
                cancel: Some(cancel),
                shared,
                worker: Some(worker),
                last: None,
            })
        }
        pub fn send_speech(&self, start_ms: u64, wav_path: PathBuf) {
            let _ = self.commands.send(CommandMsg::Speech { start_ms, wav_path });
        }
        pub fn clear_speech(&self) {
            let _ = self.commands.send(CommandMsg::ClearSpeech);
        }
        pub fn send_gesture(&self, name: String, start_ms: u64, duration_sec: f32) {
            let _ = self.commands.send(CommandMsg::Gesture {
                name,
                start_ms,
                duration_sec,
            });
        }
        pub fn status(&self) -> Status {
            self.shared.lock().unwrap().clone()
        }
        pub fn stopping(&self) -> bool {
            self.cancel.is_none()
        }
        pub fn sample(&mut self, time: u64, state: Value) {
            if self.cancel.is_some() && self.last.is_none_or(|t| t < time) {
                self.last = Some(time);
                self.requested.send_replace(Some((time, state)));
            }
        }
        pub fn stop(&mut self) {
            if let Some(tx) = self.cancel.take() {
                let _ = tx.send(());
            }
        }
        pub fn finish(&mut self) {
            self.stop();
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
    }
    impl Drop for Session {
        fn drop(&mut self) {
            self.stop();
        }
    }

    struct Stream {
        input: ChildStdin,
        output: BufReader<ChildStdout>,
    }
    impl Stream {
        async fn send(&mut self, msg: Value) -> Result<(), String> {
            let mut data = serde_json::to_vec(&msg).map_err(|e| e.to_string())?;
            data.push(b'\n');
            self.input
                .write_all(&data)
                .await
                .map_err(|e| format!("OpenANI-1 stdin: {e}"))
        }
        async fn line(&mut self) -> Result<Vec<u8>, String> {
            const LIMIT: u64 = 16 * 1024;
            let mut line = Vec::new();
            (&mut self.output)
                .take(LIMIT + 1)
                .read_until(b'\n', &mut line)
                .await
                .map_err(|e| format!("OpenANI-1 stdout: {e}"))?;
            if line.len() as u64 > LIMIT || line.last() != Some(&b'\n') {
                return Err("OpenANI-1: конец потока или строка длиннее 16 КиБ".into());
            }
            Ok(line)
        }
        async fn exchange(&mut self, msg: Value, limit: Duration) -> Result<Vec<u8>, String> {
            timeout(limit, async {
                self.send(msg).await?;
                self.line().await
            })
            .await
            .map_err(|_| "Истекло время ответа OpenANI-1".to_string())?
        }
        async fn read_frames(
            &mut self,
            bones: Vec<String>,
            mut rx: watch::Receiver<Option<(u64, Value)>>,
            mut cmd_rx: mpsc::UnboundedReceiver<CommandMsg>,
            status: &Mutex<Status>,
            wake: Option<&(dyn Fn() + Send + Sync)>,
        ) -> Result<(), String> {
            let reply = self
                .exchange(
                    json!({"type":"init","version":1,"bones":bones}),
                    Duration::from_secs(60),
                )
                .await?;
            let ready: Value = serde_json::from_slice(&reply)
                .map_err(|_| "OpenANI-1: неверный JSON приветствия")?;
            if ready["type"] != "ready" || ready["version"] != 1 {
                return Err("OpenANI-1: ожидалось ready версии 1".into());
            }
            let speech_audio = ready["speech_audio"].as_bool() == Some(true);
            let known_gestures: Vec<String> = ready["gestures"]
                .as_array()
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(String::from))
                        .collect()
                })
                .unwrap_or_default();
            let start = Instant::now();
            *status.lock().unwrap() = Status::Ready {
                start,
                latest: None,
            };
            if let Some(w) = wake {
                w();
            }
            while rx.changed().await.is_ok() {
                while let Ok(msg) = cmd_rx.try_recv() {
                    let wire = match msg {
                        CommandMsg::Speech { start_ms, wav_path } => {
                            if !speech_audio {
                                let _ = std::fs::remove_file(wav_path);
                                continue;
                            }
                            json!({"type":"speech","start_ms":start_ms,"wav_path":wav_path})
                        }
                        CommandMsg::ClearSpeech => {
                            if !speech_audio {
                                continue;
                            }
                            json!({"type":"speech_clear"})
                        }
                        CommandMsg::Gesture {
                            name,
                            start_ms,
                            duration_sec,
                        } => {
                            if !known_gestures.is_empty()
                                && !known_gestures.iter().any(|g| g == &name)
                            {
                                continue;
                            }
                            json!({
                                "type": "gesture",
                                "name": name,
                                "start_ms": start_ms,
                                "duration_sec": duration_sec,
                            })
                        }
                    };
                    self.send(wire).await?;
                }
                let request = rx.borrow_and_update().clone();
                if let Some((time, mut state)) = request {
                    if ready["garment_profile"].as_bool() != Some(true) {
                        if let Some(fields) = state.as_object_mut() {
                            fields.remove("garment");
                            fields.remove("standing_arms");
                        }
                    }
                    let req_started = Instant::now();
                    let line = self
                        .exchange(
                            json!({"type":"sample","time_ms":time,"state":state}),
                            Duration::from_secs(15),
                        )
                        .await?;
                    let frame = Arc::new(Pose::decode(&line, time)?);
                    let had_latest = matches!(
                        &*status.lock().unwrap(),
                        Status::Ready { latest: Some(_), .. }
                    );
                    *status.lock().unwrap() = Status::Ready {
                        start,
                        latest: Some((Instant::now(), frame)),
                    };
                    // Wake immediately on the very first frame or after a slow catch-up; during normal
                    // sub-millisecond reads let the UI's steady 16 ms pacing drive the next frame
                    // instead of spinning a repaint busy-loop.
                    if !had_latest || req_started.elapsed() >= Duration::from_millis(12) {
                        if let Some(w) = wake {
                            w();
                        }
                    }
                }
            }
            Ok(())
        }
    }
    async fn run(
        cfg: Settings,
        bones: Vec<String>,
        rx: watch::Receiver<Option<(u64, Value)>>,
        cmd_rx: mpsc::UnboundedReceiver<CommandMsg>,
        mut stop: oneshot::Receiver<()>,
        status: &Mutex<Status>,
        wake: Option<&(dyn Fn() + Send + Sync)>,
    ) -> Result<(), String> {
        let mut cmd = Command::new(cfg.program);
        cmd.args(cfg.args)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        for key in [
            "PATH",
            "SystemRoot",
            "WINDIR",
            "TEMP",
            "TMP",
            "TMPDIR",
            "HOME",
            "USERPROFILE",
            "LOCALAPPDATA",
            "APPDATA",
            "LANG",
            "LC_ALL",
            "LD_LIBRARY_PATH",
            "DYLD_LIBRARY_PATH",
            "CUDA_VISIBLE_DEVICES",
            "ROCR_VISIBLE_DEVICES",
            "HIP_VISIBLE_DEVICES",
            "VIRTUAL_ENV",
            "OPENANI_HF_REPO",
            "HF_TOKEN",
            "HF_ENDPOINT",
        ] {
            if let Some(value) = std::env::var_os(key) {
                cmd.env(key, value);
            }
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Не удалось запустить OpenANI-1: {e}"))?;
        let mut peer = Stream {
            input: child.stdin.take().unwrap(),
            output: BufReader::new(child.stdout.take().unwrap()),
        };
        let result = tokio::select! {biased;_=&mut stop=>Ok(()),result=peer.read_frames(bones,rx,cmd_rx,status,wake)=>result};
        let _ = timeout(
            Duration::from_millis(100),
            peer.send(json!({"type":"stop"})),
        )
        .await;
        drop(peer);
        if !matches!(
            timeout(Duration::from_millis(350), child.wait()).await,
            Ok(Ok(_))
        ) {
            let _ = child.start_kill();
            child
                .wait()
                .await
                .map_err(|e| format!("Не удалось завершить OpenANI-1: {e}"))?;
        }
        result
    }
}
