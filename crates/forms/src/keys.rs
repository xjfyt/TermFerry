//! Embedded keys are always checked off the UI thread. Local paths are references:
//! browsing, dropping or typing a path must not silently convert it into a synced key.
use super::*;
use std::{io::Read, path::PathBuf, time::Duration};
use termferry_ssh::PublicIdentity;
use zeroize::Zeroizing;

const LIMIT: usize = 128 * 1024;

#[derive(Default)]
pub(super) struct Pair {
    pub private: Zeroizing<String>,
    pub supplied: Option<PublicIdentity>,
    pub derived: Option<PublicIdentity>,
    pub stored: Option<PublicIdentity>,
    pub expanded: bool,
    pub reset_public: bool,
    pub check: Option<Task<()>>,
    pub save_after: Option<bool>,
}

impl Pair {
    pub fn changed(&self) -> bool {
        !self.private.is_empty() || self.supplied.is_some() || self.reset_public
    }

    pub fn verified(&self) -> Option<&PublicIdentity> {
        let derived = self.derived.as_ref()?;
        match self.supplied.as_ref().or(self.stored.as_ref()) {
            None => Some(derived),
            Some(key) if key.fingerprint == derived.fingerprint => Some(key),
            _ => None,
        }
    }

    pub fn issue(&self, panel: &Panel) -> &'static str {
        if self.derived.is_none() {
            panel.t(
                "无法读取私钥，请检查格式与口令。",
                "Check the private key format and passphrase.",
            )
        } else {
            panel.t(
                "公钥与私钥不匹配，请更换公钥或使用自动提取。",
                "The keys do not match. Replace the public key or derive it from the private key.",
            )
        }
    }
}

#[derive(Default)]
pub(super) struct Selection {
    private: Option<Zeroizing<String>>,
    public: Option<PublicIdentity>,
}

impl Selection {
    pub fn from_text(text: String) -> Option<Self> {
        let mut selected = Self::default();
        selected.add(text)?;
        Some(selected)
    }

    fn add(&mut self, text: String) -> Option<()> {
        let text = Zeroizing::new(text);
        if text.len() > LIMIT {
            return None;
        }
        if edit::looks_like_key(&text) {
            if self.private.is_some() {
                return None;
            }
            self.private = Some(text);
        } else {
            if self.public.is_some() {
                return None;
            }
            self.public = Some(PublicIdentity::parse(&text)?);
        }
        Some(())
    }
}

enum Import {
    Keys(Selection),
    Path(String),
    Config(String),
}

fn read_text(path: &std::path::Path, limit: usize) -> Option<String> {
    if !path.is_file() {
        return None;
    }
    let mut text = String::new();
    let n = std::fs::File::open(path)
        .ok()?
        .take((limit + 1) as u64)
        .read_to_string(&mut text)
        .ok()?;
    (n <= limit).then_some(text)
}

fn read_files(target: FileUse, paths: &[PathBuf]) -> Option<Import> {
    match (target, paths) {
        (FileUse::KeyPath, [path]) if path.is_file() => {
            Some(Import::Path(path.to_str()?.to_owned()))
        }
        (FileUse::Config, [path]) => {
            let text = read_text(path, 512 * 1024)?;
            (!text.contains("PRIVATE KEY-----")).then_some(Import::Config(text))
        }
        (FileUse::Identity, [_] | [_, _]) => {
            let mut selection = Selection::default();
            for path in paths {
                selection.add(read_text(path, LIMIT)?)?;
            }
            Some(Import::Keys(selection))
        }
        _ => None,
    }
}

impl Draft {
    pub(super) fn private_key(&self) -> &str {
        if self.keys.private.is_empty() {
            self.old_identity()
                .map(|i| i.private_key.as_str())
                .unwrap_or_default()
        } else {
            self.keys.private.as_str()
        }
    }

    pub(super) fn passphrase(&self, cx: &App, path: &str) -> String {
        let entered = self.raw("passphrase", cx);
        if entered.is_empty()
            && (self.auth == AuthKind::KeyFile || self.keys.private.is_empty())
            && let Some(old) = self.old_identity()
            && old.key_path == path
        {
            return old.passphrase.clone();
        }
        entered
    }
}

impl Panel {
    pub(super) fn verify_pair(&mut self, debounce: bool, cx: &mut Context<Self>) {
        let Some(d) = self.draft.as_mut() else { return };
        if d.auth != AuthKind::Key || d.private_key().is_empty() {
            return;
        }
        d.keys.derived = None;
        let private = Zeroizing::new(d.private_key().to_owned());
        let passphrase = Zeroizing::new(d.passphrase(cx, ""));
        // Each draft owns the task. Replacing it or closing the draft drops the
        // previous continuation so stale results cannot overwrite new input.
        d.keys.check = Some(cx.spawn(async move |this, cx| {
            if debounce {
                cx.background_executor()
                    .timer(Duration::from_millis(300))
                    .await;
            }
            let result = cx
                .background_executor()
                .spawn(async move { PublicIdentity::from_private(&private, &passphrase) })
                .await;
            let _ = this.update(cx, |panel, cx| {
                let Some(d) = panel.draft.as_mut() else {
                    return;
                };
                d.keys.derived = result;
                d.keys.check = None;
                if let Some(connect) = d.keys.save_after.take()
                    && let Err(message) = panel.save_draft(connect, cx)
                {
                    panel.feedback = Some((message.to_owned(), true));
                }
                cx.notify();
            });
        }));
    }

    pub(super) fn import_keys(&mut self, selection: Selection, cx: &mut Context<Self>) {
        let Some(d) = self.draft.as_mut() else { return };
        d.file_task = None;
        if let Some(private) = selection.private {
            d.keys.private = private;
            d.keys.stored = None;
            self.verify_pair(false, cx);
        }
        if let Some(public) = selection.public
            && let Some(d) = self.draft.as_mut()
        {
            d.keys.supplied = Some(public);
        }
        self.changed(cx);
    }

    pub(super) fn choose_file(&mut self, target: FileUse, w: &mut Window, cx: &mut Context<Self>) {
        self.load_files(target, None, w, cx);
    }

    pub(super) fn load_files(
        &mut self,
        target: FileUse,
        dropped: Option<Vec<PathBuf>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(d) = self.draft.as_mut() else { return };
        d.keys.save_after = None;
        let prompt = dropped.is_none().then(|| {
            cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: target == FileUse::Identity,
                prompt: Some(if self.zh { "打开" } else { "Open" }.into()),
            })
        });
        let invalid = if target == FileUse::Identity {
            if self.zh {
                "请选择一把私钥、一把公钥或一对密钥，每个文件不超过 128 KiB。"
            } else {
                "Select one private key, one public key or a pair. Limit 128 KiB per file."
            }
        } else if self.zh {
            "无法读取，请检查文件格式和大小。"
        } else {
            "Could not read the file. Check format and size."
        };
        d.file_task = Some(cx.spawn_in(w, async move |this, cx| {
            let paths = match prompt {
                Some(prompt) => match prompt.await {
                    Ok(Ok(paths)) => paths,
                    _ => Some(vec![]),
                },
                None => dropped,
            };
            let cancelled = paths.is_none();
            let value = cx
                .background_executor()
                .spawn(async move { read_files(target, &paths?) })
                .await;
            let _ = this.update_in(cx, move |panel, w, cx| {
                let Some(d) = panel.draft.as_mut() else {
                    return;
                };
                d.file_task = None;
                if cancelled {
                    cx.notify();
                    return;
                }
                match value {
                    Some(Import::Keys(keys)) => panel.import_keys(keys, cx),
                    Some(Import::Path(path)) => {
                        // Only switch away from the linked identity after a successful
                        // selection. Cancelling the file dialog leaves the draft intact.
                        if matches!(panel.page, Page::Host(_)) && !d.inline {
                            d.inline = true;
                            d.auth = AuthKind::KeyFile;
                            d.fields["passphrase"].update(cx, |f, cx| f.set_value("", w, cx));
                        }
                        d.fields["key-path"].update(cx, |f, cx| f.set_value(path, w, cx));
                        panel.changed(cx);
                    }
                    Some(Import::Config(text)) => {
                        if let Some(field) = &d.body {
                            d.preview = None;
                            field.update(cx, |f, cx| f.set_value(text, w, cx));
                        }
                        panel.changed(cx);
                    }
                    None => {
                        panel.feedback = Some((invalid.into(), true));
                        cx.notify();
                    }
                }
            });
        }));
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::core::prelude::v1::test]
    fn mismatch_blocks_save_and_manual_comment_survives() {
        let mut pair = Pair {
            derived: Some(PublicIdentity {
                openssh: "derived".into(),
                fingerprint: "first".into(),
            }),
            ..Default::default()
        };
        assert_eq!(pair.verified().unwrap().openssh, "derived");
        pair.supplied = Some(PublicIdentity {
            openssh: "manual".into(),
            fingerprint: "second".into(),
        });
        assert!(pair.verified().is_none());
        pair.supplied.as_mut().unwrap().fingerprint = "first".into();
        assert_eq!(pair.verified().unwrap().openssh, "manual");
    }

    #[::core::prelude::v1::test]
    fn invalid_or_ambiguous_file_sets_are_rejected() {
        let text =
            "-----BEGIN OPENSSH PRIVATE KEY-----\nfixture\n-----END OPENSSH PRIVATE KEY-----";
        let mut selection = Selection::from_text(text.into()).unwrap();
        assert!(selection.add(text.into()).is_none());
        assert!(selection.add("malformed".into()).is_none());
        assert!(read_files(FileUse::Identity, &[]).is_none());
        assert!(
            read_files(
                FileUse::Identity,
                &[PathBuf::new(), PathBuf::new(), PathBuf::new()]
            )
            .is_none()
        );
        assert!(Selection::from_text("a".repeat(LIMIT + 1)).is_none());
    }
}
