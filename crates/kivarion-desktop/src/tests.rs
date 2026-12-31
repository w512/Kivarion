//! The window without a screen, on copies of the public fixtures.
use crate::{
    CloseWindow, CopyPassword, CopyUsername, EditEntry, Lock, NewDatabase, NewEntry, OpenSettings,
    SaveEntry, ShowLicenses, bind,
    desk::Desk,
    edit::Text,
    extra::Panel,
    guard::Activity,
    model::Order,
    settings::Settings,
    site::Source,
    sparkle::Install,
    touch::{Keeper, Refusal},
    view::View,
};
use gpui::{
    AppContext as _, ClipboardItem, Entity, Modifiers, MouseButton, MouseDownEvent, MouseUpEvent,
    TestAppContext, VisualTestContext, point, px, size,
};
use gpui_component::Root;
use kivarion_core::{Action, IconChoice, Problem, Session};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    rc::Rc,
    sync::{Arc, Mutex},
    time::Duration,
};
use zeroize::Zeroizing;

struct Bench {
    dir: tempfile::TempDir,
    desk: Entity<Desk>,
}

fn copy(dir: &tempfile::TempDir, name: &str) -> PathBuf {
    let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/../../fixtures/");
    let path = dir.path().join(name);
    std::fs::copy(format!("{fixtures}{name}"), &path).unwrap();
    path
}

/// An empty KDBX 4.1 database.
fn fresh(dir: &tempfile::TempDir) -> PathBuf {
    let (new, file) = (Session::default(), Session::default());
    new.create("Example".into(), "123".into()).unwrap();
    let path = dir.path().join("Example.kdbx");
    file.copy_from(&new, &path).unwrap();
    path
}

fn start<'a>(name: &str, cx: &'a mut TestAppContext) -> (Bench, &'a mut VisualTestContext) {
    // A key derivation takes real time on another thread.
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_component::init(cx);
        crate::look::init(cx);
        bind(cx);
    });
    let dir = tempfile::tempdir().unwrap();
    let file = if name.is_empty() {
        fresh(&dir)
    } else {
        copy(&dir, name)
    };
    let mut desk = None;
    let (_, cx) = cx.add_window_view(|w, cx| {
        let view = cx.new(|cx| Desk::new(Some(file), w, cx));
        desk = Some(view.clone());
        Root::new(view, w, cx)
    });
    cx.update(|w, _| w.activate_window());
    cx.run_until_parked();
    let desk = desk.unwrap();
    (Bench { dir, desk }, cx)
}

impl Bench {
    fn password(&self, text: &str, cx: &mut VisualTestContext) {
        self.desk.update_in(cx, |d, w, cx| {
            d.password
                .update(cx, |input, cx| input.set_value(text.to_owned(), w, cx))
        });
    }

    fn unlock(&self, text: &str, cx: &mut VisualTestContext) {
        self.password(text, cx);
        self.desk.update_in(cx, |d, w, cx| d.unlock(w, cx));
        cx.run_until_parked();
    }

    fn unlocked<'a>(name: &str, cx: &'a mut TestAppContext) -> (Self, &'a mut VisualTestContext) {
        let (bench, cx) = start(name, cx);
        bench.unlock("123", cx);
        assert!(bench.read(cx, |d| d.browser.is_some()));
        (bench, cx)
    }

    /// Types into a field of the editor the way a person does.
    fn type_in(&self, field: &str, text: &str, cx: &mut VisualTestContext) {
        self.desk.update_in(cx, |d, w, cx| {
            let editor = d.browser.as_ref().unwrap().editor.as_ref().unwrap();
            match editor.input(field).unwrap() {
                Text::Line(line) => line.update(cx, |line, cx| line.focus(w, cx)),
                Text::Area(area) => area.update(cx, |area, cx| area.focus(w, cx)),
            }
        });
        cx.run_until_parked();
        cx.simulate_input(text);
        cx.run_until_parked();
    }

    fn add(&self, title: &str, password: &str, cx: &mut VisualTestContext) {
        cx.dispatch_action(NewEntry);
        cx.run_until_parked();
        self.type_in("Title", title, cx);
        self.type_in("Password", password, cx);
        cx.dispatch_action(SaveEntry);
        cx.run_until_parked();
    }

    fn answer(&self, title: &str, choice: usize, cx: &mut VisualTestContext) {
        self.desk.update_in(cx, |d, w, cx| {
            assert_eq!(d.prompt.as_ref().expect("a question").title, title);
            d.answer(choice, w, cx);
        });
        cx.run_until_parked();
    }

    fn session(&self, cx: &mut VisualTestContext) -> std::sync::Arc<Session> {
        self.read(cx, |d| d.browser.as_ref().unwrap().session.clone())
    }

    fn titles(&self, cx: &mut VisualTestContext) -> Vec<String> {
        self.read(cx, |d| {
            let rows = &d.browser.as_ref().unwrap().rows;
            rows.iter().map(|r| r.title.clone()).collect()
        })
    }

    fn read<T>(&self, cx: &mut VisualTestContext, f: impl FnOnce(&Desk) -> T) -> T {
        self.desk.read_with(cx, |d, _| f(d))
    }

    fn search(&self, text: &str, cx: &mut VisualTestContext) {
        cx.simulate_keystrokes(if cfg!(target_os = "macos") {
            "cmd-f"
        } else {
            "ctrl-f"
        });
        cx.run_until_parked();
        cx.simulate_input(text);
        // The delay starts once the task has run up to it.
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_millis(200));
        cx.run_until_parked();
    }
}

#[gpui::test]
fn a_database_is_read_searched_and_locked(cx: &mut TestAppContext) {
    let (bench, cx) = start("TestDatabase.kdbx", cx);
    let file = bench.dir.path().join("TestDatabase.kdbx");
    let before = std::fs::read(&file).unwrap();
    bench.unlock("wrong", cx);
    assert!(bench.read(cx, |d| d.browser.is_none() && d.error.is_some()));

    bench.unlock("123", cx);
    let (session, all) = bench.read(cx, |d| {
        let b = d.browser.as_ref().unwrap();
        // Nothing opens by itself in a plain list.
        assert!(d.error.is_none() && b.detail.is_none() && !b.loading);
        (b.session.clone(), b.rows.len())
    });
    assert!(all > 1);
    // The typed password does not outlive the unlock.
    bench.desk.read_with(cx, |d, cx| {
        assert!(d.password.read(cx).value().is_empty());
    });

    let title = bench.read(cx, |d| {
        let rows = &d.browser.as_ref().unwrap().rows;
        rows.iter()
            .find(|r| !r.title.is_empty())
            .unwrap()
            .title
            .clone()
    });
    bench.search(&title, cx);
    bench.read(cx, |d| {
        let b = d.browser.as_ref().unwrap();
        assert!(
            !b.rows.is_empty() && b.rows.len() < all,
            "{} of {all} for {title:?}",
            b.rows.len()
        );
        assert_eq!(b.entry.as_ref(), Some(&b.rows[0].id));
    });

    // A group ends the search and shows its own entries.
    let group = bench.read(cx, |d| d.browser.as_ref().unwrap().rows[0].group_id.clone());
    bench
        .desk
        .update_in(cx, |d, w, cx| d.select_group(Some(group.clone()), w, cx));
    cx.run_until_parked();
    bench.read(cx, |d| {
        let b = d.browser.as_ref().unwrap();
        assert!(b.detail.is_none() && b.rows.iter().all(|r| r.group_id == group));
        assert!(b.rows.iter().any(|r| r.title == title));
    });

    cx.dispatch_action(Lock);
    cx.run_until_parked();
    bench.read(cx, |d| {
        assert!(d.browser.is_none() && d.file.as_ref() == Some(&file));
    });
    assert!(session.closed());
    assert_eq!(std::fs::read(&file).unwrap(), before);
    assert_eq!(std::fs::read_dir(bench.dir.path()).unwrap().count(), 1);
}

#[gpui::test]
fn a_late_answer_does_not_open_a_locked_window(cx: &mut TestAppContext) {
    let (bench, cx) = start("TestDatabase.kdbx", cx);
    bench.password("123", cx);
    let session = bench.desk.update_in(cx, |d, w, cx| {
        d.unlock(w, cx);
        let session = d.opening.clone().unwrap();
        d.lock(w, cx);
        session
    });
    cx.run_until_parked();
    bench.read(cx, |d| {
        assert!(d.browser.is_none() && d.opening.is_none() && d.error.is_none());
    });
    assert!(session.closed());
}

#[gpui::test]
fn secrets_are_hidden_with_the_window_and_leave_the_clipboard(cx: &mut TestAppContext) {
    let (bench, cx) = start("TestDatabase.kdbx", cx);
    bench.unlock("123", cx);
    // The first entry with a masked field.
    let name = bench.desk.update_in(cx, |d, _, cx| {
        let b = d.browser.as_mut().unwrap();
        let ids: Vec<_> = b.rows.iter().map(|r| r.id.clone()).collect();
        for id in ids {
            b.show(Some(id));
            let detail = b.detail.as_ref().unwrap();
            if let Some(field) = detail.fields.iter().find(|f| f.value.is_none()) {
                let name = field.name.clone();
                d.reveal(&name, cx);
                return name;
            }
        }
        panic!("no masked field");
    });
    let revealed = |d: &Desk| d.browser.as_ref().unwrap().revealed.is_some();
    assert!(bench.read(cx, revealed));
    cx.deactivate_window();
    cx.run_until_parked();
    assert!(!bench.read(cx, revealed));

    let text = |cx: &mut VisualTestContext| {
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default()
    };
    bench.desk.update_in(cx, |d, _, cx| d.copy_field(&name, cx));
    assert!(!text(cx).is_empty());
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(31));
    cx.run_until_parked();
    assert!(text(cx).is_empty());

    // What another program copied in the meantime stays.
    bench.desk.update_in(cx, |d, _, cx| d.copy_field(&name, cx));
    cx.write_to_clipboard(ClipboardItem::new_string("theirs".into()));
    cx.dispatch_action(Lock);
    cx.executor().advance_clock(Duration::from_secs(31));
    cx.run_until_parked();
    assert_eq!(text(cx), "theirs");
}

#[gpui::test]
fn secure_input_is_on_only_while_a_password_is_typed(cx: &mut TestAppContext) {
    let (bench, cx) = start("TestDatabase.kdbx", cx);
    assert!(bench.read(cx, |d| d.secure.on()));
    cx.deactivate_window();
    cx.run_until_parked();
    assert!(!bench.read(cx, |d| d.secure.on()));
    cx.update(|w, _| w.activate_window());
    cx.run_until_parked();
    assert!(bench.read(cx, |d| d.secure.on()));
    bench.unlock("123", cx);
    assert!(!bench.read(cx, |d| d.secure.on()));
}

/// Opens the file anew and returns the titles with their passwords.
fn stored(path: &std::path::Path) -> Vec<(String, String)> {
    let session = Session::default();
    session.open_vault(path, Some("123".into()), None).unwrap();
    let rows = session.search("").unwrap();
    rows.into_iter()
        .map(|r| (r.title, session.reveal(&r.id, "Password").unwrap()))
        .collect()
}

#[gpui::test]
fn an_entry_is_added_edited_and_written_before_locking(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let file = bench.dir.path().join("Example.kdbx");
    bench.add("Mail", "first", cx);
    bench.read(cx, |d| {
        let b = d.browser.as_ref().unwrap();
        assert!(d.error.is_none() && b.editor.is_none());
        assert_eq!(b.detail.as_ref().unwrap().row.title, "Mail");
    });

    // The field holds the old password behind dots, and shows it on request.
    cx.dispatch_action(EditEntry);
    cx.run_until_parked();
    bench.type_in("Password", "", cx);
    bench.desk.update_in(cx, |d, w, cx| {
        let editor = d.editor().unwrap();
        assert!(!editor.draft.changed());
        let Some(Text::Line(line)) = editor.input("Password") else {
            panic!("a line")
        };
        assert_eq!(line.read(cx).value().as_ref(), "first");
        assert!(line.read(cx).presentation().is_masked());
        line.update(cx, |line, cx| line.set_masked(false, w, cx));
        // Another app comes forward.
        d.conceal(w, cx);
        assert!(line.read(cx).presentation().is_masked());
    });
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-a"
    } else {
        "ctrl-a"
    });
    bench.type_in("Password", "second", cx);
    assert!(bench.read(cx, |d| d.secure.on()));
    cx.dispatch_action(SaveEntry);
    cx.run_until_parked();
    let detail = |d: &Desk| {
        let detail = d.browser.as_ref().unwrap().detail.as_ref().unwrap();
        (detail.row.title.clone(), detail.history_count)
    };
    assert_eq!(bench.read(cx, detail), ("Mail".into(), 1));

    // Locking writes the queue first.
    let session = bench.session(cx);
    cx.dispatch_action(Lock);
    cx.run_until_parked();
    assert!(session.closed() && bench.read(cx, |d| d.browser.is_none() && !d.covered));
    assert_eq!(stored(&file), [("Mail".into(), "second".into())]);
}

#[gpui::test]
fn a_draft_is_kept_saved_or_discarded_by_choice(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    cx.dispatch_action(NewEntry);
    cx.run_until_parked();
    bench.type_in("Title", "Draft", cx);
    let draft = |d: &Desk| d.browser.as_ref().unwrap().editor.is_some();

    cx.dispatch_action(Lock);
    cx.run_until_parked();
    bench.answer("Save entry changes?", 2, cx);
    assert!(bench.read(cx, draft));

    // A search waits for the answer, and the field keeps its old text.
    bench.search("x", cx);
    let search = bench.read(cx, |d| d.browser.as_ref().unwrap().search.clone());
    assert!(search.read_with(cx, |s, _| s.value().is_empty()));
    bench.answer("Save entry changes?", 2, cx);
    assert!(bench.read(cx, draft));

    bench
        .desk
        .update_in(cx, |d, w, cx| d.settle(w, cx, |_, _, _| {}));
    bench.answer("Save entry changes?", 1, cx);
    assert!(!bench.read(cx, draft) && bench.titles(cx).is_empty());

    cx.dispatch_action(NewEntry);
    cx.run_until_parked();
    bench.type_in("Title", "Kept", cx);
    cx.dispatch_action(Lock);
    cx.run_until_parked();
    bench.answer("Save entry changes?", 0, cx);
    assert!(bench.read(cx, |d| d.browser.is_none()));
    let file = bench.dir.path().join("Example.kdbx");
    assert_eq!(stored_titles(&file), ["Kept"]);
}

#[gpui::test]
fn a_draft_outlasts_an_automatic_lock(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let file = bench.dir.path().join("Example.kdbx");
    bench.add_group("Work", cx);
    let group = bench.read(cx, |d| d.browser.as_ref().unwrap().group.clone().unwrap());
    let auto_lock = |cx: &mut VisualTestContext| {
        bench
            .desk
            .update_in(cx, |d, w, cx| d.auto_lock("Locked.", w, cx));
        cx.run_until_parked();
        assert!(bench.read(cx, |d| d.browser.is_none() && d.locking.is_none()));
    };
    cx.dispatch_action(NewEntry);
    cx.run_until_parked();
    bench.type_in("Title", "Unfinished", cx);
    bench.type_in("Password", "hunter2", cx);
    bench.desk.update(cx, |d, _| {
        let draft = &mut d.editor().unwrap().draft;
        draft.attach("a.txt", b"file".to_vec().into());
    });
    auto_lock(cx);
    let told = |d: &Desk| d.error.clone().unwrap_or_default().to_string();
    assert!(bench.read(cx, told).contains("Your changes are kept"));
    // Nothing of it is in the file or readable in memory.
    assert!(stored_titles(&file).is_empty());
    bench.read(cx, |d| {
        let sealed = d.kept_draft().unwrap();
        for secret in ["hunter2", "Unfinished"] {
            assert!(!sealed.windows(secret.len()).any(|w| w == secret.as_bytes()));
        }
    });

    // It waits for the right password, and quitting asks first.
    bench.unlock("wrong", cx);
    assert!(bench.read(cx, |d| d.browser.is_none() && d.kept.len() == 1));
    cx.dispatch_action(crate::Quit);
    cx.run_until_parked();
    bench.answer("Lose unsaved entry changes?", 1, cx);
    assert!(bench.read(cx, |d| d.kept.len() == 1));

    bench.unlock("123", cx);
    bench.read(cx, |d| {
        let editor = d.browser.as_ref().unwrap().editor.as_ref().unwrap();
        assert_eq!(editor.draft.value("Title"), Some("Unfinished"));
        assert_eq!(editor.draft.value("Password"), Some("hunter2"));
        assert!(d.kept.is_empty() && d.error.is_none());
    });
    bench.type_in("Notes", "goes on", cx);
    // Twice is no different.
    auto_lock(cx);
    bench.unlock("123", cx);
    cx.dispatch_action(SaveEntry);
    cx.run_until_parked();
    bench.written(cx);
    bench.read(cx, |d| {
        let detail = d.browser.as_ref().unwrap().detail.as_ref().unwrap();
        assert_eq!(
            (&detail.row.group_id, detail.notes.as_str()),
            (&group, "goes on")
        );
        assert_eq!((detail.history_count, detail.attachments.len()), (0, 1));
    });
    assert_eq!(stored(&file), [("Unfinished".into(), "hunter2".into())]);

    // An editor without changes leaves nothing behind.
    cx.dispatch_action(EditEntry);
    cx.run_until_parked();
    auto_lock(cx);
    assert!(bench.read(cx, |d| d.kept.is_empty() && d.error.is_none()));
}

#[gpui::test]
fn a_kept_draft_meets_a_changed_or_deleted_entry(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let file = bench.dir.path().join("Example.kdbx");
    bench.add("Mail", "first", cx);
    let id = bench.read(cx, |d| d.browser.as_ref().unwrap().entry.clone().unwrap());
    let lock_while_editing = |notes: &str, cx: &mut VisualTestContext| {
        cx.dispatch_action(EditEntry);
        cx.run_until_parked();
        bench.type_in("Notes", notes, cx);
        bench
            .desk
            .update_in(cx, |d, w, cx| d.auto_lock("Locked.", w, cx));
        cx.run_until_parked();
    };
    let elsewhere = |change: &dyn Fn(&Session, &str)| {
        let other = Session::default();
        other.open_vault(&file, Some("123".into()), None).unwrap();
        let root = other.list_groups().unwrap()[0].id.clone();
        change(&other, &root);
        other.flush().unwrap();
        other.lock();
    };
    let told = |d: &Desk| d.error.clone().unwrap_or_default().to_string();

    lock_while_editing("mine", cx);
    // The dates of a file are in whole seconds.
    std::thread::sleep(Duration::from_millis(1100));
    elsewhere(&|other, root| {
        let fields = [("Password".to_owned(), "theirs".to_owned())].into();
        other
            .save_entry(Some(id.clone()), root.into(), fields)
            .unwrap();
    });
    bench.unlock("123", cx);
    assert!(bench.read(cx, told).contains("changed elsewhere"));
    cx.dispatch_action(SaveEntry);
    cx.run_until_parked();
    bench.written(cx);
    // Both changes are there.
    assert_eq!(stored(&file), [("Mail".into(), "theirs".into())]);
    bench.read(cx, |d| {
        let detail = d.browser.as_ref().unwrap().detail.as_ref().unwrap();
        assert_eq!(
            (detail.row.id.as_str(), detail.notes.as_str()),
            (id.as_str(), "mine")
        );
    });

    lock_while_editing("more ", cx);
    elsewhere(&|other, _| {
        let trash = kivarion_core::Action::Trash;
        other.relocate(id.clone(), false, trash).unwrap();
    });
    bench.unlock("123", cx);
    assert!(bench.read(cx, told).contains("was deleted"));
    cx.dispatch_action(SaveEntry);
    cx.run_until_parked();
    bench.written(cx);
    assert_eq!(stored(&file), [("Mail".into(), "theirs".into())]);
    bench.read(cx, |d| {
        let detail = d.browser.as_ref().unwrap().detail.as_ref().unwrap();
        assert!(detail.row.id != id && detail.notes.contains("more "));
    });
}

fn stored_titles(path: &std::path::Path) -> Vec<String> {
    let session = Session::default();
    session.open_vault(path, Some("123".into()), None).unwrap();
    let rows = session.search("").unwrap();
    rows.into_iter().map(|r| r.title).collect()
}

#[gpui::test]
fn an_old_file_is_converted_only_after_consent(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("TestDatabase.kdbx", cx);
    let file = bench.dir.path().join("TestDatabase.kdbx");
    let before = std::fs::read(&file).unwrap();
    let count = bench.titles(cx).len();
    cx.dispatch_action(NewEntry);
    cx.run_until_parked();
    bench.answer("Convert this database to KDBX 4.1?", 2, cx);
    assert!(bench.read(cx, |d| d.browser.as_ref().unwrap().editor.is_none()));

    cx.dispatch_action(NewEntry);
    cx.run_until_parked();
    bench.answer("Convert this database to KDBX 4.1?", 0, cx);
    // Consent alone writes nothing.
    bench.session(cx).flush().unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), before);
    bench.type_in("Title", "New", cx);
    cx.dispatch_action(SaveEntry);
    cx.run_until_parked();
    cx.dispatch_action(Lock);
    cx.run_until_parked();
    assert_eq!(stored_titles(&file).len(), count + 1);
    let backup = file.with_file_name("TestDatabase.kdbx.bak");
    assert_eq!(std::fs::read(backup).unwrap(), before);
}

#[gpui::test]
fn a_conflict_is_shown_and_never_loses_changes_silently(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let file = bench.dir.path().join("Example.kdbx");
    let other = Session::default();
    other.open_vault(&file, Some("123".into()), None).unwrap();
    let root = other.list_groups().unwrap()[0].id.clone();
    let theirs = [("Title".into(), "Theirs".into())].into();
    other.save_entry(None, root, theirs).unwrap();
    other.flush().unwrap();

    bench.add("Ours", "pw", cx);
    cx.dispatch_action(Lock);
    cx.run_until_parked();
    bench.answer("Changes could not be saved to the file", 2, cx);
    bench.read(cx, |d| {
        let b = d.browser.as_ref().unwrap();
        assert_eq!(b.status.problem, Some(Problem::Conflict));
        assert!(!d.covered && b.rows.len() == 1);
    });
    assert_eq!(stored_titles(&file), ["Theirs"]);

    // A copy keeps ours, and work goes on in it.
    let copy = bench.dir.path().join("Copy.kdbx");
    let path = copy.clone();
    bench
        .desk
        .update_in(cx, |d, w, cx| d.copy_to(path, None, w, cx));
    cx.run_until_parked();
    assert_eq!(bench.titles(cx), ["Ours"]);
    assert!(bench.read(cx, |d| d.file.as_ref() == Some(&copy) && d.error.is_none()));
    bench.add("More", "pw", cx);
    cx.dispatch_action(Lock);
    cx.run_until_parked();
    assert_eq!(stored_titles(&copy).len(), 2);
    assert_eq!(stored_titles(&file), ["Theirs"]);
}

#[gpui::test]
fn reloading_takes_the_file_and_drops_our_changes(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let file = bench.dir.path().join("Example.kdbx");
    let other = Session::default();
    other.open_vault(&file, Some("123".into()), None).unwrap();
    let root = other.list_groups().unwrap()[0].id.clone();
    let theirs = [("Title".into(), "Theirs".into())].into();
    other.save_entry(None, root, theirs).unwrap();
    other.flush().unwrap();
    bench.add("Ours", "pw", cx);
    bench.session(cx).flush().unwrap();
    bench.desk.update_in(cx, |d, w, cx| d.reload(w, cx));
    bench.answer("Discard unsaved changes and reload the file?", 0, cx);
    assert_eq!(bench.titles(cx), ["Theirs"]);
    assert!(bench.read(cx, |d| !d.covered && !d.browser.as_ref().unwrap().dirty()));
}

#[gpui::test]
fn groups_are_named_moved_to_the_bin_and_restored(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    bench
        .desk
        .update_in(cx, |d, w, cx| d.name_group(None, w, cx));
    cx.run_until_parked();
    cx.simulate_input("Work");
    bench.answer("New Group", 0, cx);
    let group = bench.read(cx, |d| {
        let b = d.browser.as_ref().unwrap();
        let id = b.group.clone().unwrap();
        assert_eq!(b.group_name(&id), "Work");
        id
    });
    bench.add("Inside", "pw", cx);
    let entry = bench.read(cx, |d| d.browser.as_ref().unwrap().entry.clone().unwrap());

    let id = entry.clone();
    bench.desk.update_in(cx, |d, w, cx| {
        d.relocate(id, false, Action::Trash, w, cx);
    });
    bench.answer("Move this item to the Recycle Bin?", 1, cx);
    assert_eq!(bench.titles(cx), ["Inside"]);
    let id = entry.clone();
    bench.desk.update_in(cx, |d, w, cx| {
        d.relocate(id, false, Action::Trash, w, cx);
    });
    bench.answer("Move this item to the Recycle Bin?", 0, cx);
    bench.read(cx, |d| {
        let b = d.browser.as_ref().unwrap();
        assert!(d.error.is_none() && b.deleted(b.group.as_ref().unwrap()));
        assert_eq!(b.entry.as_ref(), Some(&entry));
    });
    // Nothing is added to the bin.
    cx.dispatch_action(NewEntry);
    cx.run_until_parked();
    assert!(bench.read(cx, |d| d.browser.as_ref().unwrap().editor.is_none()));
    bench.desk.update_in(cx, |d, w, cx| {
        d.relocate(entry, false, Action::Restore, w, cx);
    });
    cx.run_until_parked();
    assert_eq!(
        bench.read(cx, |d| d.browser.as_ref().unwrap().group.clone()),
        Some(group)
    );
}

#[gpui::test]
fn a_file_joins_the_draft_and_a_late_one_is_dropped(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let file = bench.dir.path().join("note.txt");
    std::fs::write(&file, "text").unwrap();
    // Discarded before the file was read.
    cx.dispatch_action(NewEntry);
    cx.run_until_parked();
    bench.desk.update_in(cx, |d, w, cx| {
        let editor = d.browser.as_ref().unwrap().editor.as_ref().unwrap();
        let token = editor.token();
        d.read_attachment(file.clone(), token, w, cx);
        d.settle(w, cx, |_, _, _| {});
        d.answer(1, w, cx);
        d.new_entry(false, w, cx);
    });
    cx.run_until_parked();
    bench.read(cx, |d| {
        let editor = d.browser.as_ref().unwrap().editor.as_ref().unwrap();
        assert!(!editor.draft.changed() && editor.draft.attachment_names().is_empty());
    });

    bench.type_in("Title", "With a file", cx);
    bench.desk.update_in(cx, |d, w, cx| {
        let editor = d.browser.as_ref().unwrap().editor.as_ref().unwrap();
        let token = editor.token();
        d.read_attachment(file, token, w, cx);
        // Not before the file is in the draft.
        assert!(!d.save_entry(w, cx));
    });
    cx.run_until_parked();
    cx.dispatch_action(SaveEntry);
    cx.run_until_parked();
    bench.read(cx, |d| {
        let detail = d.browser.as_ref().unwrap().detail.as_ref().unwrap();
        assert_eq!(detail.attachments.len(), 1);
        assert_eq!((detail.attachments[0].size, detail.history_count), (4, 0));
    });
}

/// Writes an invented database for pictures of the window.
#[test]
#[ignore = "run by hand with KIVARION_DEMO=path"]
fn demo_database() {
    let path = PathBuf::from(std::env::var_os("KIVARION_DEMO").unwrap());
    let s = Session::default();
    s.create("Personal".into(), "123".into()).unwrap();
    let root = s.list_groups().unwrap()[0].id.clone();
    let group = |parent: &str, name: &str| s.save_group(None, parent.into(), name.into()).unwrap();
    let work = group(&root, "Work");
    let servers = group(&work, "Servers");
    group(&work, "Clients");
    let finance = group(&root, "Finance");
    let shops = group(&root, "Shopping");
    let travel = group(&root, "Travel");
    let entry = |group: &str, title: &str, user: &str, url: &str, icon: u32| {
        let mut fields: std::collections::HashMap<String, String> = Default::default();
        for (name, value) in [("Title", title), ("UserName", user), ("URL", url)] {
            if !value.is_empty() {
                fields.insert(name.into(), value.into());
            }
        }
        fields.insert("Password".into(), "correct horse".into());
        if title == "Northwind Mail" {
            fields.insert(
                "Notes".into(),
                "Recovery address is the work one.\nAsk Dana for the shared mailbox.".into(),
            );
            fields.insert("Support PIN".into(), "0042".into());
        }
        let id = s.save_entry(None, group.into(), fields).unwrap();
        if icon > 0 {
            s.set_icon(&id, kivarion_core::IconChoice::Standard(icon))
                .unwrap();
        }
        id
    };
    let mail = entry(
        &work,
        "Northwind Mail",
        "alex@example.com",
        "https://mail.example.com",
        0,
    );
    s.add_attachment(&mail, "recovery-codes.txt", vec![b'1'; 1840])
        .unwrap();
    entry(
        &work,
        "Issue Tracker",
        "alex",
        "https://tracker.example.com",
        0,
    );
    entry(&work, "Wiki", "alex@example.com", "", 0);
    entry(&servers, "Build server", "deploy", "", 3);
    entry(&servers, "Database replica", "readonly", "", 38);
    entry(&servers, "Router", "admin", "", 0);
    entry(
        &finance,
        "Contoso Bank",
        "alex.m",
        "https://bank.example.com",
        37,
    );
    entry(&finance, "Tax Office", "", "", 0);
    entry(&shops, "Fabrikam Store", "alex@example.com", "", 0);
    entry(&shops, "Books & More", "alex@example.com", "", 56);
    entry(&travel, "Airline Club", "7731 204", "", 0);
    entry(&travel, "Hotel Rewards", "alex@example.com", "", 0);
    entry(&root, "Home Wi-Fi", "", "", 12);
    entry(&root, "Laptop", "alex", "", 18);
    entry(&root, "Zoo Membership", "alex@example.com", "", 0);
    Session::default().copy_from(&s, &path).unwrap();
}

#[gpui::test]
fn a_new_database_is_named_filled_and_saved(cx: &mut TestAppContext) {
    let (bench, cx) = start("", cx);
    cx.dispatch_action(NewDatabase);
    cx.run_until_parked();
    // The cursor is in the password already.
    assert!(bench.read(cx, |d| d.secure.on() && d.file.is_none()));
    cx.simulate_input("123");
    bench.desk.update_in(cx, |d, w, cx| {
        d.create_database(w, cx);
        assert!(d.browser.is_none() && d.error.is_some(), "not repeated yet");
        let again = d.fresh.as_ref().unwrap().again.clone();
        again.update(cx, |input, cx| input.focus(w, cx));
    });
    cx.run_until_parked();
    cx.simulate_input("123");
    cx.simulate_keystrokes("enter");
    cx.run_until_parked();
    assert!(bench.read(cx, |d| d.browser.is_some() && d.fresh.is_none()));
    bench.add("First", "pw", cx);

    // Nothing leaves memory silently.
    cx.dispatch_action(Lock);
    cx.run_until_parked();
    bench.answer("Save your changes to a new file?", 2, cx);
    let path = bench.dir.path().join("New Database.kdbx");
    let target = path.clone();
    bench
        .desk
        .update_in(cx, |d, w, cx| d.copy_to(target, None, w, cx));
    cx.run_until_parked();
    cx.dispatch_action(Lock);
    cx.run_until_parked();
    assert!(bench.read(cx, |d| d.browser.is_none() && d.prompt.is_none()));
    assert_eq!(stored(&path), [("First".into(), "pw".into())]);
}

#[gpui::test]
fn a_generated_password_is_used_only_when_asked(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    cx.dispatch_action(NewEntry);
    cx.run_until_parked();
    bench.type_in("Title", "Generated", cx);
    let password = bench.desk.update_in(cx, |d, w, cx| {
        d.toggle_generator(cx);
        d.generate_with(cx, |o| {
            o.length = 24;
            o.symbols = false;
        });
        let editor = d.editor().unwrap();
        assert!(editor.draft.value("Password").is_none());
        let password = editor.generator.as_ref().unwrap().candidate.to_string();
        assert!(password.len() == 24 && password.chars().all(|c| c.is_ascii_alphanumeric()));
        d.use_generated(w, cx);
        assert!(d.editor().unwrap().generator.is_none());
        password
    });
    cx.dispatch_action(SaveEntry);
    cx.run_until_parked();
    cx.dispatch_action(Lock);
    cx.run_until_parked();
    let file = bench.dir.path().join("Example.kdbx");
    assert_eq!(stored(&file), [("Generated".into(), password)]);
}

#[gpui::test]
fn attachments_of_an_entry_are_added_renamed_exported_and_restored(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    bench.add("First", "pw", cx);
    let id = bench.read(cx, |d| d.browser.as_ref().unwrap().entry.clone().unwrap());
    let files = |cx: &mut VisualTestContext| {
        bench.read(cx, |d| {
            let detail = d.browser.as_ref().unwrap().detail.as_ref().unwrap();
            let names = detail.attachments.iter().map(|a| a.name.clone());
            names.collect::<Vec<_>>()
        })
    };
    let source = bench.dir.path().join("note.txt");
    std::fs::write(&source, "text").unwrap();
    bench.desk.update_in(cx, |d, w, cx| {
        d.attach_to_entry(id.clone(), source.clone(), w, cx)
    });
    cx.run_until_parked();
    assert_eq!(files(cx), ["note.txt"]);

    bench
        .desk
        .update_in(cx, |d, w, cx| d.ask_rename("note.txt".into(), w, cx));
    bench.desk.update_in(cx, |d, w, cx| {
        let input = d.prompt.as_ref().unwrap().input.clone().unwrap();
        input.update(cx, |input, cx| input.set_value("a.txt", w, cx));
    });
    bench.answer("Rename Attachment", 0, cx);
    assert_eq!(files(cx), ["a.txt"]);

    // The open database is never replaced by an export.
    let vault = bench.dir.path().join("Example.kdbx");
    let out = bench.dir.path().join("out.txt");
    for path in [&vault, &out] {
        bench.desk.update_in(cx, |d, w, cx| {
            d.export(id.clone(), "a.txt".into(), path.clone(), w, cx)
        });
        cx.run_until_parked();
        assert_eq!(bench.read(cx, |d| d.error.is_some()), path == &vault);
    }
    assert_eq!(std::fs::read(&out).unwrap(), b"text");

    bench
        .desk
        .update_in(cx, |d, w, cx| d.ask_remove("a.txt".into(), w, cx));
    bench.answer("Delete “a.txt”?", 0, cx);
    assert!(files(cx).is_empty());

    // The newest version still has it.
    bench.desk.update_in(cx, |d, w, cx| {
        d.open_history(w, cx);
        assert!(!d.free(), "nothing changes under the panel");
        d.ask_restore(w, cx);
    });
    bench.answer("Restore this version?", 0, cx);
    assert_eq!(files(cx), ["a.txt"]);
    assert!(bench.read(cx, |d| d.free() && d.error.is_none()));
}

#[gpui::test]
fn versions_are_deleted_one_by_one_or_together(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    bench.add("One", "pw", cx);
    bench.change_entry(&[("Title", "Two")], cx);
    bench.change_entry(&[("Title", "Three")], cx);
    bench.change_entry(&[("Title", "Four")], cx);
    let shown = |cx: &mut VisualTestContext| {
        bench.read(cx, |d| {
            let Some(Panel::History {
                versions, selected, ..
            }) = &d.browser.as_ref().unwrap().panel
            else {
                panic!("the history")
            };
            let titles: Vec<_> = versions.iter().map(|v| v.title.clone()).collect();
            (titles, *selected)
        })
    };
    bench.desk.update_in(cx, |d, w, cx| d.open_history(w, cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("down");
    assert_eq!(shown(cx).1, 1);
    let ask = |all: bool, cx: &mut VisualTestContext| {
        bench
            .desk
            .update_in(cx, |d, w, cx| d.ask_delete_versions(all, w, cx));
    };
    ask(false, cx);
    bench.answer("Delete this version?", 1, cx);
    assert_eq!(shown(cx).0, ["Three", "Two", "One"]);
    ask(false, cx);
    bench.answer("Delete this version?", 0, cx);
    assert_eq!(shown(cx), (vec!["Three".into(), "One".into()], 1));
    // The last of the list: the one before it is chosen.
    ask(false, cx);
    bench.answer("Delete this version?", 0, cx);
    assert_eq!(shown(cx), (vec!["Three".into()], 0));
    ask(true, cx);
    bench.answer("Delete all versions?", 0, cx);
    assert!(shown(cx).0.is_empty());
    // Nothing is left to ask about.
    ask(true, cx);
    assert!(bench.read(cx, |d| d.prompt.is_none() && d.error.is_none()));
    assert_eq!(bench.titles(cx), ["Four"]);
    cx.simulate_keystrokes("escape");
    assert!(bench.read(cx, |d| d.free()));
    bench.written(cx);
}

#[gpui::test]
fn an_icon_changes_only_the_entry_it_was_chosen_for(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    bench.add("First", "pw", cx);
    let first = bench.read(cx, |d| d.browser.as_ref().unwrap().entry.clone().unwrap());
    bench.desk.update_in(cx, |d, w, cx| {
        d.open_icons(w, cx);
        d.set_icon(IconChoice::Standard(19), w, cx);
    });
    cx.run_until_parked();
    let icon = |id: &str, cx: &mut VisualTestContext| {
        let row = bench.session(cx).get_entry(id).unwrap().row;
        (row.icon, row.custom_icon.is_some())
    };
    assert_eq!(icon(&first, cx), (19, false));

    let text = bench.dir.path().join("not.png");
    std::fs::write(&text, "text").unwrap();
    bench
        .desk
        .update_in(cx, |d, w, cx| d.icon_from(first.clone(), text, w, cx));
    cx.run_until_parked();
    assert!(bench.read(cx, |d| d.error.is_some()));
    assert_eq!(icon(&first, cx), (19, false));

    // Another entry was opened while the file was being chosen.
    bench.add("Second", "pw", cx);
    let second = bench.read(cx, |d| d.browser.as_ref().unwrap().entry.clone().unwrap());
    let image = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icon.png");
    let choose = |id: &str, cx: &mut VisualTestContext| {
        bench
            .desk
            .update_in(cx, |d, w, cx| d.icon_from(id.into(), image.into(), w, cx));
        cx.run_until_parked();
    };
    choose(&first, cx);
    assert!(bench.read(cx, |d| d.error.is_some()));
    assert!(!icon(&first, cx).1 && !icon(&second, cx).1);
    choose(&second, cx);
    assert!(icon(&second, cx).1);

    // The panel goes away with the database.
    bench.desk.update_in(cx, |d, w, cx| d.open_history(w, cx));
    cx.dispatch_action(Lock);
    cx.run_until_parked();
    assert!(bench.read(cx, |d| d.browser.is_none()));
}

#[gpui::test]
fn a_backup_is_restored_and_failed_changes_are_not_dropped_silently(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let file = bench.dir.path().join("Example.kdbx");
    bench.add("First", "one", cx);
    bench.session(cx).flush().unwrap();
    bench.add("Second", "two", cx);
    bench.session(cx).flush().unwrap();

    // The newest backup is the file before the second entry.
    let prepare = |cx: &mut VisualTestContext| {
        bench.desk.update_in(cx, |d, w, cx| {
            d.open_restore(w, cx);
            d.submit_restore(w, cx);
        });
        cx.run_until_parked();
    };
    prepare(cx);
    bench.answer("Restore this backup?", 1, cx);
    assert_eq!(bench.session(cx).search("").unwrap().len(), 2);
    bench.desk.update_in(cx, |d, w, cx| d.close_panel(w, cx));
    prepare(cx);
    bench.answer("Restore this backup?", 0, cx);
    bench.session(cx).flush().unwrap();
    assert_eq!(stored(&file), [("First".into(), "one".into())]);

    // Another program changes the file: our next change stays in memory.
    let other = std::fs::read(&file).unwrap();
    std::fs::write(&file, [other, vec![0]].concat()).unwrap();
    bench.add("Third", "three", cx);
    _ = bench.session(cx).flush();
    cx.run_until_parked();
    prepare(cx);
    bench.answer("Restore this backup?", 0, cx);
    bench.answer("Discard changes that could not be saved?", 1, cx);
    assert_eq!(bench.session(cx).search("Third").unwrap().len(), 1);
}

#[gpui::test]
fn the_master_key_changes_only_with_the_current_one(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let key = bench.dir.path().join("new.key");
    std::fs::write(&key, "key file").unwrap();
    let submit = |current: &str, again: &str, cx: &mut VisualTestContext| {
        let key = key.clone();
        bench.desk.update_in(cx, |d, w, cx| {
            let form = d.key_form().unwrap();
            form.mode = crate::vault::KeyFile::Replace;
            form.key = Some(key);
            let inputs = [&form.current, &form.password, &form.again].map(|s| s.input.clone());
            for (input, text) in inputs.iter().zip([current, "new", again]) {
                let text = text.to_owned();
                input.update(cx, |input, cx| input.set_value(text, w, cx));
            }
            d.submit_key(w, cx);
        });
        cx.run_until_parked();
        bench
            .desk
            .update(cx, |d, _| d.key_form().map(|f| f.message.is_some()))
    };
    bench.desk.update_in(cx, |d, w, cx| d.open_key(w, cx));
    cx.run_until_parked();
    assert!(
        bench.read(cx, |d| d.secure.on()),
        "a password is typed here"
    );
    assert_eq!(submit("123", "other", cx), Some(true));
    assert_eq!(submit("wrong", "new", cx), Some(true));
    assert_eq!(submit("123", "new", cx), None);

    cx.dispatch_action(Lock);
    cx.run_until_parked();
    bench.unlock("123", cx);
    assert!(bench.read(cx, |d| d.browser.is_none()));
    bench.desk.update(cx, |d, _| d.key = Some(key.clone()));
    bench.unlock("new", cx);
    assert!(bench.read(cx, |d| d.browser.is_some()));

    // The key file in use is never written over by an export.
    bench.add("First", "pw", cx);
    let id = bench.read(cx, |d| d.browser.as_ref().unwrap().entry.clone().unwrap());
    let session = bench.session(cx);
    session.add_attachment(&id, "a", b"text".to_vec()).unwrap();
    bench
        .desk
        .update_in(cx, |d, w, cx| d.export(id, "a".into(), key.clone(), w, cx));
    cx.run_until_parked();
    assert!(bench.read(cx, |d| d.error.is_some()));
    assert_eq!(std::fs::read(&key).unwrap(), b"key file");
}

#[gpui::test]
fn an_idle_window_locks_and_keeps_what_it_could_not_write(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let file = bench.dir.path().join("Example.kdbx");
    let folder = bench.dir.path().join("settings");
    let idle = |cx: &mut VisualTestContext| {
        bench.desk.update(cx, |d, _| {
            d.activity = Activity::ago(Duration::from_secs(61));
        });
        cx.executor().advance_clock(Duration::from_secs(6));
        cx.run_until_parked();
    };
    bench.desk.update(cx, |d, cx| {
        d.settings = Settings::at(Some(folder.clone()));
        d.settings.change(|v| v.auto_lock_minutes = 1).unwrap();
        cx.notify();
    });
    // Input counts, wherever it goes.
    bench.desk.update(cx, |d, _| {
        d.activity = Activity::ago(Duration::from_secs(61));
    });
    cx.simulate_keystrokes("down");
    cx.executor().advance_clock(Duration::from_secs(6));
    cx.run_until_parked();
    assert!(bench.read(cx, |d| d.browser.is_some()));

    // What the queue can write goes to the file, and there is no notice.
    bench.add("First", "one", cx);
    idle(cx);
    assert!(bench.read(cx, |d| d.browser.is_none()
        && !d.covered
        && d.notice.is_none()));
    assert_eq!(stored(&file), [("First".into(), "one".into())]);

    // A conflict cannot be solved without the person.
    bench.unlock("123", cx);
    let other = std::fs::read(&file).unwrap();
    let other = [other, vec![0]].concat();
    std::fs::write(&file, &other).unwrap();
    bench.add("Second", "two", cx);
    cx.dispatch_action(NewEntry);
    cx.run_until_parked();
    bench.type_in("Title", "Draft", cx);
    idle(cx);
    let notice = bench.read(cx, |d| {
        assert!(d.browser.is_none() && d.prompt.is_none() && !d.covered);
        assert!(d.error.is_some(), "the draft is mentioned");
        d.notice.clone().unwrap()
    });
    assert_eq!(std::fs::read(&file).unwrap(), other, "not overwritten");
    let mut kept = stored(&notice.recovery.unwrap());
    kept.sort();
    assert_eq!(
        kept,
        [
            ("First".into(), "one".into()),
            ("Second".into(), "two".into())
        ]
    );
    // It is there after a restart, too.
    assert!(Settings::at(Some(folder)).notice(Some(&file)).is_some());
}

#[gpui::test]
fn settings_work_at_once_and_are_remembered(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let file = bench.dir.path().join("Example.kdbx");
    let folder = bench.dir.path().join("settings");
    bench
        .desk
        .update(cx, |d, _| d.settings = Settings::at(Some(folder.clone())));
    let (light, size) = cx.update(|_, cx| {
        let theme = gpui_component::Theme::global(cx);
        (theme.primary, theme.font_size)
    });
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-,"
    } else {
        "ctrl-,"
    });
    cx.run_until_parked();
    assert!(bench.read(cx, |d| d.options && !d.free()));
    bench.desk.update_in(cx, |d, w, cx| {
        d.set_option(w, cx, |v| {
            v.accent = crate::look::Accent::Green;
            v.font_size = 18;
            v.clipboard_seconds = 10;
        });
    });
    cx.update(|_, cx| {
        let theme = gpui_component::Theme::global(cx);
        assert!(theme.primary != light && theme.font_size > size);
    });
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(bench.read(cx, |d| !d.options && d.free()));

    // The clipboard follows the new time.
    bench
        .desk
        .update(cx, |d, cx| d.copy("secret".into(), true, cx));
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(11));
    cx.run_until_parked();
    let left = cx.read_from_clipboard().and_then(|item| item.text());
    assert_ne!(left.as_deref(), Some("secret"));

    // The database is offered again, until that is turned off.
    cx.dispatch_action(Lock);
    cx.run_until_parked();
    bench.unlock("123", cx);
    let kept = Settings::at(Some(folder.clone()));
    assert_eq!(kept.values().last_database.as_ref(), Some(&file));
    assert_eq!(kept.values().font_size, 18);

    // They open before a database is unlocked, too.
    cx.dispatch_action(Lock);
    cx.run_until_parked();
    cx.dispatch_action(OpenSettings);
    cx.run_until_parked();
    assert!(bench.read(cx, |d| d.options && d.browser.is_none()));
}

#[gpui::test]
fn licenses_are_a_page_of_the_settings(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    cx.dispatch_action(ShowLicenses);
    cx.run_until_parked();
    assert!(bench.read(cx, |d| d.options && d.licenses.is_some()));
    // The first Esc goes back, the second closes; neither leaves the database.
    cx.simulate_keystrokes("down escape");
    assert!(bench.read(cx, |d| d.options && d.licenses.is_none()));
    cx.simulate_keystrokes("escape");
    assert!(bench.read(cx, |d| !d.options && d.browser.is_some()));

    cx.dispatch_action(ShowLicenses);
    cx.run_until_parked();
    bench
        .desk
        .update_in(cx, |d, w, cx| d.auto_lock("Locked.", w, cx));
    cx.run_until_parked();
    assert!(bench.read(cx, |d| d.browser.is_none() && d.licenses.is_none()));
}

#[gpui::test]
fn leaving_the_window_locks_unless_a_dialog_of_ours_is_open(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    bench.desk.update(cx, |d, _| {
        d.settings.change(|v| v.lock_on_focus_loss = true).unwrap();
        d.dialog_opened();
    });
    bench.desk.update(cx, |d, cx| {
        d.settings.change(|v| v.clipboard_seconds = 0).unwrap();
        d.copy("secret".into(), true, cx);
    });
    cx.deactivate_window();
    cx.run_until_parked();
    assert!(bench.read(cx, |d| d.browser.is_some()));
    // The person went elsewhere while the dialog was open.
    bench.desk.update_in(cx, |d, w, cx| d.dialog_closed(w, cx));
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert!(bench.read(cx, |d| d.browser.is_none()));

    // The copied password can still be pasted there, but not for long.
    let text = |cx: &mut VisualTestContext| {
        cx.read_from_clipboard()
            .and_then(|item| item.text())
            .unwrap_or_default()
    };
    assert_eq!(text(cx), "secret");
    cx.executor().advance_clock(Duration::from_secs(31));
    cx.run_until_parked();
    assert_eq!(text(cx), "");
}

#[gpui::test]
fn attachments_are_viewed_without_leaving_files_behind(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    bench.add("First", "pw", cx);
    let session = bench.session(cx);
    let id = bench.read(cx, |d| d.browser.as_ref().unwrap().entry.clone().unwrap());
    let icon = include_bytes!("../assets/icon.png");
    for (name, data) in [
        ("note.txt", &b"line one\nline two"[..]),
        ("icon.png", &icon[..]),
        ("scan.pdf", b"%PDF-1.7\n"),
        ("broken.png", b"\x89PNG broken \xff"),
    ] {
        session.add_attachment(&id, name, data.to_vec()).unwrap();
    }
    let view = |name: &str, cx: &mut VisualTestContext| {
        bench
            .desk
            .update_in(cx, |d, w, cx| d.view_file(name.into(), w, cx));
        cx.run_until_parked();
    };
    let preview = |cx: &mut VisualTestContext| {
        bench.read(cx, |d| {
            let preview = d.browser.as_ref()?.preview.as_ref()?;
            Some(preview.file.clone())
        })
    };

    view("note.txt", cx);
    bench.desk.update_in(cx, |d, _, cx| {
        let Some(Panel::File {
            view: View::Text(text),
            ..
        }) = &d.browser.as_ref().unwrap().panel
        else {
            panic!("text")
        };
        assert_eq!(text.read(cx).value().as_ref(), "line one\nline two");
    });
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert!(bench.read(cx, |d| d.free()));
    view("icon.png", cx);
    assert!(bench.read(cx, |d| matches!(
        d.browser.as_ref().unwrap().panel,
        Some(Panel::File {
            view: View::Picture(_),
            ..
        })
    )));
    assert!(preview(cx).is_none());
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();

    // The next preview takes the place of the last, and its file.
    view("scan.pdf", cx);
    let first = preview(cx).unwrap();
    assert_eq!(std::fs::read(&first).unwrap(), b"%PDF-1.7\n");
    view("broken.png", cx);
    let second = preview(cx).unwrap();
    assert!(!first.exists() && second.exists());
    cx.executor().advance_clock(Duration::from_secs(3));
    cx.run_until_parked();
    assert_eq!(bench.read(cx, |d| d.dialogs), 1);

    cx.dispatch_action(Lock);
    cx.run_until_parked();
    assert!(session.closed() && !second.exists());
    cx.executor().advance_clock(Duration::from_secs(3));
    cx.run_until_parked();
    assert_eq!(bench.read(cx, |d| d.dialogs), 0);
}

#[gpui::test]
fn part_of_the_notes_is_selected_and_copied(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    cx.dispatch_action(NewEntry);
    cx.run_until_parked();
    bench.type_in("Title", "Mail", cx);
    bench.type_in("Notes", "first second third", cx);
    cx.dispatch_action(SaveEntry);
    cx.run_until_parked();

    let bounds = cx.debug_bounds("value-Notes").expect("the notes on screen");
    let start = bounds.origin + point(px(1.), bounds.size.height / 2.);
    let end = start + point(px(60.), px(0.));
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    cx.simulate_keystrokes(if cfg!(target_os = "macos") {
        "cmd-c"
    } else {
        "ctrl-c"
    });
    let copied = cx.read_from_clipboard().and_then(|item| item.text());
    let copied = copied.unwrap_or_default();
    assert!(!copied.is_empty() && copied.len() < 18, "{copied:?}");
    assert!("first second third".starts_with(&copied), "{copied:?}");
}

#[gpui::test]
fn the_notes_follow_their_text_and_the_pointer(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let bounds = |cx: &mut VisualTestContext| cx.debug_bounds("area-Notes").expect("notes");
    let height = |cx: &mut VisualTestContext| f32::from(bounds(cx).size.height);
    let drag = |by: f32, cx: &mut VisualTestContext| {
        let from = bounds(cx).bottom_center();
        let (left, none) = (MouseButton::Left, Modifiers::default());
        cx.simulate_mouse_down(from, left, none);
        for step in [by / 2., by] {
            cx.simulate_mouse_move(from + point(px(0.), px(step)), Some(left), none);
        }
        cx.simulate_mouse_up(from + point(px(0.), px(by)), left, none);
        cx.run_until_parked();
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
    };
    let edit = |cx: &mut VisualTestContext| {
        cx.dispatch_action(NewEntry);
        cx.run_until_parked();
    };
    let kept = |cx: &mut VisualTestContext| bench.read(cx, |d| d.settings.values().notes_height);

    edit(cx);
    let short = height(cx);
    bench.type_in("Notes", &"line\n".repeat(8), cx);
    let grown = height(cx);
    assert!(grown > short * 1.5, "{short} {grown}");
    bench.type_in("Notes", &"line\n".repeat(40), cx);
    let most = height(cx);
    assert!(most > grown && most < short * 6., "{most}");

    // By hand it can be lower than its text, and is remembered.
    drag(-120., cx);
    let lower = height(cx);
    assert!((most - 120. - lower).abs() < 6., "{most} {lower}");
    assert!(kept(cx).is_some());
    drag(-2000., cx);
    assert!(height(cx) >= 60. && height(cx) < short, "{}", height(cx));
    drag(150., cx);
    let wanted = height(cx);

    // The next one opens at that height at least.
    cx.dispatch_action(SaveEntry);
    cx.run_until_parked();
    edit(cx);
    assert!((height(cx) - wanted).abs() < 2., "{wanted} {}", height(cx));
    // Its text begins at the top and takes all of it.
    let area = bounds(cx);
    let text = bench.desk.update(cx, |d, cx| {
        let Some(Text::Area(notes)) = d.editor().unwrap().input("Notes") else {
            panic!("an area")
        };
        notes.read(cx).input_bounds()
    });
    let (above, below) = (text.top() - area.top(), area.bottom() - text.bottom());
    assert!(above < px(16.) && below < px(32.), "{above} {below}");

    // A double click gives it back to the text.
    let edge = bounds(cx).bottom_center();
    bench.read(cx, |d| {
        assert!(d.browser.as_ref().unwrap().editor.is_some())
    });
    cx.simulate_event(MouseDownEvent {
        position: edge,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    cx.simulate_event(MouseUpEvent {
        position: edge,
        button: MouseButton::Left,
        click_count: 2,
        ..Default::default()
    });
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert!(kept(cx).is_none());
    assert!((height(cx) - short).abs() < 2.);
}

#[gpui::test]
fn a_password_is_colored_while_it_is_typed(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let colored = |name: &str, cx: &mut VisualTestContext| {
        cx.run_until_parked();
        bench.desk.update(cx, |d, cx| {
            let Some(Text::Line(line)) = d.editor().unwrap().input(name) else {
                panic!("a line")
            };
            let line = line.read(cx);
            let ranges = line.decorations().iter().map(|part| part.range.clone());
            ranges.collect::<Vec<_>>()
        })
    };
    cx.dispatch_action(NewEntry);
    cx.run_until_parked();
    bench.type_in("Password", "aB1!", cx);
    assert_eq!(colored("Password", cx), [1..2, 2..3, 3..4]);
    bench.type_in("Password", "Zz", cx);
    // More text at the end takes its colours too.
    assert_eq!(colored("Password", cx), [1..2, 2..3, 3..4, 4..5]);
    bench.type_in("UserName", "aB1!", cx);
    assert!(colored("UserName", cx).is_empty());
}

#[gpui::test]
fn collapsed_groups_stay_collapsed_after_a_restart(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let folder = bench.dir.path().join("settings");
    let restart = |cx: &mut VisualTestContext| {
        cx.dispatch_action(Lock);
        cx.run_until_parked();
        let settings = Settings::at(Some(folder.clone()));
        bench.desk.update(cx, |d, _| d.settings = settings);
        bench.unlock("123", cx);
    };
    let shown =
        |cx: &mut VisualTestContext| bench.read(cx, |d| d.browser.as_ref().unwrap().shown());
    restart(cx);
    let all = shown(cx);
    assert!(all > 1, "groups below the root");
    let file = bench.dir.path().join("Example.kdbx");
    let before = std::fs::read(&file).unwrap();

    let root = bench.read(cx, |d| d.browser.as_ref().unwrap().groups[0].id.clone());
    bench.desk.update(cx, |d, cx| d.toggle_group(&root, cx));
    assert_eq!(shown(cx), 1);
    restart(cx);
    assert_eq!(shown(cx), 1);
    // The database is not written for it, and the settings do not name it.
    assert_eq!(std::fs::read(&file).unwrap(), before);
    let text = std::fs::read_to_string(folder.join("settings.json")).unwrap();
    assert!(text.contains("collapsed") && !text.contains(&root));

    bench.desk.update(cx, |d, cx| d.toggle_group(&root, cx));
    restart(cx);
    assert_eq!(shown(cx), all);
}

/// Holds what is at `from` over `to`.
fn drag(from: &'static str, to: &'static str, cx: &mut VisualTestContext) {
    let mut center = |name| cx.debug_bounds(name).expect(name).center();
    let (from, to) = (center(from), center(to));
    let (left, none) = (MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_down(from, left, none);
    cx.simulate_mouse_move(from + point(px(6.), px(6.)), Some(left), none);
    cx.simulate_mouse_move(to, Some(left), none);
    cx.run_until_parked();
}

fn drop_at(to: &'static str, cx: &mut VisualTestContext) {
    let to = cx.debug_bounds(to).expect(to).center();
    cx.simulate_mouse_up(to, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
}

#[gpui::test]
fn entries_and_groups_are_dragged_and_taken_back(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let session = bench.session(cx);
    let root = session.list_groups().unwrap()[0].id.clone();
    let group = |parent: &str, name: &str| {
        let made = session.save_group(None, parent.to_owned(), name.into());
        made.unwrap()
    };
    let work = group(&root, "Work");
    let bank = group(&root, "Bank");
    let deep = group(&bank, "Deep");
    bench.desk.update_in(cx, |d, w, cx| {
        let browser = d.browser.as_mut().unwrap();
        browser.reload_groups().unwrap();
        browser.open_group(Some(root.clone()), None, w, cx);
    });
    cx.run_until_parked();
    bench.add("Mail", "first", cx);
    let parent = |id: &str| {
        let groups = session.list_groups().unwrap();
        let found = groups.into_iter().find(|g| g.id == id);
        found.and_then(|g| g.parent_id).unwrap()
    };
    let inside = |id: &str| session.list_entries(id, 0, 10).unwrap().len();
    let offered = |cx: &mut VisualTestContext| {
        bench.read(cx, |d| d.browser.as_ref().unwrap().moved.is_some())
    };

    // The list of the old group stays, without the entry.
    drag("entry-Mail", "group-Work", cx);
    drop_at("group-Work", cx);
    assert_eq!((inside(&root), inside(&work)), (0, 1));
    assert!(bench.titles(cx).is_empty() && offered(cx));
    bench.desk.update_in(cx, |d, w, cx| d.undo_move(w, cx));
    cx.run_until_parked();
    assert_eq!((inside(&root), inside(&work)), (1, 0));
    assert_eq!(bench.titles(cx), ["Mail"]);
    assert!(!offered(cx));

    // Among all entries it stays, and the offer passes.
    bench
        .desk
        .update_in(cx, |d, w, cx| d.select_group(None, w, cx));
    cx.run_until_parked();
    drag("entry-Mail", "group-Work", cx);
    drop_at("group-Work", cx);
    assert_eq!((bench.titles(cx).len(), inside(&work)), (1, 1));
    cx.executor().advance_clock(Duration::from_secs(11));
    cx.run_until_parked();
    assert!(!offered(cx));

    // A group does not go into its own branch.
    drag("group-Bank", "group-Deep", cx);
    drop_at("group-Deep", cx);
    assert_eq!((parent(&bank), parent(&deep)), (root.clone(), bank.clone()));
    drag("group-Bank", "group-Work", cx);
    drop_at("group-Work", cx);
    assert_eq!((parent(&bank), parent(&deep)), (work.clone(), bank.clone()));
    bench.desk.update_in(cx, |d, w, cx| d.undo_move(w, cx));
    cx.run_until_parked();
    assert_eq!(parent(&bank), root);

    // Esc and the lock let go of it.
    drag("entry-Mail", "group-Bank", cx);
    cx.simulate_keystrokes("escape");
    drop_at("group-Bank", cx);
    assert_eq!(inside(&work), 1);
    drag("entry-Mail", "group-Bank", cx);
    bench.desk.update_in(cx, |d, w, cx| d.lock(w, cx));
    assert!(!cx.update(|_, cx| cx.has_active_drag()));
}

#[gpui::test]
fn a_collapsed_group_opens_under_a_dragged_entry(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let session = bench.session(cx);
    let root = session.list_groups().unwrap()[0].id.clone();
    let bank = session
        .save_group(None, root.clone(), "Bank".into())
        .unwrap();
    session
        .save_group(None, bank.clone(), "Deep".into())
        .unwrap();
    bench.desk.update_in(cx, |d, w, cx| {
        d.browser.as_mut().unwrap().reload_groups().unwrap();
        d.toggle_group(&bank, cx);
        d.select_group(Some(root), w, cx);
    });
    cx.run_until_parked();
    bench.add("Mail", "first", cx);
    let shown =
        |cx: &mut VisualTestContext| bench.read(cx, |d| d.browser.as_ref().unwrap().shown());
    let before = shown(cx);
    drag("entry-Mail", "group-Bank", cx);
    assert_eq!(shown(cx), before);
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(shown(cx), before + 1);
    // The Recycle Bin asks as the menu does.
    drag("entry-Mail", "group-Recycle Bin", cx);
    drop_at("group-Recycle Bin", cx);
    bench.answer("Move this item to the Recycle Bin?", 0, cx);
    assert!(session.search("").unwrap().is_empty());
}

#[gpui::test]
fn the_groups_scroll_under_a_dragged_entry(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let session = bench.session(cx);
    let root = session.list_groups().unwrap()[0].id.clone();
    for n in 0..80 {
        let name = format!("Group {n}");
        session.save_group(None, root.clone(), name).unwrap();
    }
    bench.desk.update_in(cx, |d, w, cx| {
        d.browser.as_mut().unwrap().reload_groups().unwrap();
        d.select_group(Some(root), w, cx);
    });
    cx.run_until_parked();
    bench.add("Mail", "first", cx);
    let area = |cx: &mut VisualTestContext| {
        bench.read(cx, |d| {
            let list = &d.browser.as_ref().unwrap().groups_scroll;
            let list = list.0.borrow().base_handle.clone();
            (list.bounds(), list.offset().y)
        })
    };
    drag("entry-Mail", "group-Group 1", cx);
    let (bounds, before) = area(cx);
    let edge = bounds.bottom_center() - point(px(0.), px(5.));
    let (left, none) = (MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(edge, Some(left), none);
    for _ in 0..10 {
        cx.executor().advance_clock(Duration::from_millis(20));
        cx.run_until_parked();
    }
    let after = area(cx).1;
    assert!(after < before - px(30.), "{before:?} {after:?}");
    // It ends with the drag.
    cx.simulate_keystrokes("escape");
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(area(cx).1, after);
}

#[gpui::test]
fn a_right_click_on_a_group_offers_its_commands(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let session = bench.session(cx);
    let root = session.list_groups().unwrap()[0].id.clone();
    let work = session.save_group(None, root.clone(), "Work".into());
    let work = work.unwrap();
    bench.desk.update_in(cx, |d, w, cx| {
        d.browser.as_mut().unwrap().reload_groups().unwrap();
        d.select_group(Some(root.clone()), w, cx);
    });
    cx.run_until_parked();
    let click = |name: &'static str, cx: &mut VisualTestContext| {
        let at = cx.debug_bounds(name).expect(name).center();
        cx.simulate_mouse_down(at, MouseButton::Right, Modifiers::default());
        cx.simulate_mouse_up(at, MouseButton::Right, Modifiers::default());
        cx.run_until_parked();
    };
    // Another group than the one shown, which stays.
    click("group-Work", cx);
    cx.simulate_keystrokes("down enter");
    cx.run_until_parked();
    bench.desk.update_in(cx, |d, w, cx| {
        let prompt = d.prompt.as_ref().expect("a question");
        assert_eq!(prompt.title, "Rename Group");
        let input = prompt.input.clone().unwrap();
        assert_eq!(input.read(cx).value(), "Work");
        input.update(cx, |input, cx| input.set_value("Office", w, cx));
        d.answer(0, w, cx);
    });
    cx.run_until_parked();
    bench.read(cx, |d| {
        let browser = d.browser.as_ref().unwrap();
        assert_eq!(browser.group_name(&work), "Office");
        assert_eq!(browser.group.as_ref(), Some(&root));
    });
    click("group-Office", cx);
    cx.simulate_keystrokes("up enter");
    cx.run_until_parked();
    bench.answer("Move this item to the Recycle Bin?", 0, cx);
    assert!(bench.read(cx, |d| d.browser.as_ref().unwrap().deleted(&work)));
}

#[gpui::test]
fn the_database_is_locked_with_the_system(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let (tell, events) = futures::channel::mpsc::unbounded();
    bench
        .desk
        .update_in(cx, |_, w, cx| Desk::heed(events, w, cx));
    let waits = |answer: &std::sync::mpsc::Receiver<()>| {
        answer.try_recv() == Err(std::sync::mpsc::TryRecvError::Empty)
    };

    bench.desk.update(cx, |d, _| {
        d.settings
            .change(|v| v.lock_on_system_lock = false)
            .unwrap();
    });
    let (leaving, answer) = crate::system::leaving();
    tell.unbounded_send(leaving).ok().unwrap();
    cx.run_until_parked();
    assert!(bench.read(cx, |d| d.browser.is_some()) && !waits(&answer));

    bench.desk.update(cx, |d, _| {
        d.settings.change(|v| v.lock_on_system_lock = true).unwrap();
    });
    bench.add("Mail", "first", cx);
    bench
        .desk
        .update(cx, |d, cx| d.copy("first".into(), true, cx));
    let (leaving, answer) = crate::system::leaving();
    tell.unbounded_send(leaving).ok().unwrap();
    for _ in 0..500 {
        cx.run_until_parked();
        if !waits(&answer) {
            break;
        }
        cx.executor().advance_clock(Duration::from_millis(20));
        std::thread::sleep(Duration::from_millis(10));
    }
    // The system waited until the change was in the file.
    assert!(!waits(&answer));
    assert!(bench.read(cx, |d| d.browser.is_none() && d.notice.is_none()));
    let left = cx.read_from_clipboard().and_then(|item| item.text());
    assert_ne!(left.as_deref(), Some("first"));
    bench.unlock("123", cx);
    assert_eq!(bench.titles(cx), ["Mail"]);
}

#[gpui::test]
fn a_password_copied_from_its_field_is_cleared_too(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let keys = |key: &str| {
        let with = if cfg!(target_os = "macos") {
            "cmd"
        } else {
            "ctrl"
        };
        format!("{with}-a {with}-{key}")
    };
    let clipboard = |cx: &mut VisualTestContext| {
        let item = cx.read_from_clipboard();
        item.and_then(|item| item.text()).unwrap_or_default()
    };
    cx.write_to_clipboard(ClipboardItem::new_string("theirs".into()));
    cx.dispatch_action(NewEntry);
    cx.run_until_parked();
    bench.type_in("Password", "first", cx);
    cx.simulate_keystrokes(&keys("c"));
    assert_eq!(clipboard(cx), "theirs", "nothing from behind dots");
    bench.desk.update_in(cx, |d, w, cx| {
        let Some(Text::Line(line)) = d.editor().unwrap().input("Password") else {
            panic!("a line")
        };
        line.update(cx, |line, cx| line.set_masked(false, w, cx));
    });
    for key in ["c", "x"] {
        cx.simulate_keystrokes(&keys(key));
        cx.run_until_parked();
        assert_eq!(clipboard(cx), "first");
        cx.executor().advance_clock(Duration::from_secs(31));
        cx.run_until_parked();
        assert_eq!(clipboard(cx), "");
    }
}

/// Stands in for the keychain: what is kept, and what to answer next.
#[derive(Default)]
struct Fingers {
    kept: Mutex<HashMap<String, String>>,
    refuse: Mutex<Option<Refusal>>,
}

impl Fingers {
    fn asked(&self) -> Result<(), Refusal> {
        self.refuse.lock().unwrap().map_or(Ok(()), Err)
    }

    fn passwords(&self) -> Vec<String> {
        self.kept.lock().unwrap().values().cloned().collect()
    }
}

impl Keeper for Fingers {
    fn available(&self) -> bool {
        true
    }
    fn save(&self, secret: &str, account: &str) -> Result<(), Refusal> {
        self.asked()?;
        let mut kept = self.kept.lock().unwrap();
        kept.insert(account.into(), secret.into());
        Ok(())
    }
    fn load(&self, account: &str) -> Result<Zeroizing<String>, Refusal> {
        self.asked()?;
        let kept = self.kept.lock().unwrap();
        let found = kept.get(account).ok_or(Refusal::Missing)?;
        Ok(Zeroizing::new(found.clone()))
    }
    fn delete(&self, account: &str) {
        self.kept.lock().unwrap().remove(account);
    }
    fn delete_all(&self) -> bool {
        self.kept.lock().unwrap().clear();
        true
    }
}

impl Bench {
    fn fingers(&self, cx: &mut VisualTestContext) -> Arc<Fingers> {
        let fingers = Arc::new(Fingers::default());
        let keeper = fingers.clone();
        self.desk.update(cx, |d, _| {
            d.keeper = keeper;
            d.recall();
        });
        fingers
    }

    fn touch(&self, cx: &mut VisualTestContext) {
        self.desk
            .update_in(cx, |d, w, cx| d.unlock_with_touch(w, cx));
        cx.run_until_parked();
    }

    fn open(&self, cx: &mut VisualTestContext) -> bool {
        self.read(cx, |d| d.browser.is_some())
    }

    fn lock(&self, cx: &mut VisualTestContext) {
        cx.dispatch_action(Lock);
        cx.run_until_parked();
        assert!(!self.open(cx));
    }

    fn change_password(&self, old: &str, new: &str, cx: &mut VisualTestContext) {
        self.desk.update_in(cx, |d, w, cx| d.open_key(w, cx));
        cx.run_until_parked();
        self.desk.update_in(cx, |d, w, cx| {
            let form = d.key_form().unwrap();
            let inputs = [&form.current, &form.password, &form.again].map(|s| s.input.clone());
            for (input, text) in inputs.iter().zip([old, new, new]) {
                input.update(cx, |input, cx| input.set_value(text.to_owned(), w, cx));
            }
            d.submit_key(w, cx);
        });
        cx.run_until_parked();
        assert!(self.desk.update(cx, |d, _| d.key_form().is_none()));
    }
}

#[gpui::test]
fn touch_id_opens_a_database_until_its_password_is_another(cx: &mut TestAppContext) {
    let (bench, cx) = start("", cx);
    let fingers = bench.fingers(cx);
    bench.touch(cx);
    assert!(!bench.open(cx), "nothing is kept yet");
    bench.desk.update(cx, |d, cx| d.want_touch(true, cx));
    bench.unlock("wrong", cx);
    assert!(fingers.passwords().is_empty());
    bench.unlock("123", cx);
    assert_eq!(fingers.passwords(), ["123"]);
    bench.lock(cx);

    *fingers.refuse.lock().unwrap() = Some(Refusal::Cancelled);
    bench.touch(cx);
    assert!(bench.read(cx, |d| !d.touching && d.error.is_none() && d.touch_id));
    *fingers.refuse.lock().unwrap() = None;
    bench.touch(cx);
    assert!(bench.open(cx));

    // The new password is kept once the file has it.
    bench.change_password("123", "456", cx);
    bench.session(cx).flush().unwrap();
    bench.lock(cx);
    assert_eq!(fingers.passwords(), ["456"]);
    bench.touch(cx);
    assert!(bench.open(cx));
    bench.lock(cx);

    // Changed by another program.
    *fingers.kept.lock().unwrap().values_mut().next().unwrap() = "old".into();
    bench.touch(cx);
    assert!(!bench.open(cx));
    assert!(bench.read(cx, |d| !d.touch_id && d.error.is_some()));
    assert!(fingers.passwords().is_empty());
    bench.unlock("456", cx);
    assert!(fingers.passwords().is_empty(), "only when wanted again");
    bench.lock(cx);
    bench.desk.update(cx, |d, cx| d.want_touch(true, cx));
    bench.unlock("456", cx);
    bench.lock(cx);
    assert_eq!(fingers.passwords(), ["456"]);
    bench.desk.update(cx, |d, cx| d.want_touch(false, cx));
    cx.run_until_parked();
    assert!(fingers.passwords().is_empty(), "turned off at once");
}

#[gpui::test]
fn a_finger_given_after_a_lock_opens_nothing(cx: &mut TestAppContext) {
    let (bench, cx) = start("", cx);
    bench.fingers(cx);
    bench.desk.update(cx, |d, cx| d.want_touch(true, cx));
    bench.unlock("123", cx);
    bench.lock(cx);
    bench.desk.update_in(cx, |d, w, cx| {
        d.unlock_with_touch(w, cx);
        assert!(d.touching);
        // Typing meanwhile does not start a second attempt.
        d.unlock(w, cx);
        assert!(d.opening.is_none());
        d.auto_lock("Test.", w, cx);
        assert!(!d.touching);
    });
    cx.run_until_parked();
    assert!(!bench.open(cx));
    assert!(bench.read(cx, |d| d.opening.is_none() && d.dialogs == 0));
}

#[gpui::test]
fn a_key_that_is_not_in_the_file_changes_nothing_remembered(cx: &mut TestAppContext) {
    let (bench, cx) = start("", cx);
    let fingers = bench.fingers(cx);
    bench.desk.update(cx, |d, cx| d.want_touch(true, cx));
    bench.unlock("123", cx);
    // Another program changes the file, so the new key cannot be written.
    let file = bench.dir.path().join("Example.kdbx");
    let other = Session::default();
    other.open_vault(&file, Some("123".into()), None).unwrap();
    let root = other.list_groups().unwrap()[0].id.clone();
    let fields = [("Title".into(), "Theirs".into())].into();
    other.save_entry(None, root, fields).unwrap();
    other.flush().unwrap();
    other.lock();
    bench.change_password("123", "456", cx);
    _ = bench.session(cx).flush();
    cx.run_until_parked();
    bench.desk.update_in(cx, |d, w, cx| {
        d.browser.as_mut().unwrap().read_status();
        d.key_saved(w, cx);
        assert!(d.browser.as_ref().unwrap().rekeyed.is_some());
    });
    cx.run_until_parked();
    assert_eq!(fingers.passwords(), ["123"]);
    bench.desk.update(cx, |d, cx| d.retry(cx));
    bench.desk.update_in(cx, |d, w, cx| d.reload(w, cx));
    bench.answer("Discard unsaved changes and reload the file?", 0, cx);
    assert!(bench.read(cx, |d| d.browser.as_ref().unwrap().rekeyed.is_none()));
    assert_eq!(fingers.passwords(), ["123"]);
}

#[gpui::test]
fn a_key_file_and_a_consent_are_remembered_until_forgotten(cx: &mut TestAppContext) {
    let (bench, cx) = start("", cx);
    let fingers = bench.fingers(cx);
    let key = bench.dir.path().join("a.key");
    std::fs::write(&key, "key file").unwrap();
    bench.unlock("123", cx);
    bench.desk.update_in(cx, |d, w, cx| d.open_key(w, cx));
    cx.run_until_parked();
    bench.desk.update_in(cx, |d, w, cx| {
        let form = d.key_form().unwrap();
        form.mode = crate::vault::KeyFile::Replace;
        form.key = Some(key.clone());
        let current = form.current.input.clone();
        current.update(cx, |input, cx| input.set_value("123", w, cx));
        d.submit_key(w, cx);
    });
    cx.run_until_parked();
    bench.lock(cx);
    assert_eq!(bench.read(cx, |d| d.key.clone()), Some(key.clone()));
    bench.desk.update(cx, |d, cx| d.want_touch(true, cx));
    bench.unlock("123", cx);
    assert!(bench.open(cx));
    bench.lock(cx);

    // The first change to a KDBX 4.0 database asks once.
    let old = copy(&bench.dir, "TestDatabase.kdbx");
    for asks in [true, false] {
        bench
            .desk
            .update_in(cx, |d, w, cx| d.select(Some(old.clone()), w, cx));
        assert_eq!(bench.read(cx, |d| d.key.clone()), None);
        bench.unlock("123", cx);
        cx.dispatch_action(NewEntry);
        cx.run_until_parked();
        assert_eq!(bench.read(cx, |d| d.prompt.is_some()), asks);
        if asks {
            bench.answer("Convert this database to KDBX 4.1?", 0, cx);
        }
        bench.lock(cx);
    }

    bench.desk.update_in(cx, |d, w, cx| {
        d.open_settings(w, cx);
        d.ask_forget(false, w, cx);
    });
    bench.answer("Forget all databases?", 1, cx);
    assert_eq!(fingers.passwords(), ["123"]);
    bench.desk.update_in(cx, |d, w, cx| {
        d.set_option(w, cx, |values| values.counts = false);
        d.ask_forget(false, w, cx);
    });
    bench.answer("Forget all databases?", 0, cx);
    assert!(fingers.passwords().is_empty());
    let first = bench.dir.path().join("Example.kdbx");
    bench.desk.update_in(cx, |d, w, cx| {
        assert!(d.outcome.is_some() && !d.settings.values().counts);
        d.select(Some(first), w, cx);
        assert!(d.key.is_none() && !d.touch_id);
        d.ask_forget(true, w, cx);
    });
    bench.answer("Reset all settings?", 0, cx);
    assert!(bench.read(cx, |d| d.settings.values().counts));
}

#[gpui::test]
fn a_site_icon_is_fetched_on_request_only(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let sent = Arc::new(Mutex::new(vec![]));
    let (log, icon) = (sent.clone(), include_bytes!("../assets/icon.png"));
    bench.desk.update(cx, |d, _| {
        d.fetch = Arc::new(move |domain, source| {
            let asked = match source {
                Source::Service => domain.to_owned(),
                Source::Site => format!("site {domain}"),
            };
            log.lock().unwrap().push(asked);
            let found = match source {
                Source::Service => domain == "a.example",
                Source::Site => domain != "none.example",
            };
            found.then(|| icon[..].to_vec())
        });
    });
    let add = |address: &str, cx: &mut VisualTestContext| {
        cx.dispatch_action(NewEntry);
        cx.run_until_parked();
        bench.type_in("Title", address, cx);
        bench.type_in("URL", address, cx);
        cx.dispatch_action(SaveEntry);
        cx.run_until_parked();
        bench.desk.update_in(cx, |d, w, cx| d.open_icons(w, cx));
        cx.run_until_parked();
    };
    let download = |cx: &mut VisualTestContext| {
        bench.desk.update_in(cx, |d, w, cx| d.download_icon(w, cx));
        cx.run_until_parked();
    };
    let iconed = |cx: &mut VisualTestContext| {
        bench.read(cx, |d| {
            let browser = d.browser.as_ref().unwrap();
            browser.detail.as_ref().unwrap().row.custom_icon.is_some()
        })
    };
    add("https://a.example/login?token=1", cx);
    download(cx);
    assert!(sent.lock().unwrap().is_empty(), "off by default");
    bench.desk.update_in(cx, |d, w, cx| {
        d.set_option(w, cx, |values| values.site_icons = true);
        d.download_icon(w, cx);
        // Cancelled before the answer.
        d.close_panel(w, cx);
    });
    cx.run_until_parked();
    assert!(!iconed(cx));
    bench.desk.update_in(cx, |d, w, cx| d.open_icons(w, cx));
    cx.run_until_parked();
    download(cx);
    assert!(iconed(cx));
    assert!(bench.read(cx, |d| d.browser.as_ref().unwrap().panel.is_none()));
    assert_eq!(*sent.lock().unwrap(), ["a.example", "a.example"]);

    // The site itself is asked only after a question, once.
    let last = || sent.lock().unwrap().last().unwrap().clone();
    add("b.example", cx);
    download(cx);
    bench.answer("Look for an icon on b.example?", 1, cx);
    assert!(!iconed(cx) && bench.read(cx, |d| d.error.is_some()));
    assert_eq!(last(), "b.example");
    bench.desk.update_in(cx, |d, w, cx| d.open_icons(w, cx));
    cx.run_until_parked();
    download(cx);
    bench.answer("Look for an icon on b.example?", 0, cx);
    assert!(iconed(cx) && bench.read(cx, |d| d.error.is_none() && d.free()));
    assert_eq!(last(), "site b.example");
    add("c.example", cx);
    download(cx);
    assert!(iconed(cx) && bench.read(cx, |d| d.prompt.is_none()));
    assert_eq!(last(), "site c.example");

    add("none.example", cx);
    download(cx);
    assert!(!iconed(cx));
    assert!(bench.read(cx, |d| d.error.is_some()));

    // The message stays until it is closed, and the entry stays open.
    let button = cx.debug_bounds("close-error").unwrap().center();
    cx.simulate_click(button, Modifiers::default());
    cx.run_until_parked();
    assert!(bench.read(cx, |d| d.error.is_none()));
    assert!(bench.read(cx, |d| d.browser.as_ref().unwrap().entry.is_some()));
    assert!(cx.debug_bounds("close-error").is_none());
}

#[gpui::test]
fn an_update_waits_for_the_last_write_or_is_given_up(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let (tell, asked) = futures::channel::mpsc::unbounded();
    let answers = Rc::new(RefCell::new(vec![]));
    let install = || {
        let answers = answers.clone();
        let install = Install::new(move |go_on| answers.borrow_mut().push(go_on));
        tell.unbounded_send(install).unwrap();
    };
    bench
        .desk
        .update_in(cx, |_, w, cx| Desk::heed_updates(asked, w, cx));
    // An open draft: the person stays with it.
    cx.dispatch_action(NewEntry);
    cx.run_until_parked();
    bench.type_in("Title", "Draft", cx);
    install();
    cx.run_until_parked();
    let last = bench.read(cx, |d| d.prompt.as_ref().unwrap().choices.len() - 1);
    assert!(answers.borrow().is_empty());
    bench.desk.update_in(cx, |d, w, cx| d.answer(last, w, cx));
    cx.run_until_parked();
    assert_eq!(*answers.borrow(), [false]);
    assert!(bench.open(cx));

    // A question of the app is open.
    bench
        .desk
        .update_in(cx, |d, w, cx| d.ask_forget(false, w, cx));
    install();
    cx.run_until_parked();
    assert_eq!(*answers.borrow(), [false, false]);
    bench.answer("Forget all databases?", 1, cx);

    cx.dispatch_action(SaveEntry);
    install();
    cx.run_until_parked();
    assert_eq!(*answers.borrow(), [false, false, true]);
    assert!(!bench.open(cx));
    let file = bench.dir.path().join("Example.kdbx");
    assert_eq!(stored_titles(&file), ["Draft"]);
}

#[gpui::test]
fn a_new_version_is_told_about_until_it_is_skipped(cx: &mut TestAppContext) {
    let (bench, cx) = start("", cx);
    let asked = Arc::new(Mutex::new(0));
    let answer = Arc::new(Mutex::new(None));
    let (count, given) = (asked.clone(), answer.clone());
    bench.desk.update(cx, |d, _| {
        d.latest = Arc::new(move || {
            *count.lock().unwrap() += 1;
            *given.lock().unwrap()
        });
    });
    let asked = || *asked.lock().unwrap();
    let pauses = |n, cx: &mut VisualTestContext| {
        for _ in 0..n {
            cx.executor().advance_clock(crate::update::PAUSE);
            cx.run_until_parked();
        }
    };
    let told = |cx: &mut VisualTestContext| bench.read(cx, |d| d.outcome.clone().unwrap());
    pauses(3, cx);
    assert_eq!(asked(), 0, "off by default");

    // Without an answer it tries again, silently.
    let turn = |on, cx: &mut VisualTestContext| {
        bench
            .desk
            .update_in(cx, |d, w, cx| d.set_check_updates(on, w, cx));
        cx.run_until_parked();
    };
    turn(true, cx);
    pauses(2, cx);
    assert_eq!(asked(), 3);
    assert!(bench.read(cx, |d| d.newer().is_none()
        && d.outcome.is_none()
        && d.error.is_none()));
    *answer.lock().unwrap() = Some((999, 0, 1));
    pauses(3, cx);
    assert_eq!(asked(), 4, "once a day");
    let button = cx.debug_bounds("newer-open").unwrap().center();
    click(button, cx);
    let page = "https://github.com/w512/Kivarion/releases/latest";
    assert_eq!(cx.opened_url().as_deref(), Some(page));

    // It is there with an open database as well.
    bench.unlock("123", cx);
    let skip = cx.debug_bounds("newer-skip").unwrap().center();
    click(skip, cx);
    let ask_again = |cx: &mut VisualTestContext| {
        bench.desk.update(cx, |d, cx| {
            _ = d.settings.change(|values| values.checked_ms = 0);
            d.look_daily(cx);
        });
        cx.run_until_parked();
    };
    ask_again(cx);
    assert_eq!(asked(), 5);
    assert!(cx.debug_bounds("newer").is_none());
    *answer.lock().unwrap() = Some((999, 0, 2));
    ask_again(cx);
    assert!(cx.debug_bounds("newer").is_some());
    turn(false, cx);
    ask_again(cx);
    assert_eq!(asked(), 6);
    assert!(cx.debug_bounds("newer").is_none());

    // A person always gets an answer.
    let check = |found, cx: &mut VisualTestContext| {
        *answer.lock().unwrap() = found;
        bench.desk.update(cx, |d, cx| d.check_updates(cx));
        cx.run_until_parked();
    };
    check(Some((999, 0, 2)), cx);
    assert!(told(cx).contains("999.0.2 is available"));
    assert!(cx.debug_bounds("newer").is_some());
    check(Some((1, 0, 0)), cx);
    assert!(told(cx).contains("is the newest version"));
    assert!(cx.debug_bounds("newer").is_none());
    check(None, cx);
    assert!(told(cx).contains("did not answer"));
}

fn clipboard(cx: &mut VisualTestContext) -> String {
    let item = cx.read_from_clipboard();
    item.and_then(|item| item.text()).unwrap_or_default()
}

fn click(at: gpui::Point<gpui::Pixels>, cx: &mut VisualTestContext) {
    cx.simulate_click(at, Modifiers::default());
    cx.run_until_parked();
}

/// Drags over a value from its left edge and presses the shortcut for Copy.
fn copy_part(value: &'static str, width: f32, cx: &mut VisualTestContext) {
    let bounds = cx.debug_bounds(value).expect(value);
    let start = bounds.origin + point(px(1.), bounds.size.height / 2.);
    let end = start + point(px(width), px(0.));
    cx.simulate_mouse_down(start, MouseButton::Left, Modifiers::default());
    cx.simulate_mouse_move(end, Some(MouseButton::Left), Modifiers::default());
    cx.simulate_mouse_up(end, MouseButton::Left, Modifiers::default());
    cx.run_until_parked();
    cx.simulate_keystrokes("secondary-c");
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn closing_the_window_keeps_the_database_open(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let file = bench.dir.path().join("Example.kdbx");
    bench.add("Kept", "secret", cx);
    let name = "Password";
    bench.desk.update(cx, |d, cx| d.reveal(name, cx));
    cx.dispatch_action(CloseWindow);
    cx.run_until_parked();
    bench.read(cx, |d| {
        let browser = d.browser.as_ref().expect("an open database");
        assert!(d.hidden && !d.covered && d.prompt.is_none());
        assert!(browser.revealed.is_none() && !browser.dirty());
    });
    assert!(std::fs::read(&file).unwrap().len() > 100);

    // A draft is asked about before the window goes, and may keep it there.
    bench.desk.update_in(cx, |d, w, cx| d.show_window(w, cx));
    cx.dispatch_action(EditEntry);
    cx.run_until_parked();
    bench.type_in("Title", "Changed", cx);
    cx.dispatch_action(CloseWindow);
    cx.run_until_parked();
    bench.answer("Save entry changes?", 2, cx);
    assert!(bench.read(cx, |d| !d.hidden));

    // What cannot be written is asked about, too.
    cx.dispatch_action(SaveEntry);
    cx.run_until_parked();
    std::fs::write(&file, b"theirs").unwrap();
    bench.add("Later", "x", cx);
    cx.executor().advance_clock(Duration::from_secs(1));
    cx.dispatch_action(CloseWindow);
    cx.run_until_parked();
    bench.answer("Changes could not be saved to the file", 2, cx);
    assert!(bench.read(cx, |d| !d.hidden && d.browser.is_some()));
    cx.dispatch_action(CloseWindow);
    cx.run_until_parked();
    bench.answer("Changes could not be saved to the file", 1, cx);
    assert!(bench.read(cx, |d| d.hidden && d.browser.is_some()));
    // The question about quitting brings the hidden window back.
    cx.dispatch_action(crate::Quit);
    cx.run_until_parked();
    assert!(bench.read(cx, |d| !d.hidden && d.prompt.is_some()));
    bench.answer("Changes could not be saved to the file", 2, cx);

    // With the other choice closing locks and quits.
    let session = bench.session(cx);
    bench.desk.update(cx, |d, _| {
        d.settings.change(|v| v.keep_running = false).unwrap()
    });
    cx.dispatch_action(CloseWindow);
    cx.run_until_parked();
    bench.answer("Changes could not be saved to the file", 1, cx);
    assert!(session.closed());
}

#[cfg(target_os = "macos")]
#[gpui::test]
fn a_typed_password_does_not_wait_in_a_closed_window(cx: &mut TestAppContext) {
    let (bench, cx) = start("", cx);
    bench.password("123", cx);
    cx.dispatch_action(CloseWindow);
    cx.run_until_parked();
    bench.desk.read_with(cx, |d, cx| {
        assert!(d.hidden && d.file.is_some());
        assert!(d.password.read(cx).value().is_empty());
    });
}

#[gpui::test]
fn the_list_is_sorted_both_ways(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    for title in ["a", "c", "b"] {
        bench.add(title, "x", cx);
    }
    bench
        .desk
        .update(cx, |d, cx| d.sort_by(Order::Title, true, cx));
    assert_eq!(bench.titles(cx), ["c", "b", "a"]);
    // The next list and the next database keep it.
    cx.dispatch_action(Lock);
    cx.run_until_parked();
    bench.unlock("123", cx);
    assert_eq!(bench.titles(cx), ["c", "b", "a"]);
}

#[gpui::test]
fn the_search_is_cleared_with_escape_and_gives_the_entry_back(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    for title in ["First", "Second"] {
        bench.add(title, "x", cx);
    }
    let shown = |cx: &mut VisualTestContext| {
        bench.read(cx, |d| {
            let detail = d.browser.as_ref().unwrap().detail.as_ref();
            detail.map(|detail| detail.row.title.clone())
        })
    };
    assert_eq!(shown(cx).as_deref(), Some("Second"));
    bench.search("Firs", cx);
    assert_eq!(shown(cx).as_deref(), Some("First"));
    cx.simulate_keystrokes("escape");
    cx.run_until_parked();
    assert_eq!(bench.titles(cx).len(), 2);
    assert_eq!(shown(cx).as_deref(), Some("Second"));

    // A click below the rows ends the selection, one on a row does not.
    let row = cx.debug_bounds("entry-First").unwrap().center();
    click(row, cx);
    assert_eq!(shown(cx).as_deref(), Some("First"));
    let below = cx.debug_bounds("entries").unwrap().bottom_center();
    click(below - point(px(0.), px(10.)), cx);
    assert_eq!(shown(cx), None);
}

#[gpui::test]
fn copying_is_confirmed_and_a_selected_secret_stays_a_secret(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    cx.dispatch_action(NewEntry);
    cx.run_until_parked();
    bench.type_in("Title", "Example mail", cx);
    bench.type_in("UserName", "somebody", cx);
    bench.type_in("Password", "aaaaaaaaaaaaaaaaaaaa", cx);
    cx.dispatch_action(SaveEntry);
    cx.run_until_parked();
    let marked = |cx: &mut VisualTestContext| {
        bench.read(cx, |d| {
            let copied = d.browser.as_ref().unwrap().copied.as_ref();
            copied.map(|(name, _)| name.clone())
        })
    };

    cx.dispatch_action(CopyUsername);
    assert_eq!(clipboard(cx), "somebody");
    assert_eq!(marked(cx).as_deref(), Some("UserName"));
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert_eq!(marked(cx), None);
    cx.dispatch_action(CopyPassword);
    assert_eq!(clipboard(cx).len(), 20);
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(31));
    cx.run_until_parked();
    assert_eq!(clipboard(cx), "");

    // Text of the entry is selected like any other and is not cleared.
    copy_part("title", 40., cx);
    let part = clipboard(cx);
    assert!(
        !part.is_empty() && "Example mail".starts_with(&part),
        "{part:?}"
    );
    copy_part("value-UserName", 30., cx);
    let part = clipboard(cx);
    assert!(
        !part.is_empty() && "somebody".starts_with(&part),
        "{part:?}"
    );
    cx.executor().advance_clock(Duration::from_secs(31));
    cx.run_until_parked();
    assert_eq!(clipboard(cx), part);

    // Nothing can be taken from behind the dots.
    copy_part("value-Password", 60., cx);
    assert!(!clipboard(cx).contains('\u{2022}'));
    bench.desk.update(cx, |d, cx| d.reveal("Password", cx));
    cx.run_until_parked();
    copy_part("value-Password", 60., cx);
    let part = clipboard(cx);
    assert!(
        !part.is_empty() && part.bytes().all(|b| b == b'a'),
        "{part:?}"
    );
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(31));
    cx.run_until_parked();
    assert_eq!(clipboard(cx), "");
    // Hidden again, it is not copied from the old selection either.
    bench.desk.update(cx, |d, cx| d.reveal("Password", cx));
    cx.run_until_parked();
    cx.simulate_keystrokes("secondary-c");
    assert_eq!(clipboard(cx), "");
}

#[gpui::test]
fn closing_ends_the_session_where_no_window_is_kept(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    bench.add("Written", "x", cx);
    let session = bench.session(cx);
    bench.desk.update(cx, |d, _| {
        // Only macOS can bring the window back.
        let on = !cfg!(target_os = "macos");
        d.settings.change(|v| v.keep_running = on).unwrap();
    });
    cx.dispatch_action(CloseWindow);
    cx.run_until_parked();
    assert!(session.closed() && bench.read(cx, |d| !d.hidden));
    bench.unlock("123", cx);
    assert_eq!(bench.titles(cx), ["Written"]);
}

#[gpui::test]
fn the_end_of_the_app_keeps_what_it_could_not_write(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let file = bench.dir.path().join("Example.kdbx");
    let folder = bench.dir.path().join("settings");
    bench.desk.update(cx, |d, _| {
        d.settings = Settings::at(Some(folder.clone()));
    });
    let notice = || Settings::at(Some(folder.clone())).notice(Some(&file));

    // The queue is written without a copy.
    bench.add("First", "one", cx);
    bench.desk.update(cx, |d, _| d.write_last());
    assert_eq!(stored(&file), [("First".into(), "one".into())]);
    assert!(notice().is_none());

    // In a conflict the file stays as the other program left it.
    let theirs = [std::fs::read(&file).unwrap(), vec![0]].concat();
    std::fs::write(&file, &theirs).unwrap();
    bench.add("Second", "two", cx);
    bench.desk.update(cx, |d, _| d.write_last());
    assert_eq!(std::fs::read(&file).unwrap(), theirs);
    let kept = notice().expect("a notice for the next start");
    assert!(kept.reason.contains("closed before"));
    let copy = kept.recovery.expect("a copy");
    assert_eq!(stored(&copy).len(), 2);

    // Another copy of the same second does not replace the first.
    bench.desk.update(cx, |d, _| d.write_last());
    assert_ne!(notice().unwrap().recovery.unwrap(), copy);

    // The app ends while a lock is at work: one copy, told once.
    let copies = || {
        let recovery = copy.parent().unwrap();
        std::fs::read_dir(recovery).unwrap().count()
    };
    let before = copies();
    bench.desk.update_in(cx, |d, w, cx| {
        d.auto_lock("Locked.", w, cx);
        assert!(d.browser.is_none() && d.locking.is_some());
        d.write_last();
    });
    let last = notice();
    assert_eq!(copies(), before + 1);
    cx.run_until_parked();
    assert!(bench.read(cx, |d| d.locking.is_none() && d.browser.is_none()));
    assert!(copies() == before + 1 && notice() == last);
}

/// Files for kdbxweb and KeePassXC. scripts/test-copies.sh names the folder
/// and reads what the tests below leave there.
fn hand_over(from: &std::path::Path, name: &str) {
    if let Some(folder) = std::env::var_os("KIVARION_TEST_COPIES") {
        std::fs::copy(from, PathBuf::from(folder).join(name)).unwrap();
    }
}

impl Bench {
    fn add_group(&self, name: &str, cx: &mut VisualTestContext) {
        self.desk
            .update_in(cx, |d, w, cx| d.name_group(None, w, cx));
        cx.run_until_parked();
        cx.simulate_input(name);
        self.answer("New Group", 0, cx);
        assert!(self.read(cx, |d| d.error.is_none()));
    }

    /// Changes fields of the entry on screen and saves it.
    fn change_entry(&self, fields: &[(&str, &str)], cx: &mut VisualTestContext) {
        cx.dispatch_action(EditEntry);
        cx.run_until_parked();
        self.fill(fields, cx);
    }

    fn fill(&self, fields: &[(&str, &str)], cx: &mut VisualTestContext) {
        for (name, value) in fields {
            self.desk.update_in(cx, |d, w, cx| {
                let input = d.editor().unwrap().input(name).unwrap();
                let value = value.to_string();
                match input {
                    Text::Line(line) => line.update(cx, |line, cx| line.set_value(value, w, cx)),
                    Text::Area(area) => area.update(cx, |area, cx| area.set_value(value, w, cx)),
                }
            });
            // Setting a value may tell nobody; the draft is what is saved.
            let editor = |d: &mut Desk| d.editor().unwrap().draft.set(name, value.to_string());
            self.desk.update(cx, |d, _| editor(d));
        }
        cx.dispatch_action(SaveEntry);
        cx.run_until_parked();
        self.read(cx, |d| {
            assert!(d.error.is_none(), "{:?}", d.error);
            assert!(d.browser.as_ref().unwrap().editor.is_none());
        });
    }

    fn written(&self, cx: &mut VisualTestContext) {
        let status = self.session(cx).flush().unwrap();
        assert!(status.problem.is_none() && status.saved == status.revision);
        cx.run_until_parked();
    }
}

#[gpui::test]
fn a_converted_file_keeps_everything_else(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("TestDatabase.kdbx", cx);
    let file = bench.dir.path().join("TestDatabase.kdbx");
    let before = std::fs::read(&file).unwrap();
    let root = bench.session(cx).list_groups().unwrap()[0].id.clone();
    bench.desk.update_in(cx, |d, w, cx| {
        d.browser.as_mut().unwrap().group = Some(root);
        d.name_group(None, w, cx);
    });
    bench.answer("Convert this database to KDBX 4.1?", 0, cx);
    cx.simulate_input("Native verification");
    bench.answer("New Group", 0, cx);
    bench.add("First title", "dummy-123", cx);
    bench.change_entry(
        &[("Title", "Native verification entry"), ("Notes", "Updated")],
        cx,
    );
    bench.written(cx);
    // A slow run may write more than once: the old file is the oldest backup.
    let backups = bench.session(cx).backups().unwrap();
    let oldest = std::fs::read(&backups.last().unwrap().path).unwrap();
    assert!(oldest == before);
    hand_over(&file, "edited.kdbx");
}

#[gpui::test]
fn a_new_database_goes_to_its_first_file(cx: &mut TestAppContext) {
    let (bench, cx) = start("", cx);
    cx.dispatch_action(NewDatabase);
    cx.run_until_parked();
    bench.desk.update_in(cx, |d, w, cx| {
        let fresh = d.fresh.as_ref().unwrap();
        for input in [fresh.password.clone(), fresh.again.clone()] {
            input.update(cx, |input, cx| input.set_value("123", w, cx));
        }
        d.create_database(w, cx);
    });
    cx.run_until_parked();
    bench.add_group("Work", cx);
    bench.add("Native example", "dummy", cx);
    bench.change_entry(&[("Notes", "Edited in memory")], cx);
    let path = bench.dir.path().join("first.kdbx");
    let target = path.clone();
    bench
        .desk
        .update_in(cx, |d, w, cx| d.copy_to(target, None, w, cx));
    cx.run_until_parked();
    assert_eq!(stored(&path), [("Native example".into(), "dummy".into())]);
    hand_over(&path, "new.kdbx");
}

#[gpui::test]
fn a_backup_with_the_old_password_gets_the_new_one(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let file = bench.dir.path().join("Example.kdbx");
    bench.add_group("Before key change", cx);
    bench.written(cx);
    bench.change_password("123", "456", cx);
    bench.written(cx);

    // The oldest backup is older than the group and the password.
    let submit = |password: &'static str, cx: &mut VisualTestContext| {
        bench.desk.update_in(cx, |d, w, cx| {
            let Some(Panel::Restore(form)) = &mut d.browser.as_mut().unwrap().panel else {
                panic!("the backups")
            };
            form.selected = form.slots.len() - 1;
            let input = form.password.input.clone();
            input.update(cx, |input, cx| input.set_value(password, w, cx));
            d.submit_restore(w, cx);
        });
        cx.run_until_parked();
    };
    bench.desk.update_in(cx, |d, w, cx| d.open_restore(w, cx));
    submit("", cx);
    bench.read(cx, |d| {
        assert!(d.prompt.is_none());
        assert!(matches!(&d.browser.as_ref().unwrap().panel, Some(Panel::Restore(f)) if f.message.is_some()));
    });
    submit("123", cx);
    bench.answer("Restore this backup?", 0, cx);
    bench.written(cx);
    bench.add_group("Autosaved after restore", cx);
    bench.written(cx);

    let names = |password: &str| {
        let session = Session::default();
        session.open_vault(&file, Some(password.into()), None)?;
        let groups = session.list_groups()?.into_iter().map(|g| g.name);
        Ok::<Vec<_>, kivarion_core::Error>(groups.collect())
    };
    let found = names("456").unwrap();
    assert!(found.contains(&"Autosaved after restore".into()));
    assert!(!found.contains(&"Before key change".into()));
    assert!(names("123").is_err());
    hand_over(&file, "autosaved.kdbx");
    hand_over(
        &bench.dir.path().join("Example.kdbx.bak"),
        "autosaved.kdbx.bak",
    );
}

#[gpui::test]
fn a_recovery_copy_is_a_private_database(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let file = bench.dir.path().join("Example.kdbx");
    let folder = bench.dir.path().join("settings");
    bench.desk.update(cx, |d, _| {
        d.settings = Settings::at(Some(folder.clone()));
    });
    let theirs = [std::fs::read(&file).unwrap(), vec![0]].concat();
    std::fs::write(&file, theirs).unwrap();
    bench.add_group("Blocked", cx);
    bench
        .desk
        .update_in(cx, |d, w, cx| d.auto_lock("Locked.", w, cx));
    cx.run_until_parked();
    let copy = bench.read(cx, |d| d.notice.clone().unwrap().recovery.unwrap());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = |path: &std::path::Path| path.metadata().unwrap().permissions().mode() & 0o777;
        assert_eq!((mode(&copy), mode(copy.parent().unwrap())), (0o600, 0o700));
    }
    hand_over(&copy, "recovery.kdbx");
}

#[gpui::test]
fn a_card_keeps_its_secrets_files_icon_and_history(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    let file = bench.dir.path().join("Example.kdbx");
    bench
        .desk
        .update_in(cx, |d, w, cx| d.new_entry(true, w, cx));
    cx.run_until_parked();
    bench.desk.update(cx, |d, _| {
        let draft = &mut d.editor().unwrap().draft;
        assert!(draft.is_card() && draft.add_field("Code word", true));
        draft.set("Code word", "hidden".into());
    });
    bench.fill(
        &[
            ("Title", "New credit card"),
            ("Cardholder", "TEST HOLDER"),
            ("Card Number", "0004 1111 1111 1111"),
            ("Expiry Date", "08/29"),
            ("CVV/CVC", "012"),
            ("PIN", "0042"),
        ],
        cx,
    );
    let id = bench.read(cx, |d| d.browser.as_ref().unwrap().entry.clone().unwrap());

    let scan: Vec<u8> = (0..70_000u32).map(|i| (i % 251) as u8).collect();
    let source = |name: &str, data: &[u8]| {
        let folder = tempfile::tempdir_in(bench.dir.path()).unwrap().keep();
        std::fs::write(folder.join(name), data).unwrap();
        folder.join(name)
    };
    let sources = [
        source("scan.bin", &scan),
        source("extra.bin", b"extra"),
        source("SCAN.BIN", b"second"),
    ];
    for path in &sources {
        bench.desk.update_in(cx, |d, w, cx| {
            d.attach_to_entry(id.clone(), path.clone(), w, cx)
        });
        cx.run_until_parked();
    }
    bench
        .desk
        .update_in(cx, |d, w, cx| d.ask_remove("extra.bin".into(), w, cx));
    bench.answer("Delete “extra.bin”?", 0, cx);
    bench
        .desk
        .update_in(cx, |d, w, cx| d.ask_rename("SCAN (2).BIN".into(), w, cx));
    bench.desk.update_in(cx, |d, w, cx| {
        let input = d.prompt.as_ref().unwrap().input.clone().unwrap();
        input.update(cx, |input, cx| input.set_value("notes.txt", w, cx));
    });
    bench.answer("Rename Attachment", 0, cx);
    let image = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/icon.png");
    bench
        .desk
        .update_in(cx, |d, w, cx| d.icon_from(id.clone(), image.into(), w, cx));
    cx.run_until_parked();

    bench.change_entry(&[("PIN", "9999"), ("Title", "Changed card")], cx);
    bench.desk.update_in(cx, |d, w, cx| {
        d.open_history(w, cx);
        let Some(Panel::History { versions, .. }) = &d.browser.as_ref().unwrap().panel else {
            panic!("the history")
        };
        let changes = &versions[0].changes;
        let told = |c: &Option<String>| c.as_ref().is_some_and(|v| v.contains("0042"));
        assert!(!changes.iter().any(|c| told(&c.before) || told(&c.after)));
        d.ask_restore(w, cx);
    });
    bench.answer("Restore this version?", 0, cx);
    bench.written(cx);

    // Read again from the file.
    let session = Session::default();
    session.open_vault(&file, Some("123".into()), None).unwrap();
    let detail = session.get_entry(&id).unwrap();
    assert_eq!(detail.row.title, "New credit card");
    assert!(detail.row.custom_icon.is_some() && detail.history_count >= 7);
    let names: Vec<_> = detail.attachments.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["notes.txt", "scan.bin"]);
    assert_eq!(*session.attachment_data(&id, "scan.bin").unwrap(), scan);
    for (name, value) in [
        ("Card Number", "0004 1111 1111 1111"),
        ("CVV/CVC", "012"),
        ("PIN", "0042"),
        ("Code word", "hidden"),
    ] {
        assert_eq!(session.reveal(&id, name).unwrap(), value);
        let field = detail.fields.iter().find(|f| f.name == name).unwrap();
        assert!(field.value.is_none(), "{name} is masked");
    }
    hand_over(&file, "features.kdbx");
    hand_over(&sources[0], "features.kdbx.scan");
}

#[gpui::test]
fn the_columns_keep_their_widths_in_any_window(cx: &mut TestAppContext) {
    let (bench, cx) = start("", cx);
    cx.simulate_resize(size(px(1120.), px(720.)));
    bench.desk.update(cx, |d, _| d.resized((325., 379.)));
    bench.unlock("123", cx);
    let widths = |width: f32, cx: &mut VisualTestContext| {
        cx.simulate_resize(size(px(width), px(720.)));
        cx.run_until_parked();
        let mut width = |name| {
            cx.debug_bounds(name)
                .expect(name)
                .size
                .width
                .as_f32()
                .round()
        };
        let groups = width("column-groups");
        [groups, width("column-entries"), width("column-detail")]
    };
    let check = |cx: &mut VisualTestContext| {
        for width in [1120., 1632., 2560., 1120.] {
            let detail = width - 325. - 379.;
            assert_eq!(widths(width, cx), [325., 379., detail], "in {width}");
        }
    };
    check(cx);
    // The entry stays in sight in a narrow window, and what was chosen returns.
    let [groups, entries, detail] = widths(760., cx);
    assert!(
        groups >= 170. && entries >= 215. && detail >= 279.,
        "{detail}"
    );
    // Each was rounded.
    assert!((groups + entries + detail - 760.).abs() < 2.);
    check(cx);
    assert_eq!(
        bench.read(cx, |d| d.settings.values().widths()),
        (325., 379.)
    );
}

#[gpui::test]
fn details_fill_a_large_window_only_on_request(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    cx.simulate_resize(size(px(2000.), px(720.)));
    bench.add("First", "secret", cx);
    let mut measure = |wide: bool| {
        bench.desk.update_in(cx, |d, w, cx| {
            d.set_option(w, cx, |values| values.wide = wide);
        });
        cx.run_until_parked();
        let mut width = |name| {
            cx.debug_bounds(name)
                .expect(name)
                .size
                .width
                .as_f32()
                .round()
        };
        let column = width("column-detail");
        let details = width("details");
        cx.dispatch_action(EditEntry);
        cx.run_until_parked();
        let editor = cx
            .debug_bounds("editor")
            .unwrap()
            .size
            .width
            .as_f32()
            .round();
        bench
            .desk
            .update_in(cx, |d, w, cx| d.settle(w, cx, |_, _, _| {}));
        cx.run_until_parked();
        (column, details, editor)
    };
    let (column, details, editor) = measure(false);
    assert!(
        details < column && editor == details,
        "{details} of {column}"
    );
    let (column, details, editor) = measure(true);
    assert_eq!((details, editor), (column, column));
}

#[gpui::test]
fn the_place_of_the_window_is_kept_once_it_rests(cx: &mut TestAppContext) {
    let (bench, cx) = start("", cx);
    let folder = bench.dir.path().join("settings");
    bench
        .desk
        .update(cx, |d, _| d.settings = Settings::at(Some(folder.clone())));
    let written = || Settings::at(Some(folder.clone())).values().window.clone();
    let pause = |ms, cx: &mut VisualTestContext| {
        cx.executor().advance_clock(Duration::from_millis(ms));
        cx.run_until_parked();
    };
    cx.simulate_resize(size(px(900.), px(600.)));
    pause(300, cx);
    cx.simulate_resize(size(px(1000.), px(650.)));
    pause(300, cx);
    assert_eq!(written(), None);
    pause(300, cx);
    let place = written().expect("the place");
    let bounds = cx.update(|_, cx| crate::place::restored(Some(&place), cx).1);
    assert_eq!(bounds.get_bounds().size, size(px(1000.), px(650.)));

    // Leaving does not wait.
    cx.simulate_resize(size(px(1010.), px(650.)));
    bench.desk.update(cx, |d, _| d.keep_place());
    assert_ne!(written(), Some(place));
}

#[gpui::test]
fn an_address_opens_with_a_click_and_is_still_selected_by_a_drag(cx: &mut TestAppContext) {
    let (bench, cx) = Bench::unlocked("", cx);
    cx.dispatch_action(NewEntry);
    cx.run_until_parked();
    bench.type_in("Title", "Mail", cx);
    bench.type_in("URL", "example.com/login", cx);
    cx.dispatch_action(SaveEntry);
    cx.run_until_parked();

    let whole = "example.com/login";
    copy_part("value-URL", 60., cx);
    let copied = clipboard(cx);
    assert!(
        !copied.is_empty() && copied.len() < whole.len(),
        "{copied:?}"
    );
    assert!(whole.starts_with(&copied), "{copied:?}");
    assert_eq!(cx.opened_url(), None);

    // The empty space after it is not a link.
    let row = cx.debug_bounds("value-URL").unwrap();
    click(row.top_right() + point(px(-2.), row.size.height / 2.), cx);
    assert_eq!(cx.opened_url(), None);
    let address = cx.debug_bounds("address").unwrap().center();
    click(address, cx);
    assert_eq!(
        cx.opened_url().as_deref(),
        Some("https://example.com/login")
    );
}

#[cfg(unix)]
#[gpui::test]
fn the_file_can_be_reloaded_after_a_failed_write(cx: &mut TestAppContext) {
    use std::os::unix::fs::PermissionsExt as _;
    let (bench, cx) = Bench::unlocked("", cx);
    let file = bench.dir.path().join("Example.kdbx");
    bench.add("Kept", "pw", cx);
    bench.session(cx).flush().unwrap();
    let allow = |mode| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(bench.dir.path(), mode).unwrap();
    };
    allow(0o500);
    bench.add("Lost", "pw", cx);
    _ = bench.session(cx).flush();
    cx.run_until_parked();
    bench.desk.update(cx, |d, cx| {
        let browser = d.browser.as_mut().unwrap();
        browser.read_status();
        let problem = browser.status.problem;
        assert!(problem.is_some() && problem != Some(Problem::Conflict));
        cx.notify();
    });
    cx.run_until_parked();

    // Without the file our changes stay.
    let aside = file.with_extension("aside");
    allow(0o700);
    std::fs::rename(&file, &aside).unwrap();
    let reload = |cx: &mut VisualTestContext| {
        click(cx.debug_bounds("reload").unwrap().center(), cx);
        bench.answer("Discard unsaved changes and reload the file?", 0, cx);
    };
    reload(cx);
    assert_eq!(bench.titles(cx).len(), 2);
    assert!(bench.read(cx, |d| d.error.is_some()
        && d.browser.as_ref().unwrap().dirty()));
    std::fs::rename(&aside, &file).unwrap();
    reload(cx);
    assert_eq!(bench.titles(cx), ["Kept"]);
    assert!(bench.read(cx, |d| d.error.is_none()
        && !d.browser.as_ref().unwrap().dirty()));
}
