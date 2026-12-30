use super::*;

/// Compares attachment bytes across a save and reopen.
fn sha256(data: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

const PNG: &[u8] =
    b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x06\0\0\0\x1f\x15\xc4\x89";

fn create() -> (Session, String) {
    let s = Session::default();
    s.create("Features".into(), "123".into()).unwrap();
    let root = s.list_groups().unwrap()[0].id.clone();
    (s, root)
}

fn fields(pairs: &[(&str, &str)]) -> HashMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect()
}

fn entry<'a>(db: &'a Database, id: &str) -> keepass::db::EntryRef<'a> {
    db.entry(EntryId::from_uuid(uuid(id).unwrap())).unwrap()
}

/// Writes the session to a new file and opens that file in a new session.
fn reopen(s: &Session) -> (Session, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("features.kdbx");
    Session::default().copy_from(s, &path).unwrap();
    let opened = Session::default();
    assert!(
        opened
            .open_vault(&path, Some("123".into()), None)
            .unwrap()
            .editable
    );
    (opened, dir)
}

fn new_card(s: &Session, root: &str) -> String {
    s.update_entry(
        None,
        root.into(),
        EntryChanges {
            fields: fields(&[
                ("Title", "Test card"),
                ("UserName", ""),
                ("Cardholder", "TEST HOLDER"),
                ("Card Number", "0004 1111 1111 1111"),
                ("Expiry Date", "08/29"),
                ("CVV/CVC", "012"),
                ("PIN", "0042"),
                ("Bank", "Test Bank"),
                ("Branch", "public"),
                ("Code word", "hidden"),
            ]),
            protection: [("Code word".to_string(), true)].into(),
            template: Some(CARD_TEMPLATE.into()),
            ..Default::default()
        },
    )
    .unwrap()
}

#[test]
fn a_card_keeps_values_protection_and_marker_through_a_file() {
    let (s, root) = create();
    let id = new_card(&s, &root);
    // The same field names without the marker are an ordinary entry.
    let plain = s
        .save_entry(
            None,
            root.clone(),
            fields(&[("Title", "Plain"), ("Card Number", "1234"), ("PIN", "1")]),
        )
        .unwrap();
    let (s, _dir) = reopen(&s);
    let card = s.get_entry(&id).unwrap();
    assert_eq!(card.template.as_deref(), Some(CARD_TEMPLATE));
    let masked: Vec<_> = card
        .fields
        .iter()
        .filter(|f| f.value.is_none())
        .map(|f| f.name.as_str())
        .collect();
    assert_eq!(masked, ["Card Number", "Code word", "CVV/CVC", "PIN"]);
    assert_eq!(s.reveal(&id, "Card Number").unwrap(), "0004 1111 1111 1111");
    assert_eq!(s.reveal(&id, "CVV/CVC").unwrap(), "012");
    assert_eq!(s.reveal(&id, "PIN").unwrap(), "0042");
    assert_eq!(s.reveal(&id, "Code word").unwrap(), "hidden");
    let shown = |name: &str| {
        card.fields
            .iter()
            .find(|f| f.name == name)
            .and_then(|f| f.value.clone())
    };
    assert_eq!(shown("Expiry Date").as_deref(), Some("08/29"));
    assert_eq!(shown("Branch").as_deref(), Some("public"));
    s.read(|db| {
        let e = entry(db, &id);
        for name in ["Card Number", "CVV/CVC", "PIN", "Code word"] {
            assert!(e.fields[name].is_protected(), "{name}");
        }
        for name in ["Cardholder", "Expiry Date", "Bank", "Branch", "Title"] {
            assert!(!e.fields[name].is_protected(), "{name}");
        }
        assert_eq!(e.icon(), Some(&Icon::BuiltIn(66)));
        assert_eq!(e.autotype.as_ref().map(|a| a.enabled), Some(false));
        let p = entry(db, &plain);
        assert!(!p.fields["Card Number"].is_protected() && !p.fields["PIN"].is_protected());
        Ok(())
    })
    .unwrap();
    let plain = s.get_entry(&plain).unwrap();
    assert!(plain.template.is_none());
    assert_eq!(plain.fields.iter().filter(|f| f.value.is_none()).count(), 0);

    // A card secret cannot be unprotected; an ordinary field can.
    s.update_entry(
        Some(id.clone()),
        root.clone(),
        EntryChanges {
            protection: [("PIN".to_string(), false), ("Code word".to_string(), false)].into(),
            ..Default::default()
        },
    )
    .unwrap();
    s.read(|db| {
        let e = entry(db, &id);
        assert!(e.fields["PIN"].is_protected() && !e.fields["Code word"].is_protected());
        assert_eq!(e.fields["Code word"].get(), "hidden");
        Ok(())
    })
    .unwrap();
    // The template is only for a new entry.
    let again = EntryChanges {
        template: Some(CARD_TEMPLATE.into()),
        ..Default::default()
    };
    assert_eq!(
        s.update_entry(Some(id), root, again).err(),
        Some(Error::Invalid)
    );
}

#[test]
fn custom_fields_are_renamed_removed_and_checked() {
    let (s, root) = create();
    let id = s
        .update_entry(
            None,
            root.clone(),
            EntryChanges {
                fields: fields(&[
                    ("Title", "Fields"),
                    ("Secret", "s"),
                    ("E-mail", "test@example.com"),
                ]),
                protection: [("Secret".to_string(), true)].into(),
                ..Default::default()
            },
        )
        .unwrap();
    let names: Vec<_> = s
        .get_entry(&id)
        .unwrap()
        .fields
        .into_iter()
        .map(|f| f.name)
        .collect();
    assert_eq!(names, ["E-mail", "Secret"]);
    let change = |c: EntryChanges| s.update_entry(Some(id.clone()), root.clone(), c);
    // Renaming a protected field keeps a value the editor never saw.
    change(EntryChanges {
        renamed: [("Secret".to_string(), "Token".to_string())].into(),
        ..Default::default()
    })
    .unwrap();
    assert_eq!(s.reveal(&id, "Token").unwrap(), "s");
    for bad in [
        EntryChanges {
            fields: fields(&[("title", "x")]),
            ..Default::default()
        },
        EntryChanges {
            fields: fields(&[(" ", "x")]),
            ..Default::default()
        },
        EntryChanges {
            removed: vec!["Notes".into()],
            ..Default::default()
        },
        EntryChanges {
            renamed: [("Token".to_string(), "URL".to_string())].into(),
            ..Default::default()
        },
    ] {
        assert_eq!(change(bad).err(), Some(Error::Invalid));
    }
    assert_eq!(
        change(EntryChanges {
            fields: fields(&[("TOKEN", "x")]),
            ..Default::default()
        })
        .err(),
        Some(Error::Exists)
    );
    assert_eq!(
        change(EntryChanges {
            removed: vec!["Missing".into()],
            ..Default::default()
        })
        .err(),
        Some(Error::NotFound)
    );
    change(EntryChanges {
        removed: vec!["Token".into()],
        ..Default::default()
    })
    .unwrap();
    assert_eq!(s.reveal(&id, "Token").err(), Some(Error::NotFound));
    // Every successful change above is one history version; failures none.
    assert_eq!(s.history(&id).unwrap().len(), 2);
}

#[test]
fn history_shows_what_changed_without_secret_values() {
    let (s, root) = create();
    let id = s
        .save_entry(
            None,
            root.clone(),
            fields(&[
                ("Title", "One"),
                ("Password", "old-secret"),
                ("URL", "https://a.example"),
            ]),
        )
        .unwrap();
    s.add_attachment(&id, "note.txt", b"first".to_vec())
        .unwrap();
    s.update_entry(
        Some(id.clone()),
        root.clone(),
        EntryChanges {
            fields: fields(&[
                ("Title", "Two"),
                ("Password", "new-secret"),
                ("Hidden", "h"),
            ]),
            protection: [("Hidden".to_string(), true)].into(),
            ..Default::default()
        },
    )
    .unwrap();
    s.remove_attachment(&id, "note.txt").unwrap();
    s.set_icon(
        &id,
        IconChoice::Image {
            data: PNG.to_vec(),
            name: None,
        },
    )
    .unwrap();

    let versions = s.history(&id).unwrap();
    assert_eq!(versions.len(), 4);
    assert!(
        versions.windows(2).all(|w| w[0].index > w[1].index),
        "newest first"
    );
    let first = versions.last().unwrap();
    assert_eq!(first.title, "One");
    let text = format!(
        "{:?}",
        versions.iter().flat_map(|v| &v.changes).collect::<Vec<_>>()
    );
    assert!(
        !text.contains("old-secret") && !text.contains("new-secret") && !text.contains("\"h\""),
        "{text}"
    );
    let changes: Vec<_> = first
        .changes
        .iter()
        .map(|c| {
            (
                c.kind,
                c.name.as_str(),
                c.before.as_deref(),
                c.after.as_deref(),
                c.secret,
            )
        })
        .collect();
    assert_eq!(
        changes,
        [
            (ChangeKind::Field, "Title", Some("One"), Some("Two"), false),
            (ChangeKind::Field, "Password", Some(""), Some(""), true),
            (ChangeKind::Field, "Hidden", None, Some(""), true),
            (
                ChangeKind::Icon,
                "Icon",
                Some("standard:0"),
                Some("custom"),
                false
            ),
        ]
    );
    // The newest version differs only in the icon.
    let newest = &versions[0];
    assert_eq!(newest.changes.len(), 1);
    assert_eq!(newest.changes[0].kind, ChangeKind::Icon);
    assert_eq!(newest.changes[0].before.as_deref(), Some("standard:0"));
    assert_eq!(newest.changes[0].after.as_deref(), Some("custom"));
    // The version with the attachment reports it, by size.
    let attached = &versions[2];
    let file = attached
        .changes
        .iter()
        .find(|c| c.kind == ChangeKind::Attachment)
        .unwrap();
    assert_eq!(
        (file.before.as_deref(), file.after.as_deref()),
        (Some("5"), None)
    );
}

#[test]
fn restoring_a_version_brings_back_fields_attachments_and_icon() {
    let (s, root) = create();
    let id = new_card(&s, &root);
    s.add_attachment(&id, "scan.bin", vec![7; 3000]).unwrap();
    s.set_icon(
        &id,
        IconChoice::Image {
            data: PNG.to_vec(),
            name: Some("example.com".into()),
        },
    )
    .unwrap();
    let before = s.history(&id).unwrap().len();
    s.update_entry(
        Some(id.clone()),
        root.clone(),
        EntryChanges {
            fields: fields(&[("PIN", "9999"), ("Title", "Changed")]),
            ..Default::default()
        },
    )
    .unwrap();
    s.remove_attachment(&id, "scan.bin").unwrap();
    s.set_icon(&id, IconChoice::Standard(12)).unwrap();
    assert!(s.get_entry(&id).unwrap().attachments.is_empty());

    let (s, _dir) = reopen(&s);
    let target = s
        .history(&id)
        .unwrap()
        .into_iter()
        .find(|v| v.index as usize == before)
        .unwrap();
    assert_eq!(target.title, "Test card");
    s.restore_version(&id, target.index).unwrap();
    let (s, _dir2) = reopen(&s);
    let restored = s.get_entry(&id).unwrap();
    assert_eq!(restored.row.title, "Test card");
    assert_eq!(s.reveal(&id, "PIN").unwrap(), "0042");
    assert_eq!(restored.attachments.len(), 1);
    assert!(restored.row.custom_icon.is_some());
    s.read(|db| {
        let e = entry(db, &id);
        assert!(e.fields["PIN"].is_protected() && e.fields["Card Number"].is_protected());
        let (_, file) = e.attachments_named().next().unwrap();
        assert_eq!(sha256(file.data.get()), sha256(&[7; 3000]));
        assert_eq!(e.custom_icon().unwrap().data, PNG);
        // The card's standard icon stays for clients without custom icons.
        assert_eq!(e.fallback_icon(), Some(66));
        assert_eq!(
            e.custom_icon().unwrap().name.as_deref(),
            Some("example.com")
        );
        // The state before the restore is now the newest version.
        let newest = e.history.as_ref().unwrap().get_entries().last().unwrap();
        assert_eq!(newest.fields["Title"].get(), "Changed");
        assert_eq!(newest.icon(), Some(&Icon::BuiltIn(12)));
        Ok(())
    })
    .unwrap();
    assert_eq!(s.restore_version(&id, 99).err(), Some(Error::NotFound));
}

#[test]
fn attachments_are_named_safely_and_survive_a_file() {
    let (s, root) = create();
    let id = s
        .save_entry(None, root, fields(&[("Title", "Files")]))
        .unwrap();
    let data: Vec<u8> = (0..=255u8).cycle().take(70_000).collect();
    assert_eq!(
        s.add_attachment(&id, "report.pdf", data.clone()).unwrap(),
        "report.pdf"
    );
    assert_eq!(
        s.add_attachment(&id, "REPORT.pdf", b"2".to_vec()).unwrap(),
        "REPORT (2).pdf"
    );
    assert_eq!(
        s.add_attachment(&id, ".env", b"3".to_vec()).unwrap(),
        ".env"
    );
    assert_eq!(
        s.add_attachment(&id, ".ENV", b"4".to_vec()).unwrap(),
        ".ENV (2)"
    );
    for bad in ["", "  ", "a/b", "a\\b", "a\u{7}b", &"x".repeat(256)] {
        assert_eq!(
            s.add_attachment(&id, bad, vec![]).err(),
            Some(Error::Invalid),
            "{bad:?}"
        );
        assert_eq!(
            s.rename_attachment(&id, ".env", bad).err(),
            Some(Error::Invalid)
        );
    }
    assert_eq!(
        s.rename_attachment(&id, ".env", "Report.PDF").err(),
        Some(Error::Exists)
    );
    assert_eq!(
        s.rename_attachment(&id, "missing", "x").err(),
        Some(Error::NotFound)
    );
    s.rename_attachment(&id, "report.pdf", "Report.pdf")
        .unwrap();
    s.rename_attachment(&id, ".ENV (2)", "env.txt").unwrap();
    s.remove_attachment(&id, ".env").unwrap();
    assert_eq!(
        s.remove_attachment(&id, ".env").err(),
        Some(Error::NotFound)
    );
    let names: Vec<_> = s
        .get_entry(&id)
        .unwrap()
        .attachments
        .into_iter()
        .map(|a| (a.name, a.size))
        .collect();
    assert_eq!(
        names,
        [
            ("env.txt".to_string(), 1),
            ("REPORT (2).pdf".into(), 1),
            ("Report.pdf".into(), 70_000)
        ]
    );

    let (s, dir) = reopen(&s);
    let out = dir.path().join("exported.pdf");
    std::fs::write(&out, b"old contents").unwrap();
    s.export_attachment(&id, "Report.pdf", &out, &[]).unwrap();
    assert_eq!(sha256(&std::fs::read(&out).unwrap()), sha256(&data));
    // The removed attachment is still in the version before its removal.
    s.read(|db| {
        let e = entry(db, &id);
        let history = e.history.as_ref().unwrap().get_entries();
        assert!(history.len() >= 7);
        let last = e.historical(history.len() - 1).unwrap();
        assert_eq!(last.attachment_by_name(".env").unwrap().data.get(), b"3");
        Ok(())
    })
    .unwrap();

    let root = dir.path().join("previews");
    let file = s.preview_attachment(&id, "Report.pdf", &root).unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), data);
    storage::preview::discard(&root, &file).unwrap();
    assert!(!file.exists());
    s.lock();
    assert_eq!(
        s.preview_attachment(&id, "Report.pdf", &root).err(),
        Some(Error::Closed)
    );
    assert_eq!(
        s.export_attachment(&id, "Report.pdf", &out, &[]).err(),
        Some(Error::Closed)
    );
}

#[test]
fn custom_icons_are_shared_checked_and_kept_while_history_uses_them() {
    let (s, root) = create();
    let a = s
        .save_entry(None, root.clone(), fields(&[("Title", "A")]))
        .unwrap();
    let b = s
        .save_entry(None, root.clone(), fields(&[("Title", "B")]))
        .unwrap();
    assert_eq!(
        s.set_icon(&a, IconChoice::Standard(69)).err(),
        Some(Error::Invalid)
    );
    s.set_icon(&a, IconChoice::Standard(68)).unwrap();
    for bad in [
        b"not an image".to_vec(),
        vec![],
        [PNG, &vec![0; MAX_ICON_BYTES]].concat(),
    ] {
        assert_eq!(
            s.set_icon(
                &a,
                IconChoice::Image {
                    data: bad,
                    name: None
                }
            )
            .err(),
            Some(Error::Invalid)
        );
    }
    let svg = b"\xef\xbb\xbf <?xml version=\"1.0\"?><svg xmlns=\"http://www.w3.org/2000/svg\"/>";
    assert_eq!(image_type(svg), Some("image/svg+xml"));
    assert_eq!(image_type(b"<svgfoo>"), None);
    let icon = s
        .set_icon(
            &a,
            IconChoice::Image {
                data: PNG.to_vec(),
                name: None,
            },
        )
        .unwrap()
        .unwrap();
    // The same bytes are stored once.
    let shared = s
        .set_icon(
            &b,
            IconChoice::Image {
                data: PNG.to_vec(),
                name: None,
            },
        )
        .unwrap()
        .unwrap();
    assert_eq!(icon, shared);
    assert_eq!(s.custom_icon_data(&icon).unwrap(), PNG);
    assert_eq!(
        s.set_icon(&b, IconChoice::Existing(icon.clone())).unwrap(),
        Some(icon.clone())
    );
    assert_eq!(
        s.set_icon(&b, IconChoice::Existing("nope".into())).err(),
        Some(Error::NotFound)
    );
    let rows = s.list_entries(&root, 0, 10).unwrap();
    assert!(
        rows.iter()
            .all(|r| r.custom_icon.as_deref() == Some(icon.as_str()))
    );

    // Both entries leave the icon, but their history still uses it.
    s.set_icon(&a, IconChoice::Standard(1)).unwrap();
    s.set_icon(&b, IconChoice::Standard(1)).unwrap();
    assert!(s.custom_icon_data(&icon).is_ok());
    // Once every version that used it is trimmed, it is removed and
    // recorded as deleted.
    for i in 0..MAX_HISTORY {
        for id in [&a, &b] {
            s.save_entry(
                Some(id.clone()),
                root.clone(),
                fields(&[("Title", &format!("edit {i}"))]),
            )
            .unwrap();
        }
    }
    assert_eq!(s.custom_icon_data(&icon).err(), Some(Error::NotFound));
    s.read(|db| {
        assert_eq!(db.num_custom_icons(), 0);
        assert!(db.deleted_objects.contains_key(&uuid(&icon)?));
        Ok(())
    })
    .unwrap();
}

#[test]
fn deleted_versions_take_their_files_and_icons_with_them() {
    let (s, root) = create();
    let id = s
        .save_entry(None, root.clone(), fields(&[("Title", "0")]))
        .unwrap();
    let title = |title: &str| {
        let changed = fields(&[("Title", title)]);
        s.save_entry(Some(id.clone()), root.clone(), changed)
            .unwrap();
    };
    s.add_attachment(&id, "a.txt", b"only once".to_vec())
        .unwrap();
    let image = IconChoice::Image {
        data: PNG.to_vec(),
        name: None,
    };
    let icon = s.set_icon(&id, image).unwrap().unwrap();
    title("1");
    s.remove_attachment(&id, "a.txt").unwrap();
    s.set_icon(&id, IconChoice::Standard(1)).unwrap();
    title("2");
    let state = |s: &Session| -> Vec<(u32, String)> {
        let versions = s.history(&id).unwrap();
        versions.into_iter().map(|v| (v.index, v.title)).collect()
    };
    let titles = |s: &Session| -> Vec<String> { state(s).into_iter().map(|v| v.1).collect() };
    let files = |s: &Session| s.read(|db| Ok(db.num_attachments())).unwrap();
    assert_eq!(titles(&s), ["1", "1", "1", "0", "0", "0"]);
    assert_eq!(files(&s), 1);

    assert_eq!(s.delete_versions(&id, Some(6)).err(), Some(Error::NotFound));
    assert_eq!(state(&s).len(), 6);
    let modified = s.get_entry(&id).unwrap().row.modified_ms;
    // The oldest one, then the newest: the order of the rest stays.
    s.delete_versions(&id, Some(0)).unwrap();
    assert_eq!(titles(&s), ["1", "1", "1", "0", "0"]);
    s.delete_versions(&id, Some(4)).unwrap();
    assert_eq!(titles(&s), ["1", "1", "0", "0"]);
    // Other versions still use both.
    assert_eq!(files(&s), 1);
    assert!(s.custom_icon_data(&icon).is_ok());
    let (again, _dir) = reopen(&s);
    assert_eq!(state(&again), state(&s));

    s.delete_versions(&id, None).unwrap();
    assert_eq!(files(&s), 0);
    assert_eq!(s.custom_icon_data(&icon).err(), Some(Error::NotFound));
    let (again, _dir) = reopen(&s);
    assert!(state(&again).is_empty());
    assert_eq!(files(&again), 0);
    let detail = again.get_entry(&id).unwrap();
    assert_eq!((detail.row.title.as_str(), detail.row.icon), ("2", 1));
    assert_eq!(detail.row.modified_ms, modified);
    // Nothing is left to delete, and history begins anew.
    let revision = s.save_status().unwrap().revision;
    s.delete_versions(&id, None).unwrap();
    assert_eq!(s.save_status().unwrap().revision, revision);
    title("3");
    assert_eq!(titles(&s), ["2"]);
    s.relocate(id.clone(), false, Action::Trash).unwrap();
    assert_eq!(s.delete_versions(&id, None).err(), Some(Error::Invalid));
}

#[test]
fn restoring_a_version_whose_icon_is_gone_uses_a_standard_icon() {
    let (s, root) = create();
    let id = s
        .save_entry(None, root.clone(), fields(&[("Title", "A")]))
        .unwrap();
    let icon = s
        .set_icon(
            &id,
            IconChoice::Image {
                data: PNG.to_vec(),
                name: None,
            },
        )
        .unwrap()
        .unwrap();
    s.set_icon(&id, IconChoice::Standard(5)).unwrap();
    // Another client removed the icon but left the history pointing at it.
    s.change(|db| {
        let id = db.iter_all_custom_icons().next().unwrap().id();
        db.custom_icon_mut(id).unwrap().remove();
        Ok(((), true))
    })
    .unwrap();
    let version = s.history(&id).unwrap()[0].index;
    s.restore_version(&id, version).unwrap();
    let detail = s.get_entry(&id).unwrap();
    assert_eq!(detail.row.custom_icon, None);
    assert!(s.custom_icon_data(&icon).is_err());
    let (s, _dir) = reopen(&s);
    assert_eq!(s.get_entry(&id).unwrap().row.icon, 0);
}

#[test]
fn entries_in_the_recycle_bin_do_not_change() {
    let (s, root) = create();
    let id = s.save_entry(None, root, fields(&[("Title", "A")])).unwrap();
    s.add_attachment(&id, "a.txt", b"a".to_vec()).unwrap();
    s.relocate(id.clone(), false, Action::Trash).unwrap();
    assert_eq!(
        s.add_attachment(&id, "b.txt", vec![]).err(),
        Some(Error::Invalid)
    );
    assert_eq!(
        s.set_icon(&id, IconChoice::Standard(1)).err(),
        Some(Error::Invalid)
    );
    assert_eq!(s.restore_version(&id, 0).err(), Some(Error::Invalid));
    assert_eq!(
        s.remove_attachment(&id, "a.txt").err(),
        Some(Error::Invalid)
    );
    // Reading and exporting stay possible.
    assert_eq!(s.history(&id).unwrap().len(), 1);
    let dir = tempfile::tempdir().unwrap();
    s.export_attachment(&id, "a.txt", &dir.path().join("a.txt"), &[])
        .unwrap();
}

#[test]
fn unique_names_follow_kivarion_1_8() {
    let taken = |names: &[&str]| names.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert_eq!(unique_attachment_name(&taken(&[]), "a.txt"), "a.txt");
    assert_eq!(
        unique_attachment_name(&taken(&["A.TXT", "a (2).txt"]), "a.txt"),
        "a (3).txt"
    );
    assert_eq!(
        unique_attachment_name(&taken(&["archive.tar.gz"]), "archive.tar.gz"),
        "archive.tar (2).gz"
    );
    assert_eq!(
        unique_attachment_name(&taken(&["README"]), "readme"),
        "readme (2)"
    );
}

/// Everything an edit may touch, to compare before and after a refusal.
fn state_of(s: &Session, id: &str) -> (Entry, usize, u64) {
    let entry = s
        .read(|db| Ok(((*entry(db, id)).clone(), db.num_entries())))
        .unwrap();
    (entry.0, entry.1, s.save_status().unwrap().revision)
}

#[test]
fn a_refused_edit_leaves_the_entry_as_it_was() {
    let (s, root) = create();
    let id = s
        .update_entry(
            None,
            root.clone(),
            EntryChanges {
                fields: fields(&[("Title", "Example"), ("A", "first"), ("B", "second")]),
                protection: [("B".to_string(), true)].into(),
                ..Default::default()
            },
        )
        .unwrap();
    let rename = |pairs: &[(&str, &str)]| -> HashMap<String, String> { fields(pairs) };
    let before = state_of(&s, &id);
    for (bad, error) in [
        (
            EntryChanges {
                renamed: rename(&[("A", "B")]),
                ..Default::default()
            },
            Error::Exists,
        ),
        (
            EntryChanges {
                renamed: rename(&[("A", "C"), ("B", "C")]),
                ..Default::default()
            },
            Error::Exists,
        ),
        (
            EntryChanges {
                renamed: rename(&[("A", "b")]),
                ..Default::default()
            },
            Error::Exists,
        ),
        (
            EntryChanges {
                removed: vec!["A".into()],
                renamed: rename(&[("Missing", "C")]),
                ..Default::default()
            },
            Error::NotFound,
        ),
        // Found out last, after every other change was worked out.
        (
            EntryChanges {
                fields: fields(&[("Title", "Changed")]),
                removed: vec!["A".into()],
                protection: [("Missing".to_string(), true)].into(),
                ..Default::default()
            },
            Error::NotFound,
        ),
    ] {
        let result = s.update_entry(Some(id.clone()), root.clone(), bad);
        assert_eq!(result.err(), Some(error));
        assert!(state_of(&s, &id) == before);
    }
    // A refused new entry is not left behind either.
    for bad in [
        EntryChanges {
            fields: fields(&[("Field", "1"), ("FIELD", "2")]),
            ..Default::default()
        },
        EntryChanges {
            fields: fields(&[("Title", "New")]),
            renamed: rename(&[("Missing", "C")]),
            template: Some(CARD_TEMPLATE.into()),
            ..Default::default()
        },
    ] {
        assert!(s.update_entry(None, root.clone(), bad).is_err());
        assert!(state_of(&s, &id) == before);
    }
}

#[test]
fn renames_may_take_names_that_other_renames_give_up() {
    // The map has a random order each time; both must always work.
    for _ in 0..16 {
        let (s, root) = create();
        let id = s
            .update_entry(
                None,
                root.clone(),
                EntryChanges {
                    fields: fields(&[("A", "first"), ("B", "second")]),
                    protection: [("B".to_string(), true)].into(),
                    ..Default::default()
                },
            )
            .unwrap();
        let rename = |pairs: &[(&str, &str)]| {
            s.update_entry(
                Some(id.clone()),
                root.clone(),
                EntryChanges {
                    renamed: fields(pairs),
                    ..Default::default()
                },
            )
            .unwrap();
        };
        let value = |name: &str| {
            s.read(|db| {
                let value = entry(db, &id).fields.get(name).cloned();
                Ok(value.map(|v| (v.get().clone(), v.is_protected())))
            })
            .unwrap()
        };
        rename(&[("B", "C"), ("A", "B")]);
        assert_eq!(value("A"), None);
        assert_eq!(value("B"), Some(("first".into(), false)));
        assert_eq!(value("C"), Some(("second".into(), true)));
        rename(&[("B", "C"), ("C", "B")]);
        assert_eq!(value("B"), Some(("second".into(), true)));
        assert_eq!(value("C"), Some(("first".into(), false)));
    }
}

#[test]
fn rows_carry_the_dates_the_list_is_sorted_by() {
    let day = |d: u64| keepass::db::Times::epoch() + std::time::Duration::from_secs(d * 86_400);
    let mut db = Database::new();
    let root = db.root().id().uuid().to_string();
    let mut group = db.root_mut();
    let mut entry = group.add_entry();
    entry.set_unprotected("Title", "Dated");
    entry.times.creation = Some(day(1));
    entry.times.last_modification = Some(day(2));
    let id = entry.id().uuid().to_string();
    let mut bare = group.add_entry();
    bare.set_unprotected("Title", "Undated");
    bare.times.creation = None;
    bare.times.last_modification = None;
    let s = Session::default();
    s.open_with(|| Ok(Workspace::new(db, None, None))).unwrap();
    let ms = |d| Some(day(d).and_utc().timestamp_millis());
    for rows in [
        s.list_entries(&root, 0, 10).unwrap(),
        s.search("dated").unwrap(),
    ] {
        let dates: Vec<_> = rows.iter().map(|r| (r.created_ms, r.modified_ms)).collect();
        assert_eq!(dates, [(ms(1), ms(2)), (None, None)]);
    }
    assert_eq!(s.get_entry(&id).unwrap().row.created_ms, ms(1));
}

#[test]
fn a_group_reports_its_custom_icon() {
    let (s, root) = create();
    assert_eq!(s.list_groups().unwrap()[0].custom_icon, None);
    let icon = s
        .change(|db| {
            let id = GroupId::from_uuid(uuid(&root)?);
            let mut group = db.group_mut(id).ok_or(Error::NotFound)?;
            let icon = group.set_icon_custom_new(PNG.to_vec()).id();
            Ok((icon.uuid().to_string(), true))
        })
        .unwrap();
    let (opened, _dir) = reopen(&s);
    let group = &opened.list_groups().unwrap()[0];
    assert_eq!(group.custom_icon.as_deref(), Some(icon.as_str()));
    assert_eq!(opened.custom_icon_data(&icon).unwrap(), PNG);
}

#[test]
fn an_edit_changes_fields_and_attachments_in_one_step() {
    let (s, root) = create();
    let file = |name: &str, data: &[u8]| (name.to_string(), Zeroizing::new(data.to_vec()));
    let names = |s: &Session, id: &str| -> Vec<String> {
        let list = s.get_entry(id).unwrap().attachments;
        list.into_iter().map(|a| a.name).collect()
    };
    // A new entry takes its files at once, without a history version.
    let id = s
        .update_entry(
            None,
            root.clone(),
            EntryChanges {
                fields: fields(&[("Title", "A")]),
                attached: vec![file("old.txt", b"old"), file("keep.txt", b"keep")],
                ..Default::default()
            },
        )
        .unwrap();
    assert_eq!(names(&s, &id), ["keep.txt", "old.txt"]);
    assert_eq!(s.get_entry(&id).unwrap().history_count, 0);

    // Refused edits change neither the fields nor the files.
    let revision = s.save_status().unwrap().revision;
    let edit = |changes| s.update_entry(Some(id.clone()), root.clone(), changes);
    let refused = [
        (
            vec!["missing".to_string()],
            file("new.txt", b""),
            Error::NotFound,
        ),
        (
            vec!["old.txt".to_string()],
            file("a/b", b""),
            Error::Invalid,
        ),
    ];
    for (detached, attached, error) in refused {
        let result = edit(EntryChanges {
            fields: fields(&[("Title", "B")]),
            detached,
            attached: vec![attached],
            ..Default::default()
        });
        assert_eq!(result.err(), Some(error));
    }
    assert_eq!(s.get_entry(&id).unwrap().row.title, "A");
    assert_eq!(names(&s, &id), ["keep.txt", "old.txt"]);
    assert_eq!(s.save_status().unwrap().revision, revision);

    // One revision and one version; a name given up is free, a taken one
    // gets a number.
    edit(EntryChanges {
        fields: fields(&[("Title", "B")]),
        detached: vec!["old.txt".into()],
        attached: vec![file("old.txt", b"new"), file("KEEP.txt", b"second")],
        ..Default::default()
    })
    .unwrap();
    assert_eq!(s.save_status().unwrap().revision, revision + 1);
    let (s, _dir) = reopen(&s);
    let detail = s.get_entry(&id).unwrap();
    assert_eq!((detail.row.title.as_str(), detail.history_count), ("B", 1));
    assert_eq!(names(&s, &id), ["KEEP (2).txt", "keep.txt", "old.txt"]);
    let data = |name: &str| s.attachment_data(&id, name).unwrap().to_vec();
    assert_eq!(data("old.txt"), b"new");
    assert_eq!(data("KEEP (2).txt"), b"second");
    // The version before the edit still has the removed file.
    s.restore_version(&id, s.history(&id).unwrap()[0].index)
        .unwrap();
    assert_eq!(names(&s, &id), ["keep.txt", "old.txt"]);
    assert_eq!(*s.attachment_data(&id, "old.txt").unwrap(), b"old");
}
