//! Moments UI: Moment Types dialog, the type icon used everywhere (lists, player strip, popups),
//! the player's moment strip, marking with I / O and the New / Edit Moment window.

use super::*;
use crate::db::{check_interval, Moment, MomentQuery, MomentRow, MomentSort, MomentType};
use crate::moments::{self as timeline, type_icon_png, GLYPHS, NEW_TYPE_COLOR, NEW_TYPE_GLYPH};

/// Player strip under the position bar: up to LANES rows of moments, each with its type icon.
const LANES: usize = 2;
/// A lane = the moment's solid line at the bottom + its square icon standing on the line.
const LANE_ICON: f32 = 16.0;
const LANE_LINE: f32 = 4.0;
const LANE_H: f32 = LANE_ICON + LANE_LINE;
const LANE_GAP: f32 = 1.0;
const STRIP_BG: Color32 = Color32::from_gray(0x1c);
const ICON_BOX: Color32 = Color32::from_gray(0x40);
/// Keys picking the 1st..9th type in the New Moment window.
const TYPE_KEYS: [Key; 9] = [Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5, Key::Num6, Key::Num7, Key::Num8, Key::Num9];


/// Moment Types editor; `edit` = unsaved name / colour / glyph of the selected type.
#[derive(Default)]
pub(super) struct MomentTypesDlg {
    pub(super) sel: Option<i64>,
    pub(super) edit: MomentType,
    pub(super) new: String,
}

impl MomentTypesDlg {
    fn select(&mut self, t: &MomentType) {
        self.sel = Some(t.id);
        self.edit = t.clone();
    }
}

/// New Moment (after O) / Edit Moment window: type and comment of `m`; `m.id` 0 = new.
pub(super) struct MomentPopup {
    pub(super) m: Moment,
    /// Player frame at the start of a new moment.
    pub(super) image: Option<Vec<u8>>,
    /// Playback was paused for the window and continues when it closes.
    pub(super) resume: bool,
    /// Typed start / end (Edit Moment, New moment here...).
    pub(super) times: Option<[String; 2]>,
    /// Why OK was refused.
    pub(super) error: String,
}

impl MomentPopup {
    fn new(m: Moment, image: Option<Vec<u8>>, resume: bool) -> Self {
        MomentPopup { m, image, resume, times: None, error: String::new() }
    }

    pub(super) fn edit(m: Moment) -> Self {
        let times = Some([fmt_time(m.start), fmt_time(m.end)]);
        MomentPopup { times, ..Self::new(m, None, false) }
    }

    /// The moment with the typed times.
    fn moment(&self) -> Result<Moment> {
        let mut m = self.m.clone();
        if let Some([start, end]) = &self.times {
            m.start = time_field(start, m.start)?;
            m.end = time_field(end, m.end)?;
        }
        check_interval(m.start, m.end)?;
        Ok(m)
    }
}

/// Catalog-wide Moments tab: criteria, result rows and the selected moment.
#[derive(Default)]
pub(super) struct MomentList {
    pub(super) query: MomentQuery,
    pub(super) rows: Vec<MomentRow>,
    pub(super) sel: Option<i64>,
    /// Re-read `rows` before they are shown next (criteria or catalog changed).
    pub(super) dirty: bool,
}

const MOMENT_SORTS: [(MomentSort, &str); 4] = [
    (MomentSort::Video, "Video and time"),
    (MomentSort::Type, "Type"),
    (MomentSort::Created, "Created"),
    (MomentSort::Length, "Length"),
];
/// Preview size in the Moments tab.
const PREVIEW: Vec2 = Vec2::new(80.0, 45.0);

/// A typed time; text left as shown keeps the exact (fractional) old time.
fn time_field(text: &str, old: f64) -> Result<f64> {
    if text.trim() == fmt_time(old) {
        return Ok(old);
    }
    timeline::parse_time(text).ok_or_else(|| anyhow!("'{}' is not a time (hh:mm:ss)", text.trim()))
}

/// Type icon: own image, else the glyph in the type colour, else a colour dot.
pub(super) fn moment_icon(ui: &mut Ui, t: &MomentType, tex: Option<&TextureHandle>, size: f32) -> Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(size), Sense::hover());
    paint_moment_icon(ui.painter(), rect, t, tex);
    resp
}

/// Hover details of a moment on the player: icon, type, times, comment.
fn moment_tip(ui: &mut Ui, ty: &MomentType, tex: Option<&TextureHandle>, m: &Moment) {
    ui.horizontal(|ui| {
        moment_icon(ui, ty, tex, 16.0);
        ui.strong(&ty.name);
    });
    ui.label(format!("{} - {}", fmt_time(m.start), fmt_time(m.end)));
    if !m.comment.is_empty() {
        ui.label(&m.comment);
    }
}

pub(super) fn paint_moment_icon(p: &egui::Painter, rect: Rect, t: &MomentType, tex: Option<&TextureHandle>) {
    let color = Color32::from_rgb(t.color[0], t.color[1], t.color[2]);
    if let Some(tex) = tex {
        let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
        p.image(tex.id(), rect, uv, Color32::WHITE);
    } else if !t.glyph.is_empty() {
        p.text(rect.center(), Align2::CENTER_CENTER, &t.glyph, FontId::proportional(rect.height() * 0.85), color);
    } else {
        p.circle_filled(rect.center(), rect.height() * 0.3, color);
    }
}

impl App {
    /// Texture of the type's own icon image, None = draw the glyph.
    pub(super) fn type_icon(&mut self, t: &MomentType) -> Option<TextureHandle> {
        if !t.has_icon {
            return None;
        }
        let db = self.db.as_ref()?;
        cached_tex(&mut self.type_icons, &self.ctx, t.id, "moment_type", || db.moment_type_icon(t.id).ok().flatten())
    }

    pub(super) fn ui_moment_types_dialog(&mut self, ctx: &egui::Context, acts: &mut Vec<Act>) {
        if self.moment_types_dlg.is_none() {
            return;
        }
        let types = self.moment_types.clone();
        let icons: Vec<Option<TextureHandle>> = types.iter().map(|t| self.type_icon(t)).collect();
        let Some(d) = &mut self.moment_types_dlg else { return };
        let mut open = true;
        egui::Window::new("Moment Types").open(&mut open).collapsible(false).default_size([340.0, 520.0]).show(ctx, |ui| {
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut d.new).hint_text("New moment type").desired_width(200.0));
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                if (ui.button("Add").clicked() || enter) && !d.new.trim().is_empty() {
                    acts.push(Act::AddMomentType(std::mem::take(&mut d.new)));
                }
            });
            egui::ScrollArea::vertical().id_salt("moment_types").max_height(200.0).auto_shrink([false, true]).show(ui, |ui| {
                for (i, (t, tex)) in types.iter().zip(&icons).enumerate() {
                    ui.horizontal(|ui| {
                        let n = if i < 9 { format!("{}", i + 1) } else { String::new() };
                        ui.add_sized([12.0, 18.0], egui::Label::new(RichText::new(n).color(TEXT_GRAY).size(10.0)));
                        moment_icon(ui, t, tex.as_ref(), 18.0);
                        if ui.selectable_label(d.sel == Some(t.id), &t.name).clicked() {
                            d.select(t);
                        }
                    });
                }
            });
            ui.separator();
            let Some(id) = d.sel else {
                ui.label(RichText::new("Select a type to edit it").color(TEXT_GRAY));
                return;
            };
            ui.horizontal(|ui| {
                if ui.button("Move Up").clicked() {
                    acts.push(Act::MoveMomentType(id, true));
                }
                if ui.button("Move Down").clicked() {
                    acts.push(Act::MoveMomentType(id, false));
                }
                ui.label("Colour");
                ui.color_edit_button_srgb(&mut d.edit.color).on_hover_text("Colour of the type on the player bar");
            });
            ui.add(egui::TextEdit::singleline(&mut d.edit.name).desired_width(240.0));
            ui.label(RichText::new("Icon").color(TEXT_GRAY));
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = Vec2::splat(2.0);
                let c = d.edit.color;
                for g in GLYPHS {
                    let text = RichText::new(*g).size(16.0).color(Color32::from_rgb(c[0], c[1], c[2]));
                    if ui.add(egui::Button::new(text).selected(d.edit.glyph == *g).min_size(Vec2::splat(26.0))).clicked() {
                        d.edit.glyph = g.to_string();
                    }
                }
            });
            ui.horizontal(|ui| {
                if ui.button("From file...").on_hover_text("Use an image file as the icon (replaces the symbol)").clicked() {
                    acts.push(Act::PickMomentTypeIcon(id));
                }
                if d.edit.has_icon && ui.button("Remove image").on_hover_text("Show the symbol again").clicked() {
                    acts.push(Act::ClearMomentTypeIcon(id));
                }
            });
            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Save").clicked() && !d.edit.name.trim().is_empty() {
                    acts.push(Act::SaveMomentType(d.edit.clone()));
                }
                if ui.button("Delete").on_hover_text("Only types without moments can be deleted").clicked() {
                    acts.push(Act::DeleteMomentType(id));
                }
            });
        });
        if !open {
            self.moment_types_dlg = None;
        }
    }

    /// Moment type acts (keeps `apply_one` short).
    pub(super) fn apply_moment_type(&mut self, act: Act) -> Result<()> {
        match act {
            Act::AddMomentType(name) => {
                let id = self.db().insert_moment_type(&name, NEW_TYPE_COLOR, NEW_TYPE_GLYPH)?;
                self.reload_lists();
                self.select_type_in_dialog(id);
            }
            Act::SaveMomentType(t) => {
                self.db().update_moment_type(&t)?;
                self.reload_lists();
                self.select_type_in_dialog(t.id);
            }
            Act::DeleteMomentType(id) => {
                self.db().delete_moment_type(id)?;
                self.type_icons.remove(&id);
                for ids in [&mut self.filter.moment_type_ids, &mut self.filter_edit.moment_type_ids, &mut self.moment_list.query.type_ids] {
                    ids.retain(|t| *t != id);
                }
                self.refresh_videos();
                if let Some(d) = self.moment_types_dlg.as_mut().filter(|d| d.sel == Some(id)) {
                    *d = MomentTypesDlg { new: std::mem::take(&mut d.new), ..Default::default() };
                }
                self.reload_lists();
            }
            Act::MoveMomentType(id, up) => {
                self.db().move_moment_type(id, up)?;
                self.reload_lists();
            }
            Act::PickMomentTypeIcon(id) => {
                if let Some(p) = rfd::FileDialog::new().add_filter("Images", &["png", "jpg", "jpeg"]).pick_file() {
                    self.set_type_icon(id, Some(type_icon_png(image::open(&p)?)?))?;
                }
            }
            Act::ClearMomentTypeIcon(id) => self.set_type_icon(id, None)?,
            _ => unreachable!("not a moment type act"),
        }
        Ok(())
    }

    pub(super) fn set_type_icon(&mut self, id: i64, png: Option<Vec<u8>>) -> Result<()> {
        self.db().set_moment_type_icon(id, png.as_deref())?;
        self.type_icons.remove(&id);
        self.reload_lists();
        if let Some(d) = self.moment_types_dlg.as_mut().filter(|d| d.sel == Some(id)) {
            d.edit.has_icon = png.is_some();
        }
        Ok(())
    }

    /// After a change: the dialog shows the saved type (other unsaved edits are dropped).
    fn select_type_in_dialog(&mut self, id: i64) {
        let Some(t) = self.moment_types.iter().find(|t| t.id == id).cloned() else { return };
        if let Some(d) = &mut self.moment_types_dlg {
            d.select(&t);
        }
    }

    fn moment_type_of(&self, m: &Moment) -> MomentType {
        self.moment_types.iter().find(|t| t.id == m.type_id).cloned().unwrap_or_default()
    }

    // ---------- moments of the video in the player ----------

    /// Keeps `moments` on the video in the player.
    pub(super) fn sync_moments(&mut self) {
        if self.moments_video != self.player_video {
            self.reload_moments();
        }
    }

    pub(super) fn reload_moments(&mut self) {
        self.moments_video = self.player_video;
        let (Some(id), Some(db)) = (self.player_video, self.db.as_ref()) else {
            self.moments.clear();
            return;
        };
        let (ms, len) = (db.moments_for_video(id), db.video(id).map(|v| v.map_or(0.0, |v| v.length)));
        self.moments = self.ok(ms).unwrap_or_default();
        self.moments_len = self.ok(len).unwrap_or(0.0);
    }

    /// I: a moment starts at the current position (the frame shown is kept as its preview).
    pub(super) fn moment_in(&mut self) {
        if self.player_video.is_none() {
            return;
        }
        let t = self.current_time();
        self.moment_draft = Some((t, self.frame_jpeg().ok().map(|(jpg, ..)| jpg)));
        self.status = format!("Moment starts at {} - press O at its end", fmt_time(t));
    }

    /// O: the moment ends here; playback pauses while the New Moment window is open.
    pub(super) fn moment_out(&mut self) {
        let Some(video_id) = self.player_video else { return };
        let Some(start) = self.moment_draft.as_ref().map(|d| d.0) else {
            self.status = "Press I at the start of the moment first".into();
            return;
        };
        let end = self.current_time();
        if self.ok(check_interval(start, end)).is_none() {
            return;
        }
        let Some(type_id) = self.new_moment_type() else { return };
        let image = self.moment_draft.take().and_then(|d| d.1);
        let resume = self.player.as_ref().is_some_and(|p| p.state() == vlc::State::Playing);
        if let Some(p) = self.player.as_ref().filter(|_| resume) {
            p.set_pause(true);
        }
        self.moment_popup = Some(MomentPopup::new(Moment { video_id, type_id, start, end, ..Default::default() }, image, resume));
    }

    /// Esc: drops the moment being marked.
    pub(super) fn moment_cancel(&mut self) {
        self.moment_draft = None;
        self.status = "Moment cancelled".into();
    }

    /// Type of a new moment: the last used one, else the first.
    fn new_moment_type(&mut self) -> Option<i64> {
        let last = self.last_moment_type.filter(|id| self.moment_types.iter().any(|t| t.id == *id));
        let id = last.or(self.moment_types.first().map(|t| t.id));
        if id.is_none() {
            self.status = "Add a moment type first (File > Moment Types...)".into();
        }
        id
    }

    /// New Moment window with typed times, starting at `t` of a video `len` seconds long (strip's context menu).
    fn moment_at(&mut self, t: f64, len: f64) {
        let Some(video_id) = self.player_video else { return };
        let Some(type_id) = self.new_moment_type() else { return };
        let end = (t + 10.0).min(len);
        self.moment_popup = Some(MomentPopup::edit(Moment { video_id, type_id, start: t, end, ..Default::default() }));
    }

    /// Moment items of the player's context menus: marking at the playing position, or with `at`
    /// (time under the pointer, video length) a new moment there.
    pub(super) fn moment_menu(&mut self, ui: &mut Ui, at: Option<(f64, f64)>) {
        if let Some((t, len)) = at {
            if ui.button("New moment here...").clicked() {
                self.moment_at(t, len);
                ui.close_menu();
            }
        } else {
            let marking = self.moment_draft.is_some();
            if ui.button("Start moment here (I)").clicked() {
                self.moment_in();
                ui.close_menu();
            }
            if ui.add_enabled(marking, egui::Button::new("End moment here (O)")).clicked() {
                self.moment_out();
                ui.close_menu();
            }
            if ui.add_enabled(marking, egui::Button::new("Cancel moment (Esc)")).clicked() {
                self.moment_cancel();
                ui.close_menu();
            }
        }
        ui.separator();
        if ui.button("Moment Types...").clicked() {
            self.moment_types_dlg = Some(MomentTypesDlg::default());
            ui.close_menu();
        }
    }

    /// In / Out buttons of the player (same as I / O).
    pub(super) fn moment_mark_buttons(&mut self, ui: &mut Ui) {
        let b = |text: &str| egui::Button::new(RichText::new(text).size(11.0)).frame(false).small();
        if ui.add_enabled(self.player_video.is_some(), b("In")).on_hover_text("Start a moment here (I)").clicked() {
            self.moment_in();
        }
        let out = ui.add_enabled(self.moment_draft.is_some(), b("Out"));
        if out.on_hover_text("End the moment here and choose its type (O)").clicked() {
            self.moment_out();
        }
    }

    /// `[` / `]`: previous / next moment of the video in the player.
    pub(super) fn jump_moment(&mut self, forward: bool) {
        let t = self.current_time();
        let m = if forward { timeline::next(&self.moments, t) } else { timeline::prev(&self.moments, t) };
        if let Some(start) = m.map(|m| m.start) {
            self.seek(start);
        }
    }

    /// Previous / next moment buttons of the player; returns the start to seek to.
    pub(super) fn moment_jump_buttons(&self, ui: &mut Ui) -> Option<f64> {
        let now = self.current_time();
        let mut to = None;
        for (text, tip, t) in [
            ("⏮", "Previous moment ([)", timeline::prev(&self.moments, now)),
            ("⏭", "Next moment (])", timeline::next(&self.moments, now)),
        ] {
            let b = egui::Button::new(RichText::new(text).size(11.0)).frame(false).small();
            if ui.add_enabled(t.is_some(), b).on_hover_text(tip).clicked() {
                to = t.map(|m| m.start);
            }
        }
        to
    }

    /// Icon of the moment playing at `t`, next to the time label.
    pub(super) fn current_moment_icon(&mut self, ui: &mut Ui, t: f64) {
        let Some(m) = timeline::at(&self.moments, t).cloned() else { return };
        let ty = self.moment_type_of(&m);
        let tex = self.type_icon(&ty);
        let text = if m.comment.is_empty() { ty.name.clone() } else { format!("{}: {}", ty.name, m.comment) };
        moment_icon(ui, &ty, tex.as_ref(), 14.0).on_hover_text(text);
    }

    /// Lanes of the player's moments under the position bar, the one at `now` brighter. Click = returns the
    /// moment's start to seek to, hover = details, right click = Edit / Delete.
    pub(super) fn moment_strip(&mut self, ui: &mut Ui, width: f32, len: f64, now: f64, acts: &mut Vec<Act>) -> Option<f64> {
        let height = LANES as f32 * (LANE_H + LANE_GAP) - LANE_GAP;
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Other, true, "Moments"));
        // Same horizontal extent as the position bar's track.
        let track = rect.shrink2(Vec2::new(8.0, 0.0));
        ui.painter().rect_filled(track, 2.0, STRIP_BG);
        // The player reports no length while it opens (or without a player): use the catalog's.
        let len = if len > 0.0 { len } else { self.moments_len };
        if len <= 0.0 {
            return None;
        }
        let x = |t: f64| track.left() + track.width() * (t / len).clamp(0.0, 1.0) as f32;
        let lanes = timeline::lanes(&self.moments, LANES);
        let bars: Vec<Rect> = self
            .moments
            .iter()
            .zip(&lanes)
            .map(|(m, lane)| {
                let top = track.top() + *lane as f32 * (LANE_H + LANE_GAP);
                Rect::from_min_max(Pos2::new(x(m.start), top), Pos2::new(x(m.end).max(x(m.start) + 2.0), top + LANE_H))
            })
            .collect();
        let current = timeline::at(&self.moments, now).map(|m| m.id);
        for (m, bar) in self.moments.clone().iter().zip(&bars) {
            let ty = self.moment_type_of(m);
            let c = Color32::from_rgb(ty.color[0], ty.color[1], ty.color[2]);
            // Solid line along the lane bottom (`bar` stays the hover / click area).
            let line = Rect::from_min_max(Pos2::new(bar.left(), bar.bottom() - LANE_LINE), bar.right_bottom());
            ui.painter().rect_filled(line, 1.0, if current == Some(m.id) { c } else { c.gamma_multiply(0.6) });
            // Square type icon standing on the line in the middle; none on a too short bar.
            if bar.width() >= LANE_ICON + 2.0 {
                let r = Rect::from_center_size(Pos2::new(bar.center().x, line.top() - LANE_ICON / 2.0), Vec2::splat(LANE_ICON));
                ui.painter().rect_filled(r, 2.0, ICON_BOX);
                let r = r.shrink(1.0);
                let tex = self.type_icon(&ty);
                paint_moment_icon(ui.painter(), r, &ty, tex.as_ref());
            }
        }
        if let Some((start, _)) = &self.moment_draft {
            let r = Rect::from_min_max(Pos2::new(x(*start), track.top()), Pos2::new(x(now).max(x(*start) + 2.0), track.bottom()));
            ui.painter().rect_filled(r, 0.0, Color32::from_white_alpha(40));
            ui.painter().line_segment([r.left_top(), r.left_bottom()], Stroke::new(2.0, LIME));
        }

        // Moment under the pointer: at that time, the bar nearest vertically.
        let hovered = resp.hover_pos().and_then(|pos| {
            (0..bars.len())
                .filter(|i| bars[*i].expand2(Vec2::new(2.0, 0.0)).x_range().contains(pos.x))
                .min_by(|a, b| (bars[*a].center().y - pos.y).abs().total_cmp(&(bars[*b].center().y - pos.y).abs()))
                .map(|i| self.moments[i].clone())
        });
        if resp.secondary_clicked() {
            self.strip_menu = hovered.as_ref().map(|m| m.id);
            let pos = resp.interact_pointer_pos().unwrap_or(track.center());
            self.strip_at = ((pos.x - track.left()) / track.width()).clamp(0.0, 1.0) as f64 * len;
        }
        // Right click on a moment = Edit / Delete, elsewhere = a new moment there.
        resp.context_menu(|ui| match self.strip_menu {
            Some(id) => self.moment_edit_menu(ui, id, acts),
            None => self.moment_menu(ui, Some((self.strip_at, len))),
        });
        let m = hovered?;
        let ty = self.moment_type_of(&m);
        let tex = self.type_icon(&ty);
        let resp = resp.on_hover_ui_at_pointer(|ui| moment_tip(ui, &ty, tex.as_ref(), &m));
        resp.clicked().then_some(m.start)
    }

    /// Plates of the moments playing at `t` in the top-left corner of the video `rect` (up to 3, by start);
    /// they fade in / out. Display only: hover-sensing, so clicks still reach the video.
    pub(super) fn moment_overlay(&mut self, ui: &mut Ui, rect: Rect, t: f64) {
        const MAX: usize = 3;
        let font = FontId::proportional(13.0);
        let mut y = rect.top() + 12.0;
        let mut shown = 0;
        for m in self.moments.clone() {
            let id = ui.id().with(("moment_plate", m.id));
            let a = ui.ctx().animate_bool_with_time(id, m.start <= t && t < m.end, 0.3);
            if a <= 0.0 || shown == MAX {
                continue;
            }
            shown += 1;
            let ty = self.moment_type_of(&m);
            let tex = self.type_icon(&ty);
            let mut text = ty.name.clone();
            if !m.comment.is_empty() {
                let cut: String = m.comment.chars().take(60).collect();
                let more = if cut.len() < m.comment.len() { "…" } else { "" };
                text = format!("{text}: {cut}{more}");
            }
            let mut p = ui.painter_at(rect);
            p.set_opacity(a);
            let galley = p.layout_no_wrap(text.clone(), font.clone(), Color32::WHITE);
            let plate = Rect::from_min_size(Pos2::new(rect.left() + 12.0, y), Vec2::new(galley.size().x + 40.0, 26.0));
            p.rect_filled(plate, 4.0, Color32::from_black_alpha(170));
            let c = Color32::from_rgb(ty.color[0], ty.color[1], ty.color[2]);
            p.rect_filled(Rect::from_min_size(plate.min, Vec2::new(4.0, plate.height())), 2.0, c);
            paint_moment_icon(&p, Rect::from_center_size(Pos2::new(plate.left() + 18.0, plate.center().y), Vec2::splat(18.0)), &ty, tex.as_ref());
            p.galley(Pos2::new(plate.left() + 30.0, plate.center().y - galley.size().y / 2.0), galley, Color32::WHITE);
            let resp = ui.interact(plate, id.with("hit"), Sense::hover());
            resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Label, true, &text));
            y += plate.height() + 4.0;
        }
    }

    /// Edit... / Delete of moment `id` (strip's context menu).
    fn moment_edit_menu(&mut self, ui: &mut Ui, id: i64, acts: &mut Vec<Act>) {
        if ui.button("Edit...").clicked() {
            if let Some(m) = self.moments.iter().find(|m| m.id == id) {
                self.moment_popup = Some(MomentPopup::edit(m.clone()));
            }
            ui.close_menu();
        }
        if ui.button("Delete").clicked() {
            acts.push(Act::DeleteMoment(id));
            ui.close_menu();
        }
    }

    /// New Moment / Edit Moment window: 1-9 or a click picks the type, Enter = OK, Esc = cancel.
    pub(super) fn ui_moment_popup(&mut self, ctx: &egui::Context, acts: &mut Vec<Act>) {
        if self.moment_popup.is_none() {
            return;
        }
        let types = self.moment_types.clone();
        let icons: Vec<Option<TextureHandle>> = types.iter().map(|t| self.type_icon(t)).collect();
        let Some(pp) = &mut self.moment_popup else { return };
        // Keys typed into the Moment Types dialog are not for this window.
        let keys = self.moment_types_dlg.is_none();
        let (mut ok, mut cancel, key) = ctx.input(|i| {
            let k = |key| keys && i.key_pressed(key);
            (k(Key::Enter), k(Key::Escape), TYPE_KEYS.iter().position(|key| k(*key)))
        });
        let mut edit_types = false;
        // Digits go to the comment while it is being typed.
        if let Some(t) = key.filter(|_| !ctx.wants_keyboard_input()).and_then(|n| types.get(n)) {
            pp.m.type_id = t.id;
        }
        let title = if pp.m.id == 0 { "New Moment" } else { "Edit Moment" };
        egui::Window::new(title)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                match &mut pp.times {
                    Some([start, end]) => {
                        ui.horizontal(|ui| {
                            ui.label("Start");
                            ui.add(egui::TextEdit::singleline(start).desired_width(70.0));
                            ui.label("End");
                            ui.add(egui::TextEdit::singleline(end).desired_width(70.0));
                        });
                    }
                    None => {
                        ui.label(RichText::new(format!("{} - {}", fmt_time(pp.m.start), fmt_time(pp.m.end))).color(TEXT_GRAY));
                    }
                }
                egui::ScrollArea::vertical().id_salt("moment_popup_types").max_height(240.0).show(ui, |ui| {
                    for (i, (t, tex)) in types.iter().zip(&icons).enumerate() {
                        ui.horizontal(|ui| {
                            let n = if i < 9 { format!("{}", i + 1) } else { String::new() };
                            ui.add_sized([12.0, 18.0], egui::Label::new(RichText::new(n).color(TEXT_GRAY).size(10.0)));
                            moment_icon(ui, t, tex.as_ref(), 18.0);
                            if ui.selectable_label(pp.m.type_id == t.id, &t.name).clicked() {
                                pp.m.type_id = t.id;
                            }
                        });
                    }
                });
                ui.add(egui::TextEdit::singleline(&mut pp.m.comment).hint_text("Comment").desired_width(260.0));
                if !pp.error.is_empty() {
                    ui.label(RichText::new(&pp.error).color(Color32::from_rgb(0xff, 0x70, 0x70)));
                }
                ui.horizontal(|ui| {
                    ok |= ui.button("OK").clicked();
                    cancel |= ui.button("Cancel").clicked();
                    edit_types = ui.button("Types...").on_hover_text("Add moment types, change their colours and icons").clicked();
                });
            });
        if edit_types {
            self.moment_types_dlg = Some(MomentTypesDlg::default());
        }
        let save = if ok && !cancel {
            match pp.moment() {
                Ok(m) => Some(m),
                Err(e) => {
                    pp.error = e.to_string();
                    return;
                }
            }
        } else {
            None
        };
        if save.is_none() && !cancel {
            return;
        }
        let Some(pp) = self.moment_popup.take() else { return };
        if pp.resume {
            if let Some(p) = &self.player {
                p.set_pause(false);
            }
        }
        if let Some(m) = save {
            acts.push(Act::SaveMoment(m, pp.image));
        }
    }

    /// Moment acts (keeps `apply_one` short).
    pub(super) fn apply_moment(&mut self, act: Act) -> Result<()> {
        match act {
            Act::SaveMoment(m, image) => {
                if m.id == 0 {
                    self.db().insert_moment(m.video_id, m.type_id, m.start, m.end, &m.comment, image.as_deref())?;
                } else {
                    self.db().update_moment(&m)?;
                    // A new start may have another nearest scene.
                    self.moment_previews.remove(&m.id);
                }
                self.last_moment_type = Some(m.type_id);
                self.status = format!("Saved moment {} - {}", fmt_time(m.start), fmt_time(m.end));
            }
            Act::DeleteMoment(id) => {
                self.db().delete_moment(id)?;
                self.moment_previews.remove(&id);
                if self.moment_sel == Some(id) {
                    self.moment_sel = None;
                }
                self.status = "Moment deleted".into();
            }
            _ => unreachable!("not a moment act"),
        }
        self.reload_moments();
        self.reload_video_meta();
        // Moments column / filter of the catalog; also marks the Moments tab for re-reading.
        self.refresh_videos();
        Ok(())
    }

    /// Moments tab: every moment of the catalog, searchable. Double click / Enter = select its video and
    /// play it from the moment's start.
    pub(super) fn ui_moments_tab(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let list = &mut self.moment_list;
        let search = ui.add(egui::TextEdit::singleline(&mut list.query.text).hint_text("Search comment, video or type").desired_width(f32::INFINITY));
        list.dirty |= search.changed();
        let types = self.moment_types.clone();
        let icons: Vec<Option<TextureHandle>> = types.iter().map(|t| self.type_icon(t)).collect();
        let list = &mut self.moment_list;
        ui.horizontal_wrapped(|ui| {
            for (t, tex) in types.iter().zip(&icons) {
                let on = list.query.type_ids.contains(&t.id);
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    moment_icon(ui, t, tex.as_ref(), 14.0);
                    if ui.selectable_label(on, &t.name).on_hover_text("Show moments of this type (several = any of them)").clicked() {
                        if on {
                            list.query.type_ids.retain(|id| *id != t.id);
                        } else {
                            list.query.type_ids.push(t.id);
                        }
                        list.dirty = true;
                    }
                });
            }
        });
        ui.horizontal(|ui| {
            ui.label("Sort");
            let name = MOMENT_SORTS.iter().find(|s| s.0 == list.query.sort).map_or("", |s| s.1);
            egui::ComboBox::from_id_salt("moment_sort").selected_text(name).show_ui(ui, |ui| {
                for (s, n) in MOMENT_SORTS {
                    list.dirty |= ui.selectable_value(&mut list.query.sort, s, n).changed();
                }
            });
            list.dirty |= ui.checkbox(&mut list.query.desc, "Descending").changed();
        });
        if self.moment_list.dirty {
            self.moment_list.dirty = false;
            let r = self.db().search_moments(&self.moment_list.query);
            self.moment_list.rows = self.ok(r).unwrap_or_default();
        }
        ui.label(RichText::new(format!("{} moments", self.moment_list.rows.len())).color(TEXT_GRAY));

        let rows = self.moment_list.rows.clone();
        let mut open = None;
        egui::ScrollArea::vertical().id_salt("moment_list").auto_shrink([false; 2]).show(ui, |ui| {
            for row in &rows {
                let m = &row.moment;
                let ty = self.moment_type_of(m);
                let tex = self.type_icon(&ty);
                let db = self.db.as_ref().expect("catalog open");
                let preview = cached_tex(&mut self.moment_previews, &self.ctx, m.id, "moment", || db.moment_preview(m.id).ok().flatten());
                let sel = self.moment_list.sel == Some(m.id);
                let frame = egui::Frame::none().fill(if sel { SELECT } else { Color32::TRANSPARENT }).inner_margin(2.0);
                let inner = frame.show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(PREVIEW, Sense::hover());
                        match &preview {
                            Some(t) => {
                                let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                                ui.painter().image(t.id(), r, uv, Color32::WHITE);
                            }
                            None => {
                                ui.painter().rect_filled(r, 0.0, Color32::from_gray(0x1c));
                            }
                        }
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| {
                                moment_icon(ui, &ty, tex.as_ref(), 14.0);
                                ui.label(RichText::new(&ty.name).strong());
                                ui.label(RichText::new(format!("{} - {}", fmt_time(m.start), fmt_time(m.end))).color(TEXT_GRAY));
                            });
                            ui.label(&row.video_title);
                            if !m.comment.is_empty() {
                                ui.label(RichText::new(&m.comment).color(TEXT_GRAY).size(11.0));
                            }
                        });
                    });
                });
                let resp = ui.interact(inner.response.rect, ui.id().with(("moment_row", m.id)), Sense::click());
                let label = format!("{} {}", fmt_time(m.start), row.video_title);
                resp.widget_info(|| egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, sel, &label));
                let resp = resp.on_hover_text(&row.video_path);
                if resp.clicked() {
                    self.moment_list.sel = Some(m.id);
                }
                if resp.double_clicked() {
                    open = Some(m.clone());
                }
            }
        });
        let typing = search.has_focus() || search.lost_focus() || ui.ctx().wants_keyboard_input();
        let enter = !typing && self.moment_popup.is_none() && ui.input(|i| i.key_pressed(Key::Enter));
        if enter {
            open = self.moment_list.sel.and_then(|id| rows.iter().find(|r| r.moment.id == id)).map(|r| r.moment.clone());
        }
        if let Some(m) = open {
            self.moment_list.sel = Some(m.id);
            acts.push(Act::Select(m.video_id));
            acts.push(Act::Play(m.video_id, m.start));
        }
    }

    /// Moments pane: moments of the selected video; click = play it from the moment's start.
    pub(super) fn ui_moments_side(&mut self, ui: &mut Ui, acts: &mut Vec<Act>) {
        let Some(video) = self.selected else {
            ui.label(RichText::new("Select a video in the catalog").color(TEXT_GRAY));
            return;
        };
        let sel = self.moment_sel.and_then(|id| self.video_moments.iter().find(|m| m.id == id)).cloned();
        let mut edit = None;
        // Fixed-height row (see ui_cast).
        ui.allocate_ui_with_layout(Vec2::new(ui.available_width(), 26.0), egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.add_enabled(sel.is_some(), egui::Button::new("Delete")).on_hover_text("Delete the selected moment").clicked() {
                acts.extend(sel.as_ref().map(|m| Act::DeleteMoment(m.id)));
            }
            if ui.add_enabled(sel.is_some(), egui::Button::new("Edit")).on_hover_text("Edit the selected moment").clicked() {
                edit = sel.clone();
            }
        });
        if self.video_moments.is_empty() {
            ui.label(RichText::new("No moments. While the video plays, press I where a moment starts and O where it ends.").color(TEXT_GRAY));
        }
        let ms = self.video_moments.clone();
        egui::ScrollArea::vertical().id_salt("video_moments").auto_shrink([false; 2]).show(ui, |ui| {
            for m in &ms {
                let ty = self.moment_type_of(m);
                let tex = self.type_icon(&ty);
                ui.horizontal(|ui| {
                    moment_icon(ui, &ty, tex.as_ref(), 18.0);
                    let tip = format!("{} - {} ({})", fmt_time(m.start), fmt_time(m.end), fmt_time(m.end - m.start));
                    let r = ui.selectable_label(self.moment_sel == Some(m.id), format!("{}  {}", fmt_time(m.start), ty.name));
                    let r = r.on_hover_text(tip);
                    if r.clicked() {
                        self.moment_sel = Some(m.id);
                        acts.push(Act::Play(video, m.start));
                    }
                    r.context_menu(|ui| {
                        if ui.button("Edit...").clicked() {
                            edit = Some(m.clone());
                            ui.close_menu();
                        }
                        if ui.button("Delete").clicked() {
                            acts.push(Act::DeleteMoment(m.id));
                            ui.close_menu();
                        }
                    });
                });
                if !m.comment.is_empty() {
                    ui.horizontal(|ui| {
                        ui.add_space(22.0);
                        ui.label(RichText::new(&m.comment).color(TEXT_GRAY).size(11.0));
                    });
                }
            }
        });
        if let Some(m) = edit {
            self.moment_popup = Some(MomentPopup::edit(m));
        }
    }
}
