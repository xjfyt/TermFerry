//! Persisted desktop entities. IDs are stable across moves, edits and devices.
use serde::{Deserialize, Serialize};
mod import;
mod presets;
pub use import::{ImportReport, import_ssh_config, parse_target};
pub use presets::*;

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    pub data: RecordData,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", content = "value", rename_all = "snake_case")]
pub enum RecordData {
    Host(Host),
    Group(Group),
    Identity(Identity),
    KnownHost(KnownHost),
    Forward(Forward),
    Snippet(Snippet),
    Log(Log),
    Preferences(Preferences),
}

impl Record {
    pub fn new(data: RecordData) -> Self {
        let id = match &data {
            RecordData::Preferences(_) => "preferences".into(),
            _ => uuid::Uuid::new_v4().to_string(),
        };
        Self { id, data }
    }
    pub fn label(&self) -> &str {
        match &self.data {
            RecordData::Host(h) => h.display_name(),
            RecordData::Group(v) => &v.label,
            RecordData::Identity(v) => &v.label,
            RecordData::KnownHost(v) => &v.host,
            RecordData::Forward(v) => &v.label,
            RecordData::Snippet(v) => &v.label,
            RecordData::Log(v) => &v.label,
            RecordData::Preferences(_) => "TermFerry",
        }
    }
    pub fn local_only(&self) -> bool {
        matches!(self.data, RecordData::Preferences(_) | RecordData::Log(_))
    }
    pub fn sensitive(&self) -> bool {
        matches!(self.data, RecordData::Identity(_))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Host {
    pub label: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub group_id: Option<String>,
    pub identity_id: Option<String>,
    pub tags: Vec<String>,
    pub note: String,
    /// Explicit choice always wins over automatic recognition.
    pub os_icon: String,
    /// Encrypted display hint. None is a legacy record, Some("") a reset.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detected_os: Option<String>,
    pub backspace: String,
    pub theme: String,
    pub jump_id: Option<String>,
    pub startup_snippet_id: Option<String>,
}
impl Default for Host {
    fn default() -> Self {
        Self {
            label: String::new(),
            host: String::new(),
            port: 22,
            username: String::new(),
            group_id: None,
            identity_id: None,
            tags: Vec::new(),
            note: String::new(),
            os_icon: String::new(),
            detected_os: None,
            backspace: String::new(),
            theme: String::new(),
            jump_id: None,
            startup_snippet_id: None,
        }
    }
}
impl Host {
    pub fn display_name(&self) -> &str {
        if self.label.trim().is_empty() {
            &self.host
        } else {
            &self.label
        }
    }
}
#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub label: String,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Identity {
    pub label: String,
    pub username: String,
    pub kind: AuthKind,
    pub password: String,
    pub private_key: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub public_key: String,
    pub passphrase: String,
    pub key_path: String,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AuthKind {
    #[default]
    Password,
    Key,
    KeyFile,
    Interactive,
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct KnownHost {
    pub host: String,
    pub port: u16,
    pub fingerprint: String,
}

#[derive(Clone, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Forward {
    pub label: String,
    pub host_id: String,
    pub kind: ForwardKind,
    pub bind_host: String,
    pub bind_port: u16,
    pub target_host: String,
    pub target_port: u16,
}

#[derive(Clone, Copy, Default, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForwardKind {
    #[default]
    Local,
    Remote,
    Dynamic,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Snippet {
    pub label: String,
    pub command: String,
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Log {
    pub label: String,
    pub at: i64,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preferences {
    pub zh: bool,
    pub font: String,
    pub font_size: u16,
    pub reconnect: bool,
    pub confirm_close: bool,
    pub theme: String,
    pub app_theme: String,
    pub scrollback: usize,
    pub copy_on_select: bool,
    pub bell: bool,
    pub option_as_meta: bool,
    pub bright_bold: bool,
    pub keyword_highlight: bool,
    pub highlight_colors: [u32; 6],
    pub detect_os: bool,
    pub shell: String,
    pub term: String,
    pub keepalive: u64,
    pub logs: bool,
    pub show_hidden: bool,
    pub confirm_delete: bool,
    pub associations: std::collections::BTreeMap<String, String>,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            zh: true,
            font: "Source Code Pro".into(),
            font_size: 20,
            reconnect: true,
            confirm_close: false,
            theme: "homebrew".into(),
            app_theme: "dark".into(),
            scrollback: 40_000,
            copy_on_select: false,
            bell: false,
            option_as_meta: true,
            bright_bold: false,
            keyword_highlight: true,
            highlight_colors: [0xf05d62, 0xffcb00, 0x82d24f, 0x2196f3, 0x8585ff, 0xce5297],
            detect_os: true,
            shell: if cfg!(target_os = "macos") {
                "/bin/zsh".into()
            } else {
                String::new()
            },
            term: "xterm-256color".into(),
            keepalive: 0,
            logs: true,
            show_hidden: false,
            confirm_delete: true,
            associations: Default::default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn close_confirmation_is_opt_in_for_new_and_upgraded_profiles() {
        let mut prefs: Preferences = serde_json::from_str(r#"{"reconnect":false}"#).unwrap();
        assert!(!Preferences::default().confirm_close);
        assert!(!prefs.confirm_close && !prefs.reconnect && prefs.confirm_delete);
        prefs.confirm_close = true;
        assert_eq!(
            serde_json::from_str::<Preferences>(&serde_json::to_string(&prefs).unwrap()).unwrap(),
            prefs
        );
    }
    #[test]
    fn identities_preserve_public_keys_and_accept_older_snapshots() {
        let mut identity: Identity =
            serde_json::from_str(r#"{"kind":"key","private_key":"test-marker"}"#).unwrap();
        assert!(identity.public_key.is_empty());
        identity.public_key = "public-marker".to_owned();
        let record = Record::new(RecordData::Identity(identity));
        let roundtrip: Record =
            serde_json::from_slice(&serde_json::to_vec(&record).unwrap()).unwrap();
        assert!(roundtrip == record && roundtrip.sensitive());
    }

    #[test]
    fn record_round_trip_and_storage_policy() {
        let mut host = Record::new(RecordData::Host(Host {
            host: "example.org".into(),
            ..Default::default()
        }));
        assert_eq!(host.label(), "example.org");
        let before = host.id.clone();
        if let RecordData::Host(h) = &mut host.data {
            h.label = "开发机".into();
        }
        let copy: Record = serde_json::from_slice(&serde_json::to_vec(&host).unwrap()).unwrap();
        assert!(copy == host);
        assert_eq!(copy.id, before);
        assert_eq!(copy.label(), "开发机");
        assert!(!host.local_only() && !host.sensitive());
        assert!(Record::new(RecordData::Identity(Identity::default())).sensitive());
        assert!(Record::new(RecordData::Log(Log::default())).local_only());
        let prefs = Record::new(RecordData::Preferences(Preferences::default()));
        assert_eq!(prefs.id, "preferences");
        assert!(prefs.local_only());
    }
}
