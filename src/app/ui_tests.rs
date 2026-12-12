//! Headless UI tests: `App::frame` runs on a bare `egui::Context` (no window), widgets are found
//! by their accessibility (AccessKit) label and driven with synthetic pointer / keyboard events.

use super::*;
use eframe::egui::accesskit::Role;
use eframe::egui::{DroppedFile, Event, PointerButton, RawInput, ViewportEvent, ViewportId, ViewportInfo};
use std::sync::atomic::AtomicU32;

static N: AtomicU32 = AtomicU32::new(0);

/// `name` inside a fresh, empty temp folder.
fn temp(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("fvc_ui_{}_{}", std::process::id(), N.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join(name)
}

fn jpeg(w: u32, h: u32) -> Vec<u8> {
    let img = image::RgbImage::from_pixel(w, h, image::Rgb([200, 100, 50]));
    let mut buf = std::io::Cursor::new(Vec::new());
    image::DynamicImage::ImageRgb8(img).write_to(&mut buf, image::ImageFormat::Jpeg).unwrap();
    buf.into_inner()
}

struct Harness {
    app: App,
    time: f64,
    /// (label, rect, role) of every labelled widget of the last frame.
    nodes: Vec<(String, Rect, Role)>,
}

impl Harness {
    fn new() -> Self {
        let ctx = egui::Context::default();
        theme::apply(&ctx);
        ctx.enable_accesskit();
        let mut h = Harness { app: App::with_ctx(ctx, None), time: 0.0, nodes: Vec::new() };
        h.app.recent.clear();
        h.frame();
        h
    }

    fn run(&mut self, mut input: RawInput, dt: f64) {
        self.time += dt;
        input.time = Some(self.time);
        input.screen_rect = Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(1400.0, 860.0)));
        let ctx = self.app.ctx.clone();
        let out = ctx.run(input, |ctx| self.app.frame(ctx));
        if let Some(u) = out.platform_output.accesskit_update {
            self.nodes = u
                .nodes
                .iter()
                .filter_map(|(_, n)| {
                    let b = n.bounds()?;
                    let r = Rect::from_min_max(Pos2::new(b.x0 as f32, b.y0 as f32), Pos2::new(b.x1 as f32, b.y1 as f32));
                    Some((n.name()?.to_string(), r, n.role()))
                })
                .collect();
        }
    }

    fn events(&mut self, events: Vec<Event>) {
        self.run(RawInput { events, ..Default::default() }, 0.1);
    }

    fn frame(&mut self) {
        self.events(vec![]);
    }

    fn has(&self, label: &str) -> bool {
        self.nodes.iter().any(|(n, ..)| n == label)
    }

    fn labels(&self) -> Vec<&str> {
        self.nodes.iter().map(|(n, ..)| n.as_str()).collect()
    }

    /// Position of the last widget with this label (after one more frame, so the layout has settled).
    fn find(&mut self, label: &str, role: Option<Role>) -> Pos2 {
        // A new window needs a sizing pass plus one frame before it sits at its final place.
        self.frame();
        self.frame();
        self.nodes
            .iter()
            .rev()
            .find(|(n, _, r)| n == label && role.map_or(true, |x| x == *r))
            // Wide rows (catalog list) extend past their clipped pane: aim near the left edge.
            .map(|(_, r, _)| Pos2::new(r.left() + (r.width() / 2.0).min(40.0), r.center().y))
            .unwrap_or_else(|| panic!("no widget {label:?} among {:?}", self.labels()))
    }

    fn pointer(&mut self, pos: Pos2, button: PointerButton, pressed: bool, modifiers: Modifiers, dt: f64) {
        let e = Event::PointerButton { pos, button, pressed, modifiers };
        self.run(RawInput { events: vec![e], modifiers, ..Default::default() }, dt);
    }

    fn click_at(&mut self, pos: Pos2, button: PointerButton, modifiers: Modifiers) {
        self.events(vec![Event::PointerMoved(pos)]);
        self.pointer(pos, button, true, modifiers, 0.05);
        self.pointer(pos, button, false, modifiers, 0.05);
        self.frame();
    }

    fn click(&mut self, label: &str) {
        let p = self.find(label, None);
        self.click_at(p, PointerButton::Primary, Modifiers::NONE);
    }

    fn click_role(&mut self, label: &str, role: Role) {
        let p = self.find(label, Some(role));
        self.click_at(p, PointerButton::Primary, Modifiers::NONE);
    }

    fn ctrl_click(&mut self, label: &str) {
        let p = self.find(label, None);
        self.click_at(p, PointerButton::Primary, Modifiers::COMMAND);
    }

    fn right_click(&mut self, label: &str) {
        let p = self.find(label, None);
        self.click_at(p, PointerButton::Secondary, Modifiers::NONE);
    }

    fn double_click(&mut self, label: &str) {
        let p = self.find(label, None);
        // Wait so an earlier click doesn't turn this into a triple click.
        self.run(RawInput::default(), 1.0);
        self.events(vec![Event::PointerMoved(p)]);
        for pressed in [true, false, true, false] {
            self.pointer(p, PointerButton::Primary, pressed, Modifiers::NONE, 0.02);
        }
        self.frame();
    }

    fn drag(&mut self, from: Pos2, to: Pos2) {
        self.events(vec![Event::PointerMoved(from)]);
        self.pointer(from, PointerButton::Primary, true, Modifiers::NONE, 0.05);
        for i in 1..=10 {
            let p = from + (to - from) * (i as f32 / 10.0);
            self.run(RawInput { events: vec![Event::PointerMoved(p)], ..Default::default() }, 0.05);
        }
        self.pointer(to, PointerButton::Primary, false, Modifiers::NONE, 0.05);
        self.frame();
    }

    fn key(&mut self, key: Key, modifiers: Modifiers) {
        let e = |pressed| Event::Key { key, physical_key: None, pressed, repeat: false, modifiers };
        self.run(RawInput { events: vec![e(true)], modifiers, ..Default::default() }, 0.05);
        self.run(RawInput { events: vec![e(false)], modifiers, ..Default::default() }, 0.05);
        self.frame();
    }

    fn type_text(&mut self, s: &str) {
        self.events(vec![Event::Text(s.into())]);
        self.frame();
    }

    fn drop_files(&mut self, paths: Vec<PathBuf>) {
        let dropped_files = paths.into_iter().map(|p| DroppedFile { path: Some(p), ..Default::default() }).collect();
        self.run(RawInput { dropped_files, ..Default::default() }, 0.1);
        self.frame();
    }

    fn close_window(&mut self) {
        let mut input = RawInput::default();
        input.viewports.insert(ViewportId::ROOT, ViewportInfo { events: vec![ViewportEvent::Close], ..Default::default() });
        self.run(input, 0.1);
    }

    /// Makes `db` the open catalog, saved encrypted with password "pw" in a fresh temp folder.
    fn open(&mut self, db: Db) -> PathBuf {
        let path = temp("cat.fvc");
        self.app.set_catalog(db, path.clone(), crypt::Key::new("pw").unwrap()).unwrap();
        self.frame();
        path
    }

    fn pw(&mut self, pw: &str, pw2: &str) {
        let d = self.app.pw_dlg.as_mut().expect("password dialog");
        d.pw = pw.into();
        d.pw2 = pw2.into();
        self.frame();
    }
}

struct Seed {
    a: i64,
    b: i64,
    actor: i64,
    thumbs: Vec<i64>,
    file_a: PathBuf,
}

/// Alpha (existing 100-byte file, 2 scenes, keyword, cast) and Beta (missing file).
fn seed() -> (Db, Seed) {
    let db = Db::load_memory(None).unwrap();
    let file_a = temp("alpha.mp4");
    std::fs::write(&file_a, [0u8; 100]).unwrap();
    let cover = jpeg(64, 36);
    let a = db.insert_video(&file_a.to_string_lossy(), "Alpha", 60.0, None, 3, 1_000_000_000, Some(&cover)).unwrap();
    let b = db.insert_video("c:/missing/beta.mp4", "Beta", 120.0, None, 5, 2_000_000_000, None).unwrap();
    let thumbs = vec![db.insert_thumb(a, 0.0, &cover, 64, 36).unwrap(), db.insert_thumb(a, 30.0, &cover, 64, 36).unwrap()];
    db.add_video_tag(a, "nature").unwrap();
    db.add_thumb_tag(thumbs[1], "sunset").unwrap();
    let actor = db.insert_actor("John", "Doe").unwrap();
    db.set_actor_image(actor, &jpeg(32, 40)).unwrap();
    db.add_cast(a, actor).unwrap();
    (db, Seed { a, b, actor, thumbs, file_a })
}

fn decrypt_catalog(path: &Path, pw: &str) -> Db {
    let (_, image) = crypt::decrypt(pw, &std::fs::read(path).unwrap()).unwrap();
    Db::load_memory(Some(&image)).unwrap()
}

#[test]
fn start_page_creates_new_encrypted_catalog() {
    let mut h = Harness::new();
    assert!(h.has("Select a video catalog"));
    assert!(h.has("No recent catalogs"));
    h.click("New...");
    assert!(h.app.new_catalog.is_some());
    let path = temp("new.fvc");
    h.app.new_catalog.as_mut().unwrap().path = Some(path.clone());
    h.frame();
    h.click("OK");
    assert!(matches!(h.app.pw_dlg.as_ref().unwrap().mode, PwMode::New(_)));

    h.click("OK");
    assert_eq!(h.app.pw_dlg.as_ref().unwrap().error, "Enter a password");
    h.type_text("secret");
    assert_eq!(h.app.pw_dlg.as_ref().unwrap().pw, "secret");
    h.app.pw_dlg.as_mut().unwrap().pw2 = "other".into();
    h.click("OK");
    assert_eq!(h.app.pw_dlg.as_ref().unwrap().error, "Passwords do not match");
    h.pw("secret", "secret");
    h.click("OK");
    assert!(h.app.pw_dlg.is_none());
    assert!(h.app.db.is_some());
    assert!(crypt::is_encrypted(&std::fs::read(&path).unwrap()));
    assert_eq!(h.app.recent[0], path);
    assert_eq!(load_recent()[0], path);
    assert!(h.has("0 videos, 0.00 GB"));
}

#[test]
fn new_catalog_dialog_cancel_and_shortcut() {
    let mut h = Harness::new();
    h.key(Key::N, Modifiers::COMMAND);
    assert!(h.app.new_catalog.is_some());
    assert!(h.has("No Catalog file location selected yet"));
    h.click("Cancel");
    assert!(h.app.new_catalog.is_none());
}

#[test]
fn start_page_unlocks_recent_catalog() {
    let path = temp("enc.fvc");
    {
        let (db, _) = seed();
        let key = crypt::Key::new("pw").unwrap();
        std::fs::write(&path, crypt::encrypt(&key, &db.image().unwrap()).unwrap()).unwrap();
    }
    let missing = temp("gone.fvc");
    let mut h = Harness::new();
    h.app.recent = vec![missing.clone(), path.clone()];
    h.frame();
    assert!(h.has(&missing.display().to_string()));
    h.click(&path.display().to_string());
    assert_eq!(h.app.start_sel, 1);
    h.click("Open");
    assert!(matches!(h.app.pw_dlg.as_ref().unwrap().mode, PwMode::Unlock(..)));

    h.type_text("bad");
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.app.pw_dlg.as_ref().unwrap().error, "Wrong password");
    h.type_text("pw");
    h.click("OK");
    assert!(h.app.pw_dlg.is_none());
    assert_eq!(h.app.videos.len(), 2);
    assert_eq!(h.app.recent[0], path);
    assert!(h.has("2 videos, 3.00 GB"));
}

#[test]
fn plain_catalog_is_protected_and_password_changed() {
    let path = temp("plain.fvc");
    {
        let db = Db::open(&path).unwrap();
        db.insert_video("c:/x.mp4", "X", 1.0, None, 0, 10, None).unwrap();
    }
    let mut h = Harness::new();
    h.app.open_catalog(&path);
    assert!(matches!(h.app.pw_dlg.as_ref().unwrap().mode, PwMode::Protect(_)));
    h.pw("p", "p");
    h.click("OK");
    assert!(crypt::is_encrypted(&std::fs::read(&path).unwrap()));
    assert!(!path.with_extension("fvc-wal").exists());
    assert_eq!(h.app.videos.len(), 1);

    h.click("File");
    h.click("Change Password...");
    assert!(matches!(h.app.pw_dlg.as_ref().unwrap().mode, PwMode::Change));
    h.pw("n", "n");
    h.click("OK");
    assert_eq!(h.app.status, "Password changed");
    assert_eq!(decrypt_catalog(&path, "n").list_videos(&Filter::default()).unwrap().len(), 1);

    h.app.pw_dlg = Some(PasswordDlg::new(PwMode::Change));
    h.frame();
    h.click("Cancel");
    assert!(h.app.pw_dlg.is_none());

    h.app.open_catalog(&temp("none.fvc"));
    assert!(h.app.status.starts_with("Failed to open catalog"), "{}", h.app.status);
}

#[test]
fn saves_on_shortcut_autosave_and_close() {
    let (db, s) = seed();
    let mut h = Harness::new();
    let path = h.open(db);
    h.key(Key::S, Modifiers::COMMAND);
    assert!(h.app.status.starts_with("Saved"), "{}", h.app.status);

    let v = Video { title: "Changed".into(), ..h.app.db().video(s.a).unwrap().unwrap() };
    h.app.db().update_video(&v).unwrap();
    h.app.last_save = Instant::now() - AUTOSAVE * 2;
    h.frame();
    assert_eq!(h.app.saved_changes, h.app.db().conn.total_changes());
    assert_eq!(decrypt_catalog(&path, "pw").video(s.a).unwrap().unwrap().title, "Changed");

    h.close_window();
    assert!(!h.app.close_failed);
    // The folder is gone: saving fails, the first close is cancelled with an error.
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
    h.close_window();
    assert!(h.app.close_failed);
    assert!(h.app.status.contains("catalog not saved"), "{}", h.app.status);
}

#[test]
fn catalog_select_step_sort_and_filter_window() {
    let (db, s) = seed();
    let mut h = Harness::new();
    h.open(db);
    assert!(h.has("Alpha") && h.has("Beta"));
    h.click_role("Alpha", Role::Button);
    assert_eq!(h.app.selected, Some(s.a));
    assert_eq!(h.app.scenes.len(), 2);
    assert_eq!(h.app.cast.len(), 1);
    assert_eq!(h.app.video_tags[0].name, "nature");
    assert!(h.has("FileSize:"));

    h.key(Key::PageDown, Modifiers::COMMAND);
    assert_eq!(h.app.selected, Some(s.b));
    h.key(Key::PageUp, Modifiers::COMMAND);
    assert_eq!(h.app.selected, Some(s.a));

    h.click("Length");
    assert_eq!(h.app.filter.sort, SortBy::Length);
    h.click("Length");
    assert!(h.app.filter.desc);
    assert_eq!(h.app.videos[0].id, s.b);

    h.app.show_filter = true;
    h.frame();
    h.click("Filter on Keywords");
    h.click("nature");
    h.click("Use Filter");
    assert_eq!(h.app.videos.iter().map(|v| v.id).collect::<Vec<_>>(), vec![s.a]);
    assert!(h.app.filter.is_active());
    h.click("Filter on Cast");
    h.click("John Doe");
    assert_eq!(h.app.filter_edit.actor_ids, vec![s.actor]);
    h.click("No Filter");
    assert!(!h.app.filter.is_active());
    assert_eq!(h.app.videos.len(), 2);
    h.click("Filter on Content");
    assert!(h.has("AND Genre is:"));
    h.app.filter_edit.title = "bet".into();
    h.frame();
    h.click("Use Filter");
    assert_eq!(h.app.videos.iter().map(|v| v.id).collect::<Vec<_>>(), vec![s.b]);
    h.click("Hide");
    assert!(!h.app.show_filter);
    h.click("Clear");
    assert!(!h.app.filter.is_active());
    assert_eq!(h.app.videos.len(), 2);
}

#[test]
fn quick_search_filters_and_selects() {
    let (db, s) = seed();
    let mut h = Harness::new();
    h.open(db);
    h.key(Key::F, Modifiers::COMMAND);
    assert!(h.app.quick.is_some());
    h.type_text("alp");
    assert_eq!(h.app.filter.title, "alp");
    assert_eq!(h.app.videos.len(), 1);
    assert!(h.has("1 videos"));
    h.click("Description");
    assert!(h.app.quick_fields[2]);
    assert_eq!(h.app.filter.description, "alp");
    h.key(Key::F, Modifiers::COMMAND);
    h.key(Key::Enter, Modifiers::NONE);
    assert!(h.app.quick.is_none());
    assert_eq!(h.app.selected, Some(s.a));

    h.key(Key::F, Modifiers::COMMAND);
    h.key(Key::Escape, Modifiers::NONE);
    assert!(h.app.quick.is_none());
    assert_eq!(h.app.filter.title, "");
    assert_eq!(h.app.videos.len(), 2);

    // Only on the Video Catalog tab; switching tabs closes it.
    h.key(Key::F, Modifiers::COMMAND);
    h.click("Add Videos");
    assert_eq!(h.app.tab, Tab::Add);
    assert!(h.app.quick.is_none());
}

#[test]
fn details_keywording_actions_panes() {
    let (db, s) = seed();
    let mut h = Harness::new();
    h.open(db);
    h.app.apply(vec![Act::Select(s.a)]);
    h.frame();
    h.app.edit.as_mut().unwrap().title = "Alpha 2".into();
    h.app.apply(vec![Act::SaveVideo]);
    assert_eq!(h.app.db().video(s.a).unwrap().unwrap().title, "Alpha 2");

    h.click("Keywording");
    assert_eq!(h.app.side, Some(Side::Keywording));
    h.app.apply(vec![Act::AddTag("forest".into())]);
    h.frame();
    assert_eq!(h.app.video_tags.len(), 2);
    h.click_role("forest", Role::Label);
    assert_eq!(h.app.video_tags.len(), 1);
    h.click_role("forest", Role::Label); // now a suggestion
    assert_eq!(h.app.video_tags.len(), 2);

    h.app.apply(vec![Act::KeywordScene(s.thumbs[0])]);
    assert_eq!(h.app.tag_target, TagTarget::Scenes);
    assert_eq!(h.app.scene_sel, vec![s.thumbs[0]]);
    h.app.apply(vec![Act::AddTag("pan".into())]);
    assert_eq!(h.app.scene_tags[&s.thumbs[0]], vec!["pan".to_string()]);
    h.frame();
    assert!(h.has("Tag (1) selected scenes"));
    h.app.apply(vec![Act::RemoveTag("pan".into())]);
    assert!(!h.app.scene_tags.contains_key(&s.thumbs[0]));
    h.click("Tag Both");
    assert_eq!(h.app.tag_target, TagTarget::Both);

    h.click("Actions");
    assert!(h.has("Open Folder"));
    h.click("Remove");
    assert_eq!(h.app.selected, None);
    assert_eq!(h.app.videos.len(), 1);
    assert!(h.has("Select a video in the catalog"));
    h.click("Actions"); // toggles the flyout off
    assert_eq!(h.app.side, None);
}

#[test]
fn cast_pane_remove_and_drag_actor_in() {
    let (db, s) = seed();
    let mut h = Harness::new();
    h.open(db);
    h.app.apply(vec![Act::Select(s.a)]);
    h.click("Cast");
    h.click("John Doe");
    assert_eq!(h.app.cast_sel, Some(s.actor));
    h.click("Remove");
    assert!(h.app.cast.is_empty());

    h.click("Actors");
    assert_eq!(h.app.tab, Tab::Actors);
    let from = h.find("John Doe", None);
    let to = h.find("Drag Actors here from the Actors window", None);
    h.drag(from, to);
    assert_eq!(h.app.cast.iter().map(|a| a.id).collect::<Vec<_>>(), vec![s.actor]);

    h.app.apply(vec![Act::NewCastActor]);
    h.app.actor_dlg.as_mut().unwrap().first = "Extra".into();
    h.frame();
    h.click("OK");
    assert_eq!(h.app.cast.len(), 2);
}

#[test]
fn ctrl_click_actors_go_to_cast_together() {
    let (db, s) = seed();
    let ann = db.insert_actor("Ann", "Lee").unwrap();
    let bob = db.insert_actor("Bob", "Ray").unwrap();
    db.remove_cast(s.a, s.actor).unwrap();
    let mut h = Harness::new();
    h.open(db);
    h.app.apply(vec![Act::Select(s.a)]);
    h.click("Actors");
    h.click("Ann Lee");
    h.ctrl_click("Bob Ray");
    assert_eq!(h.app.actor_multi, vec![ann, bob]);
    // A plain click selects one again; Ctrl+click toggles.
    h.click("John Doe");
    assert_eq!(h.app.actor_multi, vec![s.actor]);
    h.ctrl_click("Ann Lee");
    h.ctrl_click("Bob Ray");
    h.ctrl_click("John Doe");
    assert_eq!((h.app.actor_multi.clone(), h.app.actor_sel), (vec![ann, bob], Some(bob)));

    // Dragging one of the selected actors drops all of them into Cast.
    h.app.side = Some(Side::Cast);
    let from = h.find("Ann Lee", None);
    let to = h.find("Drag Actors here from the Actors window", None);
    h.drag(from, to);
    let mut cast: Vec<i64> = h.app.cast.iter().map(|a| a.id).collect();
    cast.sort();
    assert_eq!(cast, vec![ann, bob]);

    // The context menu adds the whole selection too.
    h.ctrl_click("John Doe");
    h.app.apply(vec![Act::RemoveCast(ann), Act::RemoveCast(bob)]);
    h.right_click("John Doe");
    h.click("Add 3 Actors to Cast");
    assert_eq!(h.app.cast.len(), 3);
}

#[test]
fn actors_pane_and_actor_dialog() {
    let (db, s) = seed();
    let mut h = Harness::new();
    h.open(db);
    h.click("Actors");
    h.click("John Doe");
    assert_eq!(h.app.actor_sel, Some(s.actor));
    h.double_click("John Doe");
    assert_eq!(h.app.actor_dlg.as_ref().and_then(|d| d.id), Some(s.actor));
    h.click("Cancel");
    assert!(h.app.actor_dlg.is_none());

    h.click("Edit");
    h.app.actor_dlg.as_mut().unwrap().bio = "bio".into();
    h.frame();
    h.click("OK");
    assert_eq!(h.app.actors[0].bio, "bio");
    assert_eq!(h.app.status, "Saved actor John Doe");

    h.click("New");
    assert!(h.app.actor_dlg.as_ref().unwrap().id.is_none());
    h.app.actor_dlg.as_mut().unwrap().first = "Ann".into();
    let png = temp("p.png");
    image::RgbImage::from_pixel(10, 10, image::Rgb([1, 2, 3])).save(&png).unwrap();
    h.drop_files(vec![png]);
    assert!(h.app.actor_dlg.as_ref().unwrap().image_changed);
    h.key(Key::V, Modifiers::COMMAND); // Ctrl+V: silent when the clipboard has no image
    h.click("OK");
    assert_eq!(h.app.actors.len(), 2);
    let ann = h.app.actors.iter().find(|a| a.first == "Ann").unwrap().id;
    assert!(h.app.db().actor_image(ann).unwrap().is_some());

    h.app.actor_first_q = "zz".into();
    h.frame();
    assert!(!h.has("John Doe"));
    h.click("Reset");
    assert!(h.has("John Doe"));

    h.app.apply(vec![Act::FilterByActor(s.actor)]);
    assert_eq!(h.app.tab, Tab::Catalog);
    assert_eq!(h.app.videos.iter().map(|v| v.id).collect::<Vec<_>>(), vec![s.a]);
    h.app.apply(vec![Act::DeleteActor(s.actor)]);
    assert!(h.app.filter.actor_ids.is_empty());
    assert_eq!(h.app.actors.len(), 1);
}

#[test]
fn scene_context_menu_and_delete() {
    let (db, s) = seed();
    let mut h = Harness::new();
    h.open(db);
    h.app.apply(vec![Act::Select(s.a)]);
    h.frame();
    assert!(h.has("00:00:00") && h.has("00:00:30"));

    h.right_click("00:00:30");
    h.click("Use image as Video Thumbnail");
    assert_eq!(h.app.db().video_cover(s.a).unwrap(), h.app.db().thumb_image(s.thumbs[1]).unwrap());
    h.right_click("00:00:30");
    h.click("Keywording");
    assert_eq!(h.app.side, Some(Side::Keywording));
    assert_eq!(h.app.scene_sel, vec![s.thumbs[1]]);
    h.right_click("00:00:30");
    h.click("Use image for New Actor portrait");
    assert_eq!(h.app.actor_dlg.as_ref().unwrap().cast_video, Some(s.a));
    h.click("OK");
    assert_eq!(h.app.cast.len(), 2);

    h.ctrl_click("00:00:00");
    assert_eq!(h.app.scene_sel, vec![s.thumbs[1], s.thumbs[0]]);
    h.key(Key::Delete, Modifiers::NONE);
    assert!(h.app.scenes.is_empty());
    assert!(h.app.db().thumbs(s.a).unwrap().is_empty());

    h.click("Show Time");
    assert!(!h.app.show_time);
    // No player: capture is a no-op.
    h.app.status = "idle".into();
    h.app.apply(vec![Act::Capture]);
    assert_eq!(h.app.status, "idle");
}

#[test]
fn moment_types_dialog() {
    let (db, s) = seed();
    let meme = db.moment_types().unwrap()[1].id;
    db.insert_moment(s.a, meme, 1.0, 2.0, "", None).unwrap();
    let mut h = Harness::new();
    h.open(db);
    assert_eq!(h.app.moment_types.len(), 6);
    h.click("File");
    h.click("Moment Types...");
    assert!(h.app.moment_types_dlg.is_some());
    assert!(h.has("Select a type to edit it"));

    h.app.moment_types_dlg.as_mut().unwrap().new = "Plot twist".into();
    h.frame();
    h.click("Add");
    let twist = h.app.moment_types.last().unwrap().clone();
    assert_eq!((twist.name.as_str(), twist.glyph.as_str()), ("Plot twist", "📌"));
    assert_eq!(h.app.moment_types_dlg.as_ref().unwrap().sel, Some(twist.id)); // the new type is selected

    h.click("🎬");
    h.app.moment_types_dlg.as_mut().unwrap().edit.name = "Twist".into();
    h.frame();
    h.click("Save");
    let t = h.app.moment_types.iter().find(|t| t.id == twist.id).unwrap();
    assert_eq!((t.name.as_str(), t.glyph.as_str()), ("Twist", "🎬"));
    h.click("Move Up");
    let n = h.app.moment_types.len();
    assert_eq!(h.app.moment_types[n - 2].id, twist.id);

    // Own image replaces the glyph; "Remove image" brings the glyph back.
    let png = crate::moments::type_icon_png(image::DynamicImage::ImageRgb8(image::RgbImage::new(8, 8))).unwrap();
    h.app.set_type_icon(twist.id, Some(png)).unwrap();
    h.frame();
    assert!(h.app.type_icons.get(&twist.id).is_some_and(|t| t.is_some()));
    h.click("Remove image");
    assert!(!h.app.moment_types.iter().find(|t| t.id == twist.id).unwrap().has_icon);
    assert!(h.app.type_icons.get(&twist.id).is_none());

    // A used type is kept.
    h.click_role("Meme", Role::Button);
    h.click("Delete");
    assert_eq!(h.app.status, "Error: Type 'Meme' is used by 1 moments");
    assert!(h.app.moment_types.iter().any(|t| t.id == meme));
    assert_eq!(h.app.moment_types_dlg.as_ref().unwrap().sel, Some(meme));

    h.click_role("Twist", Role::Button);
    h.click("Delete");
    assert!(!h.app.moment_types.iter().any(|t| t.id == twist.id));
    assert_eq!(h.app.moment_types_dlg.as_ref().unwrap().sel, None);
}

#[test]
fn player_moments_mark_jump_and_strip() {
    let (db, s) = seed();
    let types = db.moment_types().unwrap();
    let mut h = Harness::new();
    h.open(db);
    let key = |h: &mut Harness, k: Key| h.key(k, Modifiers::NONE);
    // Nothing in the player: I does nothing.
    key(&mut h, Key::I);
    assert!(h.app.moment_draft.is_none());

    // Beta's file is missing, so no player opens: the position is the pending seek target.
    h.app.player_video = Some(s.b);
    let at = |h: &mut Harness, t: f64| {
        h.app.seek_pending = Some(t);
        h.app.seek_started = Instant::now();
    };
    at(&mut h, 10.0);
    key(&mut h, Key::I);
    assert_eq!(h.app.moment_draft.as_ref().map(|d| d.0), Some(10.0));
    key(&mut h, Key::Escape);
    assert!(h.app.moment_draft.is_none());
    assert_eq!(h.app.status, "Moment cancelled");

    key(&mut h, Key::O);
    assert_eq!(h.app.status, "Press I at the start of the moment first");
    key(&mut h, Key::I);
    at(&mut h, 5.0);
    key(&mut h, Key::O);
    assert_eq!(h.app.status, "Error: Moment end must be after its start");
    assert!(h.app.moment_popup.is_none() && h.app.moment_draft.is_some());

    at(&mut h, 25.0);
    key(&mut h, Key::O);
    let m = &h.app.moment_popup.as_ref().expect("New Moment window").m;
    assert_eq!((m.video_id, m.type_id, m.start, m.end), (s.b, types[0].id, 10.0, 25.0));
    key(&mut h, Key::Num2);
    assert_eq!(h.app.moment_popup.as_ref().unwrap().m.type_id, types[1].id);
    // Player keys are ignored while the window is open.
    key(&mut h, Key::I);
    assert!(h.app.moment_draft.is_none());
    h.app.moment_popup.as_mut().unwrap().m.comment = "lol".into();
    key(&mut h, Key::Enter);
    assert!(h.app.moment_popup.is_none());
    let ms = h.app.db().moments_for_video(s.b).unwrap();
    assert_eq!(ms.len(), 1);
    assert_eq!((ms[0].type_id, ms[0].start, ms[0].end, ms[0].comment.as_str()), (types[1].id, 10.0, 25.0, "lol"));
    assert_eq!(h.app.moments, ms);

    // The last used type is preselected; Esc cancels the window.
    at(&mut h, 40.0);
    key(&mut h, Key::I);
    at(&mut h, 50.0);
    key(&mut h, Key::O);
    assert_eq!(h.app.moment_popup.as_ref().unwrap().m.type_id, types[1].id);
    key(&mut h, Key::Escape);
    assert!(h.app.moment_popup.is_none());
    assert_eq!(h.app.db().moments_for_video(s.b).unwrap().len(), 1);

    // `[` / `]` seek to moment starts (the missing file is only reported).
    h.app.db().insert_moment(s.b, types[0].id, 60.0, 70.0, "", None).unwrap();
    h.app.reload_moments();
    at(&mut h, 0.0);
    key(&mut h, Key::CloseBracket);
    assert_eq!(h.app.status, "File not found: c:/missing/beta.mp4");
    let target = |h: &mut Harness, t: f64, forward: bool| {
        at(h, t);
        h.app.seek_anim = None;
        h.app.jump_moment(forward);
        h.app.seek_anim.map(|a| a.1)
    };
    assert_eq!(target(&mut h, 0.0, true), Some(10.0));
    assert_eq!(target(&mut h, 30.0, true), Some(60.0));
    assert_eq!(target(&mut h, 30.0, false), Some(10.0));
    assert_eq!(target(&mut h, 80.0, true), None);

    // Strip (Beta is 120 s): click seeks to the moment, right click edits / deletes it.
    at(&mut h, 0.0);
    h.frame();
    // The "Moments" tab and side pane buttons share the label: the strip is the one that is no button.
    let r = h.nodes.iter().find(|(n, _, role)| n == "Moments" && *role == Role::Unknown).expect("moment strip").1;
    let x = |t: f32| Pos2::new(r.left() + 8.0 + (r.width() - 16.0) * t / 120.0, r.center().y);
    h.app.seek_anim = None;
    h.click_at(x(65.0), PointerButton::Primary, Modifiers::NONE);
    assert_eq!(h.app.seek_anim.map(|a| a.1), Some(60.0));

    assert!(!h.has("Delete"));
    h.click_at(x(65.0), PointerButton::Secondary, Modifiers::NONE);
    h.click("Delete");
    assert_eq!(h.app.moments.len(), 1);
    assert_eq!(h.app.status, "Moment deleted");

    h.click_at(x(17.0), PointerButton::Secondary, Modifiers::NONE);
    h.click("Edit...");
    let pp = h.app.moment_popup.as_mut().expect("Edit Moment window");
    assert_eq!(pp.m.id, ms[0].id);
    pp.m.comment = "so funny".into();
    h.frame();
    h.click("OK");
    let ms = h.app.db().moments_for_video(s.b).unwrap();
    assert_eq!((ms.len(), ms[0].comment.as_str(), ms[0].type_id), (1, "so funny", types[1].id));
}

#[test]
fn moment_plates_on_video() {
    let (db, s) = seed();
    let types = db.moment_types().unwrap();
    let long = "x".repeat(70);
    db.insert_moment(s.b, types[0].id, 10.0, 25.0, "lol", None).unwrap();
    db.insert_moment(s.b, types[1].id, 12.0, 30.0, &long, None).unwrap();
    let mut h = Harness::new();
    h.open(db);
    // Beta's file is missing, so no player opens: the position is the pending seek target.
    h.app.player_video = Some(s.b);
    let at = |h: &mut Harness, t: f64| {
        h.app.seek_pending = Some(t);
        h.app.seek_started = Instant::now();
        for _ in 0..10 {
            h.frame();
        }
    };
    let first = format!("{}: lol", types[0].name);
    let second = format!("{}: {}…", types[1].name, "x".repeat(60));
    at(&mut h, 5.0);
    assert!(!h.has(&first));
    at(&mut h, 15.0);
    assert!(h.has(&first) && h.has(&second), "{:?}", h.labels());
    at(&mut h, 27.0);
    assert!(!h.has(&first) && h.has(&second));

    h.app.show_moment_plates = false;
    h.frame();
    assert!(!h.has(&second));
}

#[test]
fn moment_menus_and_buttons() {
    let (db, s) = seed();
    let mut h = Harness::new();
    h.open(db);
    // Beta's file is missing, so no player opens: the position is the pending seek target.
    h.app.player_video = Some(s.b);
    let at = |h: &mut Harness, t: f64| {
        h.app.seek_pending = Some(t);
        h.app.seek_started = Instant::now();
    };

    // In / Out buttons; Types... opens the types editor, whose keys don't reach the New Moment window.
    at(&mut h, 10.0);
    h.click("In");
    assert_eq!(h.app.moment_draft.as_ref().map(|d| d.0), Some(10.0));
    at(&mut h, 20.0);
    h.click("Out");
    let m = &h.app.moment_popup.as_ref().expect("New Moment window").m;
    assert_eq!((m.start, m.end), (10.0, 20.0));
    h.click("Types...");
    assert!(h.app.moment_types_dlg.is_some());
    h.key(Key::Enter, Modifiers::NONE);
    assert!(h.app.moment_popup.is_some());
    h.app.moment_types_dlg = None;
    h.click("Cancel");
    assert!(h.app.moment_popup.is_none());

    // Context menu of the video.
    at(&mut h, 30.0);
    h.right_click("Video");
    h.click("Start moment here (I)");
    assert_eq!(h.app.moment_draft.as_ref().map(|d| d.0), Some(30.0));
    h.right_click("Video");
    h.click("Cancel moment (Esc)");
    assert!(h.app.moment_draft.is_none());
    assert_eq!(h.app.status, "Moment cancelled");
    h.right_click("Video");
    h.click("Moment Types...");
    assert!(h.app.moment_types_dlg.is_some());
    h.app.moment_types_dlg = None;

    // Right click on an empty place of the strip (Beta is 120 s): a new moment there, times typed.
    h.frame();
    let r = h.nodes.iter().find(|(n, _, role)| n == "Moments" && *role == Role::Unknown).expect("moment strip").1;
    let x = |t: f32| Pos2::new(r.left() + 8.0 + (r.width() - 16.0) * t / 120.0, r.center().y);
    h.click_at(x(100.0), PointerButton::Secondary, Modifiers::NONE);
    h.click("New moment here...");
    let pp = h.app.moment_popup.as_ref().expect("New Moment window");
    assert_eq!(pp.m.id, 0);
    assert_eq!(pp.times, Some(["00:01:40".to_string(), "00:01:50".to_string()]));
    h.click("OK");
    let ms = h.app.db().moments_for_video(s.b).unwrap();
    assert_eq!(ms.len(), 1);
    assert!((ms[0].start - 100.0).abs() < 0.5 && (ms[0].end - ms[0].start - 10.0).abs() < 1e-9, "{:?}", ms[0]);
}

#[test]
fn moments_pane_lists_edits_and_deletes() {
    let (db, s) = seed();
    let types = db.moment_types().unwrap();
    let m1 = db.insert_moment(s.b, types[0].id, 10.4, 25.0, "first", None).unwrap();
    let m2 = db.insert_moment(s.b, types[2].id, 60.0, 70.0, "", None).unwrap();
    let mut h = Harness::new();
    h.open(db);
    h.app.side = Some(Side::Moments);
    h.frame();
    assert!(h.has("Select a video in the catalog"));
    h.app.apply(vec![Act::Select(s.b)]);
    h.frame();
    assert_eq!(h.app.video_moments.iter().map(|m| m.id).collect::<Vec<_>>(), vec![m1, m2]);
    assert!(h.has("first"));

    // Click = play the video from the moment's start (Beta's file is missing).
    h.click(&format!("00:01:00  {}", types[2].name));
    assert_eq!(h.app.moment_sel, Some(m2));
    assert_eq!(h.app.status, "File not found: c:/missing/beta.mp4");

    // Times are typed; a bad interval keeps the window open with the reason.
    h.click("Edit");
    let pp = h.app.moment_popup.as_mut().expect("Edit Moment window");
    assert_eq!(pp.times, Some(["00:01:00".to_string(), "00:01:10".to_string()]));
    pp.times = Some(["00:01:00".into(), "00:00:50".into()]);
    h.frame();
    h.click("OK");
    assert_eq!(h.app.moment_popup.as_ref().unwrap().error, "Moment end must be after its start");
    h.app.moment_popup.as_mut().unwrap().times.as_mut().unwrap()[1] = "1:20".into();
    h.frame();
    h.click("OK");
    assert!(h.app.moment_popup.is_none());
    let m = h.app.db().moment(m2).unwrap().unwrap();
    assert_eq!((m.start, m.end), (60.0, 80.0));

    // Context menu edit; an unchanged field keeps the exact time.
    h.right_click(&format!("00:00:10  {}", types[0].name));
    h.click("Edit...");
    h.app.moment_popup.as_mut().unwrap().times.as_mut().unwrap()[1] = "abc".into();
    h.frame();
    h.click("OK");
    assert_eq!(h.app.moment_popup.as_ref().unwrap().error, "'abc' is not a time (hh:mm:ss)");
    h.app.moment_popup.as_mut().unwrap().times.as_mut().unwrap()[1] = "00:00:30".into();
    h.frame();
    h.click("OK");
    let m = h.app.db().moment(m1).unwrap().unwrap();
    assert_eq!((m.start, m.end, m.comment.as_str()), (10.4, 30.0, "first"));

    h.click("Delete");
    assert_eq!(h.app.video_moments.iter().map(|m| m.id).collect::<Vec<_>>(), vec![m1]);
    assert_eq!(h.app.moment_sel, None);
}

#[test]
fn moments_tab_search_types_sort_and_open() {
    let (db, s) = seed();
    let types = db.moment_types().unwrap();
    let (funny, meme) = (types[0].clone(), types[1].clone());
    let a1 = db.insert_moment(s.a, funny.id, 20.0, 30.0, "sunset joke", None).unwrap();
    let b1 = db.insert_moment(s.b, meme.id, 5.0, 50.0, "", Some(&jpeg(16, 9))).unwrap();
    let b2 = db.insert_moment(s.b, funny.id, 70.0, 72.0, "", None).unwrap();
    let mut h = Harness::new();
    h.open(db);
    h.app.tab = Tab::Moments;
    h.frame();
    let ids = |h: &Harness| h.app.moment_list.rows.iter().map(|r| r.moment.id).collect::<Vec<_>>();
    assert_eq!(ids(&h), vec![a1, b1, b2]); // video title, then time
    assert!(h.has("3 moments"));
    // Own image, else the nearest scene (Alpha has scenes at 0 and 30 s, Beta none).
    let has_preview = |h: &Harness, id: i64| h.app.moment_previews.get(&id).map(|t| t.is_some());
    assert_eq!((has_preview(&h, a1), has_preview(&h, b1), has_preview(&h, b2)), (Some(true), Some(true), Some(false)));

    // Text matches comment, video title or type name.
    for (text, want) in [("joke", vec![a1]), ("meme", vec![b1]), ("beta", vec![b1, b2]), ("", vec![a1, b1, b2])] {
        h.app.moment_list.query.text = text.into();
        h.app.moment_list.dirty = true;
        h.frame();
        assert_eq!(ids(&h), want, "{text}");
    }
    // Type chips: any of the chosen types.
    h.click_role(&funny.name, Role::Button);
    assert_eq!(ids(&h), vec![a1, b2]);
    h.click_role(&meme.name, Role::Button);
    assert_eq!(ids(&h), vec![a1, b1, b2]);
    h.click_role(&funny.name, Role::Button);
    assert_eq!(ids(&h), vec![b1]);
    h.app.moment_list.query.type_ids.clear();
    h.app.moment_list.query.sort = crate::db::MomentSort::Length;
    h.app.moment_list.query.desc = true;
    h.app.moment_list.dirty = true;
    h.frame();
    assert_eq!(ids(&h), vec![b1, a1, b2]);

    // Enter / double click: select the video and play it from the moment's start (Beta's file is missing).
    h.app.apply(vec![Act::Select(s.a)]);
    h.click("00:00:05 Beta");
    assert_eq!(h.app.moment_list.sel, Some(b1));
    h.key(Key::Enter, Modifiers::NONE);
    assert_eq!(h.app.selected, Some(s.b));
    assert_eq!(h.app.status, "File not found: c:/missing/beta.mp4");
    h.app.status.clear();
    h.double_click("00:01:10 Beta");
    assert_eq!(h.app.moment_list.sel, Some(b2));
    assert_eq!(h.app.status, "File not found: c:/missing/beta.mp4");

    // Changes elsewhere refresh the list.
    h.app.apply(vec![Act::DeleteMoment(b2)]);
    h.frame();
    assert_eq!(ids(&h), vec![b1, a1]);
}

#[test]
fn catalog_filter_and_column_by_moments() {
    let (db, s) = seed();
    let meme = db.moment_types().unwrap()[1].clone();
    db.insert_moment(s.b, meme.id, 1.0, 2.0, "", None).unwrap();
    let mut h = Harness::new();
    h.open(db);
    let count = |h: &Harness, id: i64| h.app.videos.iter().find(|v| v.id == id).map(|v| v.moments);
    assert_eq!((count(&h, s.a), count(&h, s.b)), (Some(0), Some(1)));

    h.app.show_filter = true;
    h.click("Filter on Moments");
    h.click(&meme.name);
    h.click("Use Filter");
    assert_eq!(h.app.videos.iter().map(|v| v.id).collect::<Vec<_>>(), vec![s.b]);
    assert!(h.app.filter.is_active());

    // A new moment shows in the column and the filter at once.
    let m = Moment { video_id: s.a, type_id: meme.id, start: 5.0, end: 6.0, ..Default::default() };
    h.app.apply(vec![Act::SaveMoment(m, None)]);
    assert_eq!((count(&h, s.a), count(&h, s.b)), (Some(1), Some(1)));

    h.click("Clear");
    assert!(h.app.filter_edit.moment_type_ids.is_empty());
}

#[test]
fn export_video_list_dialog_and_act() {
    let (db, _) = seed();
    let mut h = Harness::new();
    h.open(db);
    h.click("File");
    h.click("Export Video List...");
    let d = h.app.export_dlg.as_ref().unwrap();
    assert_eq!(d.fields.len(), export::Field::ALL.len());
    h.frame();

    let path = std::env::temp_dir().join(format!("fvc_ui_export_{}.csv", std::process::id()));
    h.app.apply(vec![Act::ExportVideos(vec![export::Field::Title], export::Format::Csv, path.clone())]);
    assert!(h.app.status.starts_with("Exported 2 video(s)"), "{}", h.app.status);
    assert!(std::fs::read_to_string(&path).unwrap().contains("Title\r\n"));
    let _ = std::fs::remove_file(path);

    h.app.apply(vec![Act::ExportVideos(vec![], export::Format::Csv, std::env::temp_dir().join("x.csv"))]);
    assert!(h.app.status.contains("at least one field"), "{}", h.app.status);
}

#[test]
fn genres_dialog_and_menus() {
    let (db, s) = seed();
    let mut h = Harness::new();
    h.open(db);
    h.click("File");
    h.click("Genres...");
    assert!(h.app.genres_dlg.is_some());
    h.app.genres_dlg.as_mut().unwrap().new = "Zeta".into();
    h.frame();
    h.click("Add");
    assert!(h.app.genres.iter().any(|g| g.name == "Zeta"));
    // "Zeta" is at the end of the list, scrolled out of view: edit a genre near the top.
    let action = h.app.genres.iter().find(|g| g.name == "Action").unwrap().id;
    h.click("Action");
    assert_eq!(h.app.genres_dlg.as_ref().unwrap().sel, Some(action));
    h.app.genres_dlg.as_mut().unwrap().rename = "Zed".into();
    h.frame();
    h.click("Rename");
    assert!(h.app.genres.iter().any(|g| g.id == action && g.name == "Zed"));

    h.app.apply(vec![Act::Select(s.a)]);
    h.app.edit.as_mut().unwrap().genre = Some(action);
    h.app.apply(vec![Act::SaveVideo]);
    h.app.shared_genre = Some(action);
    h.app.filter.genre = Some(action);
    h.app.filter_edit.genre = Some(action);
    h.click_role("Zed", Role::Button);
    h.click("Delete");
    assert!(!h.app.genres.iter().any(|g| g.id == action));
    assert_eq!(h.app.edit.as_ref().unwrap().genre, None);
    assert_eq!((h.app.shared_genre, h.app.filter.genre, h.app.filter_edit.genre), (None, None, None));
    h.click("Add default genres");
    assert_eq!(h.app.status, "Added 1 default genres");

    h.app.zoom = 2.0;
    h.app.tab = Tab::Actors;
    h.click("Window");
    h.click("Reset Current Layout");
    assert_eq!((h.app.tab, h.app.zoom, h.app.side), (Tab::Catalog, 1.0, Some(Side::Details)));
    h.click("Window");
    h.click("Cast");
    assert_eq!(h.app.side, Some(Side::Cast));
    h.click("Help");
    h.click("About");
    assert!(h.app.show_about);
    assert!(h.has(&format!("Clean-room Rust clone, version {}", env!("CARGO_PKG_VERSION"))));
    h.click("File");
    h.click("Add Actor...");
    assert!(h.app.actor_dlg.is_some());
    h.app.actor_dlg = None;
    h.key(Key::Q, Modifiers::COMMAND);
    assert!(h.app.actor_dlg.is_some());
}

#[test]
fn check_dialog_finds_missing_and_duplicates() {
    let (db, s) = seed();
    let copy = temp("copy.mp4");
    std::fs::write(&copy, [0u8; 100]).unwrap();
    let c = db.insert_video(&copy.to_string_lossy(), "Alpha copy", 60.0, None, 0, 0, None).unwrap();
    let mut h = Harness::new();
    h.open(db);
    assert!(h.has("3 videos, 3.00 GB"));
    h.click("File");
    h.click("Find Duplicates and Missing Files...");
    let d = h.app.check_dlg.as_ref().unwrap();
    assert_eq!(d.check.missing.iter().map(|v| v.id).collect::<Vec<_>>(), vec![s.b]);
    assert_eq!(d.check.duplicates.len(), 1);
    assert_eq!(d.check.sizes_updated, 2);
    assert!(h.has("Missing files (1)"));
    assert!(h.has("3 videos, 2.00 GB")); // sizes refreshed from disk

    h.click("Select all missing");
    h.click("Remove 1 from catalog");
    assert!(h.app.check_dlg.as_ref().unwrap().check.missing.is_empty());
    assert_eq!(h.app.videos.len(), 2);

    h.click_role("Alpha copy", Role::Label);
    assert_eq!(h.app.selected, Some(c));
    h.app.check_dlg.as_mut().unwrap().sel.insert(c);
    h.frame();
    h.click("Remove 1 from catalog");
    assert!(h.app.check_dlg.as_ref().unwrap().check.duplicates.is_empty());
    assert!(h.has("No duplicates found."));
    h.click("Check again");
    assert!(h.app.status.starts_with("0 missing file(s), 0 group(s)"), "{}", h.app.status);
    assert!(h.has(&format!("1 videos, {:.2} GB", 100.0 / 1e9)));
    assert!(s.file_a.exists());
}

#[test]
fn dropped_files_go_to_add_videos_queue() {
    let (db, s) = seed();
    let mut h = Harness::new();
    h.open(db);
    let new = temp("new.mkv");
    std::fs::write(&new, [0u8; 4]).unwrap();
    h.drop_files(vec![s.file_a.clone(), new.clone(), temp("notes.txt")]);
    assert_eq!(h.app.tab, Tab::Add);
    assert_eq!(h.app.queue.iter().map(|q| q.cataloged).collect::<Vec<_>>(), vec![true, false]);
    assert!(h.has("1 video(s) to index"));

    h.click("3. Fill out shared properties");
    h.app.shared_tag_input = "demo".into();
    h.frame();
    h.click("Add");
    assert_eq!(h.app.shared_tags, vec!["demo".to_string()]);
    h.click_role("demo", Role::Label);
    assert!(h.app.shared_tags.is_empty());
    h.click("2. Set thumb generation interval");
    assert_eq!(h.app.interval(), 60.0); // default: one scene per minute
    h.click("120 seconds");
    assert_eq!(h.app.interval(), 120.0);
    h.click("300 seconds");
    assert_eq!(h.app.interval(), 300.0);
    h.app.pref_interval = 7.0;
    h.click("Custom");
    assert_eq!(h.app.interval(), 7.0);
}

/// Needs ffmpeg/ffprobe in PATH (skipped otherwise).
#[test]
fn indexes_dropped_video_with_size() {
    let clip = temp("clip.mp4");
    let ok = hidden_cmd("ffmpeg")
        .args(["-v", "error", "-y", "-f", "lavfi", "-i", "testsrc=duration=3:size=320x180:rate=25"])
        .arg(&clip)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if !ok {
        eprintln!("ffmpeg unavailable, skipping");
        return;
    }
    let mut h = Harness::new();
    h.open(Db::load_memory(None).unwrap());
    h.drop_files(vec![clip.parent().unwrap().to_path_buf()]);
    assert_eq!(h.app.queue.len(), 1);
    h.app.shared_tags = vec!["demo".into()];
    h.click("Start");
    assert!(h.app.job.is_some());
    for _ in 0..600 {
        if h.app.job.is_none() {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
        h.frame();
    }
    assert!(h.app.job.is_none(), "indexing did not finish");
    assert_eq!(h.app.videos.len(), 1);
    let size = std::fs::metadata(&clip).unwrap().len() as i64;
    assert_eq!(h.app.videos[0].file_size, size);
    assert_eq!(h.app.totals, (1, size));
    assert!(h.app.log.iter().any(|l| l == "Indexing done: 1 video(s) added"), "{:?}", h.app.log);
    assert!(h.app.status.starts_with("Saved") || h.app.status.starts_with("Indexing done"));
    h.app.add_paths(vec![clip]);
    assert!(h.app.queue[0].cataloged);
}

#[test]
fn helpers() {
    assert_eq!(human_size(2_000), "2 KB");
    assert_eq!(human_size(3_500_000), "3.5 MB");
    assert_eq!(human_size(2_500_000_000), "2.50 GB");
    assert_eq!(stars(2), "★★☆☆☆");
    let mut v = vec![1, 2];
    toggle(&mut v, 1);
    toggle(&mut v, 3);
    assert_eq!(v, vec![2, 3]);
    save_recent(&[PathBuf::from("a.fvc"), PathBuf::from("b.fvc")]);
    assert_eq!(load_recent(), vec![PathBuf::from("a.fvc"), PathBuf::from("b.fvc")]);
    assert!(config_dir().is_some());
}

#[test]
fn filter_window_keeps_its_size() {
    let (db, _) = seed();
    let mut h = Harness::new();
    h.open(db);
    h.app.show_filter = true;
    h.frame();
    let first = h.find("Hide", None);
    for _ in 0..10 {
        h.frame();
    }
    assert_eq!(h.find("Hide", None), first);
}

#[test]
fn double_clicks_edit_actor_and_play_missing_file() {
    let (db, s) = seed();
    let mut h = Harness::new();
    h.open(db);
    h.click("Actors");
    h.double_click("John Doe");
    assert_eq!(h.app.actor_dlg.as_ref().and_then(|d| d.id), Some(s.actor));
    h.app.actor_dlg = None;
    h.click("Video Catalog");
    h.double_click("Beta");
    assert_eq!(h.app.status, "File not found: c:/missing/beta.mp4");
    assert_eq!(h.app.videos.iter().find(|v| v.id == s.b).unwrap().views, 0); // not played, not counted
}

#[test]
fn views_shown_in_catalog_and_details() {
    let (db, s) = seed();
    let mut h = Harness::new();
    h.open(db);
    h.app.apply(vec![Act::Select(s.a)]);
    h.frame();
    assert!(h.has("Views:") && h.has("Views"));
    h.app.count_view(s.a);
    h.app.count_view(s.a);
    h.frame();
    let edit = h.app.edit.clone().unwrap();
    assert_eq!(edit.views, 2);
    assert!(h.has(&format!("2 (last {})", edit.last_viewed)));
    // Saving other details keeps the count.
    h.app.apply(vec![Act::SaveVideo]);
    assert_eq!(h.app.videos.iter().find(|v| v.id == s.a).unwrap().views, 2);
    h.app.col_w[2] = 100.0; // narrower Title column so the Views header is inside the 400 px pane
    h.click("Views");
    h.click("Views");
    assert_eq!((h.app.filter.sort, h.app.filter.desc), (SortBy::Views, true));
    assert_eq!(h.app.videos[0].id, s.a);
    assert_eq!(decrypt_check(&mut h, s.a), 2);
}

/// Views survive saving the encrypted catalog.
fn decrypt_check(h: &mut Harness, id: i64) -> i64 {
    h.key(Key::S, Modifiers::COMMAND);
    let path = h.app.catalog.as_ref().unwrap().0.clone();
    decrypt_catalog(&path, "pw").video(id).unwrap().unwrap().views
}

#[test]
fn actor_tiles_show_video_count_and_gender() {
    let (db, s) = seed();
    let ann = db.insert_actor("Ann", "Lee").unwrap();
    let mut h = Harness::new();
    h.open(db);
    let count = |h: &Harness, id: i64| h.app.actors.iter().find(|a| a.id == id).unwrap().videos;
    assert_eq!((count(&h, s.actor), count(&h, ann)), (1, 0));
    h.click("Actors");
    assert!(h.has("Ann Lee") && h.has("John Doe"));

    // Gender in the actor dialog picks the placeholder.
    h.double_click("Ann Lee");
    h.click("Female");
    assert_eq!(h.app.actor_dlg.as_ref().unwrap().gender, Gender::Female);
    h.click("OK");
    assert_eq!(h.app.actors.iter().find(|a| a.id == ann).unwrap().gender, Gender::Female);

    // Counts follow cast changes and video removal.
    h.app.apply(vec![Act::Select(s.b), Act::AddCast(ann), Act::AddCast(s.actor)]);
    assert_eq!((count(&h, s.actor), count(&h, ann)), (2, 1));
    assert_eq!(h.app.cast.iter().find(|a| a.id == s.actor).unwrap().videos, 2);
    h.app.apply(vec![Act::RemoveCast(ann)]);
    assert_eq!(count(&h, ann), 0);
    h.app.apply(vec![Act::RemoveVideo(s.b)]);
    assert_eq!(count(&h, s.actor), 1);
    h.frame();
    assert_eq!(actor_tooltip(&h.app.actors.iter().find(|a| a.id == s.actor).unwrap().clone()), "1 video(s) in the catalog");
}

#[test]
fn catalog_tiles_view() {
    let (db, s) = seed();
    let mut h = Harness::new();
    let path = h.open(db);
    assert_eq!(h.app.catalog_view, CatalogView::Details);
    for (v, _) in CatalogView::ALL {
        h.app.apply(vec![Act::SetCatalogView(v)]);
        h.frame();
        assert!(h.has("Alpha") && h.has("Beta"), "{v:?}");
    }
    h.app.apply(vec![Act::SetCatalogView(CatalogView::Small)]);
    assert!(h.has("Sort by:"));
    h.click("Alpha");
    assert_eq!(h.app.selected, Some(s.a));
    h.double_click("Beta");
    assert_eq!(h.app.status, "File not found: c:/missing/beta.mp4");
    h.click("Ascending");
    assert!(h.app.filter.desc);
    assert_eq!(h.app.videos[0].id, s.b);
    h.right_click("Beta");
    h.click("Remove");
    assert_eq!(h.app.videos.len(), 1);

    // The view is stored in the catalog.
    h.key(Key::S, Modifiers::COMMAND);
    let mut h2 = Harness::new();
    h2.open(decrypt_catalog(&path, "pw"));
    assert_eq!(h2.app.catalog_view, CatalogView::Small);
    assert_eq!(elide("Abcdef", 4), "Abc…");
    assert_eq!(elide("Abc", 4), "Abc");
}

#[test]
fn layout_never_changes_by_itself() {
    // Panes, windows and rows must not grow (or move) without user input: after a few frames to settle,
    // every widget stays where it is, for every tab, catalog view and side pane.
    let (db, s) = seed();
    let mut h = Harness::new();
    h.open(db);
    h.app.apply(vec![Act::Select(s.a)]);
    for (tab, _) in Tab::ALL {
        for (view, _) in CatalogView::ALL {
            for side in Side::ALL.map(|s| Some(s.0)).into_iter().chain([None]) {
                h.app.tab = tab;
                h.app.side = side;
                h.app.apply(vec![Act::SetCatalogView(view)]);
                for _ in 0..4 {
                    h.frame();
                }
                let before = h.nodes.clone();
                for _ in 0..3 {
                    h.frame();
                }
                assert!(h.nodes == before, "layout moved: {tab:?} {view:?} {side:?}");
            }
        }
    }
}

fn mcp_call(h: &mut Harness, tool: &str, args: serde_json::Value) -> serde_json::Value {
    let msg = serde_json::json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": tool, "arguments": args}});
    let r = crate::mcp::protocol::handle(&mut h.app, &msg).unwrap();
    assert!(r["result"]["isError"].is_null(), "{r}");
    r
}

#[test]
fn mcp_changes_show_in_ui() {
    let (db, s) = seed();
    let mut h = Harness::new();
    h.open(db);
    mcp_call(&mut h, "update_video", serde_json::json!({"id": s.a, "title": "Renamed by MCP"}));
    h.frame();
    assert!(h.has("Renamed by MCP"));
    mcp_call(&mut h, "select_video", serde_json::json!({"id": s.b}));
    assert_eq!(h.app.selected, Some(s.b));
    let ty = h.app.moment_types[0].id;
    let r = mcp_call(&mut h, "add_moment", serde_json::json!({"video_id": s.b, "type_id": ty, "start": 5, "end": 9}));
    let moment = r["result"]["structuredContent"]["id"].as_i64().unwrap();
    assert_eq!(h.app.video_moments.len(), 1); // Moments pane of the selected video
    mcp_call(&mut h, "play_moment", serde_json::json!({"id": moment}));
    assert_eq!(h.app.status, "File not found: c:/missing/beta.mp4");
    mcp_call(&mut h, "remove_video", serde_json::json!({"id": s.b}));
    h.frame();
    assert_eq!(h.app.selected, None);
    assert!(!h.has("Beta"));
    mcp_call(&mut h, "create_actor", serde_json::json!({"first": "Mcp", "last": "Actor"}));
    assert!(h.app.actors.iter().any(|a| a.first == "Mcp"));
}

/// Fake indexing job fed by the returned sender.
fn fake_job(h: &mut Harness) -> std::sync::mpsc::Sender<Msg> {
    let (tx, rx) = channel();
    h.app.job = Some(RunningJob { rx, cancel: Arc::new(AtomicBool::new(false)), file_progress: 0.0, frame_progress: 0.0, current: String::new() });
    h.app.last_progress = 0.0;
    tx
}

#[test]
fn mcp_index_status_progress() {
    let (db, _) = seed();
    let mut h = Harness::new();
    h.open(db);
    let progress = |h: &mut Harness| {
        let r = mcp_call(h, "index_status", serde_json::json!({}));
        let s: serde_json::Value = serde_json::from_str(r["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        (s["running"].as_bool().unwrap(), s["progress"].as_f64().unwrap())
    };
    assert_eq!(progress(&mut h), (false, 0.0));

    // Running: share of files started; done: 100 %.
    let tx = fake_job(&mut h);
    tx.send(Msg::File { index: 1, total: 4, path: "b.mp4".into() }).unwrap();
    h.frame();
    assert_eq!(progress(&mut h), (true, 0.25));
    tx.send(Msg::Finished { added: 4, cancelled: false }).unwrap();
    h.frame();
    assert_eq!(progress(&mut h), (false, 1.0));

    // Cancelled: keeps the reached value.
    let tx = fake_job(&mut h);
    tx.send(Msg::File { index: 2, total: 4, path: "c.mp4".into() }).unwrap();
    tx.send(Msg::Finished { added: 2, cancelled: true }).unwrap();
    h.frame();
    assert_eq!(progress(&mut h), (false, 0.5));
}

/// TEMPORARY export of a plain SQLite copy (File > Export Unencrypted Copy...).
#[test]
fn export_unencrypted_copy() {
    let (db, s) = seed();
    let mut h = Harness::new();
    let catalog = h.open(db);
    let out = temp("plain.sqlite");
    h.app.export_plain(&out).unwrap();
    assert_eq!(h.app.status, format!("Unencrypted copy saved to {}", out.display()));

    let bytes = std::fs::read(&out).unwrap();
    assert!(bytes.starts_with(b"SQLite format 3\0"));
    let conn = rusqlite::Connection::open(&out).unwrap();
    let n: i64 = conn.query_row("SELECT COUNT(*) FROM VideoFile", [], |r| r.get(0)).unwrap();
    assert_eq!(n, 2);
    let title: String = conn.query_row("SELECT Title FROM VideoFile WHERE ID = ?1", [s.a], |r| r.get(0)).unwrap();
    assert_eq!(title, "Alpha");

    // The encrypted catalog itself is never overwritten with plaintext.
    h.app.save_catalog().unwrap();
    let before = std::fs::read(&catalog).unwrap();
    assert!(h.app.export_plain(&catalog).is_err());
    assert_eq!(std::fs::read(&catalog).unwrap(), before);
    assert!(crate::crypt::is_encrypted(&before));
}

#[test]
fn no_video_removal_while_indexing() {
    let (db, s) = seed();
    let mut h = Harness::new();
    h.open(db);
    h.app.apply(vec![Act::SetCatalogView(CatalogView::Small)]);
    h.frame();
    let tx = fake_job(&mut h);
    let refused = |h: &mut Harness, how: &str| {
        assert_eq!(h.app.status, crate::indexer::REMOVE_WHILE_INDEXING, "{how}");
        assert!(h.app.remove_dlg.is_none(), "{how}");
        assert_eq!(h.app.videos.len(), 2, "{how}");
        assert_eq!(h.app.db().list_videos(&Filter::default()).unwrap().len(), 2, "{how}");
        h.app.status.clear();
    };

    // Every way to remove is refused: actions, context menu, Delete key, Ctrl+A + Delete (no dialog).
    h.app.apply(vec![Act::RemoveVideo(s.a)]);
    refused(&mut h, "RemoveVideo");
    h.app.apply(vec![Act::RemoveVideos(vec![s.a, s.b])]);
    refused(&mut h, "RemoveVideos");
    h.right_click("Beta");
    h.click("Remove");
    refused(&mut h, "context menu");
    h.click("Alpha");
    h.key(Key::Delete, Modifiers::NONE);
    refused(&mut h, "Delete key");
    h.key(Key::A, Modifiers::COMMAND);
    h.key(Key::Delete, Modifiers::NONE);
    refused(&mut h, "Ctrl+A, Delete");

    // A confirmation dialog opened before indexing started is refused on OK as well.
    h.app.remove_dlg = Some(vec![s.a, s.b]);
    h.click("OK");
    refused(&mut h, "dialog OK");

    // After indexing finishes removal works again (file kept on disk).
    tx.send(Msg::Finished { added: 0, cancelled: false }).unwrap();
    h.frame();
    assert!(h.app.job.is_none());
    // Ctrl+A above left both selected: select only Beta so the menu removes just it.
    h.click("Beta");
    h.right_click("Beta");
    h.click("Remove");
    assert_eq!(h.app.videos.iter().map(|v| v.id).collect::<Vec<_>>(), vec![s.a]);
    assert_eq!(h.app.status, "Video removed from catalog (file kept on disk)");
}

#[test]
fn mcp_http_in_gui() {
    let (db, _) = seed();
    let mut h = Harness::new();
    h.open(db);
    let port = h.app.start_mcp(0).unwrap();
    let client = std::thread::spawn(move || {
        use std::io::{Read, Write};
        let body = r#"{"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"catalog_info","arguments":{}}}"#;
        let mut s = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let req = format!("POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len());
        s.write_all(req.as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        out
    });
    let started = Instant::now();
    while !client.is_finished() {
        h.frame();
        assert!(started.elapsed() < Duration::from_secs(5), "MCP request was not served");
        std::thread::sleep(Duration::from_millis(10));
    }
    let out = client.join().unwrap();
    assert!(out.starts_with("HTTP/1.1 200"), "{out}");
    assert!(out.contains("\"videos\":2"), "{out}");
}

#[test]
fn catalog_lock_blocks_second_app() {
    let (db, _) = seed();
    let mut h = Harness::new();
    let path = h.open(db);
    let mut other = Harness::new();
    let err = other.app.set_catalog(Db::load_memory(None).unwrap(), path, crypt::Key::new("pw").unwrap());
    assert!(err.unwrap_err().to_string().contains("another MineVerse Studio process"));
}

/// Catalog row of the video with this title, clicked with `modifiers`.
fn click_row(h: &mut Harness, title: &str, modifiers: Modifiers) {
    let p = h.find(title, Some(Role::Button));
    h.click_at(p, PointerButton::Primary, modifiers);
}

fn sorted(mut v: Vec<i64>) -> Vec<i64> {
    v.sort();
    v
}

#[test]
fn catalog_multi_select_remove_and_cast() {
    let (db, s) = seed();
    let g = db.insert_video("c:/missing/gamma.mp4", "Gamma", 30.0, None, 1, 10, None).unwrap();
    let mut h = Harness::new();
    h.open(db);
    let all = sorted(vec![s.a, s.b, g]);

    // Ctrl toggles, the last clicked video is the one shown.
    click_row(&mut h, "Alpha", Modifiers::NONE);
    click_row(&mut h, "Gamma", Modifiers::COMMAND);
    assert_eq!(sorted(h.app.multi.clone()), sorted(vec![s.a, g]));
    assert_eq!(h.app.selected, Some(g));
    click_row(&mut h, "Gamma", Modifiers::COMMAND);
    assert_eq!(h.app.multi, vec![s.a]);
    assert_eq!(h.app.selected, Some(s.a));

    // Shift selects the range between the anchor and the click, in list order.
    let order: Vec<String> = h.app.videos.iter().map(|v| v.title.clone()).collect();
    click_row(&mut h, &order[0], Modifiers::NONE);
    click_row(&mut h, &order[2], Modifiers::SHIFT);
    assert_eq!(sorted(h.app.multi.clone()), all);
    click_row(&mut h, &order[1], Modifiers::NONE);
    assert_eq!(h.app.multi.len(), 1);

    // Ctrl+A, then one actor for every selected video.
    h.key(Key::A, Modifiers::COMMAND);
    assert_eq!(sorted(h.app.multi.clone()), all);
    h.click("Actors");
    h.right_click("John Doe");
    h.click("Add to Cast (3 videos)");
    for id in &all {
        assert_eq!(h.app.db().cast(*id).unwrap().iter().map(|a| a.id).collect::<Vec<_>>(), vec![s.actor]);
    }
    h.app.tab = Tab::Catalog;
    h.frame();

    // Delete asks first; Cancel keeps the videos.
    h.key(Key::Delete, Modifiers::NONE);
    assert_eq!(h.app.remove_dlg.as_ref().map(|d| d.len()), Some(3));
    h.click("Cancel");
    assert!(h.app.remove_dlg.is_none());
    assert_eq!(h.app.videos.len(), 3);

    // Context menu on a selected row removes the whole selection after OK.
    h.right_click("Alpha");
    h.click("Remove (3)");
    assert!(h.has("Remove 3 videos from catalog? Files stay on disk."));
    h.click("OK");
    assert!(h.app.videos.is_empty());
    assert!(h.app.multi.is_empty() && h.app.selected.is_none());
}

#[test]
fn single_remove_and_scene_delete_skip_the_dialog() {
    let (db, s) = seed();
    let mut h = Harness::new();
    h.open(db);
    click_row(&mut h, "Alpha", Modifiers::NONE);
    click_row(&mut h, "Beta", Modifiers::COMMAND);
    // Right click outside the selection selects only that video.
    let g = h.app.db().insert_video("c:/missing/gamma.mp4", "Gamma", 30.0, None, 1, 10, None).unwrap();
    h.app.apply(vec![Act::Refresh]);
    h.right_click("Gamma");
    assert_eq!(h.app.multi, vec![g]);
    h.click("Remove");
    assert!(h.app.remove_dlg.is_none());
    assert_eq!(h.app.videos.len(), 2);

    // Delete after a scene click deletes scenes, not videos.
    click_row(&mut h, "Alpha", Modifiers::NONE);
    h.click("00:00:30");
    h.key(Key::Delete, Modifiers::NONE);
    assert_eq!(h.app.db().thumbs(s.a).unwrap().len(), 1);
    assert_eq!(h.app.videos.len(), 2);
    assert!(h.app.remove_dlg.is_none());
}

#[test]
fn tiles_multi_select() {
    let (db, s) = seed();
    let mut h = Harness::new();
    h.open(db);
    h.app.apply(vec![Act::SetCatalogView(CatalogView::Medium)]);
    h.frame();
    h.click("Alpha");
    h.ctrl_click("Beta");
    assert_eq!(sorted(h.app.multi.clone()), sorted(vec![s.a, s.b]));
    h.right_click("Alpha");
    h.click("Remove (2)");
    assert!(h.app.remove_dlg.is_some());
}

#[test]
fn external_player_option() {
    let (db, s) = seed();
    let path = s.file_a.to_string_lossy().to_string();
    let mut h = Harness::new();
    h.open(db);
    assert!(!h.app.external_player);
    h.click("Window");
    h.click("Play in external player");
    h.click("Window"); // close the menu
    assert!(h.app.external_player);
    assert!(load_settings());

    // Double click plays externally, the embedded player stays closed.
    h.double_click("Alpha");
    assert_eq!(h.app.last_external, Some((path.clone(), 0.0)));
    assert!(h.app.player_video.is_none());
    assert_eq!(h.app.videos.iter().find(|v| v.id == s.a).unwrap().views, 1);

    // A scene click only selects; "Play from here" plays externally from the scene.
    h.app.last_external = None;
    h.click("00:00:30");
    assert_eq!(h.app.scene_sel, vec![s.thumbs[1]]);
    assert!(h.app.last_external.is_none() && h.app.player_video.is_none());
    h.right_click("00:00:30");
    h.click("Play from here");
    assert_eq!(h.app.last_external, Some((path.clone(), 30.0)));

    // Missing file: status, no launch.
    h.app.last_external = None;
    h.double_click("Beta");
    assert_eq!(h.app.status, "File not found: c:/missing/beta.mp4");
    assert!(h.app.last_external.is_none());

    // Option off: back to the embedded player; the setting is saved.
    h.click("Window");
    h.click("Play in external player");
    assert!(!h.app.external_player && !load_settings());
}

#[test]
fn player_toolbar_plays_externally_at_position() {
    let (db, s) = seed();
    let mut h = Harness::new();
    h.open(db);
    h.click("External player"); // disabled without a video in the player
    assert!(h.app.last_external.is_none());
    // Alpha's file is not a real video, so no player opens: the position is the pending seek target.
    h.app.player_video = Some(s.a);
    h.app.seek_pending = Some(12.0);
    h.app.seek_started = Instant::now();
    h.click("External player");
    assert_eq!(h.app.last_external, Some((s.file_a.to_string_lossy().to_string(), 12.0)));
}

#[test]
fn start_page_removes_recent_catalogs() {
    let (a, b, c) = (temp("a.fvc"), temp("b.fvc"), temp("c.fvc"));
    std::fs::write(&b, b"x").unwrap();
    let mut h = Harness::new();
    h.app.recent = vec![a.clone(), b.clone(), c.clone()];
    h.frame();
    // Missing catalog: right click > Remove from list.
    h.right_click(&a.display().to_string());
    h.click("Remove from list");
    assert_eq!(h.app.recent, vec![b.clone(), c.clone()]);
    assert_eq!(load_recent(), vec![b.clone(), c.clone()]);
    // Selected last row: Remove button; the selection moves to the remaining row.
    h.click(&c.display().to_string());
    h.click("Remove");
    assert_eq!((h.app.recent.clone(), h.app.start_sel), (vec![b.clone()], 0));
    assert!(b.exists()); // only the list entry goes
    h.click("Remove");
    assert!(h.app.recent.is_empty() && load_recent().is_empty());
    assert!(h.has("No recent catalogs"));
}