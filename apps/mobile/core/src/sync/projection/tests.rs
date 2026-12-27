use super::*;
use serde_json::{Value, json};
use termferry_model::{AuthKind, Forward, Group, KnownHost, Record, Snippet};

fn save(store: &Store, profile: Profile) -> Result<()> {
    super::save(store, profile, None, None)
}

fn edit(store: &Store, profile: Profile, patch: Value) -> Result<()> {
    super::save(store, profile, None, Some(&serde_json::from_value(patch)?))
}

fn credential(
    store: &Store,
    id: &str,
    target: &str,
    port: u16,
    username: &str,
    fp: &str,
) -> Result<Identity> {
    super::credential(
        store,
        &serde_json::from_value(json!({
            "id":"terminal","hostId":id,"host":target,"port":port,"username":username,
            "fingerprint":fp,"rows":22,"cols":80
        }))?,
    )
}

fn host(name: &str) -> Host {
    Host {
        host: name.into(),
        username: "demo".into(),
        ..Default::default()
    }
}

fn fingerprint() -> String {
    format!("SHA256:{}", "A".repeat(43))
}

#[test]
fn linked_credentials_require_an_exact_direct_binding_and_a_valid_pin() -> Result<()> {
    let store = Store::ephemeral()?;
    let identity = Record::new(Data::Identity(Identity {
        username: "demo".into(),
        password: "fixture-password".into(),
        private_key: "fixture-private-key".into(),
        passphrase: "fixture-passphrase".into(),
        ..Default::default()
    }));
    let record = Record::new(Data::Host(Host {
        username: String::new(),
        identity_id: Some(identity.id.clone()),
        tags: vec!["visible-tag".into()],
        note: "fixture-note".into(),
        ..host("DEMO.example")
    }));
    let remote_pin = Record::new(Data::KnownHost(KnownHost {
        host: "demo.example".into(),
        port: 22,
        fingerprint: fingerprint(),
    }));
    store.put_many(&[identity.clone(), record.clone(), remote_pin])?;
    let state = snapshot(&store)?;
    let id = mobile_id(&record.id).unwrap();
    assert_eq!(state.identities[&id], "password");
    assert_eq!(state.host_meta[&id].tags, ["visible-tag"]);
    assert!(!serde_json::to_string(&state)?.contains("fixture-"));
    assert!(state.data.pins.is_empty());
    assert_eq!(state.trust.account_pins["demo.example:22"], fingerprint());
    let login = || credential(&store, &id, "demo.example", 22, "demo", &fingerprint());
    let auth = login()?;
    assert_eq!(auth.password, "fixture-password");
    assert!(auth.private_key.is_empty() && auth.passphrase.is_empty());
    let mut next = state.data;
    next.hosts[0].label = "Alias".into();
    next.hosts[0].favorite = true;
    next.resume.push(id.clone());
    save(&store, next)?;
    let after = snapshot(&store)?;
    assert!(after.data.hosts[0].favorite);
    assert_eq!(after.data.resume[0], id);
    let mut expected = record.clone();
    if let Data::Host(h) = &mut expected.data {
        h.label = "Alias".into();
    }
    assert!(store.list()?.contains(&expected));
    assert_eq!(login()?.password, "fixture-password");
    assert!(credential(&store, &id, "other.example", 22, "demo", &fingerprint()).is_err());
    assert!(credential(&store, &id, "demo.example", 22, "other", &fingerprint()).is_err());
    assert!(credential(&store, &id, "demo.example", 23, "demo", &fingerprint()).is_err());
    assert!(credential(&store, &id, "demo.example", 22, "demo", "invalid").is_err());

    let mut changed = identity;
    if let Data::Identity(i) = &mut changed.data {
        i.key_path = "fixture-path".into();
    }
    store.put(&changed)?;
    assert!(snapshot(&store)?.identities.is_empty());
    assert!(login().is_err());
    Ok(())
}

#[test]
fn profile_excludes_the_desktop_theme_and_projection_uses_known_presets() -> Result<()> {
    let store = Store::ephemeral()?;
    let mut record = Record::new(Data::Host(host("theme.example")));
    let id = mobile_id(&record.id).unwrap();
    for (name, expected) in [
        ("", None),
        ("forest", Some("forest")),
        ("homebrew", Some("homebrew")),
        ("Homebrew", Some("homebrew")),
        ("not-a-preset", None),
    ] {
        let Data::Host(machine) = &mut record.data else {
            unreachable!()
        };
        machine.theme = name.into();
        store.put(&record)?;
        let state = snapshot(&store)?;
        assert_eq!(state.host_meta[&id].theme, expected);
        let view = serde_json::to_value(&state)?;
        assert_eq!(view["hostMeta"][&id]["theme"].as_str(), expected);
        assert!(view["data"]["hosts"][0].get("theme").is_none());
        let mut forged = view["data"].clone();
        forged["hosts"][0]["theme"] = json!("dark");
        assert!(serde_json::from_value::<Profile>(forged).is_err());
    }
    Ok(())
}

#[test]
fn ordinary_saves_preserve_desktop_groups_icons_and_filtered_tags() -> Result<()> {
    let store = Store::ephemeral()?;
    let group = Record::new(Data::Group(Group {
        label: "Demo".into(),
    }));
    let empty = Record::new(group.data.clone());
    let host = Record::new(Data::Host(Host {
        group_id: Some(group.id.clone()),
        tags: vec![
            "dev".into(),
            "bad\nline".into(),
            " \u{feff}".into(),
            "\u{202e}bad".into(),
        ],
        os_icon: "Debian".into(),
        note: "private-note".into(),
        ..host("demo.example")
    }));
    let gid = mobile_id(&group.id).unwrap();
    let id = mobile_id(&host.id).unwrap();
    store.put_many(&[group, empty, host.clone()])?;
    let state = snapshot(&store)?;
    assert_eq!(state.groups.len(), 2);
    assert_ne!(state.groups[0].id, state.groups[1].id);
    assert!(state.groups.iter().all(|g| g.label == "Demo"));
    assert!(state.groups.iter().any(|g| g.id == gid));
    assert_eq!(
        serde_json::to_value(&state)?["hostMeta"][&id],
        json!({"tags":["dev"], "tagsLocked":true, "osIcon":"debian", "manualIcon":"debian",
               "hasNote":true, "groupId":gid})
    );
    assert!(!serde_json::to_string(&state)?.contains("private-note"));
    let mut forged = serde_json::to_value(&state.data)?;
    forged["hosts"][0]["tags"] = json!(["forged"]);
    assert!(serde_json::from_value::<Profile>(forged).is_err());
    let mut edited = state.data;
    edited.hosts[0].favorite = true;
    save(&store, edited)?;
    assert!(store.list()?.contains(&host));
    Ok(())
}

#[test]
fn desktop_os_cache_survives_mobile_edits_without_overriding_manual_icons() -> Result<()> {
    let store = Store::ephemeral()?;
    let mut machine = host("demo.example");
    let record = Record::new(Data::Host(machine.clone()));
    let id = mobile_id(&record.id).unwrap();
    store.put(&record)?;
    store.remember_os(&machine, "ubuntu")?;
    assert!(store.list()?.contains(&record));
    let mut state = snapshot(&store)?;
    assert_eq!(state.host_meta[&id].os_icon, Some("ubuntu"));
    state.data.hosts[0].label = "Alias".into();
    save(&store, state.data)?;
    assert_eq!(snapshot(&store)?.host_meta[&id].os_icon, Some("ubuntu"));
    for (icon, expected) in [
        ("debian", Some("debian")),
        ("https://invalid.example", None),
        ("", Some("ubuntu")),
    ] {
        machine.os_icon = icon.into();
        store.put(&Record {
            id: record.id.clone(),
            data: Data::Host(machine.clone()),
        })?;
        assert_eq!(snapshot(&store)?.host_meta[&id].os_icon, expected);
    }
    store.reset_os(&termferry_model::os_cache_key(&machine))?;
    assert_eq!(snapshot(&store)?.host_meta[&id].os_icon, None);
    Ok(())
}

#[test]
fn editor_creates_updates_and_resets_one_host_without_freezing_detected_icons() -> Result<()> {
    let store = Store::ephemeral()?;
    let mut profile = snapshot(&store)?.data;
    let id = Uuid::new_v4().simple().to_string();
    profile.hosts.push(serde_json::from_value(json!({
        "id":id,"host":"demo.example","port":22,"label":"","username":"demo",
        "favorite":false,"group":""
    }))?);
    let note = "测试\nline\t2";
    edit(
        &store,
        profile,
        json!({
            "hostId":id,"theme":"forest","tags":["test"],"note":note,"backspace":"del"
        }),
    )?;
    store.remember_os(&host("demo.example"), "ubuntu")?;
    let state = snapshot(&store)?;
    let meta = &state.host_meta[&id];
    assert_eq!(meta.os_icon, Some("ubuntu"));
    assert!(meta.manual_icon.is_none());
    assert_eq!(meta.backspace, Some("del"));
    assert_eq!(details(&store, &id)?, json!({"ok":true,"note":note}));
    edit(&store, state.data, json!({"hostId":id, "osIcon":"debian"}))?;
    let state = snapshot(&store)?;
    let meta = &state.host_meta[&id];
    assert_eq!(meta.os_icon, Some("debian"));
    assert_eq!(meta.manual_icon, Some("debian"));
    assert_eq!(meta.theme, Some("forest"));
    assert_eq!(meta.tags, ["test"]);
    assert_eq!(details(&store, &id)?["note"], note);
    edit(
        &store,
        state.data,
        json!({
            "hostId":id, "osIcon":"","theme":"","tags":[],"note":"","backspace":""
        }),
    )?;
    let state = snapshot(&store)?;
    assert_eq!(
        serde_json::to_value(&state.host_meta[&id])?,
        json!({"osIcon":"ubuntu"})
    );
    assert_eq!(details(&store, &id)?, json!({"ok":true,"note":""}));
    Ok(())
}

#[test]
fn exact_group_can_move_between_duplicate_names_and_remove_a_host_from_its_group() -> Result<()> {
    let store = Store::ephemeral()?;
    let group = Record::new(Data::Group(Group {
        label: "Demo".into(),
    }));
    let target = Record::new(group.data.clone());
    let machine = Record::new(Data::Host(Host {
        group_id: Some(group.id.clone()),
        ..host("demo.example")
    }));
    let id = mobile_id(&machine.id).unwrap();
    let destination = mobile_id(&target.id).unwrap();
    store.put_many(&[group, target, machine])?;
    edit(
        &store,
        snapshot(&store)?.data,
        json!({"hostId":id,"groupId":destination}),
    )?;
    let mut state = snapshot(&store)?;
    assert_eq!(state.host_meta[&id].group_id.as_ref(), Some(&destination));
    state.data.hosts[0].group.clear();
    edit(&store, state.data, json!({"hostId":id,"groupId":""}))?;
    assert!(snapshot(&store)?.host_meta[&id].group_id.is_none());
    Ok(())
}

#[test]
fn invalid_edit_cannot_commit_ordinary_changes_or_overwrite_hidden_desktop_fields() -> Result<()> {
    let store = Store::ephemeral()?;
    let machine = Record::new(Data::Host(Host {
        tags: vec!["visible".into(), "invalid\n".into()],
        note: "😄".repeat(2049),
        ..host("demo.example")
    }));
    let hidden = Record::new(Data::Host(Host {
        port: 0,
        note: "hidden-note".into(),
        ..host("hidden.example")
    }));
    let id = mobile_id(&machine.id).unwrap();
    let hidden_id = mobile_id(&hidden.id).unwrap();
    store.put_many(&[machine, hidden])?;
    assert!(details(&store, &hidden_id).is_err());
    assert_eq!(
        details(&store, &id)?,
        json!({"ok":true,"note":"","noteLocked":true})
    );
    let version = store.generation();
    for patch in [
        json!({"hostId":hidden_id,"theme":"forest"}),
        json!({"hostId":id,"tags":["visible"]}),
        json!({"hostId":id,"note":""}),
        json!({"hostId":id,"groupId":id}),
        json!({"hostId":id,"osIcon":"https://invalid.example"}),
        json!({"hostId":id,"theme":"custom"}),
        json!({"hostId":id,"backspace":"enter"}),
        json!({"hostId":id,"backspace":null}),
        json!({"hostId":id,"identityId":null}),
        json!({"hostId":id,"startupSnippetId":id}),
    ] {
        let mut state = snapshot(&store)?;
        state.data.hosts[0].label = "must not commit".into();
        assert!(edit(&store, state.data, patch).is_err());
        assert_eq!(store.generation(), version);
    }
    edit(
        &store,
        snapshot(&store)?.data,
        json!({"hostId":id,"theme":"light"}),
    )?;
    let state = snapshot(&store)?;
    assert_eq!(state.host_meta[&id].theme, Some("light"));
    assert!(state.host_meta[&id].tags_locked);
    assert!(state.host_meta[&id].has_note);
    Ok(())
}

#[test]
fn editor_rejects_unsupported_text_without_partially_replacing_tags() -> Result<()> {
    let store = Store::ephemeral()?;
    let machine = Record::new(Data::Host(host("demo.example")));
    let id = mobile_id(&machine.id).unwrap();
    store.put(&machine)?;
    let version = store.generation();
    for patch in [
        json!({"hostId":id, "tags":vec!["x";65]}),
        json!({"hostId":id, "tags":["a"," "]}),
        json!({"hostId":id, "tags":["a","x\t"]}),
        json!({"hostId":id, "tags":["a","😄".repeat(49)]}),
        json!({"hostId":id, "tags":["a"], "note":"\u{202e}bad"}),
        json!({"hostId":id, "tags":["a"], "note":"😄".repeat(2049)}),
    ] {
        assert!(edit(&store, snapshot(&store)?.data, patch).is_err());
        assert_eq!(store.generation(), version);
    }
    Ok(())
}

#[test]
fn prompt_only_hosts_are_visible_but_cannot_unlock_credentials() -> Result<()> {
    let store = Store::ephemeral()?;
    let identity = Record::new(Data::Identity(Identity {
        password: "must-remain-private".into(),
        ..Default::default()
    }));
    let gateway = Record::new(Data::Host(Host {
        username: String::new(),
        identity_id: Some(identity.id.clone()),
        ..host("jump.example")
    }));
    let via = Record::new(Data::Host(Host {
        username: String::new(),
        jump_id: Some(gateway.id.clone()),
        ..host("via.example")
    }));
    let id = mobile_id(&gateway.id).unwrap();
    store.put_many(&[identity, gateway.clone(), via])?;
    let state = snapshot(&store)?;
    assert_eq!(state.data.hosts.len(), 2);
    assert!(state.data.hosts.iter().all(|h| h.username.is_empty()));
    assert!(
        state
            .data
            .hosts
            .iter()
            .any(|h| h.jump_id.as_ref() == Some(&id))
    );
    assert!(state.identities.is_empty());
    assert!(!serde_json::to_string(&state)?.contains("must-remain-private"));
    store.trust_host(KnownHost {
        host: "jump.example".into(),
        port: 22,
        fingerprint: fingerprint(),
    })?;
    for username in ["", "demo"] {
        assert!(credential(&store, &id, "jump.example", 22, username, &fingerprint()).is_err());
    }
    let mut changed = snapshot(&store)?.data;
    changed
        .hosts
        .iter_mut()
        .find(|h| h.id == id)
        .unwrap()
        .username = "other".into();
    assert!(save(&store, changed).is_err());
    assert!(store.list()?.contains(&gateway));
    Ok(())
}

#[test]
fn clearing_username_removes_identity_and_startup_links() -> Result<()> {
    let store = Store::ephemeral()?;
    let existing = Record::new(Data::Host(Host {
        identity_id: Some(Uuid::new_v4().to_string()),
        startup_snippet_id: Some(Uuid::new_v4().to_string()),
        ..host("demo.example")
    }));
    store.put(&existing)?;
    let mut bad = snapshot(&store)?.data;
    bad.hosts[0].username = " ".into();
    assert!(save(&store, bad).is_err());
    let mut edited = snapshot(&store)?.data;
    edited.hosts[0].username.clear();
    edited.hosts.push(serde_json::from_value(json!({
        "id":Uuid::new_v4().simple().to_string(),"host":"another.example","port":22,
        "label":"","username":"","group":"","favorite":false
    }))?);
    save(&store, edited)?;
    assert_eq!(snapshot(&store)?.data.hosts.len(), 2);
    for r in store.list()? {
        let Data::Host(h) = r.data else {
            unreachable!()
        };
        assert!(h.username.is_empty());
        assert!(h.identity_id.is_none() && h.startup_snippet_id.is_none());
    }
    Ok(())
}

#[test]
fn account_keys_follow_the_effective_desktop_username_on_direct_hosts() -> Result<()> {
    let store = Store::ephemeral()?;
    let key = Record::new(Data::Identity(Identity {
        kind: AuthKind::Key,
        username: "demo".into(),
        private_key: "fixture-key".into(),
        ..Default::default()
    }));
    let direct = Record::new(Data::Host(Host {
        identity_id: Some(key.id.clone()),
        ..host("direct.example")
    }));
    let override_user = Record::new(Data::Host(Host {
        identity_id: Some(key.id.clone()),
        username: "other".into(),
        ..host("other.example")
    }));
    let target = Record::new(Data::Host(Host {
        identity_id: Some(key.id.clone()),
        jump_id: Some(direct.id.clone()),
        ..host("private.example")
    }));
    let id = mobile_id(&direct.id).unwrap();
    let override_id = mobile_id(&override_user.id).unwrap();
    store.put_many(&[key, direct, override_user, target])?;
    store.trust_host(KnownHost {
        host: "other.example".into(),
        port: 22,
        fingerprint: fingerprint(),
    })?;
    let state = snapshot(&store)?;
    assert_eq!(state.data.hosts.len(), 3);
    assert_eq!(state.identities.len(), 2);
    assert_eq!(state.identities[&id], "key");
    assert_eq!(state.identities[&override_id], "key");
    assert_eq!(
        credential(
            &store,
            &override_id,
            "other.example",
            22,
            "other",
            &fingerprint()
        )?
        .private_key,
        "fixture-key"
    );
    assert!(
        credential(
            &store,
            &override_id,
            "other.example",
            22,
            "demo",
            &fingerprint()
        )
        .is_err()
    );
    assert!(!serde_json::to_string(&state)?.contains("fixture-key"));
    Ok(())
}

#[test]
fn group_moves_create_one_record_and_retargeting_clears_automatic_actions() -> Result<()> {
    let store = Store::ephemeral()?;
    let group = Record::new(Data::Group(Group { label: "A".into() }));
    let a = Record::new(Data::Host(Host {
        group_id: Some(group.id.clone()),
        identity_id: Some(Uuid::new_v4().to_string()),
        startup_snippet_id: Some(Uuid::new_v4().to_string()),
        theme: "forest".into(),
        ..host("a.example")
    }));
    store.put_many(&[group, a.clone()])?;
    let mut next = snapshot(&store)?.data;
    assert_eq!(next.hosts[0].group, "A");
    next.hosts[0].group = "B".into();
    next.hosts[0].port = 2222;
    let id = Uuid::new_v4();
    next.hosts.push(serde_json::from_value(json!({
        "id": id.simple().to_string(), "host":"b.example", "username":"b", "port":22,
        "label":"B", "group":"B", "favorite":false
    }))?);
    save(&store, next)?;
    let records = store.list()?;
    let groups: Vec<_> = records
        .iter()
        .filter(|r| matches!(&r.data, Data::Group(g) if g.label == "B"))
        .collect();
    assert_eq!(groups.len(), 1);
    assert!(records.iter().any(|r| r.id == id.to_string()));
    for record in &records {
        if let Data::Host(h) = &record.data {
            assert_eq!(h.group_id.as_ref(), Some(&groups[0].id));
            assert!(h.identity_id.is_none() && h.startup_snippet_id.is_none());
            if record.id == a.id {
                assert_eq!(h.theme, "forest");
            }
        }
    }
    let mut next = snapshot(&store)?.data;
    next.hosts.retain(|h| h.host == "a.example");
    save(&store, next)?;
    assert!(!store.list()?.iter().any(|r| r.id == id.to_string()));
    Ok(())
}

#[test]
fn invalid_or_hidden_records_are_never_reassigned_deleted_or_connected_directly() -> Result<()> {
    let store = Store::ephemeral()?;
    let hidden = Record::new(Data::Host(Host {
        jump_id: Some("missing".into()),
        ..host("private.example")
    }));
    let multiline = Record::new(Data::Snippet(Snippet {
        label: "startup".into(),
        command: "echo A\necho B".into(),
    }));
    let malformed = Record {
        id: Uuid::new_v4().simple().to_string(),
        data: Data::Host(host("bad.example")),
    };
    let visible = Record::new(Data::Host(host("visible.example")));
    store.put_many(&[
        hidden.clone(),
        multiline.clone(),
        malformed.clone(),
        visible,
    ])?;
    let state = snapshot(&store)?;
    assert_eq!(state.skipped, 3);
    assert_eq!(state.skipped_hosts, 2);
    assert_eq!(state.skipped_snippets, 1);
    let summaries = serde_json::to_value(&state.read_only_hosts)?;
    for reason in ["id", "jump"] {
        assert!(
            summaries
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["reason"] == reason)
        );
    }
    assert_eq!(state.host_meta.len(), 1);
    assert_eq!(state.data.hosts.len(), 1);
    assert!(state.data.snippets.is_empty());
    let mut forged = state.data;
    forged.hosts[0].id = mobile_id(&hidden.id).unwrap();
    assert!(save(&store, forged).is_err());
    let mut alias = snapshot(&store)?.data;
    alias.hosts[0].id.clone_from(&malformed.id);
    assert!(save(&store, alias).is_err());
    let mut next = snapshot(&store)?.data;
    next.hosts.clear();
    save(&store, next)?;
    let records = store.list()?;
    assert_eq!(records.len(), 3);
    assert!(
        records.contains(&hidden) && records.contains(&multiline) && records.contains(&malformed)
    );
    Ok(())
}

#[test]
fn read_only_summaries_do_not_expose_raw_connection_strings_or_extra_fields() -> Result<()> {
    let store = Store::ephemeral()?;
    let group = Record::new(Data::Group(Group {
        label: "Demo".into(),
    }));
    let gid = mobile_id(&group.id).unwrap();
    let target = Record::new(Data::Host(Host {
        label: "工作机".into(),
        username: "private-user".into(),
        tags: vec!["private-tag".into()],
        note: "private-note".into(),
        group_id: Some(group.id.clone()),
        jump_id: Some(Uuid::new_v4().to_string()),
        ..host("Demo.example")
    }));
    let unsafe_address = Record::new(Data::Host(Host {
        label: "private-user:password@example.org".into(),
        ..host("ssh://user:password@example.org")
    }));
    let label = Record::new(Data::Host(Host {
        label: "spoof\u{202e}text".into(),
        ..host("label.example")
    }));
    let username = Record::new(Data::Host(Host {
        username: "private\nuser".into(),
        ..host("user.example")
    }));
    let port = Record::new(Data::Host(Host {
        port: 0,
        ..host("port.example")
    }));
    store.put_many(&[group, target.clone(), unsafe_address, label, username, port])?;
    let state = snapshot(&store)?;
    assert!(
        state.data.hosts.is_empty() && state.identities.is_empty() && state.host_meta.is_empty()
    );
    let rows = serde_json::to_value(&state.read_only_hosts)?;
    let rows = rows.as_array().unwrap();
    assert_eq!(state.skipped_hosts, 5);
    assert_eq!(rows.len(), state.skipped_hosts);
    for expected in [
        json!({"reason":"missingJump","label":"工作机","host":"demo.example","port":22,"groupId":gid}),
        json!({"reason":"address","label":""}),
        json!({"reason":"label","label":"label.example","host":"label.example","port":22}),
        json!({"reason":"username","label":"user.example","host":"user.example","port":22}),
        json!({"reason":"port","label":"port.example","host":"port.example"}),
    ] {
        assert!(rows.contains(&expected));
    }
    assert!(
        credential(
            &store,
            &mobile_id(&target.id).unwrap(),
            "demo.example",
            22,
            "private-user",
            &fingerprint()
        )
        .is_err()
    );
    save(&store, state.data)?;
    assert_eq!(snapshot(&store)?.skipped_hosts, 5);
    Ok(())
}

#[test]
fn nested_jump_remains_read_only_even_when_each_intermediate_host_is_visible() -> Result<()> {
    let store = Store::ephemeral()?;
    let a = Record::new(Data::Host(host("gateway.example")));
    let b = Record::new(Data::Host(Host {
        jump_id: Some(a.id.clone()),
        ..host("middle.example")
    }));
    let c = Record::new(Data::Host(Host {
        jump_id: Some(b.id.clone()),
        ..host("target.example")
    }));
    store.put_many(&[a, b, c.clone()])?;
    let state = snapshot(&store)?;
    assert_eq!(state.data.hosts.len(), 2);
    assert_eq!(
        serde_json::to_value(&state)?["readOnlyHosts"],
        json!([
            {"reason":"multiHop","label":"target.example","host":"target.example","port":22}
        ])
    );
    let mut forged = state.data;
    forged.hosts.push(serde_json::from_value(json!({
        "id":mobile_id(&c.id),"host":"target.example","port":22,
        "username":"demo","label":"","group":"","favorite":false
    }))?);
    assert!(save(&store, forged).is_err());
    assert!(store.list()?.contains(&c));
    Ok(())
}

#[test]
fn bracketed_ipv6_requires_an_exact_literal_and_keeps_desktop_spelling() -> Result<()> {
    let store = Store::ephemeral()?;
    let address = "[2001:0DB8:0:0::1]";
    store.put(&Record::new(Data::Host(host(address))))?;
    let mut edited = snapshot(&store)?.data;
    assert_eq!(edited.hosts[0].host, "2001:db8::1");
    edited.hosts[0].username = "new-user".into();
    save(&store, edited)?;
    assert!(matches!(&store.list()?[0].data,Data::Host(h) if h.host==address));
    for invalid in [
        "[example.org]",
        "[192.0.2.1]",
        "[::1]:22",
        "[::1",
        "user@[::1]",
        "[[::1]]",
    ] {
        assert!(input::normalized(invalid).is_none());
    }
    Ok(())
}

#[test]
fn remote_changes_to_a_jump_invalidate_downstream_pins_and_recents() -> Result<()> {
    let store = Store::ephemeral()?;
    let mut jump = Record::new(Data::Host(host("jump.example")));
    let target = Record::new(Data::Host(Host {
        jump_id: Some(jump.id.clone()),
        ..host("private.example")
    }));
    store.put_many(&[jump.clone(), target.clone()])?;
    let id = mobile_id(&jump.id).unwrap();
    let mut legacy = Device::default();
    legacy
        .pins
        .insert("private.example:22".into(), fingerprint());
    store.set_preference(PREF, &serde_json::to_string(&legacy)?)?;
    let mut next = snapshot(&store)?.data;
    let key = format!("via/{id}/private.example:22");
    next.pins.insert(key.clone(), fingerprint());
    next.resume.push(mobile_id(&target.id).unwrap());
    save(&store, next)?;
    let state = snapshot(&store)?.data;
    assert_eq!(state.pins.len(), 2);
    assert_eq!(state.resume.len(), 1);
    jump.data = Data::Host(host("new.example"));
    store.put(&jump)?;
    let state = snapshot(&store)?.data;
    assert_eq!(state.pins.len(), 1);
    assert!(state.pins.contains_key("private.example:22"));
    assert!(state.resume.is_empty());
    store.delete(&jump.id)?;
    let state = snapshot(&store)?;
    assert!(state.data.hosts.is_empty());
    assert!(state.host_meta.is_empty());
    assert_eq!(state.skipped, 1);
    Ok(())
}

#[test]
fn hidden_dependencies_guard_deletes_and_startup_commands_atomically() -> Result<()> {
    let store = Store::ephemeral()?;
    let target = Record::new(Data::Host(host("forward.example")));
    let rule = Record::new(Data::Forward(Forward {
        host_id: target.id.clone(),
        ..Default::default()
    }));
    let snippet = Record::new(Data::Snippet(Snippet {
        label: "Startup".into(),
        command: "pwd".into(),
    }));
    let invalid = Record::new(Data::Host(Host {
        startup_snippet_id: Some(snippet.id.clone()),
        ..host("bad host")
    }));
    store.put_many(&[target.clone(), rule, invalid, snippet.clone()])?;
    let mut next = snapshot(&store)?.data;
    next.hosts.clear();
    assert!(save(&store, next).is_err());
    let mut next = snapshot(&store)?.data;
    next.hosts[0].label = "New label".into();
    next.snippets[0].command = "echo test".into();
    next.font = 18;
    assert!(save(&store, next).is_err());
    let stored = store.list()?;
    assert!(stored.contains(&target) && stored.contains(&snippet));
    assert_eq!(snapshot(&store)?.data.font, 14);
    Ok(())
}

#[test]
fn malformed_routes_and_commands_are_rejected_before_writing() -> Result<()> {
    let store = Store::ephemeral()?;
    store.put(&Record::new(Data::Host(host("::ffff:192.0.2.1"))))?;
    let mut data = serde_json::to_value(snapshot(&store)?.data)?;
    assert_eq!(data["hosts"][0]["host"], "::ffff:c000:201");
    let mut partial = data.clone();
    partial.as_object_mut().unwrap().remove("snippets");
    assert!(serde_json::from_value::<Profile>(partial).is_err());
    data["hosts"][0]["jumpId"] = Value::Null;
    assert!(serde_json::from_value::<Profile>(data.clone()).is_err());
    data["hosts"][0]["jumpId"] = data["hosts"][0]["id"].clone();
    assert!(save(&store, serde_json::from_value(data)?).is_err());
    let mut profile = snapshot(&store)?.data;
    profile.snippets.push(MobileSnippet {
        id: Uuid::new_v4().simple().to_string(),
        name: "Text".into(),
        command: "echo \u{202e}text".into(),
    });
    assert!(save(&store, profile).is_err());
    Ok(())
}

#[test]
fn account_pin_migration_retires_only_duplicates_and_blocks_disagreement() -> Result<()> {
    let store = Store::ephemeral()?;
    let old = format!("SHA256:{}", "A".repeat(43));
    let other = format!("SHA256:B{}", "A".repeat(42));
    let mut legacy = Device::default();
    let at = "demo.example:22";
    let other_port = "demo.example:2222";
    legacy.pins.insert(at.into(), old.clone());
    legacy.pins.insert(other_port.into(), old.clone());
    legacy.pins.insert("device.example:22".into(), old.clone());
    store.set_preference(PREF, &serde_json::to_string(&legacy)?)?;
    let pin = |port, fp: &str| {
        Record::new(Data::KnownHost(KnownHost {
            host: "DEMO.example".into(),
            port,
            fingerprint: fp.into(),
        }))
    };
    let same = pin(22, &old);
    let disagreement = pin(2222, &other);
    store.put_many(&[same.clone(), disagreement])?;
    let first = snapshot(&store)?;
    assert!(!first.data.pins.contains_key(at));
    assert_eq!(first.trust.account_pins[at], old);
    assert_eq!(first.data.pins[other_port], old);
    assert!(first.trust.pin_conflicts.contains(other_port));
    assert!(!first.trust.account_pins.contains_key(other_port));
    let library = Library::load(&store)?;
    assert!(!library.trusted(other_port, &old));
    assert!(!library.trusted(other_port, &other));
    assert!(library.trusted("device.example:22", &old));
    // Repeated status calls are read-only after the one-time migration.
    let version = store.generation();
    snapshot(&store)?;
    assert_eq!(version, store.generation());
    store.delete(&same.id)?;
    assert!(!Library::load(&store)?.trusted(at, &old));
    let mut next = snapshot(&store)?.data;
    next.pins.remove(other_port);
    save(&store, next)?;
    assert!(Library::load(&store)?.trusted(other_port, &other));
    Ok(())
}

#[test]
fn competing_pins_pending_replacements_and_invalid_records_fail_closed() -> Result<()> {
    use termferry_vault::Conflict;
    let pin = |host: &str, fp: String| {
        Record::new(Data::KnownHost(KnownHost {
            host: host.into(),
            port: 22,
            fingerprint: fp,
        }))
    };
    let first = pin("[2001:0db8::1]", fingerprint());
    let alternate = pin("2001:db8::1", format!("SHA256:C{}", "A".repeat(42)));
    let invalid = pin("demo.example", "not-a-valid-fingerprint".into());
    let store = Store::ephemeral()?;
    store.put_many(&[first.clone(), alternate, invalid])?;
    let state = snapshot(&store)?;
    assert!(state.trust.account_pins.is_empty());
    assert!(state.trust.pin_conflicts.contains("[2001:db8::1]:22"));
    assert!(state.trust.pin_conflicts.contains("demo.example:22"));
    assert!(!serde_json::to_string(&state)?.contains("not-a-valid"));
    let other = pin("new.example", fingerprint());
    let conflict = Conflict {
        id: first.id.clone(),
        local: Some(first),
        remote: Some(other),
    };
    let review = trust::Trust::new(&BTreeMap::new(), &[conflict], &Device::default());
    assert!(review.account_pins.is_empty());
    assert!(review.pin_conflicts.contains("new.example:22"));
    assert!(review.pin_conflicts.contains("[2001:db8::1]:22"));
    assert!(
        serde_json::to_value(review)?["knownHosts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|row| row["conflict"] == true)
    );
    Ok(())
}

#[test]
fn reusable_identity_metadata_has_public_values_only() -> Result<()> {
    use russh::keys::{PrivateKey, ssh_key::private::Ed25519Keypair};
    let store = Store::ephemeral()?;
    let private: PrivateKey = Ed25519Keypair::from_seed(&[7; 32]).into();
    let public = private.public_key().to_openssh()?;
    let record = Record::new(Data::Identity(Identity {
        label: "Shared".into(),
        kind: AuthKind::Key,
        password: "private-password".into(),
        passphrase: "private-passphrase".into(),
        private_key: "private-key".into(),
        public_key: format!("{public} private-comment"),
        ..Default::default()
    }));
    let id = mobile_id(&record.id).unwrap();
    let target = Record::new(Data::Host(Host {
        identity_id: Some(record.id.clone()),
        ..host("demo.example")
    }));
    let hid = mobile_id(&target.id).unwrap();
    store.put_many(&[record, target])?;
    let state = serde_json::to_value(snapshot(&store)?)?;
    assert!(!state.to_string().contains("private-"));
    assert_eq!(state["identities"][&hid], "key");
    assert_eq!(state["hostMeta"][&hid]["identityId"], id);
    assert_eq!(
        state["identityList"][0],
        json!({
            "id":id,"username":"","label":"Shared","kind":"key","available":true,
            "hostIds":[hid],"publicKey":public,"fingerprint":private.public_key().fingerprint(russh::keys::HashAlg::Sha256).to_string()
        })
    );
    let mut library = Library::load(&store)?;
    library.conflicts.insert(desktop_id(&id)?);
    assert_eq!(
        serde_json::to_value(library.project(&store))?["identityList"][0]["reason"],
        "conflict"
    );
    assert!(library.project(&store).identities.is_empty());
    Ok(())
}

#[test]
fn association_rejects_missing_fields_unusable_secrets_and_indirect_routes_atomically() -> Result<()>
{
    let store = Store::ephemeral()?;
    let key = Record::new(Data::Identity(Identity {
        label: "Available".into(),
        kind: AuthKind::Key,
        private_key: "hidden-key".into(),
        ..Default::default()
    }));
    let gateway = Record::new(Data::Host(Host {
        identity_id: Some(key.id.clone()),
        ..host("jump.example")
    }));
    let target = Record::new(Data::Host(Host {
        jump_id: Some(gateway.id.clone()),
        ..host("target.example")
    }));
    let empty = Record::new(Data::Identity(Identity::default()));
    let id = mobile_id(&gateway.id).unwrap();
    let target_id = mobile_id(&target.id).unwrap();
    let key_id = mobile_id(&key.id).unwrap();
    let empty_id = mobile_id(&empty.id).unwrap();
    store.put_many(&[gateway, target, key, empty])?;
    assert!(serde_json::from_value::<Association>(json!({"hostId":id})).is_err());
    let version = store.generation();
    for binding in [
        json!({"hostId":target_id, "identityId":key_id}),
        json!({"hostId":id,"identityId":empty_id}),
        json!({"hostId":id,"identityId":id}),
        json!({"hostId":id,"identityId":Uuid::new_v4().simple().to_string()}),
        json!({"hostId":"missing","identityId":null}),
    ] {
        let mut profile = snapshot(&store)?.data;
        profile.hosts[0].label = "must not commit".into();
        assert!(
            super::save(
                &store,
                profile,
                Some(serde_json::from_value(binding)?),
                None
            )
            .is_err()
        );
        assert_eq!(store.generation(), version);
    }
    let profile = snapshot(&store)?.data;
    let unlink = serde_json::from_value(json!({"hostId":id,"identityId":null}))?;
    super::save(&store, profile, Some(unlink), None)?;
    assert!(snapshot(&store)?.host_meta[&id].identity_id.is_none());
    assert!(snapshot(&store)?.identities.is_empty());
    Ok(())
}
