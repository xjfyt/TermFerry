//! Local profile unlock only. This file is never synchronized or sent to Web SSH.
use super::crypto::{self, Key};
use anyhow::{Context, Result, ensure};
use std::{
    fs::{self, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};
use uuid::Uuid;
use zeroize::Zeroizing;

pub(super) fn legacy(handle: &str) -> Result<Zeroizing<Key>> {
    let secret = Zeroizing::new(
        keyring::Entry::new("TermFerry", handle)?
            .get_password()
            .context("Allow the one-time upgrade of the old TermFerry credential, then retry.")?,
    );
    Ok(Zeroizing::new(crypto::parse(&secret)?))
}

pub(super) struct DeviceKey(PathBuf);

impl DeviceKey {
    pub(super) fn open(dir: &Path, handle: &str) -> Result<Self> {
        let raw = handle.strip_prefix("local-v1:").unwrap_or(handle);
        let id = Uuid::parse_str(raw).context("Invalid profile identifier")?;
        ensure!(raw == id.to_string(), "Noncanonical profile identifier");
        let mut builder = fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.recursive(true).create(dir)?;
        let metadata = fs::symlink_metadata(dir)?;
        ensure!(
            metadata.is_dir(),
            "Device key directory must be a real directory"
        );
        #[cfg(unix)]
        private(&metadata)?;
        Ok(Self(dir.join(format!("{id}.key"))))
    }

    fn read(&self) -> Result<Option<Zeroizing<Key>>> {
        let mut options = OpenOptions::new();
        options.read(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
        }
        let file = match options.open(&self.0) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && meta.len() > 0 && meta.len() <= 4096,
            "Invalid device key file"
        );
        #[cfg(unix)]
        private(&meta)?;
        let mut bytes = Zeroizing::new(Vec::with_capacity(meta.len() as usize));
        file.take(4097).read_to_end(&mut bytes)?;
        ensure!(
            bytes.len() as u64 == meta.len(),
            "Device key changed during read"
        );
        #[cfg(windows)]
        let bytes = dpapi(&mut bytes, false)?;
        let key = bytes
            .as_slice()
            .try_into()
            .context("Invalid device key length")?;
        Ok(Some(Zeroizing::new(key)))
    }

    pub(super) fn load(
        &self,
        handle: &str,
        legacy: impl FnOnce(&str) -> Result<Zeroizing<Key>>,
    ) -> Result<(Zeroizing<Key>, bool)> {
        if let Some(key) = self.read()? {
            return Ok((key, false));
        }
        ensure!(
            !handle.starts_with("local-v1:"),
            "Missing device key. Restore the matching key file before retrying."
        );
        Ok((legacy(handle)?, true))
    }

    pub(super) fn install(&self, key: &Key) -> Result<()> {
        let dir = self.0.parent().context("Missing device key directory")?;
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        #[cfg(windows)]
        let encoded = dpapi(&mut Zeroizing::new(*key)[..], true)?;
        #[cfg(windows)]
        temp.write_all(&encoded)?;
        #[cfg(not(windows))]
        temp.write_all(key)?;
        temp.as_file().sync_all()?;
        // Retrying interrupted upgrades must never clobber a different key.
        if let Err(err) = temp.persist_noclobber(&self.0)
            && err.error.kind() != ErrorKind::AlreadyExists
        {
            return Err(err.error.into());
        }
        #[cfg(unix)]
        fs::File::open(dir)?.sync_all()?;
        ensure!(
            self.read()?.as_deref() == Some(key),
            "Could not verify local device key"
        );
        Ok(())
    }
}

#[cfg(unix)]
fn private(metadata: &fs::Metadata) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    // SAFETY: geteuid reads the process credential without arguments.
    ensure!(
        metadata.uid() == unsafe { libc::geteuid() } && metadata.mode() & 0o077 == 0,
        "Device key files and directory must be private to your user account"
    );
    Ok(())
}

// Use the signed-in Windows user, never machine scope or interactive prompts.
#[cfg(windows)]
fn dpapi(bytes: &mut [u8], protect: bool) -> Result<Zeroizing<Vec<u8>>> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };
    use zeroize::Zeroize;
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len().try_into()?,
        pbData: bytes.as_mut_ptr(),
    };
    let mut out = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    };
    // SAFETY: input and output blobs live for the synchronous calls. On success
    // DPAPI owns the returned allocation until we wipe it and call LocalFree.
    unsafe {
        let ok = if protect {
            CryptProtectData(
                &input,
                null(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                null(),
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error().into());
        }
        ensure!(!out.pbData.is_null(), "Empty device key result");
        let data = std::slice::from_raw_parts_mut(out.pbData, out.cbData as usize);
        let result = Zeroizing::new(data.to_vec());
        data.zeroize();
        LocalFree(out.pbData.cast());
        Ok(result)
    }
}
