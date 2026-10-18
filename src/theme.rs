//! Look of the original Fast Video Cataloger (WPF + AvalonDock "Fvc" theme).
//! Colours come from the original `fvcdictionary.baml` / `mainwindow.baml` resources.

use eframe::egui::{
    self, epaint::TextShape, Align2, Color32, FontFamily, FontId, Pos2, Rect, Response, RichText, Rounding, Sense,
    Stroke, TextureHandle, Ui, Vec2, WidgetInfo, WidgetType,
};

pub const WINDOW: Color32 = Color32::from_rgb(0x53, 0x53, 0x53); // title bar, menu, status bar
pub const PANEL: Color32 = Color32::from_rgb(0x46, 0x46, 0x46); // fvc_Inner_Panel_Gray
pub const DARK: Color32 = Color32::from_rgb(0x2c, 0x2c, 0x2c);
pub const ROW_A: Color32 = Color32::from_rgb(0x3c, 0x3c, 0x3c);
pub const ROW_B: Color32 = Color32::from_rgb(0x2c, 0x2c, 0x2c);
pub const HEADER: Color32 = Color32::from_rgb(0x90, 0x8e, 0x8e); // fvc_ListHeader_Gray
pub const SELECT: Color32 = Color32::from_rgb(0x79, 0x8d, 0xa4); // fvc_Highlight_Gray
pub const MOUSE_OVER: Color32 = Color32::from_rgb(0x97, 0x97, 0x97);
pub const LIME: Color32 = Color32::from_rgb(0xb1, 0xff, 0x02);
pub const TEXT: Color32 = Color32::from_rgb(0xf4, 0xf4, 0xf4);
pub const TEXT_GRAY: Color32 = Color32::from_rgb(0xa0, 0xa0, 0xa0);
pub const PANE_TITLE: Color32 = Color32::from_rgb(0x3a, 0x3a, 0x3a);
pub const TAB_STRIP: Color32 = Color32::from_rgb(0x2f, 0x2f, 0x2f);
pub const SECTION: Color32 = Color32::from_rgb(0x6a, 0x6a, 0x6a);
pub const PLAYER_BG: Color32 = Color32::from_rgb(0x31, 0x31, 0x32);
pub const LABEL_BG: Color32 = Color32::from_rgba_premultiplied(0xa0, 0xa0, 0xa0, 0xa0); // #a0ffffff
pub const LABEL_TEXT: Color32 = Color32::from_rgb(0x62, 0x62, 0x62);
pub const PURPLE: Color32 = Color32::from_rgb(0x5a, 0x0e, 0x6e);
pub const GREEN: Color32 = Color32::from_rgb(0x48, 0xc0, 0x1c);

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

/// Arial (regular, bold) font files of this platform; Liberation Sans is Arial's metric-compatible stand-in on Linux.
fn arial_paths() -> (Vec<std::path::PathBuf>, Vec<std::path::PathBuf>) {
    use std::path::PathBuf;
    let mut regular = Vec::new();
    let mut bold = Vec::new();
    if let Some(w) = std::env::var_os("WINDIR") {
        let d = PathBuf::from(w).join("Fonts");
        regular.push(d.join("arial.ttf"));
        bold.push(d.join("arialbd.ttf"));
    }
    for d in ["/System/Library/Fonts/Supplemental", "/Library/Fonts"] {
        regular.push(PathBuf::from(d).join("Arial.ttf"));
        bold.push(PathBuf::from(d).join("Arial Bold.ttf"));
    }
    let ms = PathBuf::from("/usr/share/fonts/truetype/msttcorefonts");
    regular.extend([ms.join("Arial.ttf"), ms.join("arial.ttf")]);
    bold.extend([ms.join("Arial_Bold.ttf"), ms.join("arialbd.ttf")]);
    for d in ["/usr/share/fonts/truetype/liberation", "/usr/share/fonts/liberation-sans", "/usr/share/fonts/TTF"] {
        regular.push(PathBuf::from(d).join("LiberationSans-Regular.ttf"));
        bold.push(PathBuf::from(d).join("LiberationSans-Bold.ttf"));
    }
    (regular, bold)
}

/// Arial like the original (falls back to egui's default font when not installed).
fn install_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let (regular, bold) = arial_paths();
    let load = |paths: &[std::path::PathBuf]| paths.iter().find_map(|p| std::fs::read(p).ok());
    let mut bold_family = fonts.families[&FontFamily::Proportional].clone();
    if let Some(b) = load(&regular) {
        fonts.font_data.insert("arial".into(), egui::FontData::from_owned(b));
        fonts.families.get_mut(&FontFamily::Proportional).unwrap().insert(0, "arial".into());
        bold_family.insert(0, "arial".into());
    }
    if let Some(b) = load(&bold) {
        fonts.font_data.insert("arialbd".into(), egui::FontData::from_owned(b));
        bold_family.insert(0, "arialbd".into());
    }
    fonts.families.insert(FontFamily::Name("bold".into()), bold_family);
    ctx.set_fonts(fonts);
}

pub fn apply(ctx: &egui::Context) {
    install_fonts(ctx);
    ctx.set_theme(egui::Theme::Dark);
    let mut v = egui::Visuals::dark();
    v.override_text_color = Some(TEXT);
    v.panel_fill = PANEL;
    v.window_fill = PANEL;
    v.window_stroke = Stroke::new(1.0, Color32::from_gray(0x2a));
    v.window_rounding = Rounding::same(2.0);
    v.menu_rounding = Rounding::same(0.0);
    v.extreme_bg_color = DARK;
    v.faint_bg_color = ROW_A;
    v.hyperlink_color = Color32::from_rgb(0x98, 0xdd, 0xfb);
    v.selection.bg_fill = SELECT;
    v.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    let r = Rounding::same(2.0);
    v.widgets.noninteractive.bg_fill = PANEL;
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, Color32::from_gray(0x35));
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.inactive.bg_fill = Color32::from_gray(0x3a);
    v.widgets.inactive.weak_bg_fill = Color32::from_gray(0x3a);
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, Color32::from_gray(0x2a));
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.inactive.rounding = r;
    v.widgets.hovered.bg_fill = Color32::from_gray(0x5a);
    v.widgets.hovered.weak_bg_fill = Color32::from_gray(0x5a);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, MOUSE_OVER);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, Color32::WHITE);
    v.widgets.hovered.rounding = r;
    v.widgets.active.bg_fill = SELECT;
    v.widgets.active.weak_bg_fill = SELECT;
    v.widgets.active.bg_stroke = Stroke::new(1.0, Color32::WHITE);
    v.widgets.active.rounding = r;
    v.widgets.open.weak_bg_fill = Color32::from_gray(0x5a);
    v.widgets.open.rounding = r;
    ctx.set_visuals(v);
    ctx.style_mut(|s| {
        s.spacing.item_spacing = Vec2::new(6.0, 4.0);
        s.spacing.button_padding = Vec2::new(8.0, 3.0);
        s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(13.0));
        s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(13.0));
        s.text_styles.insert(egui::TextStyle::Small, FontId::proportional(11.0));
        s.text_styles.insert(egui::TextStyle::Heading, bold(16.0));
    });
}

/// AvalonDock pane title bar ("Video Catalog", "Video Player", ...).
pub fn pane_title(ui: &mut Ui, title: &str) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 22.0), Sense::hover());
    ui.painter().rect_filled(rect, 0.0, PANE_TITLE);
    ui.painter().text(rect.left_center() + Vec2::new(6.0, 0.0), Align2::LEFT_CENTER, title, FontId::proportional(13.0), TEXT);
}

/// Bottom tab strip of an AvalonDock anchorable pane group. Returns true when the selection changed.
pub fn bottom_tabs<T: PartialEq + Copy>(ui: &mut Ui, current: &mut T, tabs: &[(T, &str)]) -> bool {
    let (strip, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 24.0), Sense::hover());
    ui.painter().rect_filled(strip, 0.0, TAB_STRIP);
    let mut x = strip.left();
    let mut changed = false;
    for (t, name) in tabs {
        let g = ui.painter().layout_no_wrap(name.to_string(), FontId::proportional(13.0), TEXT);
        let r = Rect::from_min_size(Pos2::new(x, strip.top()), Vec2::new(g.size().x + 22.0, strip.height()));
        let resp = ui.interact(r, ui.id().with(("tab", *name)), Sense::click());
        let active = *current == *t;
        resp.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, active, name));
        if active {
            ui.painter().rect_filled(r, 0.0, PANEL);
        } else if resp.hovered() {
            ui.painter().rect_filled(r, 0.0, Color32::from_gray(0x3c));
        }
        let color = if active { Color32::WHITE } else { TEXT_GRAY };
        ui.painter().galley(r.center() - g.size() / 2.0, g, color);
        if resp.clicked() && !active {
            *current = *t;
            changed = true;
        }
        x = r.right();
    }
    changed
}

/// Auto-hidden AvalonDock side tabs (vertical text on the right edge). Click toggles the flyout.
pub fn side_tabs<T: PartialEq + Copy>(ui: &mut Ui, current: &mut Option<T>, tabs: &[(T, &str)]) {
    let mut y = ui.max_rect().top() + 4.0;
    let x = ui.max_rect().left();
    let w = ui.max_rect().width();
    for (t, name) in tabs {
        let g = ui.painter().layout_no_wrap(name.to_string(), FontId::proportional(13.0), TEXT);
        let r = Rect::from_min_size(Pos2::new(x, y), Vec2::new(w, g.size().x + 18.0));
        let resp = ui.interact(r, ui.id().with(("side", *name)), Sense::click());
        let active = *current == Some(*t);
        resp.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, active, name));
        let fill = if active {
            PANEL
        } else if resp.hovered() {
            Color32::from_gray(0x60)
        } else {
            Color32::from_gray(0x3c)
        };
        ui.painter().rect_filled(r.shrink2(Vec2::new(2.0, 1.0)), 0.0, fill);
        let pos = Pos2::new(r.center().x + g.size().y / 2.0, r.top() + 9.0);
        let color = if active { Color32::WHITE } else { TEXT_GRAY };
        ui.painter().add(TextShape::new(pos, g, color).with_angle(std::f32::consts::FRAC_PI_2));
        if resp.clicked() {
            *current = if active { None } else { Some(*t) };
        }
        y = r.bottom() + 2.0;
    }
}

/// Expander header with the round ⊖ / ⊕ glyph ("1. Drag and Drop files here").
pub fn section<R>(ui: &mut Ui, id: &str, title: &str, default_open: bool, body: impl FnOnce(&mut Ui) -> R) -> Option<R> {
    let id = ui.id().with(id);
    let mut open = ui.data_mut(|d| *d.get_persisted_mut_or(id, default_open));
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 20.0), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(WidgetType::CollapsingHeader, true, title));
    let p = ui.painter();
    p.rect_filled(rect, 0.0, if resp.hovered() { Color32::from_gray(0x78) } else { SECTION });
    p.rect_stroke(rect, 0.0, Stroke::new(1.0, Color32::from_gray(0x38)));
    let c = Pos2::new(rect.left() + 11.0, rect.center().y);
    p.circle_filled(c, 6.0, Color32::from_gray(0xe8));
    p.line_segment([c - Vec2::new(3.5, 0.0), c + Vec2::new(3.5, 0.0)], Stroke::new(1.6, Color32::from_gray(0x30)));
    if !open {
        p.line_segment([c - Vec2::new(0.0, 3.5), c + Vec2::new(0.0, 3.5)], Stroke::new(1.6, Color32::from_gray(0x30)));
    }
    p.text(Pos2::new(rect.left() + 22.0, rect.center().y), Align2::LEFT_CENTER, title, FontId::proportional(13.0), TEXT);
    if resp.clicked() {
        open = !open;
        ui.data_mut(|d| d.insert_persisted(id, open));
    }
    if open {
        let r = egui::Frame::none().inner_margin(egui::Margin::symmetric(4.0, 4.0)).show(ui, body).inner;
        Some(r)
    } else {
        None
    }
}

/// Header row cell of a WPF GridView. Returns true when clicked.
pub fn header_cell(ui: &mut Ui, rect: Rect, text: &str, sort: Option<bool>) -> bool {
    let resp = ui.interact(rect, ui.id().with(("hdr", text)), Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, text));
    let p = ui.painter();
    p.rect_filled(rect, 0.0, if resp.hovered() { Color32::from_gray(0xa0) } else { HEADER });
    p.line_segment([rect.right_top(), rect.right_bottom()], Stroke::new(1.0, Color32::from_gray(0x6a)));
    let label = match sort {
        Some(true) => format!("{text} ▼"),
        Some(false) => format!("{text} ▲"),
        None => text.to_string(),
    };
    p.text(rect.left_center() + Vec2::new(4.0, 0.0), Align2::LEFT_CENTER, label, FontId::proportional(13.0), Color32::WHITE);
    resp.clicked()
}

/// Portrait placeholder drawn on actor tiles without a photo.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Silhouette {
    Neutral,
    Man,
    Woman,
}

/// Head-and-shoulders figure filling `r` (bottom edge = shoulders).
fn paint_silhouette(p: &egui::Painter, r: Rect, kind: Silhouette) {
    let (body, hair) = match kind {
        Silhouette::Neutral => (Color32::from_gray(0x80), Color32::from_gray(0x68)),
        Silhouette::Man => (Color32::from_rgb(0x74, 0x8c, 0xb0), Color32::from_rgb(0x4a, 0x5a, 0x74)),
        Silhouette::Woman => (Color32::from_rgb(0xb8, 0x84, 0xa4), Color32::from_rgb(0x6e, 0x48, 0x5c)),
    };
    let s = r.width().min(r.height() * 0.9);
    let cx = r.center().x;
    let head_r = s * 0.2;
    let head = Pos2::new(cx, r.bottom() - s * 0.62);
    let shoulders_w = if kind == Silhouette::Woman { s * 0.62 } else { s * 0.74 };
    let shoulders = Rect::from_min_max(Pos2::new(cx - shoulders_w / 2.0, r.bottom() - s * 0.36), Pos2::new(cx + shoulders_w / 2.0, r.bottom()));
    if kind == Silhouette::Woman {
        // Long hair behind the head down to the shoulders.
        p.circle_filled(head - Vec2::new(0.0, head_r * 0.1), head_r * 1.3, hair);
        let fall = Rect::from_min_max(Pos2::new(cx - head_r * 1.3, head.y), Pos2::new(cx + head_r * 1.3, shoulders.top() + s * 0.1));
        p.rect_filled(fall, Rounding { nw: 0.0, ne: 0.0, sw: head_r * 0.6, se: head_r * 0.6 }, hair);
    }
    let round = shoulders.width() * 0.45;
    p.rect_filled(shoulders, Rounding { nw: round, ne: round, sw: 0.0, se: 0.0 }, body);
    p.circle_filled(head, head_r, body);
    match kind {
        Silhouette::Man => {
            // Short hair cap and a shirt collar.
            p.add(egui::Shape::convex_polygon(
                vec![
                    head + Vec2::new(-head_r, -head_r * 0.05),
                    head + Vec2::new(-head_r * 0.7, -head_r * 0.8),
                    head + Vec2::new(0.0, -head_r * 1.08),
                    head + Vec2::new(head_r * 0.7, -head_r * 0.8),
                    head + Vec2::new(head_r, -head_r * 0.05),
                    head + Vec2::new(0.0, -head_r * 0.55),
                ],
                hair,
                Stroke::NONE,
            ));
            let t = shoulders.top();
            p.add(egui::Shape::convex_polygon(
                vec![Pos2::new(cx - s * 0.08, t), Pos2::new(cx + s * 0.08, t), Pos2::new(cx, t + s * 0.14)],
                Color32::from_gray(0xe8),
                Stroke::NONE,
            ));
        }
        Silhouette::Woman => {
            // Fringe over the forehead.
            p.circle_filled(head - Vec2::new(0.0, head_r * 0.55), head_r * 0.75, hair);
            p.circle_filled(head + Vec2::new(0.0, head_r * 0.18), head_r * 0.78, body);
        }
        Silhouette::Neutral => {}
    }
}

/// Small speech balloon (e.g. number of videos of an actor) whose tail points down-left at `anchor`.
fn paint_balloon(p: &egui::Painter, anchor: Pos2, text: &str) {
    let g = p.layout_no_wrap(text.to_string(), bold(11.0), Color32::BLACK);
    let size = g.size() + Vec2::new(10.0, 4.0);
    let r = Rect::from_min_size(Pos2::new(anchor.x - size.x + 4.0, anchor.y - size.y - 5.0), size);
    p.add(egui::Shape::convex_polygon(
        vec![Pos2::new(r.left() + 4.0, r.bottom() - 1.0), Pos2::new(r.left() + 11.0, r.bottom() - 1.0), Pos2::new(r.left() + 2.0, anchor.y)],
        LIME,
        Stroke::NONE,
    ));
    p.rect_filled(r, size.y / 2.0, LIME);
    p.rect_stroke(r, size.y / 2.0, Stroke::new(1.0, Color32::from_gray(0x20)));
    p.galley(r.center() - g.size() / 2.0, g, Color32::BLACK);
}

/// Rounded thumbnail tile used for scenes, actors and cast (`round_border` + `text_background`).
/// `placeholder` is drawn when there is no `tex`; `badge` is a balloon above the right end of the name bar.
#[allow(clippy::too_many_arguments)]
pub fn tile(
    ui: &mut Ui,
    size: Vec2,
    tex: Option<&TextureHandle>,
    lines: &[String],
    tags: Option<&str>,
    selected: bool,
    placeholder: Option<Silhouette>,
    badge: Option<&str>,
) -> Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| WidgetInfo::selected(WidgetType::Button, true, selected, lines.join(" ")));
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let p = ui.painter_at(rect.expand(2.0));
    let border = if selected {
        LIME
    } else if resp.hovered() {
        MOUSE_OVER
    } else {
        Color32::from_gray(0xc8)
    };
    p.rect_filled(rect, 6.0, if selected { Color32::from_rgba_unmultiplied(0xb1, 0xff, 0x02, 0x50) } else { PANEL });
    let inner = rect.shrink(3.0);
    match tex {
        Some(t) => {
            let [w, h] = t.size();
            let scale = (inner.width() / w as f32).min(inner.height() / h as f32);
            let r = Rect::from_center_size(inner.center(), Vec2::new(w as f32 * scale, h as f32 * scale));
            egui::Image::new(t).rounding(4.0).paint_at(ui, r);
        }
        None => {
            p.rect_filled(inner, 4.0, Color32::from_gray(0x30));
        }
    }
    p.rect_stroke(rect, 6.0, Stroke::new(2.0, border));
    let lh = 15.0;
    let bar = Rect::from_min_max(
        Pos2::new(inner.left() + 2.0, inner.bottom() - 8.0 - lh * lines.len() as f32),
        Pos2::new(inner.right() - 2.0, inner.bottom() - 8.0),
    );
    if let (None, Some(kind)) = (tex, placeholder) {
        let art = Rect::from_min_max(inner.min + Vec2::new(4.0, 6.0), Pos2::new(inner.right() - 4.0, bar.top()));
        paint_silhouette(&p, art, kind);
    }
    if !lines.is_empty() {
        p.rect_filled(bar, 0.0, LABEL_BG);
        for (i, l) in lines.iter().enumerate() {
            let c = Pos2::new(bar.center().x, bar.top() + lh * (i as f32 + 0.5));
            p.text(c, Align2::CENTER_CENTER, l, bold(12.0), LABEL_TEXT);
        }
    }
    if let Some(b) = badge {
        paint_balloon(&p, Pos2::new(bar.right() - 4.0, bar.top() + 1.0), b);
    }
    if let Some(t) = tags.filter(|t| !t.is_empty()) {
        let g = p.layout_no_wrap(t.to_string(), FontId::proportional(11.0), LABEL_TEXT);
        let r = Rect::from_min_size(inner.min + Vec2::splat(3.0), g.size() + Vec2::new(8.0, 2.0));
        p.rect_filled(r, 2.0, LABEL_BG);
        p.galley(r.min + Vec2::new(4.0, 1.0), g, LABEL_TEXT);
    }
    resp
}

/// Dropdown with a type-to-filter box on top: typing narrows the list, Enter picks the first match.
/// `fallback` is shown while `value` is not one of `items`. The response is marked changed on a new pick.
pub fn search_combo<T: PartialEq + Copy>(ui: &mut Ui, id: &str, width: f32, value: &mut T, items: &[(T, &str)], fallback: &str) -> Response {
    let before = *value;
    let cur = items.iter().find(|(v, _)| *v == *value).map(|(_, n)| *n).unwrap_or(fallback);
    let key = egui::Id::new(("search_combo", id));
    let open = egui::ComboBox::from_id_salt(id).width(width).selected_text(cur).show_ui(ui, |ui| {
        let mut query: String = ui.data(|d| d.get_temp(key)).unwrap_or_default();
        let edit = ui.add(egui::TextEdit::singleline(&mut query).hint_text("Search").desired_width(width));
        edit.request_focus();
        let q = query.to_lowercase();
        ui.data_mut(|d| d.insert_temp(key, query));
        let shown: Vec<(T, &str)> = items.iter().copied().filter(|(_, n)| n.to_lowercase().contains(&q)).collect();
        let mut picked = false;
        if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            if let Some(&(v, _)) = shown.first() {
                *value = v;
                picked = true;
            }
        }
        if shown.is_empty() {
            ui.weak("No matches");
        }
        for &(v, n) in &shown {
            picked |= ui.selectable_value(value, v, n).clicked();
        }
        if picked {
            ui.memory_mut(|m| m.close_popup());
        }
    });
    if open.inner.is_none() {
        ui.data_mut(|d| d.remove::<String>(key));
    }
    let mut resp = open.response;
    if *value != before {
        resp.mark_changed();
    }
    resp
}

/// Big dark text button of the original dialogs ("OK", "Cancel", "Use Filter").
pub fn button(ui: &mut Ui, text: &str) -> Response {
    ui.add(egui::Button::new(RichText::new(text).size(14.0)).min_size(Vec2::new(90.0, 26.0)))
}

/// Flat rectangular progress bar of the given height (egui's `ProgressBar` is always rounded).
pub fn progress_bar(ui: &mut Ui, progress: f32, height: f32, fill: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), height), Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, Rounding::ZERO, DARK);
    let filled = Rect::from_min_size(rect.min, Vec2::new(rect.width() * progress.clamp(0.0, 1.0), rect.height()));
    painter.rect_filled(filled, Rounding::ZERO, fill);
}

/// "FastVideoCataloger" word mark (purple / green / purple).
pub fn logo(ui: &mut Ui, size: f32) {
    let mut job = egui::text::LayoutJob::default();
    for (t, c) in [("Fast", PURPLE), ("Video", GREEN), ("Cataloger", PURPLE)] {
        job.append(t, 0.0, egui::TextFormat { font_id: bold(size), color: c, italics: true, ..Default::default() });
    }
    ui.label(job);
}
