//! Drives the whole window with simulated clicks and keys, as a user would,
//! and checks what ends up on screen, in the database and on disk.

use super::*;
use eframe::egui::{Event, PointerButton, Pos2, Rect};

struct Window {
    ctx: egui::Context,
    app: ShioriApp,
    frame: eframe::Frame,
    /// Seconds since the window opened, advanced by hand.
    time: f64,
    /// Every text drawn in the last frame, and where.
    texts: Vec<(String, Rect)>,
    files: tempfile::TempDir,
    _data: tempfile::TempDir,
}

impl Window {
    /// Opens Shiori on a folder holding `entries` (a trailing `/` makes a folder).
    fn open(entries: &[&str]) -> Self {
        let data = tempfile::tempdir().unwrap();
        let files = tempfile::tempdir().unwrap();
        for entry in entries {
            let path = files.path().join(entry.trim_end_matches('/'));
            if entry.ends_with('/') {
                std::fs::create_dir(path).unwrap();
            } else {
                std::fs::write(path, "x").unwrap();
            }
        }
        let db = Db::open_in(data.path()).unwrap();
        db.add_root(files.path()).unwrap();
        let ctx = egui::Context::default();
        let cc = eframe::CreationContext::_new_kittest(ctx.clone());
        let app = ShioriApp::new(&cc, db, data.path().join("webview"), None);
        let mut window = Self {
            ctx,
            app,
            frame: eframe::Frame::_new_kittest(),
            time: 0.0,
            texts: vec![],
            files,
            _data: data,
        };
        window.settle();
        window
    }

    fn draw(&mut self, modifiers: Modifiers, mut events: Vec<Event>) {
        self.time += 1.0 / 60.0;
        events.insert(0, Event::ModifiersChanged(modifiers));
        let input = egui::RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, egui::vec2(1280.0, 800.0))),
            time: Some(self.time),
            events,
            ..Default::default()
        };
        let (app, frame) = (&mut self.app, &mut self.frame);
        let mut output = self.ctx.run_ui(input, |ui| eframe::App::ui(app, ui, frame));
        self.texts.clear();
        for clipped in std::mem::take(&mut output.shapes) {
            collect_texts(&clipped.shape, &mut self.texts);
        }
        output.drop_without_applying_deltas();
    }

    /// Draws until scans and searches are done and the screen shows the result.
    fn settle(&mut self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            self.draw(Modifiers::NONE, vec![]);
            if self.app.startup_frame.is_none()
                && self.app.scanning.is_empty()
                && !self.app.dirty
                && self.app.shown_gen == self.app.query_gen
                && !self.app.sidebar_dirty
                && self.app.sidebar_shown_gen == self.app.sidebar_gen
            {
                break;
            }
            assert!(Instant::now() < deadline, "the window did not settle");
            std::thread::sleep(Duration::from_millis(5));
        }
        self.draw(Modifiers::NONE, vec![]);
    }

    fn shows(&self, text: &str) -> bool {
        self.texts.iter().any(|(t, _)| t.contains(text))
    }

    /// Where a text is; the left-most one if it is on screen more than once
    /// (the file list is left of the detail panel, which repeats the name).
    fn find(&self, text: &str) -> Pos2 {
        self.texts
            .iter()
            .filter(|(t, _)| t.contains(text))
            .map(|(_, rect)| rect.center())
            .min_by(|a, b| a.x.total_cmp(&b.x))
            .unwrap_or_else(|| panic!("{text:?} is not on screen"))
    }

    fn click(&mut self, text: &str, modifiers: Modifiers) {
        self.click_at(self.find(text), PointerButton::Primary, modifiers);
    }

    fn click_at(&mut self, pos: Pos2, button: PointerButton, modifiers: Modifiers) {
        self.time += 1.0; // never a double click
        self.draw(modifiers, vec![Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            let button = Event::PointerButton {
                pos,
                button,
                pressed,
                modifiers,
            };
            self.draw(modifiers, vec![button]);
        }
        self.settle();
    }

    /// Picks an entry from the right-click menu of a text.
    fn choose(&mut self, text: &str, entry: &str) {
        self.click_at(self.find(text), PointerButton::Secondary, Modifiers::NONE);
        self.click(entry, Modifiers::NONE);
    }

    /// Clicks a dialog's button; the title above it may read the same.
    fn answer(&mut self, button: &str) {
        let pos = self
            .texts
            .iter()
            .filter(|(t, _)| t == button)
            .map(|(_, rect)| rect.center())
            .max_by(|a, b| a.y.total_cmp(&b.y))
            .unwrap_or_else(|| panic!("no {button:?} button on screen"));
        self.click_at(pos, PointerButton::Primary, Modifiers::NONE);
    }

    /// Picks a menu entry that loses something and checks that nothing is lost
    /// before the dialog's `button` is clicked.
    fn remove(&mut self, text: &str, entry: &str, button: &str, exists: fn(&Self) -> bool) {
        self.choose(text, entry);
        assert!(self.app.dialog_open() && exists(self), "{entry}: not asked");
        self.press(Key::Enter, Modifiers::NONE);
        assert!(self.app.dialog_open() && exists(self), "{entry}: Enter");
        self.press(Key::Escape, Modifiers::NONE);
        assert!(!self.app.dialog_open() && exists(self), "{entry}: Esc");
        self.choose(text, entry);
        self.answer("Cancel");
        assert!(!self.app.dialog_open() && exists(self), "{entry}: Cancel");
        self.choose(text, entry);
        self.answer(button);
        assert!(!self.app.dialog_open() && !exists(self), "{entry}: agreed");
        assert_eq!(self.error(), None);
    }

    fn press(&mut self, key: Key, modifiers: Modifiers) {
        for pressed in [true, false] {
            let event = Event::Key {
                key,
                physical_key: None,
                pressed,
                repeat: false,
                modifiers,
            };
            self.draw(modifiers, vec![event]);
        }
        self.settle();
    }

    fn type_text(&mut self, text: &str) {
        for c in text.chars() {
            self.draw(Modifiers::NONE, vec![Event::Text(c.to_string())]);
        }
    }

    /// The selected files' names, in the order of the list.
    fn selected(&self) -> Vec<String> {
        let rows = self.app.selected_rows();
        rows.into_iter().map(|r| r.name.clone()).collect()
    }

    /// `name: note` of every file, read back from the database.
    fn notes(&self) -> Vec<String> {
        let all = Filter::default();
        let rows = self
            .app
            .db
            .search(&Scope::All, &all, SortKey::Name, false, 100);
        rows.unwrap()
            .iter()
            .map(|r| format!("{}: {}", r.name, r.comment))
            .collect()
    }

    fn error(&self) -> Option<&str> {
        let (message, _) = self.app.toast.as_ref()?;
        message.starts_with("Error").then_some(message.as_str())
    }
}

fn collect_texts(shape: &egui::Shape, texts: &mut Vec<(String, Rect)>) {
    match shape {
        egui::Shape::Vec(shapes) => shapes.iter().for_each(|s| collect_texts(s, texts)),
        egui::Shape::Text(t) => texts.push((
            t.galley.text().to_owned(),
            t.galley.rect.translate(t.pos.to_vec2()),
        )),
        _ => {}
    }
}

/// What the notes box shows while it is empty, for one file and for several.
const NOTE_FOR_ONE: &str = "Write a note";
const NOTE_FOR_SEVERAL: &str = "Typing here replaces";

#[test]
fn a_note_is_saved_only_to_the_files_it_was_written_for() {
    let mut w = Window::open(&["a.txt", "b.txt", "c.txt", "d.txt"]);
    w.click("b.txt", Modifiers::NONE);
    w.click(NOTE_FOR_ONE, Modifiers::NONE);
    w.type_text("keep me");
    w.click("c.txt", Modifiers::NONE);
    assert_eq!(
        w.notes(),
        ["a.txt: ", "b.txt: keep me", "c.txt: ", "d.txt: "]
    );

    w.click("d.txt", Modifiers::SHIFT);
    assert_eq!(w.selected(), ["c.txt", "d.txt"]);
    w.click(NOTE_FOR_SEVERAL, Modifiers::NONE);
    w.type_text("both");
    // as many files as before, but not the same ones
    w.click("b.txt", Modifiers::SHIFT);
    assert_eq!(w.selected(), ["b.txt", "c.txt"]);
    let notes = ["a.txt: ", "b.txt: keep me", "c.txt: both", "d.txt: both"];
    assert_eq!(w.notes(), notes);

    // the box is empty again, and leaving it like that changes nothing
    w.click(NOTE_FOR_SEVERAL, Modifiers::NONE);
    w.click("a.txt", Modifiers::NONE);
    assert_eq!(w.notes(), notes);
}

#[test]
fn a_note_being_written_is_saved_when_the_app_quits() {
    let mut w = Window::open(&["a.txt", "b.txt"]);
    w.click("a.txt", Modifiers::NONE);
    w.click(NOTE_FOR_ONE, Modifiers::NONE);
    w.type_text("half a thought");
    eframe::App::on_exit(&mut w.app, None);
    assert_eq!(w.notes(), ["a.txt: half a thought", "b.txt: "]);
}

#[test]
fn enter_confirms_a_rename() {
    let mut w = Window::open(&["a.txt", "b.txt"]);
    w.click("a.txt", Modifiers::NONE);
    w.press(Key::F2, Modifiers::NONE);
    w.type_text("2");
    w.press(Key::Enter, Modifiers::NONE);
    assert!(w.app.rename.is_none(), "the dialog is still open");
    assert_eq!(w.error(), None);
    assert_eq!(w.selected(), ["a.txt2"]);
    assert!(w.files.path().join("a.txt2").exists());

    // Enter without a change just closes the dialog
    w.press(Key::F2, Modifiers::NONE);
    w.press(Key::Enter, Modifiers::NONE);
    assert!(w.app.rename.is_none(), "the dialog is still open");
    assert_eq!(w.error(), None);
    assert_eq!(w.selected(), ["a.txt2"]);
}

#[test]
fn keys_do_not_reach_the_file_list_behind_a_dialog() {
    // a folder, because Enter goes into it where a file would really be opened
    let mut w = Window::open(&["photos/", "a.txt"]);
    w.click("photos", Modifiers::NONE);
    assert_eq!(w.selected(), ["photos"]);
    let scope = w.app.scope.clone();
    let ctx = w.ctx.clone();
    let ids = w.app.selected_ids();
    for dialog in [Action::AskTrash(ids), Action::RenameTag("tag".to_owned())] {
        w.app.confirm = None;
        w.app.apply(&ctx, dialog);
        assert!(w.app.dialog_open());
        for key in [Key::Num4, Key::Enter, Key::ArrowDown, Key::Delete, Key::F2] {
            w.press(key, Modifiers::NONE);
        }
        w.press(Key::A, Modifiers::COMMAND);
        w.press(Key::F, Modifiers::COMMAND);
        assert!(w.app.dialog_open());
        assert!(w.app.rename.is_none(), "F2 opened a second dialog");
        assert!(w.app.scope == scope, "Enter went into the folder");
        assert_eq!(w.selected(), ["photos"]);
        assert!(w.app.rows.iter().all(|r| r.star == 0));
        assert!(!w.ctx.memory(|m| m.has_focus(search_id())));
    }
}

#[test]
fn command_f_goes_to_the_search_box() {
    let mut w = Window::open(&["a.txt", "b.txt"]);
    w.click("a.txt", Modifiers::NONE);
    w.press(Key::F, Modifiers::COMMAND);
    assert!(w.ctx.memory(|m| m.has_focus(search_id())));
}

#[test]
fn deleting_a_tag_asks_first() {
    let mut w = Window::open(&["a.txt", "b.txt"]);
    let ids: Vec<i64> = w.app.rows.iter().map(|r| r.id).collect();
    w.app.db.add_tag(&ids, "work").unwrap();
    w.app.db.add_tag(&ids[..1], "urgent").unwrap();
    w.app.sidebar_dirty = true;
    w.app.dirty = true;
    w.settle();

    w.choose("work", "Delete Tag");
    assert!(w.shows("Delete the tag \"work\"?"));
    assert!(w.shows("removed from 2 item(s)"));
    w.press(Key::Escape, Modifiers::NONE);

    w.remove("work", "Delete Tag", "Delete Tag", |w| {
        w.app.db.tag_names().unwrap().contains(&"work".to_owned())
    });
    assert_eq!(w.app.rows[0].tags, ["urgent"]);
    assert_eq!(w.app.rows.len(), 2);
}

#[test]
fn removing_files_from_shiori_asks_first() {
    let mut w = Window::open(&["photos/", "a.txt", "b.txt"]);
    let id = |w: &Window, name: &str| w.app.rows.iter().find(|r| r.name == name).unwrap().id;
    let a = id(&w, "a.txt");
    w.app.db.set_comment(&[a], "keep me").unwrap();
    w.app.dirty = true;
    w.settle();

    // what is right-clicked counts, not what was selected before
    w.click("b.txt", Modifiers::NONE);
    w.choose("a.txt", "Remove from Shiori");
    assert!(w.shows("Remove 1 item(s) from Shiori?"));
    assert!(!w.shows("inside the folders"));
    w.press(Key::Escape, Modifiers::NONE);
    w.choose("photos", "Remove from Shiori");
    assert!(w.shows("inside the folders"));
    w.press(Key::Escape, Modifiers::NONE);

    w.remove("a.txt", "Remove from Shiori", "Remove from Shiori", |w| {
        w.notes().contains(&"a.txt: keep me".to_owned())
    });
    assert_eq!(w.notes(), ["b.txt: ", "photos: "]);
    assert!(w.files.path().join("a.txt").exists());
}

#[test]
fn moving_files_to_the_trash_asks_first() {
    let mut w = Window::open(&["a.txt", "b.txt"]);
    // already gone, so that nothing ends up in the real trash
    std::fs::remove_file(w.files.path().join("a.txt")).unwrap();
    w.remove("a.txt", "Move to Trash", "Move to Trash", |w| {
        w.notes().contains(&"a.txt: ".to_owned())
    });
    assert_eq!(w.notes(), ["b.txt: "]);
}

#[test]
fn deleting_a_virtual_folder_asks_first() {
    let mut w = Window::open(&["a.txt", "b.txt"]);
    let ids: Vec<i64> = w.app.rows.iter().map(|r| r.id).collect();
    let taxes = w.app.db.create_profile("Taxes", None).unwrap();
    w.app.db.add_to_profile(taxes, &ids).unwrap();
    w.app.db.create_profile("Best", Some("star:5")).unwrap();
    w.app.sidebar_dirty = true;
    w.settle();

    w.choose("Taxes", "Delete");
    assert!(w.shows("Delete the virtual folder \"Taxes\"?"));
    assert!(w.shows("Its list of 2 item(s) is removed."));
    w.press(Key::Escape, Modifiers::NONE);
    w.choose("Best", "Delete");
    assert!(w.shows("Its search is removed."));
    w.press(Key::Escape, Modifiers::NONE);

    w.remove("Taxes", "Delete", "Delete Virtual Folder", |w| {
        w.app.profiles.iter().any(|p| p.0.name == "Taxes")
    });
    assert!(w.shows("Best"));
    assert_eq!(w.app.rows.len(), 2);
}
