use cap_fs_ext::{DirExt, FollowSymlinks, MetadataExt, OpenOptionsFollowExt};
use cap_std::fs::{Dir, DirBuilder, File, OpenOptions};
#[cfg(unix)]
use cap_std::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::io::{ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};

const MAX_DOC: usize = 512 * 1024;
fn err(stage: &'static str) -> impl FnOnce(std::io::Error) -> String {
    move |e| match e.raw_os_error() {
        Some(code) => format!("Хранилище памяти ({stage}): {}, OS {code}", e.kind()),
        None => format!("Хранилище памяти ({stage}): {}", e.kind()),
    }
}
fn options() -> OpenOptions {
    let mut opts = OpenOptions::new();
    opts.follow(FollowSymlinks::No);
    #[cfg(unix)]
    opts.mode(0o600).custom_flags(libc::O_NONBLOCK);
    opts
}
fn verify(file: &File) -> Result<(), String> {
    let meta = file.metadata().map_err(err("метаданные файла"))?;
    if !meta.is_file() || meta.nlink() != 1 {
        return Err("Допустим только обычный файл памяти без дополнительных ссылок".into());
    }
    #[cfg(unix)]
    if meta.permissions().mode() & 0o077 != 0 {
        return Err("Файл памяти должен быть доступен только владельцу (0600)".into());
    }
    Ok(())
}
fn root(path: &Path) -> Result<Dir, String> {
    if !path.is_absolute() {
        return Err("Выберите абсолютный путь к личному каталогу памяти".into());
    }
    let mut anchor = PathBuf::new();
    let mut parts = vec![];
    for part in path.components() {
        match part {
            Component::RootDir | Component::Prefix(_) => anchor.push(part),
            Component::Normal(name) => parts.push(name),
            _ => return Err("Недопустимый компонент пути памяти".into()),
        }
    }
    if parts.is_empty() {
        return Err("Выберите отдельную папку для памяти".into());
    }
    let mut dir = Dir::open_ambient_dir(anchor, cap_std::ambient_authority())
        .map_err(err("открытие корня тома"))?;
    let last = parts.len() - 1;
    for (i, name) in parts.into_iter().enumerate() {
        dir = match dir.open_dir_nofollow(name) {
            Err(e) if i == last && e.kind() == ErrorKind::NotFound => {
                let b = &mut DirBuilder::new();
                #[cfg(unix)]
                b.mode(0o700);
                match dir.create_dir_with(name, b) {
                    Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
                    res => res.map_err(err("создание каталога"))?,
                }
                dir.open_dir_nofollow(name)
                    .map_err(err("открытие созданного каталога"))?
            }
            res => res.map_err(err("открытие компонента каталога"))?,
        };
    }
    #[cfg(unix)]
    if dir
        .dir_metadata()
        .map_err(err("метаданные каталога"))?
        .permissions()
        .mode()
        & 0o077
        != 0
    {
        return Err(
            "Выберите приватную папку памяти (0700) или новый путь внутри существующей папки"
                .into(),
        );
    }
    Ok(dir)
}
pub(super) struct Store {
    dir: Dir,
    _lock: std::fs::File,
}
impl Store {
    pub fn open(path: &Path) -> Result<Self, String> {
        let dir = root(path)?;
        let file = dir
            .open_with(
                ".openanimates.lock",
                options().read(true).write(true).create(true),
            )
            .map_err(err("открытие файла блокировки"))?;
        verify(&file)?;
        let lock = file.into_std();
        let start = std::time::Instant::now();
        loop {
            match lock.try_lock() {
                Ok(()) => break,
                Err(std::fs::TryLockError::WouldBlock)
                    if start.elapsed() < std::time::Duration::from_secs(2) =>
                {
                    std::thread::sleep(std::time::Duration::from_millis(10))
                }
                Err(std::fs::TryLockError::WouldBlock) => {
                    return Err("Хранилище памяти занято".into())
                }
                Err(std::fs::TryLockError::Error(e)) => {
                    return Err(err("межпроцессная блокировка")(e))
                }
            }
        }
        Ok(Self { dir, _lock: lock })
    }
    pub fn read(&self, name: &str) -> Result<Option<String>, String> {
        let f = match self.dir.open_with(name, options().read(true)) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            other => other.map_err(err("открытие документа"))?,
        };
        verify(&f)?;
        let mut text = String::new();
        f.take((MAX_DOC + 1) as u64)
            .read_to_string(&mut text)
            .map_err(err("чтение документа"))?;
        if text.len() > MAX_DOC {
            return Err("Файл памяти превышает 512 КиБ".into());
        }
        Ok(Some(text))
    }
    pub fn create(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        self.replace(name, bytes, None)
    }
    pub fn replace(&self, name: &str, bytes: &[u8], old: Option<&str>) -> Result<(), String> {
        if bytes.len() > MAX_DOC {
            return Err("Запись превышает 512 КиБ".into());
        }
        let temp = format!(".tmp-{}", super::random()?);
        let mut f = self
            .dir
            .open_with(&temp, options().write(true).create_new(true))
            .map_err(err("создание временного файла"))?;
        let publish = (|| {
            f.write_all(bytes).map_err(err("запись документа"))?;
            f.sync_all().map_err(err("синхронизация документа"))?;
            drop(f);
            if self.read(name)?.as_deref() != old {
                return Err("Конфликт ревизии перед записью".into());
            }
            self.dir
                .rename(&temp, &self.dir, name)
                .map_err(err("публикация документа"))?;
            #[cfg(unix)]
            self.dir
                .open(".")
                .and_then(|d| d.sync_all())
                .map_err(err("синхронизация каталога"))?;
            Ok(())
        })();
        if publish.is_err() {
            let _ = self.dir.remove_file(&temp);
        }
        publish
    }
    pub fn ids(&self) -> Result<Vec<String>, String> {
        let mut ids = vec![];
        for entry in self.dir.entries().map_err(err("открытие списка"))? {
            let name = entry.map_err(err("чтение списка"))?.file_name();
            if let Some(id) = name
                .to_str()
                .and_then(|s| s.strip_suffix(".md"))
                .filter(|s| super::valid_id(s) && !s.starts_with("archive-"))
            {
                ids.push(id.to_owned());
            }
        }
        ids.sort();
        Ok(ids)
    }
}
