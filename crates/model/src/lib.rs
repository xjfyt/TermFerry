//! Persisted desktop entities. IDs are stable across moves, edits and devices.
use serde::{Deserialize, Serialize};
mod import;
pub use import::{ImportReport, import_ssh_config, parse_target};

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
    pub theme: String,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            zh: true,
            font: String::new(),
            font_size: 14,
            reconnect: false,
            theme: "dark".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
