//! A restored server snapshot or a changed desktop trust record may require
//! a decision on this device. Never export full records or upload stale keys.
use serde_json::{Value, json};
use termferry_model::{Record, RecordData};
use termferry_vault::Conflict;

fn summary(record: Option<&Record>) -> Value {
    let Some(record) = record else {
        return Value::Null;
    };
    let (kind, label) = match &record.data {
        RecordData::Host(h) => ("host", h.display_name()),
        RecordData::Group(g) => ("group", g.label.as_str()),
        RecordData::Snippet(s) => ("snippet", s.label.as_str()),
        RecordData::KnownHost(pin) => {
            return json!({"kind":"pin","label":super::projection::pin_label(pin).unwrap_or_default()});
        }
        RecordData::Identity(_) => ("identity", ""),
        RecordData::Forward(_) => ("forward", ""),
        _ => ("other", ""),
    };
    let label: String = label
        .chars()
        .filter(|c| !c.is_control() && !matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        .take(96)
        .collect();
    json!({"kind":kind,"label":label})
}

pub(super) fn describe(c: &Conflict) -> Value {
    json!({"id":c.id,"local":summary(c.local.as_ref()),"remote":summary(c.remote.as_ref())})
}

#[cfg(test)]
mod tests {
    use super::*;
    use termferry_model::{Host, Identity};

    #[test]
    fn review_excludes_credentials_and_opaque_fields() {
        let local = Record::new(RecordData::Identity(Identity {
            label: "hidden-label".into(),
            password: "hidden-password".into(),
            ..Default::default()
        }));
        let remote = Record::new(RecordData::Host(Host {
            label: "demo".into(),
            note: "hidden-note".into(),
            ..Default::default()
        }));
        let preview = describe(&Conflict {
            id: "sample".into(),
            local: Some(local),
            remote: Some(remote),
        });
        assert!(!preview.to_string().contains("hidden"));
        assert_eq!(preview["local"]["kind"], "identity");
        assert_eq!(preview["remote"]["label"], "demo");
    }
}
