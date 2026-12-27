//! The window without a screen, on copies of the public fixtures.
use crate::{Lock, bind, desk::Desk};
use gpui::{AppContext as _, ClipboardItem, Entity, TestAppContext, VisualTestContext};
use gpui_component::Root;
use std::{path::PathBuf, time::Duration};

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

fn start<'a>(name: &str, cx: &'a mut TestAppContext) -> (Bench, &'a mut VisualTestContext) {
    // A key derivation takes real time on another thread.
    cx.executor().allow_parking();
    cx.update(|cx| {
        gpui_component::init(cx);
        bind(cx);
    });
    let dir = tempfile::tempdir().unwrap();
    let file = copy(&dir, name);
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
