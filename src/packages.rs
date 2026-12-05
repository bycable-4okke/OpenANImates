use serde_json::{json, Value};
use std::path::Path;

fn scan(path: &Path) -> Result<Value, String> {
    let studio = openanimates::package_bundle::open(path)?;
    let mut clips = vec![];
    let mut audio = vec![];
    for o in studio.objects() {
        let mut info = json!({"name":o.name(),"path_id":o.path_id(),"container":o.container(),"object_bytes":o.byte_size()});
        match o.class_id() {
            74 => {
                match o.read_animation_clip(Default::default()) {
                    Ok(c) => {
                        let stop =
                            c.muscle_clip
                                .as_ref()
                                .map(|m| m.stop_time - m.start_time)
                                .or_else(|| {
                                    c.rotation_curves
                                        .iter()
                                        .filter_map(|c| c.curve.keyframes.last().map(|k| k.time))
                                        .chain(c.position_curves.iter().filter_map(|c| {
                                            c.curve.keyframes.last().map(|k| k.time)
                                        }))
                                        .chain(c.float_curves.iter().filter_map(|c| {
                                            c.curve.keyframes.last().map(|k| k.time)
                                        }))
                                        .reduce(f32::max)
                                });
                        info["name"] = c.name.into();
                        info["duration"] = json!(stop);
                        info["sample_rate"] = json!(c.sample_rate);
                    }
                    Err(e) => {
                        info["decode_error"] = e.to_string().into();
                        if let Ok(bytes) = o.read_type_tree_json(false, 32 * 1024 * 1024) {
                            if let Ok(v) = serde_json::from_slice::<Value>(&bytes) {
                                info["duration"] = v
                                    .pointer("/m_MuscleClip/m_StopTime")
                                    .cloned()
                                    .unwrap_or(Value::Null);
                                info["sample_rate"] = v["m_SampleRate"].clone();
                            }
                        }
                    }
                }
                clips.push(info);
            }
            83 => {
                match o.read_audio_clip(Default::default()) {
                    Ok(a) => {
                        info["name"] = a.name.into();
                        info["format"] = a.raw_extension.into();
                        info["payload_bytes"] = a.payload.len().into();
                    }
                    Err(e) => info["decode_error"] = e.to_string().into(),
                }
                if let Ok(bytes) = o.read_type_tree_json(false, 1024 * 1024) {
                    if let Ok(v) = serde_json::from_slice::<Value>(&bytes) {
                        info["duration"] = v["m_Length"].clone();
                        info["channels"] = v["m_Channels"].clone();
                    }
                }
                audio.push(info);
            }
            _ => {}
        }
    }
    Ok(
        json!({"package":path.file_name().and_then(|s|s.to_str()),"mode":"inventory","animations":clips,"audio":audio}),
    )
}
fn run() -> Result<(), String> {
    let path = std::env::args_os()
        .nth(1)
        .ok_or("openanimates-packages FILE_OR_DIRECTORY")?;
    let path = Path::new(&path);
    let mut files = if path.is_dir() {
        std::fs::read_dir(path)
            .map_err(|e| e.to_string())?
            .map(|e| e.map(|e| e.path()))
            .collect::<std::io::Result<Vec<_>>>()
            .map_err(|e| e.to_string())?
            .into_iter()
            .filter(|p| {
                p.extension().and_then(|s| s.to_str()).is_some_and(|s| {
                    matches!(s.to_ascii_lowercase().as_str(), "me" | "unity3d" | "bundle")
                })
            })
            .collect()
    } else {
        vec![path.to_owned()]
    };
    files.sort();
    let reports = files
        .iter()
        .map(|p| {
            scan(p).unwrap_or_else(
                |e| json!({"package":p.file_name().and_then(|s|s.to_str()),"error":e}),
            )
        })
        .collect::<Vec<_>>();
    println!(
        "{}",
        serde_json::to_string_pretty(&reports).map_err(|e| e.to_string())?
    );
    if reports.iter().any(|r| r.get("error").is_some()) {
        return Err("Часть пакетов не прочитана".into());
    }
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
