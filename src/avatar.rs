//! Appearance-only manifest; this type cannot deserialize agent/provider settings.
use crate::wardrobe::Wardrobe;
use serde::Deserialize;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    format: String,
    asset: Option<PathBuf>,
    wardrobe: Wardrobe,
}
#[derive(Clone, PartialEq)]
pub(crate) struct Package {
    pub asset: Option<PathBuf>,
    pub wardrobe: Arc<Wardrobe>,
}
fn read(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    if !path.is_file() {
        return Err("Нужен обычный файл аватара".into());
    }
    let file = std::fs::File::open(path).map_err(|e| format!("Пакет аватара: {e}"))?;
    if !file.metadata().map_err(|e| e.to_string())?.is_file() {
        return Err("Нужен обычный файл пакета".into());
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > limit {
        return Err("Файл аватара превышает установленный лимит".into());
    }
    Ok(bytes)
}
fn relative(root: &Path, input: &Path) -> Result<PathBuf, String> {
    if input.as_os_str().is_empty()
        || input.to_string_lossy().contains([':', '\\'])
        || input
            .components()
            .any(|c| !matches!(c, Component::Normal(_) | Component::CurDir))
    {
        return Err("Нужен относительный путь внутри пакета аватара".into());
    }
    let path = root
        .join(input)
        .canonicalize()
        .map_err(|e| format!("Ресурс пакета аватара: {e}"))?;
    if !path.starts_with(root) || !path.is_file() {
        return Err("Ресурс выходит за папку пакета или не является файлом".into());
    }
    Ok(path)
}
impl Package {
    pub fn open(path: &Path) -> Result<(PathBuf, Self), String> {
        let path = path
            .canonicalize()
            .map_err(|e| format!("Манифест аватара: {e}"))?;
        let raw: serde_json::Value = serde_json::from_slice(&read(&path, 65536)?)
            .map_err(|e| format!("Некорректный манифест аватара: {e}"))?;
        let check_fields = |value: &serde_json::Value, known: &[&str]| -> Result<(), String> {
            if let Some(key) = value
                .as_object()
                .and_then(|obj| obj.keys().find(|k| !known.contains(&k.as_str())))
            {
                return Err(format!("Неизвестное поле пакета аватара: {key}"));
            }
            Ok(())
        };
        check_fields(&raw["wardrobe"], &["name", "aliases", "default", "outfits"])?;
        for entry in raw["wardrobe"]["outfits"].as_array().into_iter().flatten() {
            check_fields(
                entry,
                &[
                    "id",
                    "name",
                    "aliases",
                    "commands",
                    "asset",
                    "hair_assets",
                    "hairstyle",
                    "hem",
                    "stockings",
                    "censor",
                ],
            )?;
        }
        let mut manifest: Manifest = serde_json::from_value(raw)
            .map_err(|e| format!("Некорректный манифест аватара: {e}"))?;
        if manifest.format != "openanimates-avatar/1" {
            return Err("Неизвестная версия пакета аватара".into());
        }
        manifest.wardrobe.validate()?;
        let root = path.parent().ok_or("Нет родительской папки пакета")?;
        for file in manifest.asset.iter_mut().chain(
            manifest
                .wardrobe
                .outfits
                .iter_mut()
                .flat_map(|e| e.asset.iter_mut().chain(e.hair_assets.values_mut())),
        ) {
            *file = relative(root, file)?;
            let ext = file
                .extension()
                .and_then(|v| v.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !matches!(ext.as_str(), "gltf" | "glb" | "vrm") {
                return Err("Пакету аватара нужна модель GLB, VRM или glTF".into());
            }
        }
        Ok((
            path,
            Self {
                asset: manifest.asset,
                wardrobe: manifest.wardrobe.into(),
            },
        ))
    }
}

pub(crate) fn gltf(bytes: &[u8]) -> Result<gltf::Gltf, String> {
    let gltf::Gltf { document, blob } =
        gltf::Gltf::from_slice_without_validation(bytes).map_err(|e| format!("glTF: {e}"))?;
    let mut root = document.into_json();
    // The general validator omits extensions implemented by the companion.
    root.extensions_required
        .retain(|name| !matches!(name.as_str(), "VRM" | "VRMC_vrm" | "KHR_materials_specular"));
    let doc = gltf::Document::from_json(root).map_err(|e| format!("glTF: {e}"))?;
    for view in doc.views() {
        if view
            .offset()
            .checked_add(view.length())
            .is_none_or(|end| end > view.buffer().length())
        {
            return Err("Представление выходит за границы буфера glTF".into());
        }
    }
    Ok(gltf::Gltf {
        document: doc,
        blob,
    })
}
pub(crate) fn obj_faces(text: &str) -> Result<Vec<[[f32; 3]; 3]>, String> {
    let mut vertices = Vec::new();
    let mut faces = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let mut words = line.split('#').next().unwrap_or("").split_whitespace();
        let invalid = || format!("Некорректная геометрия в строке {}", i + 1);
        match words.next() {
            Some("v") => {
                let mut number = || {
                    words
                        .next()
                        .and_then(|s| s.parse::<f32>().ok())
                        .filter(|v| v.is_finite() && v.abs() < 1e12)
                        .ok_or_else(invalid)
                };
                vertices.push([number()?, number()?, number()?]);
            }
            Some("f") => {
                let mut points = Vec::new();
                for token in words {
                    let n = token
                        .split('/')
                        .next()
                        .and_then(|s| s.parse::<i64>().ok())
                        .filter(|n| *n != 0)
                        .ok_or_else(invalid)?;
                    let index = if n < 0 {
                        vertices.len() as i64 + n
                    } else {
                        n - 1
                    };
                    points.push(*vertices.get(index as usize).ok_or_else(invalid)?);
                    if points.len() > 256 {
                        return Err(invalid());
                    }
                }
                if points.len() < 3 {
                    return Err(invalid());
                }
                for pair in points[1..].windows(2) {
                    faces.push([points[0], pair[0], pair[1]]);
                }
                if faces.len() > 50000 {
                    return Err("Лимит меша — 50 000 треугольников".into());
                }
            }
            _ => {}
        }
    }
    if faces.is_empty() {
        return Err("В OBJ нет полигонов".into());
    }
    let mut lo = [f32::INFINITY; 3];
    let mut hi = [f32::NEG_INFINITY; 3];
    for point in faces.iter().flatten() {
        for k in 0..3 {
            lo[k] = lo[k].min(point[k]);
            hi[k] = hi[k].max(point[k]);
        }
    }
    let extent = (0..3).map(|k| hi[k] - lo[k]).fold(0.0, f32::max);
    if extent < 1e-8 {
        return Err("Нулевой размер модели".into());
    }
    for point in faces.iter_mut().flatten() {
        for k in 0..3 {
            point[k] = (point[k] - (hi[k] + lo[k]) * 0.5) * (2.0 / extent);
        }
    }
    Ok(faces)
}
/// The renderer performs its complete decode when available in the distribution.
pub fn validate_model(path: &Path) -> Result<(), String> {
    #[cfg(feature = "ui")]
    {
        crate::ui::validate_model(path)
    }
    #[cfg(not(feature = "ui"))]
    {
        if path
            .extension()
            .is_some_and(|v| v.eq_ignore_ascii_case("obj"))
        {
            let data = read(path, 8 * 1024 * 1024)?;
            return obj_faces(std::str::from_utf8(&data).map_err(|_| "Нужен текстовый файл OBJ")?)
                .map(drop);
        }
        let doc = gltf(&read(path, 128 * 1024 * 1024)?)?;
        if !doc.meshes().any(|m| {
            m.primitives().any(|p| {
                p.mode() == gltf::mesh::Mode::Triangles
                    && p.get(&gltf::Semantic::Positions).is_some()
            })
        }) {
            return Err("В модели нет треугольного меша".into());
        }
        let dir = path.canonicalize().map_err(|e| e.to_string())?;
        let dir = dir.parent().ok_or("Нет папки модели")?;
        let mut total = 0usize;
        for buffer in doc.buffers() {
            total = total
                .checked_add(buffer.length())
                .filter(|sum| *sum <= 128 * 1024 * 1024)
                .ok_or("Превышен лимит буферов glTF")?;
            let n = match buffer.source() {
                gltf::buffer::Source::Bin => {
                    doc.blob.as_ref().ok_or("В GLB отсутствует BIN")?.len() as u64
                }
                gltf::buffer::Source::Uri(uri) if uri.starts_with("data:") => {
                    use base64::Engine;
                    let (header, data) = uri.split_once(',').ok_or("Некорректный data URI")?;
                    if !header.ends_with(";base64") {
                        return Err("Неподдерживаемый data URI".into());
                    }
                    base64::engine::general_purpose::STANDARD
                        .decode(data)
                        .map_err(|_| "Ошибка base64")?
                        .len() as u64
                }
                gltf::buffer::Source::Uri(uri) => relative(dir, Path::new(uri))?
                    .metadata()
                    .map_err(|e| e.to_string())?
                    .len(),
            };
            if n < buffer.length() as u64 || n > 128 * 1024 * 1024 {
                return Err("Размер буфера glTF не совпадает".into());
            }
        }
        for uri in doc.images().filter_map(|i| match i.source() {
            gltf::image::Source::Uri { uri, .. } => Some(uri),
            _ => None,
        }) {
            if !uri.starts_with("data:") {
                relative(dir, Path::new(uri))?;
            }
        }
        Ok(())
    }
}
