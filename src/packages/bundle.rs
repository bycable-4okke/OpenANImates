use std::{io::Read, path::Path};
use unity_rs_core::{source::Region, studio::Studio};

const LIMIT: u64 = 256 * 1024 * 1024;

pub fn supported(path: &Path) -> bool {
    path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| {
        matches!(ext.to_ascii_lowercase().as_str(), "me" | "unity3d" | "bundle")
    })
}

/// Whether a `.me` archive is a dance: it describes itself as one and carries its bundle.
/// Other workshop items use the same extension for avatars and raw assets.
pub fn dance_archive(path: &Path) -> bool {
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 4];
    if file.read_exact(&mut magic).is_err() || magic != *b"PK\x03\x04" {
        return false;
    }
    if std::io::Seek::rewind(&mut file).is_err() {
        return false;
    }
    let Ok(zip) = zip::ZipArchive::new(file) else {
        return false;
    };
    let (mut described, mut bundle) = (false, false);
    for name in zip.file_names() {
        let Ok(name) = name else {
            return false;
        };
        described |= name == "dance_meta.json" || name == "dance.json";
        bundle |= name
            .rsplit('/')
            .next()
            .is_some_and(|s| s.eq_ignore_ascii_case("dance.bundle"));
    }
    described && bundle
}

pub fn open(path: &Path) -> Result<Studio, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    if file.metadata().map_err(|e| e.to_string())?.len() > LIMIT {
        return Err("Пакет больше 256 МиБ".into());
    }
    let studio = if path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("me")) {
        let mut zip = zip::ZipArchive::new(file).map_err(|e| e.to_string())?;
        let mut entries = Vec::new();
        for name in zip.file_names() {
            let name = name.map_err(|e| e.to_string())?;
            if name.rsplit('/').next().is_some_and(|s| s.eq_ignore_ascii_case("dance.bundle")) {
                entries.push(name.into_owned());
            }
        }
        let [name] = entries.as_slice() else {
            return Err("В .me требуется один dance.bundle".into());
        };
        let entry = zip.by_name(name).map_err(|e| e.to_string())?;
        if entry.size() > LIMIT {
            return Err("dance.bundle больше 256 МиБ".into());
        }
        let mut bytes = Vec::new();
        entry.take(LIMIT + 1).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
        if bytes.len() as u64 > LIMIT {
            return Err("dance.bundle слишком велик".into());
        }
        Studio::open_region("dance.bundle", Region::from_bytes(bytes))
    } else if supported(path) {
        Studio::open_region("dance.bundle", Region::from_file(path).map_err(|e| e.to_string())?)
    } else {
        return Err("Ожидается файл .me, .bundle или .unity3d".into());
    }.map_err(|e| e.to_string())?;
    if studio.file_count() == 0 {
        return Err("В пакете нет читаемой сериализованной сцены".into());
    }
    Ok(studio)
}
