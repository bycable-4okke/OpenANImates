use openanimates::{resolve_outfit, Action, Companion, HairColor, Outfit, Pose, Target, Zone};
use std::io::{self, BufRead, Write};
use std::process::ExitCode;

const HELP: &str = "outfits | wear ID | color blond|dark-green|acid-green|purple|pink
pose front|back | lift left|center|right | stop-lift | dance | stop-dance
press head|left-hand|right-hand|left-foot|right-foot | move SIGNED_DX | release | click TARGET
advance MILLISECONDS | damage | reset-stockings | model ID | harness ID
hammer on|off | knock | step-back | stop | say PHRASE | events | status | help | quit";

fn target(s: &str) -> Result<Target, &'static str> {
    match s {
        "head" => Ok(Target::Head),
        "backside" => Ok(Target::Backside),
        "left-hand" => Ok(Target::LeftHand),
        "right-hand" => Ok(Target::RightHand),
        "left-foot" => Ok(Target::LeftFoot),
        "right-foot" => Ok(Target::RightFoot),
        _ => Err("unknown target"),
    }
}

fn status(s: &Companion) -> String {
    format!("t={} outfit={} hair={} color={:?} pose={:?} activity={:?} reaction={:?} damaged={} model={} harness={}",
        s.now(), s.outfit_id(), if s.legacy{format!("{:?}",s.style)}else{s.hairstyle.clone()}, s.color, s.pose, s.activity(), s.reaction(), s.stockings_damaged(), s.model, s.harness)
}

fn command(s: &mut Companion, line: &str) -> Result<String, &'static str> {
    let args: Vec<_> = line.split_whitespace().collect();
    match args.as_slice() {
        ["help"] => return Ok(HELP.into()),
        ["outfits"] => {
            return Ok(s
                .wardrobe
                .outfits
                .iter()
                .map(|o| format!("{} · {}", o.id, o.name))
                .collect::<Vec<_>>()
                .join("\n"))
        }
        ["status"] => (),
        ["events"] => return Ok(s.context()),
        ["say", ..] => s.act(
            s.action_for(line.split_once(char::is_whitespace).map_or("", |(_, v)| v))?
                .ok_or("unknown companion action")?,
        )?,
        ["hammer", "on"] => s.act(Action::Hammer(true))?,
        ["hammer", "off"] => s.act(Action::Hammer(false))?,
        ["knock"] => s.act(Action::Knock)?,
        ["step-back"] => s.act(Action::StepBack(true))?,
        ["stop"] => s.act(Action::Stop)?,
        ["wear", id @ ..] if !id.is_empty() => {
            s.wear(s.select(&id.join(" ")).ok_or("unknown outfit")?)
        }
        ["color", color] => {
            s.act(Action::Color(match *color {
                "default" => HairColor::Default,
                "blond" => HairColor::Blond,
                "dark-green" => HairColor::DarkGreen,
                "acid-green" => HairColor::AcidGreen,
                "purple" => HairColor::Purple,
                "pink" => HairColor::Pink,
                _ => return Err("unknown hair color"),
            }))?;
        }
        ["pose", p] => {
            s.act(Action::Pose(match *p {
                "front" => Pose::Front,
                "back" => Pose::Back,
                _ => return Err("unknown pose"),
            }))?;
        }
        ["lift", zone] => s.lift(match *zone {
            "left" => Zone::Left,
            "center" => Zone::Center,
            "right" => Zone::Right,
            _ => return Err("unknown lift zone"),
        })?,
        ["stop-lift"] => s.stop_lift()?,
        ["dance"] => s.dance()?,
        ["stop-dance"] => s.stop_dance()?,
        ["press", part] => s.press(target(part)?)?,
        ["release"] => s.release()?,
        ["click", part] => {
            s.press(target(part)?)?;
            s.release()?;
        }
        ["move", dx] => s.move_by(
            dx.parse()
                .map_err(|_| "expected a signed 32-bit displacement")?,
        )?,
        ["advance", ms] => s.advance(
            ms.parse()
                .map_err(|_| "expected milliseconds as an unsigned integer")?,
        ),
        ["damage"] => s.damage_stockings()?,
        ["reset-stockings"] => s.act(Action::Repair)?,
        ["model", name] => s.model = (*name).into(),
        ["harness", name] => s.harness = (*name).into(),
        _ => return Err("unknown command or wrong arguments (use help)"),
    }
    Ok(status(s))
}

#[cfg(feature = "chat")]
fn chat_command(
    chat: &mut openanimates::chat::Chat,
    state: &mut Companion,
    profile:&openanimates::profile::Profile,
    line: &str,
) -> Option<Result<String, String>> {
    let (verb, rest) = line
        .split_once(char::is_whitespace)
        .map_or((line, ""), |(v, r)| (v, r.trim()));
    Some(match verb {
        "help" => Ok(format!(
            "{HELP}\navatar load PATH | avatar reset | avatar status\nprovider ID | dsh-route registered|gpt | dsh-route compatible BASE_URL | endpoint URL | executable PATH | ask TEXT | wait | poll | cancel"
        )),
        "endpoint" if !rest.is_empty() => {
            chat.endpoint = rest.into();
            Ok("ok".into())
        }
        "executable" if !rest.is_empty() => {
            chat.executable = rest.into();
            Ok("ok".into())
        }
        "provider" if !rest.is_empty() => {
            chat.dsh.provider = rest.into();
            chat.dsh.route = openanimates::dsh::Route::Registered;
            Ok("ok".into())
        }
        "dsh-route" => {
            use openanimates::dsh::Route;
            let mut cfg = chat.dsh.clone();
            match rest.split_whitespace().collect::<Vec<_>>().as_slice() {
                ["registered"] => cfg.route = Route::Registered,
                ["gpt"] => cfg.route = Route::Gpt,
                ["compatible", url] => {
                    cfg.route = Route::Compatible;
                    cfg.base_url = (*url).into();
                }
                _ => return Some(Err("dsh-route registered|gpt | dsh-route compatible BASE_URL".into())),
            }
            cfg.validate_route().map(|()| {
                chat.dsh = cfg;
                format!("DSH: {}",chat.dsh.provider_id())
            })
        }
        "ask" => chat
            .handle_phrase(state, rest)
            .map(|pending| if pending { "pending" } else { "ok" }.into()),
        "wait" | "poll" if rest.is_empty() => loop {
            chat.pump_profile_avatar(state,profile);
            if let Some(result)=chat.poll(){break result;}
            if !chat.busy(){break if verb=="wait"{Err("Нет активного запроса".into())}else{Ok("idle".into())};}
            if verb=="poll"{break Ok("pending".into());}
            std::thread::sleep(std::time::Duration::from_millis(4));
        },
        "cancel" if rest.is_empty() => Ok(if chat.cancel() { "cancelled" } else { "idle" }.into()),
        _ => return None,
    })
}
#[cfg(feature = "chat")]
fn avatar_command(
    profile: &mut openanimates::profile::Profile,
    path: Option<&std::path::Path>,
    state: &mut Companion,
    chat: &openanimates::chat::Chat,
    args: &str,
) -> Result<String, String> {
    if args == "status" {
        return Ok(profile.avatar_status(state).to_string());
    }
    let manifest = match args {
        "reset" => None,
        text => Some(std::path::Path::new(
            text.strip_prefix("load ")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or("avatar load PATH | avatar reset | avatar status")?,
        )),
    };
    let (mut next, body) = profile.stage_avatar(state, manifest)?;
    if let Some(p) = next.selected_asset(&body) {
        openanimates::avatar::validate_model(p)?;
    }
    next.capture(&body, chat);
    if let Some(path) = path {
        next.save(path)?;
    }
    *profile = next;
    *state = body;
    Ok(profile.avatar_status(state).to_string())
}

fn run() -> io::Result<ExitCode> {
    #[cfg(all(feature = "chat", not(target_os = "android")))]
    openanimates::memory::mcp::mark_cli();
    let args: Vec<_> = std::env::args().skip(1).collect();
    let mut out = io::stdout().lock();
    #[cfg(all(feature = "desktop", not(target_os = "android")))]
    if args.first().is_some_and(|s| s == "probe-openani") {
        let value = openanimates::ui::probe_openani(&args[1..]).map_err(io::Error::other)?;
        writeln!(out, "{value}")?;
        return Ok(ExitCode::SUCCESS);
    }
    #[cfg(all(feature = "chat", not(target_os = "android")))]
    if args.first().is_some_and(|s| s == "dsh-account") {
        let (path,no_open) = match args.as_slice() {
            [_,path] => (path,false),
            [_,path,option] if option=="--no-open" => (path,true),
            _=>return Err(io::Error::other("dsh-account PROFILE [--no-open]")),
        };
        let p = openanimates::profile::Profile::load(path.as_ref()).map_err(io::Error::other)?;
        let (tx,rx)=tokio::sync::oneshot::channel();
        std::thread::Builder::new().name("dsh-account-stdin".into()).spawn(move||{
            for line in io::stdin().lock().lines(){
                if line.map_or(true,|line| line.trim()=="stop"){break;}
            }
            let _=tx.send(());
        })?;
        let rt=tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        rt.block_on(async{
            #[cfg(unix)]
            let mut term=tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
                .map_err(|_|"Не удалось настроить остановку панели")?;
            let stop=async{
                #[cfg(unix)]
                tokio::select!{_=rx=>{},_=tokio::signal::ctrl_c()=>{},_=term.recv()=>{}}
                #[cfg(not(unix))]
                tokio::select!{_=rx=>{},_=tokio::signal::ctrl_c()=>{}}
            };
            openanimates::dsh::account::serve(&p.dsh,no_open,|origin|{
                let _=writeln!(out,"{}",serde_json::json!({"status":"ready","origin":origin}));
                let _=out.flush();
            },stop).await
        }).map_err(io::Error::other)?;
        return Ok(ExitCode::SUCCESS);
    }
    #[cfg(all(feature = "chat", not(target_os = "android")))]
    if args.first().is_some_and(|s| s == "probe-dsh") {
        let [_, path] = args.as_slice() else {
            return Err(io::Error::other("probe-dsh PROFILE"));
        };
        let p = openanimates::profile::Profile::load(path.as_ref()).map_err(io::Error::other)?;
        let mut s = Companion::default();
        p.apply(&mut s, &mut Default::default());
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let data = rt
            .block_on(openanimates::dsh::probe(&p.dsh, &s.model))
            .map_err(io::Error::other)?;
        writeln!(out, "{data}")?;
        return Ok(ExitCode::SUCCESS);
    }
    #[cfg(all(feature = "chat", not(target_os = "android")))]
    if args.as_slice()==["avatar-mcp"]{
        return openanimates::memory::mcp::avatar_stdio().map(|()|ExitCode::SUCCESS).map_err(io::Error::other);
    }
    #[cfg(all(feature = "chat", not(target_os = "android")))]
    if args.as_slice() == ["memory-mcp"] {
        return openanimates::memory::mcp::stdio()
            .map(|()| ExitCode::SUCCESS)
            .map_err(io::Error::other);
    }
    #[cfg(feature = "chat")]
    if args.first().is_some_and(|s| s == "memory") {
        let value = openanimates::memory::cli(&args[1..]);
        return match value {
            Ok(v) => {
                writeln!(out, "{v}")?;
                Ok(ExitCode::SUCCESS)
            }
            Err(e) => {
                eprintln!("{e}");
                Ok(ExitCode::FAILURE)
            }
        };
    }
    #[cfg(feature = "duplex")]
    if args.first().is_some_and(|s| s == "probe-duplex") {
        return match openanimates::duplex::probe(&args[1..]) {
            Ok(report) => {
                writeln!(out, "{report}")?;
                Ok(ExitCode::SUCCESS)
            }
            Err(e) => {
                eprintln!("{e}");
                Ok(ExitCode::FAILURE)
            }
        };
    }
    #[cfg(feature = "chat")]
    if args.first().is_some_and(|v| v == "probe-turn") {
        return match openanimates::turn::probe(&args[1..]) {
            Ok(v) => {
                writeln!(out, "{v}")?;
                Ok(ExitCode::SUCCESS)
            }
            Err(e) => {
                eprintln!("{e}");
                Ok(ExitCode::FAILURE)
            }
        };
    }
    #[cfg(feature = "ui")]
    if args.first().is_some_and(|v| {
        matches!(
            v.as_str(),
            "inspect-dance" | "bench-frame" | "inspect-input-mask" | "inspect-speech"
        )
    }) {
        let result = if args[0] == "bench-frame" {
            openanimates::ui::bench_frame(&args[1..])
        } else if args[0] == "inspect-input-mask" {
            openanimates::ui::inspect_input_mask(&args[1..])
        } else if args[0] == "inspect-speech" {
            openanimates::ui::inspect_speech(&args[1..])
        } else {
            openanimates::ui::inspect_dance(&args[1..])
        };
        return match result {
            Ok(v) => {
                writeln!(out, "{v}")?;
                Ok(ExitCode::SUCCESS)
            }
            Err(e) => {
                eprintln!("{e}");
                Ok(ExitCode::FAILURE)
            }
        };
    }
    if args.first().is_some_and(|s| s == "convert-model") {
        let rest = &args[1..];
        if rest.is_empty() || rest.iter().any(|a| a == "-h" || a == "--help") {
            writeln!(out, "convert-model INPUT -o OUTPUT_DIR [--name NAME] [--shader-preset soft-rim|crisp-cel] [--config CONFIG] [--inspect] [--draft]")?;
            return Ok(ExitCode::SUCCESS);
        }
        let script = std::env::var_os("OPENANIMATES_CONVERTER")
            .map(std::path::PathBuf::from)
            .filter(|p| p.is_file())
            .or_else(|| {
                let direct = std::path::PathBuf::from("tools/convert_to_openani.py");
                direct.is_file().then_some(direct)
            })
            .or_else(|| {
                std::env::current_exe().ok().and_then(|exe| {
                    exe.ancestors()
                        .take(5)
                        .map(|d| d.join("tools/convert_to_openani.py"))
                        .find(|p| p.is_file())
                })
            });
        let Some(script) = script else {
            eprintln!("Не найден скрипт tools/convert_to_openani.py (задайте OPENANIMATES_CONVERTER)");
            return Ok(ExitCode::FAILURE);
        };
        let has_config = rest.iter().any(|a| a == "--config" || a.starts_with("--config="));
        let sibling_config = if !has_config {
            rest.iter().find(|a| !a.starts_with('-')).and_then(|input_arg| {
                let input = std::path::Path::new(input_arg);
                let stem = input.file_stem()?.to_string_lossy();
                let dir = input.parent()?;
                [
                    dir.join(format!("{stem}.openani.json")),
                    dir.join(format!("{stem}.openani.toml")),
                    dir.join("openani.config.json"),
                    dir.join("openani.config.toml"),
                ]
                .into_iter()
                .find(|p| p.is_file())
            })
        } else {
            None
        };
        let mut cmd = std::process::Command::new("blender");
        cmd.args(["--background", "--factory-startup", "-noaudio", "--disable-autoexec", "--python"])
            .arg(&script)
            .arg("--")
            .args(rest);
        if let Some(cfg_path) = &sibling_config {
            cmd.arg("--config").arg(cfg_path);
        }
        let status = cmd.status();
        return match status {
            Ok(s) if s.success() => Ok(ExitCode::SUCCESS),
            Ok(s) => {
                eprintln!("Конвертер завершился с кодом {:?}", s.code());
                Ok(ExitCode::FAILURE)
            }
            Err(e) => {
                eprintln!("Не удалось запустить blender: {e}");
                Ok(ExitCode::FAILURE)
            }
        };
    }
    #[cfg(feature = "ui")]
    if args
        .first()
        .is_some_and(|s| s == "inspect-model" || s == "inspect-profile")
    {
        return match openanimates::ui::inspect_model(&args[1..], args[0] == "inspect-profile") {
            Ok(v) => {
                writeln!(out, "{v}")?;
                Ok(ExitCode::SUCCESS)
            }
            Err(e) => {
                eprintln!("{e}");
                Ok(ExitCode::FAILURE)
            }
        };
    }
    #[cfg(feature = "chat")]
    if matches!(
        args.first().map(String::as_str),
        Some("transcribe" | "synthesize")
    ) {
        use openanimates::voice::{read_wav, Settings};
        let settings = Settings::default();
        let result = match args.as_slice() {
            [cmd, path] if cmd == "transcribe" => read_wav(path.as_ref())
                .and_then(|bytes| settings.transcribe(bytes))
                .and_then(|j| j.wait()),
            [cmd, path, ..] if cmd == "synthesize" && std::path::Path::new(path).exists() => {
                Err("Выходной файл уже существует".into())
            }
            [cmd, path, words @ ..] if cmd == "synthesize" && !words.is_empty() => settings
                .synthesize(&words.join(" "))
                .and_then(|j| j.wait())
                .and_then(|bytes| {
                    let mut file = std::fs::OpenOptions::new()
                        .create_new(true)
                        .write(true)
                        .open(path)
                        .map_err(|e| e.to_string())?;
                    if let Err(e) = file.write_all(&bytes).and_then(|_| file.sync_all()) {
                        drop(file);
                        let _ = std::fs::remove_file(path);
                        return Err(e.to_string());
                    }
                    Ok(path.clone())
                }),
            _ => Err("transcribe INPUT.wav | synthesize NEW_OUTPUT.wav TEXT".into()),
        };
        return match result {
            Ok(value) => {
                writeln!(out, "{value}")?;
                Ok(ExitCode::SUCCESS)
            }
            Err(e) => {
                eprintln!("{e}");
                Ok(ExitCode::FAILURE)
            }
        };
    }
    if args.first().map(String::as_str) == Some("resolve-outfit") {
        #[cfg(feature = "chat")]
        if args.get(1).is_some_and(|v| v == "--profile") {
            let path = args
                .get(2)
                .ok_or_else(|| io::Error::other("Нужен путь к профилю"))?;
            let profile =
                openanimates::profile::Profile::load(path.as_ref()).map_err(io::Error::other)?;
            let mut s = Companion::default();
            profile.apply(&mut s, &mut Default::default());
            writeln!(
                out,
                "{}",
                s.outfit_phrase(&args[3..].join(" "))
                    .ok()
                    .flatten()
                    .and_then(|o| s.entry(o))
                    .map_or("none", |e| e.id.as_str())
            )?;
            return Ok(ExitCode::SUCCESS);
        }
        writeln!(
            out,
            "{}",
            resolve_outfit(&args[1..].join(" ")).map_or("none", Outfit::id)
        )?;
        return Ok(ExitCode::SUCCESS);
    }
    #[cfg(feature = "chat")]
    if let [cmd, flag, path] = args.as_slice() {
        if cmd == "outfits" && flag == "--profile" {
            let p =
                openanimates::profile::Profile::load(path.as_ref()).map_err(io::Error::other)?;
            let mut s = Companion::default();
            p.apply(&mut s, &mut Default::default());
            writeln!(
                out,
                "{}",
                serde_json::json!({"name":s.wardrobe.name,"outfits":s.wardrobe.outfits,"selected":s.outfit_id(),"hairstyle":s.hairstyle})
            )?;
            return Ok(ExitCode::SUCCESS);
        }
    }
    if args == ["--help"] || args == ["-h"] {
        writeln!(out, "openanimates [--preset ani]\nresolve-outfit [--profile FILE] PHRASE\noutfits --profile FILE\n\n{}", HELP)?;
        #[cfg(feature = "duplex")]
        writeln!(
            out,
            "probe-duplex FAR.wav MIC.wav [--segments-dir NEW_DIR] [--trace]"
        )?;
        #[cfg(feature = "chat")]
        writeln!(
            out,
            "--profile PATH | transcribe INPUT.wav | synthesize NEW_OUTPUT.wav TEXT | probe-turn PROFILE --text TEXT | --wav FILE"
        )?;
        #[cfg(all(feature = "chat", not(target_os = "android")))]
        writeln!(out, "probe-dsh PROFILE\ndsh-account PROFILE [--no-open]")?;
        #[cfg(feature = "ui")]
        writeln!(
            out,
            "inspect-model MODEL [--clip INDEX] [--time-ms MS] [--hold LIMB X Y Z]\ninspect-profile PROFILE [--outfit ID]\ninspect-dance CATALOG [ID [SECONDS [MODEL]]]\ninspect-speech MODEL|mannequin WAV [--time-ms 0,120,340]\ninspect-input-mask MODEL|mannequin [--dpi N] [--pose front|back] [--drag]\nbench-frame FILE [--mode rest|hold|release|animated|all] [--frames N] [--warmup N]\nconvert-model INPUT -o OUTPUT_DIR [--name NAME] [--config CONFIG]"
        )?;
        #[cfg(all(feature = "desktop", not(target_os = "android")))]
        writeln!(out,"probe-openani MODEL --profile AGENT.json --times-ms 0,250,500 [--hold left-hand X Y Z] [--dance] [--baseline]")?;
        return Ok(ExitCode::SUCCESS);
    }
    #[cfg(feature = "chat")]
    let profile_path = match args.as_slice() {
        [k, p] if k == "--profile" => Some(std::path::PathBuf::from(p)),
        [] => std::env::var_os("OPENANIMATES_PROFILE").map(std::path::PathBuf::from),
        _ => None,
    };
    #[cfg(feature = "chat")]
    let bad_args = !args.is_empty() && args != ["--preset", "ani"] && profile_path.is_none();
    #[cfg(not(feature = "chat"))]
    let bad_args = !args.is_empty() && args != ["--preset", "ani"];
    if bad_args {
        eprintln!("unknown arguments (use --help)");
        return Ok(ExitCode::FAILURE);
    }
    let mut state = Companion::default();
    if args != ["--preset", "ani"] {
        state.install_wardrobe(openanimates::wardrobe::Wardrobe::preset(false), false);
    }
    #[cfg(feature = "chat")]
    let mut chat = openanimates::chat::Chat::default();
    #[cfg(feature = "chat")]
    {
        chat.channel = openanimates::memory::Channel::Cli;
    }
    #[cfg(feature = "chat")]
    let mut profile = {
        let portable = std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("openanimates-profile.json")));
        let mut p = openanimates::profile::Profile::layers(
            portable.as_deref(),
            profile_path.as_deref(),
            None,
        )
        .map_err(io::Error::other)?;
        if let Some(path) = profile_path.as_ref() {
            chat.dsh_directory = Some(openanimates::dsh::session_root(path).join("cli"));
        }
        p.apply(&mut state, &mut chat);
        if p.avatar_package.is_some() && p.avatar_error.is_none() {
            if let Some(e) = p
                .selected_asset(&state)
                .and_then(|f| openanimates::avatar::validate_model(f).err())
            {
                p.fallback_avatar(&mut state, e);
            }
        }
        if let Some(e) = &p.avatar_error {
            eprintln!("{e}");
        }
        if args == ["--preset", "ani"] {
            state.install_wardrobe(openanimates::wardrobe::Wardrobe::preset(true), true);
        }
        p
    };
    let mut failed = false;
    #[cfg(feature="chat")]
    let input = {
        let (tx,rx)=std::sync::mpsc::sync_channel(1);
        std::thread::Builder::new().name("companion-cli-input".into()).spawn(move||{
            for line in io::stdin().lock().lines(){if tx.send(line).is_err(){break;}}
        })?;
        rx
    };
    #[cfg(not(feature="chat"))]
    let mut input=io::stdin().lock().lines();
    loop {
        #[cfg(feature="chat")]
        let line=if chat.busy(){
            chat.pump_profile_avatar(&mut state,&profile);
            match input.recv_timeout(std::time::Duration::from_millis(15)){
                Ok(v)=>v,Err(std::sync::mpsc::RecvTimeoutError::Timeout)=>continue,Err(_)=>break,
            }
        }else{let Ok(v)=input.recv() else{break};v};
        #[cfg(not(feature="chat"))]
        let Some(line)=input.next() else{break;};
        let line = line?;
        let line = line.trim();
        if line == "quit" {
            break;
        }
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        #[cfg(feature = "chat")]
        let result = if let Some(args) = line.strip_prefix("avatar ") {
            avatar_command(
                &mut profile,
                profile_path.as_deref(),
                &mut state,
                &chat,
                args.trim(),
            )
        } else {
            let before = profile.avatar_package.is_some().then(|| state.clone());
            chat_command(&mut chat, &mut state, &profile,line)
                .unwrap_or_else(|| command(&mut state, line).map_err(String::from))
                .and_then(|out| {
                    if let Some(old) = before {
                        let path = profile.selected_asset(&state);
                        if path != profile.selected_asset(&old) {
                            if let Some(e) =
                                path.and_then(|p| openanimates::avatar::validate_model(p).err())
                            {
                                if chat.depends_on_outfit() {
                                    chat.cancel();
                                }
                                state = old;
                                return Err(e);
                            }
                        }
                    }
                    Ok(out)
                })
        }
        .and_then(|out| {
            chat.notify_events(&state)?;
            Ok(out)
        });
        #[cfg(not(feature = "chat"))]
        let result = command(&mut state, line);
        match result {
            Ok(output) => {
                writeln!(out, "{output}")?;
                out.flush()?;
            }
            Err(error) => {
                eprintln!("{error}");
                failed = true;
            }
        }
    }
    #[cfg(feature = "chat")]
    if let Some(path) = profile_path {
        profile.capture(&state, &chat);
        profile.save(&path).map_err(io::Error::other)?;
    }
    Ok(if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
