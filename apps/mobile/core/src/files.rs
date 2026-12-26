//! One bounded SFTP channel per directory, preview or metadata request.
use std::time::Duration;

use russh_sftp::{
    client::{RawSftpSession, error::Error},
    protocol::{File, FileAttributes, OpenFlags, SftpHandle, StatusCode},
};
use serde::Serialize;
use termferry_ssh::Session;
use tokio::time::timeout;

use crate::session::Event;

const MAX_BYTES: usize = 64 * 1024;
const MAX_ENTRIES: usize = 256;
const MAX_PATH: usize = 4096;
const UNSUPPORTED: &str = "unsupported";
type Result<T> = std::result::Result<T, &'static str>;

pub(crate) struct Request {
    pub token: String,
    pub path: String,
    pub preview: bool,
    pub manage: Option<Manage>,
}

pub(crate) struct Manage {
    pub action: String,
    pub kind: String,
    pub name: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct Entry {
    name: String,
    kind: &'static str,
    size: u64,
}

impl Request {
    pub async fn execute(self, session: Session) -> Event {
        let result = timeout(Duration::from_secs(15), self.run(session))
            .await
            .unwrap_or(Err("timeout"));
        result.unwrap_or_else(|reason| Event::FileError {
            token: self.token,
            reason,
        })
    }

    async fn run(&self, session: Session) -> Result<Event> {
        if !absolute(&self.path) && (self.manage.is_some() || self.preview || self.path != ".") {
            return Err(UNSUPPORTED);
        }
        let stream = session.sftp_stream().await.map_err(|_| UNSUPPORTED)?;
        // RawSftpSession closes the dedicated stream on drop, including a
        // timeout or tab cancellation. Never disconnect the shared transport.
        let sftp = RawSftpSession::new(stream);
        sftp.init().await.map_err(reason)?;
        let token = self.token.clone();
        if let Some(change) = &self.manage {
            change.apply(&sftp, &self.path).await?;
            return Ok(Event::Managed { token });
        }
        let (path, attrs) = canonical(&sftp, &self.path).await?;
        if self.preview && attrs.is_regular() {
            let handle = sftp
                .open(&path, OpenFlags::READ, FileAttributes::empty())
                .await
                .map_err(reason)?
                .handle;
            let result = preview(&sftp, &handle).await;
            sftp.close(handle).await.map_err(reason)?;
            let (text, truncated) = result?;
            Ok(Event::Preview {
                token,
                path,
                text,
                truncated,
            })
        } else if !self.preview && attrs.is_dir() {
            let handle = sftp.opendir(&path).await.map_err(reason)?.handle;
            let result = list(&sftp, &handle, path.len()).await;
            sftp.close(handle).await.map_err(reason)?;
            let (entries, truncated) = result?;
            Ok(Event::Directory {
                token,
                path,
                entries,
                truncated,
            })
        } else {
            Err(UNSUPPORTED)
        }
    }
}

impl Manage {
    async fn apply(&self, sftp: &RawSftpSession, path: &str) -> Result<()> {
        if !absolute(path) || path == "/" {
            return Err(UNSUPPORTED);
        }
        let (parent, basename) = path.rsplit_once('/').ok_or(UNSUPPORTED)?;
        let directory = if parent.is_empty() { "/" } else { parent };
        if !canonical(sftp, directory).await?.1.is_dir() {
            return Err(UNSUPPORTED);
        }
        match (
            self.action.as_str(),
            self.kind.as_str(),
            self.name.as_deref(),
        ) {
            ("mkdir", "dir", None) if valid_name(basename) => {
                absent(sftp, path).await?;
                let mut attrs = FileAttributes::empty();
                attrs.permissions = Some(0o700);
                if let Err(error) = sftp.mkdir(path, attrs).await {
                    return Err(conflict(sftp, path, error).await);
                }
            }
            ("rename", "file" | "dir", Some(name)) if valid_name(name) => {
                let dest = format!("{parent}/{name}");
                if !absolute(&dest) || dest == path {
                    return Err(UNSUPPORTED);
                }
                absent(sftp, &dest).await?;
                self.check_source(sftp, path).await?;
                // Standard v3 RENAME refuses an existing target. Never fall
                // back to an overwrite-capable extension or a delete + move.
                if let Err(error) = sftp.rename(path, &dest).await {
                    return Err(conflict(sftp, &dest, error).await);
                }
            }
            ("remove", "file" | "dir", None) => {
                self.check_source(sftp, path).await?;
                if self.kind == "dir" {
                    // RMDIR is non-recursive. The server enforces emptiness
                    // at commit time, including entries hidden by pagination.
                    sftp.rmdir(path).await.map_err(reason)?;
                } else {
                    sftp.remove(path).await.map_err(reason)?;
                }
            }
            _ => return Err(UNSUPPORTED),
        }
        Ok(())
    }

    async fn check_source(&self, sftp: &RawSftpSession, path: &str) -> Result<()> {
        let (_, attrs) = canonical(sftp, path).await?;
        if (self.kind == "file" && attrs.is_regular()) || (self.kind == "dir" && attrs.is_dir()) {
            Ok(())
        } else {
            Err(UNSUPPORTED)
        }
    }
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.len() <= 255 && component(name)
}

pub(crate) async fn absent(sftp: &RawSftpSession, path: &str) -> Result<()> {
    match sftp.lstat(path).await {
        Err(Error::Status(status)) if status.status_code == StatusCode::NoSuchFile => Ok(()),
        Err(error) => Err(reason(error)),
        Ok(_) => Err("exists"),
    }
}

async fn conflict(sftp: &RawSftpSession, path: &str, error: Error) -> &'static str {
    // Generic v3 failure can indicate that a competing writer won the race.
    if matches!(&error, Error::Status(status) if status.status_code == StatusCode::Failure)
        && sftp.lstat(path).await.is_ok()
    {
        "exists"
    } else {
        reason(error)
    }
}

pub(crate) async fn canonical(
    sftp: &RawSftpSession,
    requested: &str,
) -> Result<(String, FileAttributes)> {
    let mut paths = sftp.realpath(requested).await.map_err(reason)?.files;
    if paths.len() != 1 {
        return Err(UNSUPPORTED);
    }
    let path = paths
        .remove(0)
        .filename
        .into_string()
        .map_err(|_| UNSUPPORTED)?;
    if !absolute(&path) || (requested != "." && requested != path) {
        return Err(UNSUPPORTED);
    }
    let attrs = sftp.lstat(&path).await.map_err(reason)?.attrs;
    Ok((path, attrs))
}

pub(crate) fn reason(error: Error) -> &'static str {
    match error {
        Error::Timeout => "timeout",
        Error::Status(status) if status.status_code != StatusCode::OpUnsupported => "denied",
        _ => UNSUPPORTED,
    }
}

fn component(name: &str) -> bool {
    !matches!(name, "" | "." | "..")
        && !name.contains(['/', '\\'])
        && !name.chars().any(|c| {
            c.is_control() || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
}

pub(crate) fn absolute(path: &str) -> bool {
    path == "/"
        || (path.len() <= MAX_PATH
            && path
                .strip_prefix('/')
                .is_some_and(|parts| parts.split('/').all(component)))
}

#[derive(Default)]
struct Listing {
    entries: Vec<Entry>,
    names: usize,
    examined: usize,
    truncated: bool,
}

impl Listing {
    // Stop before fetching the rest of a large directory. Even ignored or
    // malformed entries count against the work budget.
    fn push(&mut self, file: File, parent_len: usize) -> bool {
        self.examined += 1;
        self.names += file.filename.as_bytes().len();
        if self.examined > MAX_ENTRIES + 2 || self.names > MAX_BYTES {
            self.truncated = true;
            return false;
        }
        if file.filename == "." || file.filename == ".." {
            return true;
        }
        if self.entries.len() == MAX_ENTRIES {
            self.truncated = true;
            return false;
        }
        let Ok(name) = file.filename.into_string() else {
            self.truncated = true;
            return true;
        };
        if !component(&name) || parent_len + usize::from(parent_len > 1) + name.len() > MAX_PATH {
            self.truncated = true;
            return true;
        }
        let kind = if file.attrs.is_dir() {
            "dir"
        } else if file.attrs.is_regular() {
            "file"
        } else {
            "other"
        };
        self.entries.push(Entry {
            name,
            kind,
            size: file.attrs.size.unwrap_or_default(),
        });
        true
    }
}

async fn list(
    sftp: &RawSftpSession,
    handle: &SftpHandle,
    parent_len: usize,
) -> Result<(Vec<Entry>, bool)> {
    let mut listing = Listing::default();
    loop {
        match sftp.readdir(handle.clone()).await {
            Ok(page) => {
                if page.files.is_empty()
                    || !page
                        .files
                        .into_iter()
                        .all(|file| listing.push(file, parent_len))
                {
                    break;
                }
            }
            Err(Error::Status(status)) if status.status_code == StatusCode::Eof => break,
            Err(error) => return Err(reason(error)),
        }
    }
    listing
        .entries
        .sort_unstable_by(|a, b| (a.kind != "dir", &a.name).cmp(&(b.kind != "dir", &b.name)));
    Ok((listing.entries, listing.truncated))
}

async fn preview(sftp: &RawSftpSession, handle: &SftpHandle) -> Result<(String, bool)> {
    // Recheck the opened handle before reading any bytes.
    let attrs = sftp.fstat(handle.clone()).await.map_err(reason)?.attrs;
    if !attrs.is_regular() {
        return Err(UNSUPPORTED);
    }
    let mut bytes = Vec::new();
    for _ in 0..64 {
        let len = (MAX_BYTES - bytes.len()).min(16 * 1024);
        match sftp
            .read(handle.clone(), bytes.len() as u64, len as u32)
            .await
        {
            Ok(data) if data.data.is_empty() => return text(bytes, false),
            Ok(data) if data.data.len() <= len => bytes.extend_from_slice(&data.data),
            Ok(_) => return Err(UNSUPPORTED),
            Err(Error::Status(status)) if status.status_code == StatusCode::Eof => {
                return text(bytes, false);
            }
            Err(error) => return Err(reason(error)),
        }
        if bytes.len() == MAX_BYTES {
            return text(bytes, attrs.size != Some(MAX_BYTES as u64));
        }
    }
    text(bytes, true)
}

fn text(mut bytes: Vec<u8>, truncated: bool) -> Result<(String, bool)> {
    if let Err(error) = std::str::from_utf8(&bytes) {
        if !truncated || error.error_len().is_some() {
            return Err("binary");
        }
        bytes.truncate(error.valid_up_to());
    }
    let text = String::from_utf8(bytes).map_err(|_| "binary")?;
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\n' | '\r' | '\t'))
    {
        return Err("binary");
    }
    Ok((text, truncated))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn posix_paths_are_absolute_and_lossless() {
        for path in ["/", "/主目录/.环境", "/plain name/a'b", "/unicode-🦀"] {
            assert!(absolute(path));
        }
        for path in [
            "",
            ".",
            "/../x",
            "/dir/.",
            "/dir/",
            "dir/a",
            "//root",
            "/a\\b",
            "/\0",
            "/\u{202e}evil",
        ] {
            assert!(!absolute(path));
        }
        assert!(!absolute(&format!("/{}", "x".repeat(MAX_PATH))));
        let mut listing = Listing::default();
        assert!(listing.push(File::dummy(b"\xff"), 1));
        assert!(listing.push(File::dummy("a/b"), 1));
        assert!(listing.push(File::dummy("too long"), MAX_PATH));
        assert!(listing.entries.is_empty());
        assert!(listing.truncated);
    }

    #[test]
    fn new_names_use_bytes_and_do_not_disguise_the_target_path() {
        assert!(valid_name("leading and  trailing spaces "));
        assert!(valid_name(&"字".repeat(85)));
        assert!(!valid_name(&"字".repeat(86)));
        for item in [
            "",
            " ",
            ".",
            "..",
            "a/b",
            "a\\b",
            "\u{2066}",
            "a\u{2028}b",
            "a\u{200f}b",
        ] {
            assert!(!valid_name(item));
        }
    }

    #[test]
    fn directory_limits_entries_name_bytes_and_special_file_access() {
        let mut listing = Listing::default();
        assert!(listing.push(File::dummy("."), 1));
        assert!(listing.push(File::dummy(".."), 1));
        let mut attrs = FileAttributes::empty();
        attrs.set_symlink(true);
        assert!(listing.push(File::new("link", attrs), 1));
        assert_eq!(listing.entries[0].kind, "other");
        for i in 1..MAX_ENTRIES {
            assert!(listing.push(File::dummy(i.to_string()), 1));
        }
        assert!(!listing.truncated);
        assert!(!listing.push(File::dummy("overflow"), 1));
        assert!(listing.truncated);
        assert_eq!(listing.entries.len(), MAX_ENTRIES);
        let mut listing = Listing::default();
        for _ in 0..64 {
            assert!(listing.push(File::dummy("x".repeat(1024)), 1));
        }
        assert!(!listing.push(File::dummy("extra"), 1));
        assert!(listing.truncated);
        assert_eq!(listing.entries.len(), 64);
    }

    #[test]
    fn text_preview_rejects_binary_and_stops_at_a_complete_character() {
        let plain = "中文\r\n\t🦀";
        assert_eq!(
            text(plain.as_bytes().to_vec(), false),
            Ok((plain.into(), false))
        );
        for bytes in [b"a\0b".to_vec(), vec![0xff], b"\x1b[0m".to_vec()] {
            assert_eq!(text(bytes, true), Err("binary"));
        }
        let mut partial = vec![b'x'; MAX_BYTES - 2];
        partial.extend_from_slice(&"字".as_bytes()[..2]);
        assert_eq!(text(partial.clone(), false), Err("binary"));
        let (preview, truncated) = text(partial, true).unwrap();
        assert_eq!(preview.len(), MAX_BYTES - 2);
        assert!(truncated);
    }
}
