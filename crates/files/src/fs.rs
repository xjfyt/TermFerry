//! Remote paths always use POSIX separators, even when the client is Windows.
use std::{path::Path, time::UNIX_EPOCH};

use anyhow::{Context, Result, ensure};
use russh_sftp::{
    client::{SftpSession, error::Error},
    protocol::{FileAttributes, StatusCode},
};
use tokio::fs;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Local,
    Remote,
}

impl Side {
    pub fn parent(self, path: &str) -> String {
        match self {
            Self::Remote => path
                .rsplit_once('/')
                .map(|(p, _)| if p.is_empty() { "/" } else { p })
                .unwrap_or(".")
                .into(),
            Self::Local => Path::new(path)
                .parent()
                .and_then(Path::to_str)
                .unwrap_or(path)
                .into(),
        }
    }

    pub fn join(self, path: &str, name: &str) -> Result<String> {
        ensure!(safe_name(name), "Invalid or unsupported filename");
        match self {
            Self::Remote => Ok(format!("{}/{}", path.trim_end_matches('/'), name)),
            Self::Local => Ok(Path::new(path)
                .join(name)
                .to_str()
                .context("Invalid path")?
                .into()),
        }
    }
}

// Never allow an untrusted directory entry to introduce another path component
// or address a Windows device / alternate stream via the destination path.
pub fn safe_name(name: &str) -> bool {
    if matches!(name, "" | "." | "..")
        || name.contains(['/', '\\'])
        || name.chars().any(char::is_control)
    {
        return false;
    }
    if cfg!(windows) {
        let stem = name
            .split('.')
            .next()
            .unwrap_or("")
            .trim_end()
            .to_ascii_uppercase();
        if name.ends_with([' ', '.'])
            || name.contains([':', '"', '*', '?', '<', '>', '|'])
            || matches!(
                stem.as_str(),
                "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
            )
            || ["COM", "LPT"].iter().any(|p| {
                stem.strip_prefix(*p).is_some_and(|n| {
                    matches!(
                        n,
                        "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"
                    )
                })
            })
        {
            return false;
        }
    }
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Dir,
    File,
    Link,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub kind: Kind,
    pub size: u64,
    pub modified: u64, // nanoseconds since epoch; SFTP v3 reports whole seconds
    pub mode: Option<u32>,
    pub serial: u64,
}

impl From<FileAttributes> for Stamp {
    fn from(m: FileAttributes) -> Self {
        Self {
            kind: if m.is_dir() {
                Kind::Dir
            } else if m.is_regular() {
                Kind::File
            } else if m.is_symlink() {
                Kind::Link
            } else {
                Kind::Other
            },
            size: m.len(),
            modified: u64::from(m.mtime.unwrap_or_default()) * 1_000_000_000,
            mode: m.permissions,
            serial: 0,
        }
    }
}

impl From<std::fs::Metadata> for Stamp {
    fn from(m: std::fs::Metadata) -> Self {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Self {
            kind: if m.is_symlink() {
                Kind::Link
            } else if m.is_dir() {
                Kind::Dir
            } else if m.is_file() {
                Kind::File
            } else {
                Kind::Other
            },
            size: m.len(),
            modified: m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos() as u64)
                .unwrap_or_default(),
            #[cfg(unix)]
            mode: Some(m.mode()),
            #[cfg(unix)]
            serial: m.ino(),
            #[cfg(not(unix))]
            mode: None,
            #[cfg(not(unix))]
            serial: 0,
        }
    }
}

pub async fn local_stat(path: &str) -> Result<Option<Stamp>> {
    match fs::symlink_metadata(path).await {
        Ok(m) => Ok(Some(m.into())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.into()),
    }
}

pub async fn remote_stat(sftp: &SftpSession, path: &str) -> Result<Option<Stamp>> {
    match sftp.symlink_metadata(path).await {
        Ok(m) => Ok(Some(m.into())),
        Err(Error::Status(e)) if e.status_code == StatusCode::NoSuchFile => Ok(None),
        Err(e) => Err(e.into()),
    }
}

#[cfg(target_os = "macos")]
fn mode_marker(path: &Path) -> Option<char> {
    unsafe extern "C" {
        fn tf_mode_marker(path: *const std::ffi::c_char) -> std::ffi::c_int;
    }
    let path = std::ffi::CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
    // SAFETY: the path is NUL terminated and only borrowed during this call.
    let code = unsafe { tf_mode_marker(path.as_ptr()) };
    char::from_u32(code as u32).filter(|c| matches!(c, '@' | '+'))
}

async fn local_details(
    path: std::path::PathBuf,
) -> std::io::Result<(std::fs::Metadata, Option<char>)> {
    #[cfg(target_os = "macos")]
    return tokio::task::spawn_blocking(move || {
        let meta = std::fs::symlink_metadata(&path)?;
        Ok((meta, mode_marker(&path)))
    })
    .await?;
    #[cfg(not(target_os = "macos"))]
    Ok((fs::symlink_metadata(path).await?, None))
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub marker: Option<char>,
    pub hidden: bool,
    pub name: String,
    pub meta: Stamp,
}
pub struct Listing {
    pub path: String,
    pub entries: Vec<Entry>,
    pub skipped: usize,
}

pub async fn list(sftp: Option<&SftpSession>, path: String) -> Result<Listing> {
    let mut entries = vec![];
    let mut skipped = 0;
    let path = if let Some(s) = sftp {
        let dir = s
            .canonicalize(path)
            .await?
            .into_string()
            .map_err(|_| anyhow::anyhow!("Invalid UTF-8 directory"))?;
        ensure!(dir.starts_with('/'), "Expected absolute remote path");
        for f in s.read_dir(&dir).await? {
            let name = f.file_name();
            if let Ok(name) = name.to_str()
                && safe_name(name)
            {
                entries.push(Entry {
                    marker: None,
                    name: name.into(),
                    hidden: name.starts_with('.'),
                    meta: f.metadata().into(),
                });
            } else {
                skipped += 1
            }
        }
        dir
    } else {
        let root = fs::canonicalize(path).await?;
        let mut it = fs::read_dir(&root).await?;
        while let Some(f) = it.next_entry().await? {
            let name = f.file_name();
            if let Some(name) = name.to_str()
                && safe_name(name)
                && let Ok((meta, marker)) = local_details(f.path()).await
            {
                entries.push(Entry {
                    name: name.into(),
                    marker,
                    hidden: name.starts_with('.') || {
                        #[cfg(windows)]
                        {
                            use std::os::windows::fs::MetadataExt;
                            meta.file_attributes() & 2 != 0
                        }
                        #[cfg(not(windows))]
                        {
                            false
                        }
                    },
                    meta: meta.into(),
                });
                continue;
            }
            skipped += 1;
        }
        let dir = root.to_str().context("Invalid UTF-8 directory")?;
        #[cfg(windows)]
        let dir = dir
            .strip_prefix(r"\\?\")
            .filter(|rest| rest.as_bytes().get(1) == Some(&b':'))
            .unwrap_or(dir);
        dir.into()
    };
    entries.sort_by_cached_key(|e| (e.meta.kind != Kind::Dir, e.name.to_lowercase()));
    Ok(Listing {
        path,
        entries,
        skipped,
    })
}
