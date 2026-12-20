//! The phone layout: what the main window draws on Android (and on the
//! desktop with `DOWNLOAD_CRAFT_PHONE=1`, to check it in a narrow window).
//!
//! Made for a thumb and a narrow screen, not a mouse:
//! - a top bar with the name, a live summary ("2 downloading · 4.1 MB/s"),
//!   Search (opens into a box) and Settings;
//! - filter chips in one row that scrolls sideways: All, Active, Done, then
//!   Paused / Failed and the file types only when they have something;
//! - the downloads as cards, newest first: a coloured tile with the file's
//!   type, the name, a progress bar and "62% · 4.1 MB/s · 38 s left", and
//!   one round button for the obvious action (pause, resume, retry);
//! - tapping a card opens its sheet (details and every action);
//! - "Add link" floats at the bottom right and opens the add sheet.
//!
//! Sheets slide up from the bottom over a dimmed list; Back or a tap on the
//! dim area closes them. Everything reuses the desktop's own code paths
//! (`commit_add`, `do_row_act`), so downloads behave exactly as there.

use super::*;
use egui::{pos2, vec2, Align2, Color32, CornerRadius, FontId, Rect, Sense, Stroke, StrokeKind};

/// The phone layout is on: always on Android; on the desktop only for
/// checks (`DOWNLOAD_CRAFT_PHONE=1`).
pub(crate) fn phone_mode() -> bool {
    if cfg!(target_os = "android") {
        return true;
    }
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("DOWNLOAD_CRAFT_PHONE").is_some_and(|v| v != "0"))
}

#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum PhoneFilter {
    #[default]
    All,
    Active,
    Done,
    Paused,
    Failed,
    Kind(&'static str),
}

#[derive(Default)]
pub(crate) struct Phone {
    filter: PhoneFilter,
    searching: bool,
    search: String,
    /// The add sheet is up.
    adding: bool,
    add_link: String,
    add_name: String,
    add_error: String,
    /// The download whose sheet is up.
    open: Option<u64>,
    /// Asked "Delete the file too?" for this download.
    confirm_delete: Option<u64>,
    /// When the open sheet appeared (its slide-in).
    sheet_since: f64,
    /// Put the cursor in the add sheet's link box once it is drawn.
    focus_link: bool,
}

/// Sizes (points). One place, so the layout stays consistent.
const PAD: f32 = 16.0;
const TOP_H: f32 = 64.0;
const CHIP_H: f32 = 36.0;
const CARD_R: u8 = 16;
const TILE: f32 = 44.0;
const ACT: f32 = 44.0;

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "Image" => "Pictures",
        "Music" => "Music",
        "Video" => "Videos",
        "Document" => "Documents",
        "Compressed" => "Archives",
        "Apps" => "Apps",
        _ => "Other",
    }
}

/// The tile colour of a file type: one hue each, the same in every theme.
fn kind_color(kind: &str) -> Color32 {
    match kind {
        "Video" => Color32::from_rgb(0xE2, 0x4B, 0x4A),
        "Music" => Color32::from_rgb(0xD4, 0x53, 0x7E),
        "Image" => Color32::from_rgb(0x1D, 0x9E, 0x75),
        "Document" => Color32::from_rgb(0x37, 0x8A, 0xDD),
        "Compressed" => Color32::from_rgb(0xBA, 0x75, 0x17),
        "Apps" => Color32::from_rgb(0x7F, 0x77, 0xDD),
        _ => Color32::from_rgb(0x87, 0x87, 0x87),
    }
}

/// The file's extension for its tile ("MP4"), at most 4 letters.
fn ext_of(name: &str) -> String {
    match name.rsplit_once('.') {
        Some((_, e)) if !e.is_empty() && e.len() <= 5 && e.chars().all(|c| c.is_ascii_alphanumeric()) => {
            e.to_ascii_uppercase().chars().take(4).collect()
        }
        _ => "FILE".to_string(),
    }
}

fn matches(f: PhoneFilter, d: &DownloadItem) -> bool {
    match f {
        PhoneFilter::All => true,
        PhoneFilter::Active => matches!(d.status, Status::Downloading | Status::Queued),
        PhoneFilter::Done => matches!(d.status, Status::Completed),
        PhoneFilter::Paused => matches!(d.status, Status::Paused),
        PhoneFilter::Failed => matches!(d.status, Status::Failed(_)),
        PhoneFilter::Kind(k) => d.category() == k,
    }
}

fn with_alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// One line of text cut with "…" to `width`.
fn line(ui: &egui::Ui, text: &str, size: f32, color: Color32, width: f32) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), FontId::proportional(size), color);
    job.wrap = egui::text::TextWrapping { max_width: width.max(10.0), max_rows: 1, break_anywhere: true, overflow_character: Some('…') };
    ui.painter().layout_job(job)
}

/// Text that wraps to at most `rows` lines.
fn wrapped(ui: &egui::Ui, text: &str, size: f32, color: Color32, width: f32, rows: usize) -> std::sync::Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple(text.to_string(), FontId::proportional(size), color, width.max(10.0));
    job.wrap.max_rows = rows;
    job.wrap.break_anywhere = true;
    job.wrap.overflow_character = Some('…');
    ui.painter().layout_job(job)
}

#[derive(Clone, Copy)]
enum Glyph {
    Plus,
    Search,
    Settings,
    Close,
    Pause,
    Play,
    Retry,
    Check,
    Trash,
    Folder,
    Link,
}

/// Small line icons drawn to the 24-unit grid of `dm_icon`.
fn glyph(p: &egui::Painter, r: Rect, g: Glyph, c: Color32) {
    let s = r.width().min(r.height()) / 24.0;
    let o = r.center() - vec2(12.0 * s, 12.0 * s);
    let m = |x: f32, y: f32| pos2(o.x + x * s, o.y + y * s);
    let st = Stroke::new((2.0 * s).max(1.2), c);
    let seg = |a: (f32, f32), b: (f32, f32)| p.line_segment([m(a.0, a.1), m(b.0, b.1)], st);
    let sq = Rect::from_center_size(r.center(), vec2(20.0 * s, 20.0 * s));
    match g {
        Glyph::Plus => {
            seg((12.0, 5.0), (12.0, 19.0));
            seg((5.0, 12.0), (19.0, 12.0));
        }
        Glyph::Search => {
            p.circle_stroke(m(10.5, 10.5), 6.0 * s, st);
            seg((15.0, 15.0), (20.0, 20.0));
        }
        Glyph::Settings => dm_icon(p, sq, DmIcon::Settings, c, 2.0),
        Glyph::Close => {
            seg((6.0, 6.0), (18.0, 18.0));
            seg((18.0, 6.0), (6.0, 18.0));
        }
        Glyph::Pause => {
            seg((9.0, 6.0), (9.0, 18.0));
            seg((15.0, 6.0), (15.0, 18.0));
        }
        Glyph::Play => {
            p.add(egui::Shape::convex_polygon(vec![m(8.0, 5.5), m(19.0, 12.0), m(8.0, 18.5)], c, Stroke::NONE));
        }
        Glyph::Retry => dm_icon(p, sq, DmIcon::Refresh, c, 2.0),
        Glyph::Check => {
            seg((5.0, 12.5), (10.0, 17.5));
            seg((10.0, 17.5), (19.0, 7.0));
        }
        Glyph::Trash => {
            seg((5.0, 7.0), (19.0, 7.0));
            seg((10.0, 4.5), (14.0, 4.5));
            seg((7.0, 7.0), (8.0, 19.5));
            seg((8.0, 19.5), (16.0, 19.5));
            seg((16.0, 19.5), (17.0, 7.0));
        }
        Glyph::Folder => dm_icon(p, sq, DmIcon::Folder, c, 2.0),
        Glyph::Link => {
            p.circle_stroke(m(9.0, 15.0), 4.0 * s, st);
            p.circle_stroke(m(15.0, 9.0), 4.0 * s, st);
            seg((10.5, 13.5), (13.5, 10.5));
        }
    }
}

/// A round icon button; true when tapped.
fn icon_button(ui: &mut egui::Ui, rect: Rect, id: egui::Id, g: Glyph, fg: Color32, fill: Color32) -> bool {
    let r = ui.interact(rect, id, Sense::click());
    let bg = if r.is_pointer_button_down_on() { with_alpha(pl().txt, 40) } else { fill };
    if bg.a() > 0 {
        ui.painter().circle_filled(rect.center(), rect.width() / 2.0, bg);
    }
    glyph(ui.painter(), rect.shrink(rect.width() * 0.25), g, fg);
    r.clicked()
}

/// A pill button; `primary` fills it with the accent. True when tapped.
fn pill(ui: &mut egui::Ui, rect: Rect, id: egui::Id, text: &str, primary: bool, danger: bool) -> bool {
    let r = ui.interact(rect, id, Sense::click());
    let p = ui.painter();
    let radius = CornerRadius::same((rect.height() / 2.0) as u8);
    let (fill, fg) = if primary {
        (if danger { pl().error } else { pl().primary }, Color32::WHITE)
    } else {
        (with_alpha(pl().txt, 18), if danger { pl().error } else { pl().txt })
    };
    let fill = if r.is_pointer_button_down_on() { with_alpha(fill, (fill.a() as f32 * 0.75) as u8) } else { fill };
    p.rect_filled(rect, radius, fill);
    p.text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(15.0), fg);
    r.clicked()
}

/// The status line under a card's name.
fn status_line(d: &DownloadItem) -> String {
    let size = |b: u64| crate::model::format_bytes(b);
    match &d.status {
        Status::Completed => match d.total_bytes.or(Some(d.downloaded_bytes)).filter(|b| *b > 0) {
            Some(b) => format!("Done · {}", size(b)),
            None => "Done".to_string(),
        },
        Status::Downloading if d.downloaded_bytes == 0 && d.speed_bps <= 0.0 => "Connecting…".to_string(),
        Status::Downloading => {
            let mut s = match d.total_bytes.filter(|t| *t > 0) {
                Some(t) => format!("{}%", (d.downloaded_bytes as f64 / t as f64 * 100.0).floor() as u64),
                None => size(d.downloaded_bytes),
            };
            if d.speed_bps > 0.0 {
                s.push_str(&format!(" · {}", crate::model::format_speed(d.speed_bps)));
            }
            let eta = crate::model::format_eta(d);
            if !eta.is_empty() && eta != "-" && eta != "—" {
                s.push_str(&format!(" · {eta}"));
            }
            s
        }
        Status::Queued => "Waiting to start".to_string(),
        Status::Paused => match d.total_bytes.filter(|t| *t > 0) {
            Some(t) => format!("Paused · {} of {}", size(d.downloaded_bytes), size(t)),
            None if d.downloaded_bytes > 0 => format!("Paused · {}", size(d.downloaded_bytes)),
            None => "Paused".to_string(),
        },
        Status::Failed(e) => format!("Failed · {}", friendly_error(e)),
    }
}

/// A failure in words a phone user understands. The full text stays in the
/// download's log; the sheet shows this plus a short detail.
fn friendly_error(e: &str) -> String {
    // The engine's own tally ("[5 tries: 0 cut, 0 stalled …]") is not the reason.
    let e = e.split(" [").next().unwrap_or(e);
    let l = e.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| l.contains(w));
    if e.trim().is_empty() {
        "something went wrong".to_string()
    } else if has(&["dns", "failed to lookup", "no such host", "name or service not known", "address no longer exists"]) {
        "the site's address wasn't found".to_string()
    } else if has(&["timed out", "timeout", "stalled"]) {
        "the site stopped answering".to_string()
    } else if has(&["404", "not found"]) {
        "the file isn't there any more (404)".to_string()
    } else if has(&["403", "forbidden", "refused", "401"]) {
        "the site refused the download".to_string()
    } else if has(&["no space", "disk full", "storage"]) {
        "the phone is out of space".to_string()
    } else if has(&["certificate", "tls", "ssl", "connection", "connect", "peer closed", "reset", "network", "sendrequest"]) {
        "the connection dropped".to_string()
    } else {
        let first = e.lines().next().unwrap_or(e).trim();
        let cut: String = first.chars().take(80).collect();
        if cut.len() < first.len() { format!("{cut}…") } else { cut }
    }
}

/// The detail under the friendly reason in a failed download's sheet: the
/// engine's own words without the link (already shown) and doc links.
fn error_detail(e: &str, url: &str) -> String {
    let mut t = e.replace(&format!(" ({url})"), "").replace(url, "the link");
    if let Some(i) = t.find(": https://docs.rs") {
        t.truncate(i);
    }
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A save folder as a phone user knows it: from "Download" on, not the
/// app's long private path.
fn short_dir(dir: &str) -> String {
    let norm = dir.replace('\\', "/");
    match norm.find("/Download") {
        Some(i) => norm[i + 1..].to_string(),
        None => norm,
    }
}

fn fraction(d: &DownloadItem) -> Option<f32> {
    match d.status {
        Status::Completed => Some(1.0),
        _ => d.total_bytes.filter(|t| *t > 0).map(|t| (d.downloaded_bytes as f64 / t as f64).clamp(0.0, 1.0) as f32),
    }
}

impl CraftApp {
    /// The whole main window in the phone layout (instead of the desktop's
    /// title bar, side list and table).
    pub(crate) fn phone_ui(&mut self, ctx: &egui::Context) {
        // Comfortable text for a thumb: egui's own widgets (text boxes) a
        // little larger than the desktop's.
        ctx.style_mut(|s| {
            s.spacing.interact_size.y = 44.0;
            s.spacing.button_padding = vec2(14.0, 10.0);
            s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(16.0));
            s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(16.0));
        });
        // Back: close the sheet that is up (the list stays).
        let back = ctx.input(|i| i.key_pressed(egui::Key::Escape) || i.key_pressed(egui::Key::BrowserBack));
        if back {
            if self.phone.confirm_delete.is_some() {
                self.phone.confirm_delete = None;
            } else if self.phone.open.is_some() {
                self.phone.open = None;
            } else if self.phone.adding {
                self.phone.adding = false;
            } else if self.phone.searching {
                self.phone.searching = false;
                self.phone.search.clear();
            }
        }

        let active: Vec<&DownloadItem> = self.downloads.iter().filter(|d| !d.prefetch).collect();
        let n_active = active.iter().filter(|d| matches!(d.status, Status::Downloading | Status::Queued)).count();
        let speed: f64 = active.iter().filter(|d| matches!(d.status, Status::Downloading)).map(|d| d.speed_bps).sum();
        let summary = if n_active > 0 {
            let mut s = format!("{n_active} downloading");
            if speed > 0.0 {
                s.push_str(&format!(" · {}", crate::model::format_speed(speed)));
            }
            s
        } else if active.is_empty() {
            "Ready".to_string()
        } else {
            let done = active.iter().filter(|d| matches!(d.status, Status::Completed)).count();
            format!("{done} of {} done", active.len())
        };

        // ---- top bar ----
        egui::TopBottomPanel::top("phone_top")
            .exact_height(TOP_H)
            .frame(egui::Frame::new().fill(pl().bg).inner_margin(egui::Margin::symmetric(PAD as i8, 0)))
            .show_separator_line(false)
            .show(ctx, |ui| self.phone_top_bar(ui, &summary));

        // ---- chips + list ----
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(pl().bg))
            .show(ctx, |ui| {
                self.phone_chips(ui);
                self.phone_list(ui);
                // "Add link", floating over the list's bottom right.
                let full = ui.max_rect();
                let w = 148.0;
                let fab = Rect::from_min_size(pos2(full.right() - PAD - w, full.bottom() - PAD - 56.0), vec2(w, 56.0));
                let r = ui.interact(fab, egui::Id::new("phone_fab"), Sense::click());
                let p = ui.painter();
                let fill = if r.is_pointer_button_down_on() { with_alpha(pl().primary, 210) } else { pl().primary };
                p.rect_filled(fab.translate(vec2(0.0, 2.0)), CornerRadius::same(18), Color32::from_black_alpha(50));
                p.rect_filled(fab, CornerRadius::same(18), fill);
                glyph(p, Rect::from_center_size(pos2(fab.left() + 30.0, fab.center().y), vec2(22.0, 22.0)), Glyph::Plus, Color32::WHITE);
                p.text(pos2(fab.left() + 48.0, fab.center().y), Align2::LEFT_CENTER, "Add link", FontId::proportional(16.0), Color32::WHITE);
                if r.clicked() {
                    self.phone_open_add(ctx);
                }
            });

        // ---- sheets (topmost) ----
        if self.phone.adding {
            self.phone_add_sheet(ctx);
        } else if let Some(id) = self.phone.open {
            if self.downloads.iter().any(|d| d.id == id) {
                self.phone_item_sheet(ctx, id);
            } else {
                self.phone.open = None;
            }
        }
    }

    fn phone_open_add(&mut self, ctx: &egui::Context) {
        self.phone.adding = true;
        self.phone.add_error.clear();
        self.phone.add_name.clear();
        // A link copied before opening the app (the clipboard watcher).
        if self.phone.add_link.trim().is_empty() {
            if let Some(url) = self.clipboard_url.take() {
                self.phone.add_link = url;
            }
        }
        self.phone.sheet_since = ctx.input(|i| i.time);
        self.phone.focus_link = true;
    }

    fn phone_top_bar(&mut self, ui: &mut egui::Ui, summary: &str) {
        let rect = ui.max_rect();
        let mid = rect.center().y;
        let right = rect.right();
        if self.phone.searching {
            // Search: the box takes the bar; X closes it and clears.
            let close = Rect::from_center_size(pos2(right - ACT / 2.0, mid), vec2(ACT, ACT));
            if icon_button(ui, close, egui::Id::new("phone_search_close"), Glyph::Close, pl().txt, Color32::TRANSPARENT) {
                self.phone.searching = false;
                self.phone.search.clear();
            }
            let field = Rect::from_min_max(pos2(rect.left(), mid - 22.0), pos2(close.left() - 8.0, mid + 22.0));
            ui.painter().rect_filled(field, CornerRadius::same(22), with_alpha(pl().txt, 16));
            glyph(ui.painter(), Rect::from_center_size(pos2(field.left() + 22.0, mid), vec2(20.0, 20.0)), Glyph::Search, pl().dim);
            let edit = egui::TextEdit::singleline(&mut self.phone.search)
                .id(egui::Id::new("phone_search"))
                .hint_text("Search downloads")
                .frame(false)
                .font(FontId::proportional(16.0))
                .text_color(pl().txt)
                .vertical_align(egui::Align::Center);
            ui.put(Rect::from_min_max(pos2(field.left() + 42.0, field.top()), pos2(field.right() - 12.0, field.bottom())), edit);
            return;
        }
        // The mark: a round accent badge with the download arrow.
        let mark = Rect::from_center_size(pos2(rect.left() + 18.0, mid), vec2(36.0, 36.0));
        let p = ui.painter();
        p.circle_filled(mark.center(), 18.0, pl().primary);
        let a = mark.center();
        let st = Stroke::new(2.4_f32, Color32::WHITE);
        p.line_segment([a + vec2(0.0, -8.0), a + vec2(0.0, 6.0)], st);
        p.line_segment([a + vec2(-6.0, 0.5), a + vec2(0.0, 6.5)], st);
        p.line_segment([a + vec2(6.0, 0.5), a + vec2(0.0, 6.5)], st);
        let text_x = mark.right() + 12.0;
        let room = right - 2.0 * ACT - 8.0 - text_x;
        let title = line(ui, crate::model::APP_NAME, 19.0, pl().txt, room);
        let sub = line(ui, summary, 13.0, pl().dim, room);
        let top = mid - (title.size().y + sub.size().y + 2.0) / 2.0;
        ui.painter().galley(pos2(text_x, top), title.clone(), pl().txt);
        ui.painter().galley(pos2(text_x, top + title.size().y + 2.0), sub, pl().dim);

        let settings = Rect::from_center_size(pos2(right - ACT / 2.0, mid), vec2(ACT, ACT));
        let search = settings.translate(vec2(-ACT - 4.0, 0.0));
        if icon_button(ui, search, egui::Id::new("phone_search_btn"), Glyph::Search, pl().txt, Color32::TRANSPARENT) {
            self.phone.searching = true;
            focus_field(ui.ctx(), "phone_search");
        }
        if icon_button(ui, settings, egui::Id::new("phone_settings_btn"), Glyph::Settings, pl().txt, Color32::TRANSPARENT) {
            Self::open_settings_window();
        }
    }

    fn phone_chips(&mut self, ui: &mut egui::Ui) {
        let list: Vec<&DownloadItem> = self.downloads.iter().filter(|d| !d.prefetch).collect();
        let count = |f: PhoneFilter| list.iter().filter(|d| matches(f, d)).count();
        let mut chips: Vec<(PhoneFilter, String)> = vec![
            (PhoneFilter::All, "All".to_string()),
            (PhoneFilter::Active, "Active".to_string()),
            (PhoneFilter::Done, "Done".to_string()),
        ];
        for f in [PhoneFilter::Paused, PhoneFilter::Failed] {
            if count(f) > 0 || self.phone.filter == f {
                chips.push((f, if f == PhoneFilter::Paused { "Paused" } else { "Failed" }.to_string()));
            }
        }
        for k in ["Video", "Music", "Image", "Document", "Compressed", "Apps", "Other"] {
            let f = PhoneFilter::Kind(k);
            if count(f) > 0 || self.phone.filter == f {
                chips.push((f, kind_label(k).to_string()));
            }
        }
        ui.add_space(4.0);
        egui::ScrollArea::horizontal()
            .id_salt("phone_chips")
            .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(PAD);
                    ui.spacing_mut().item_spacing.x = 8.0;
                    for (f, label) in chips {
                        let n = count(f);
                        let on = self.phone.filter == f;
                        let text = if n > 0 { format!("{label}  {n}") } else { label };
                        let g = line(ui, &text, 14.0, pl().txt, 400.0);
                        let (rect, r) = ui.allocate_exact_size(vec2(g.size().x + 28.0, CHIP_H), Sense::click());
                        let p = ui.painter();
                        if on {
                            p.rect_filled(rect, CornerRadius::same(18), with_alpha(pl().primary, 46));
                            p.rect_stroke(rect, CornerRadius::same(18), Stroke::new(1.0_f32, with_alpha(pl().primary, 140)), StrokeKind::Inside);
                        } else {
                            p.rect_stroke(rect, CornerRadius::same(18), Stroke::new(1.0_f32, pl().card_bd), StrokeKind::Inside);
                        }
                        let fg = if on { pl().primary } else { pl().txt };
                        p.text(rect.center(), Align2::CENTER_CENTER, text, FontId::proportional(14.0), fg);
                        if r.clicked() {
                            self.phone.filter = f;
                        }
                    }
                    ui.add_space(PAD);
                });
            });
        ui.add_space(10.0);
    }

    fn phone_list(&mut self, ui: &mut egui::Ui) {
        let needle = self.phone.search.trim().to_lowercase();
        let mut rows: Vec<&DownloadItem> = self
            .downloads
            .iter()
            .filter(|d| !d.prefetch && matches(self.phone.filter, d))
            .filter(|d| needle.is_empty() || d.filename.to_lowercase().contains(&needle) || d.url.to_lowercase().contains(&needle))
            .collect();
        rows.sort_by(|a, b| b.created_at.cmp(&a.created_at).then(b.id.cmp(&a.id)));

        if rows.is_empty() {
            let rect = ui.available_rect_before_wrap();
            let c = pos2(rect.center().x, rect.top() + rect.height() * 0.32);
            let p = ui.painter();
            p.circle_filled(c, 40.0, with_alpha(pl().primary, 30));
            let st = Stroke::new(3.0_f32, pl().primary);
            p.line_segment([c + vec2(0.0, -16.0), c + vec2(0.0, 12.0)], st);
            p.line_segment([c + vec2(-11.0, 2.0), c + vec2(0.0, 13.0)], st);
            p.line_segment([c + vec2(11.0, 2.0), c + vec2(0.0, 13.0)], st);
            let (head, body) = if !needle.is_empty() {
                ("Nothing matches", "Try another word.".to_string())
            } else if self.phone.filter != PhoneFilter::All {
                ("Nothing here", "Tap All to see every download.".to_string())
            } else {
                ("Your downloads show here", "Tap Add link and paste a link to start.".to_string())
            };
            p.text(c + vec2(0.0, 66.0), Align2::CENTER_CENTER, head, FontId::proportional(18.0), pl().txt);
            p.text(c + vec2(0.0, 94.0), Align2::CENTER_CENTER, body, FontId::proportional(14.0), pl().dim);
            return;
        }

        let mut tapped: Option<u64> = None;
        let mut act: Option<(RowAct, u64)> = None;
        egui::ScrollArea::vertical()
            .id_salt("phone_list")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 10.0;
                let width = ui.available_width();
                for d in &rows {
                    let has_bar = matches!(d.status, Status::Downloading | Status::Paused | Status::Queued);
                    let h = if has_bar { 92.0 } else { 76.0 };
                    let (outer, resp) = ui.allocate_exact_size(vec2(width, h), Sense::click());
                    let card = Rect::from_min_max(pos2(outer.left() + PAD, outer.top()), pos2(outer.right() - PAD, outer.bottom()));
                    let p = ui.painter();
                    let fill = if resp.is_pointer_button_down_on() { pl().surface_lt } else { pl().surface };
                    p.rect_filled(card, CornerRadius::same(CARD_R), fill);
                    p.rect_stroke(card, CornerRadius::same(CARD_R), Stroke::new(1.0_f32, pl().card_bd), StrokeKind::Inside);

                    // Type tile.
                    let kind = d.category();
                    let tile = Rect::from_min_size(pos2(card.left() + 14.0, card.top() + 16.0), vec2(TILE, TILE));
                    p.rect_filled(tile, CornerRadius::same(12), with_alpha(kind_color(kind), 40));
                    p.text(tile.center(), Align2::CENTER_CENTER, ext_of(&d.filename), FontId::proportional(11.5), kind_color(kind));

                    // The one obvious action.
                    let action = match d.status {
                        Status::Downloading | Status::Queued => Some((Glyph::Pause, RowAct::Pause)),
                        Status::Paused => Some((Glyph::Play, RowAct::Resume)),
                        Status::Failed(_) => Some((Glyph::Retry, RowAct::Resume)),
                        Status::Completed => None,
                    };
                    let btn = Rect::from_center_size(pos2(card.right() - 14.0 - ACT / 2.0, tile.center().y), vec2(ACT, ACT));
                    match action {
                        Some((g, a)) => {
                            if icon_button(ui, btn, egui::Id::new(("phone_act", d.id)), g, pl().primary, with_alpha(pl().primary, 30)) {
                                act = Some((a, d.id));
                            }
                        }
                        None => {
                            ui.painter().circle_filled(btn.center(), 14.0, with_alpha(pl().success, 36));
                            glyph(ui.painter(), Rect::from_center_size(btn.center(), vec2(18.0, 18.0)), Glyph::Check, pl().success);
                        }
                    }

                    // Name and status.
                    let x = tile.right() + 12.0;
                    let room = btn.left() - 10.0 - x;
                    let name = line(ui, &d.filename, 15.5, pl().txt, room);
                    let failed = matches!(d.status, Status::Failed(_));
                    let st_color = if failed { pl().error } else { pl().dim };
                    let status = line(ui, &status_line(d), 13.0, st_color, room);
                    let p = ui.painter();
                    p.galley(pos2(x, tile.top() + 1.0), name, pl().txt);
                    p.galley(pos2(x, tile.top() + 25.0), status, st_color);

                    if has_bar {
                        let bar = Rect::from_min_size(pos2(card.left() + 14.0, card.bottom() - 18.0), vec2(card.width() - 28.0, 6.0));
                        p.rect_filled(bar, CornerRadius::same(3), with_alpha(pl().txt, 22));
                        let color = match d.status {
                            Status::Downloading => pl().primary,
                            _ => pl().dim,
                        };
                        match fraction(d) {
                            Some(f) if f > 0.0 => {
                                let fill = Rect::from_min_size(bar.min, vec2((bar.width() * f).max(6.0), bar.height()));
                                p.rect_filled(fill, CornerRadius::same(3), color);
                            }
                            // Unknown size: a short block sliding along.
                            _ if matches!(d.status, Status::Downloading) => {
                                let t = ui.input(|i| i.time) as f32;
                                let w = bar.width() * 0.25;
                                let x0 = bar.left() + (t * 0.6).fract() * (bar.width() - w);
                                p.rect_filled(Rect::from_min_size(pos2(x0, bar.top()), vec2(w, bar.height())), CornerRadius::same(3), color);
                                ui.ctx().request_repaint();
                            }
                            _ => {}
                        }
                    }
                    if resp.clicked() && act.is_none() {
                        tapped = Some(d.id);
                    }
                }
                // Room so the last card can scroll above "Add link".
                ui.add_space(96.0);
            });
        if let Some((a, id)) = act {
            self.do_row_act(a, id);
        } else if let Some(id) = tapped {
            self.phone.open = Some(id);
            self.phone.confirm_delete = None;
            self.phone.sheet_since = ui.input(|i| i.time);
        }
    }

    /// The dimmed backdrop and the sheet's card rising from the bottom; the
    /// body is drawn by `body` inside it. False when the backdrop was tapped
    /// (the sheet should close).
    fn phone_sheet(&mut self, ctx: &egui::Context, id: &str, body: impl FnOnce(&mut Self, &mut egui::Ui)) -> bool {
        let screen = ctx.screen_rect();
        let t = ((ctx.input(|i| i.time) - self.phone.sheet_since) / 0.18).clamp(0.0, 1.0) as f32;
        if t < 1.0 {
            ctx.request_repaint();
        }
        let ease = 1.0 - (1.0 - t).powi(3);
        let mut keep = true;
        egui::Area::new(egui::Id::new((id, "scrim")))
            .order(egui::Order::Foreground)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let r = ui.allocate_rect(screen, Sense::click());
                ui.painter().rect_filled(screen, CornerRadius::ZERO, Color32::from_black_alpha((120.0 * ease) as u8));
                if r.clicked() {
                    keep = false;
                }
            });
        let area = egui::Area::new(egui::Id::new((id, "sheet")))
            .order(egui::Order::Tooltip)
            .anchor(Align2::LEFT_BOTTOM, vec2(0.0, (1.0 - ease) * 120.0))
            .show(ctx, |ui| {
                ui.set_width(screen.width());
                egui::Frame::new()
                    .fill(pl().modal_bg)
                    .stroke(Stroke::new(1.0_f32, pl().modal_bd))
                    .corner_radius(CornerRadius { nw: 24, ne: 24, sw: 0, se: 0 })
                    .inner_margin(egui::Margin { left: 20, right: 20, top: 10, bottom: 24 })
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        // The grab handle.
                        let (h, _) = ui.allocate_exact_size(vec2(ui.available_width(), 14.0), Sense::hover());
                        ui.painter().rect_filled(Rect::from_center_size(h.center(), vec2(40.0, 4.0)), CornerRadius::same(2), with_alpha(pl().txt, 60));
                        body(self, ui);
                    });
            });
        let _ = area;
        keep
    }

    fn phone_add_sheet(&mut self, ctx: &egui::Context) {
        let keep = self.phone_sheet(ctx, "phone_add", |app, ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            ui.label(egui::RichText::new("Add a download").size(20.0).color(pl().txt));
            let field = |ui: &mut egui::Ui, text: &mut String, id: &str, hint: &str, room: f32| {
                egui::Frame::new()
                    .fill(with_alpha(pl().txt, 14))
                    .stroke(Stroke::new(1.0_f32, pl().card_bd))
                    .corner_radius(CornerRadius::same(14))
                    .inner_margin(egui::Margin::symmetric(14, 12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.add(
                            egui::TextEdit::singleline(text)
                                .id(egui::Id::new(id))
                                .hint_text(hint)
                                .frame(false)
                                .font(FontId::proportional(16.0))
                                .text_color(pl().txt)
                                .desired_width(ui.available_width() - room),
                        )
                    })
                    .inner
            };
            let link = field(ui, &mut app.phone.add_link, "phone_add_link", "Paste or type a link", 40.0);
            if app.phone.focus_link {
                app.phone.focus_link = false;
                link.request_focus();
            }
            if link.changed() {
                app.phone.add_error.clear();
            }
            // × empties the link (phones can't select text in the box).
            if !app.phone.add_link.is_empty() {
                let x = Rect::from_center_size(pos2(link.rect.right() - 2.0, link.rect.center().y), vec2(36.0, 36.0));
                if icon_button(ui, x, egui::Id::new("phone_add_clear"), Glyph::Close, pl().dim, with_alpha(pl().txt, 14)) {
                    app.phone.add_link.clear();
                    app.phone.add_error.clear();
                    link.request_focus();
                }
            }
            field(ui, &mut app.phone.add_name, "phone_add_name", "File name (optional)", 0.0);
            let dir = crate::model::default_download_dir();
            let note = if app.phone.add_error.is_empty() {
                format!("Saves to {}", dir.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| dir.display().to_string()))
            } else {
                app.phone.add_error.clone()
            };
            let color = if app.phone.add_error.is_empty() { pl().dim } else { pl().error };
            ui.label(egui::RichText::new(note).size(13.0).color(color));
            ui.add_space(4.0);
            let (row, _) = ui.allocate_exact_size(vec2(ui.available_width(), 50.0), Sense::hover());
            let half = (row.width() - 12.0) / 2.0;
            let later = Rect::from_min_size(row.min, vec2(half, row.height()));
            let go = Rect::from_min_size(pos2(later.right() + 12.0, row.top()), vec2(half, row.height()));
            let enter = link.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if pill(ui, later, egui::Id::new("phone_add_later"), "Later", false, false) {
                app.phone_commit_add(false);
            }
            if pill(ui, go, egui::Id::new("phone_add_go"), "Download", true, false) || enter {
                app.phone_commit_add(true);
            }
        });
        if !keep {
            self.phone.adding = false;
        }
    }

    /// Hand the sheet's link to the desktop's own add path.
    fn phone_commit_add(&mut self, start: bool) {
        let link = self.phone.add_link.trim().to_string();
        if link.is_empty() {
            self.phone.add_error = "Paste a link first.".to_string();
            return;
        }
        if !link.contains("://") && !link.starts_with("magnet:") {
            self.phone.add_error = "That doesn't look like a link. It should start with https://".to_string();
            return;
        }
        let before = self.downloads.len();
        let log_before = self.log.len();
        self.add_url = link;
        self.add_file = self.phone.add_name.trim().to_string();
        self.add_dir.clear();
        self.show_add = false;
        self.commit_add(start);
        if self.show_add {
            // It refused: its reason is the last line it logged.
            self.show_add = false;
            let why = self.log.get(log_before..).and_then(|l| l.last()).map(|l| {
                let l = l.split_once("] ").map(|(_, r)| r).unwrap_or(l);
                let l = l.strip_prefix("Add download: ").unwrap_or(l);
                let mut c = l.chars();
                c.next().map(|f| f.to_uppercase().chain(c).collect::<String>()).unwrap_or_default()
            });
            self.phone.add_error = why.unwrap_or_else(|| "Couldn't add that link.".to_string());
            return;
        }
        let _ = before;
        self.phone.adding = false;
        self.phone.add_link.clear();
        self.phone.add_name.clear();
        self.phone.filter = PhoneFilter::All;
    }

    fn phone_item_sheet(&mut self, ctx: &egui::Context, id: u64) {
        let Some(d) = self.downloads.iter().find(|d| d.id == id).cloned() else { return };
        let mut act: Option<RowAct> = None;
        let mut close = false;
        let confirming = self.phone.confirm_delete == Some(id);
        let keep = self.phone_sheet(ctx, "phone_item", |_app, ui| {
            ui.spacing_mut().item_spacing.y = 8.0;
            let w = ui.available_width();
            let kind = d.category();
            let (head, _) = ui.allocate_exact_size(vec2(w, TILE), Sense::hover());
            let tile = Rect::from_min_size(head.min, vec2(TILE, TILE));
            let p = ui.painter();
            p.rect_filled(tile, CornerRadius::same(12), with_alpha(kind_color(kind), 40));
            p.text(tile.center(), Align2::CENTER_CENTER, ext_of(&d.filename), FontId::proportional(11.5), kind_color(kind));
            let name = wrapped(ui, &d.filename, 17.0, pl().txt, w - TILE - 12.0, 2);
            let ny = head.center().y - name.size().y / 2.0;
            ui.painter().galley(pos2(tile.right() + 12.0, ny), name, pl().txt);
            ui.add_space(6.0);

            let failed = matches!(d.status, Status::Failed(_));
            let st = wrapped(ui, &status_line(&d), 14.0, if failed { pl().error } else { pl().dim }, w, 4);
            let (r, _) = ui.allocate_exact_size(st.size(), Sense::hover());
            ui.painter().galley(r.min, st, pl().dim);
            if let Some(f) = fraction(&d).filter(|_| !matches!(d.status, Status::Completed)) {
                let (bar, _) = ui.allocate_exact_size(vec2(w, 6.0), Sense::hover());
                ui.painter().rect_filled(bar, CornerRadius::same(3), with_alpha(pl().txt, 22));
                ui.painter().rect_filled(Rect::from_min_size(bar.min, vec2((bar.width() * f).max(6.0), 6.0)), CornerRadius::same(3), pl().primary);
            }
            ui.add_space(6.0);

            // Facts: where it goes and where it came from.
            let fact = |ui: &mut egui::Ui, g: Glyph, text: &str| {
                let galley = wrapped(ui, text, 13.0, pl().dim, w - 30.0, 2);
                let (r, _) = ui.allocate_exact_size(vec2(w, galley.size().y.max(20.0)), Sense::hover());
                glyph(ui.painter(), Rect::from_min_size(r.min, vec2(18.0, 18.0)), g, pl().dim);
                ui.painter().galley(pos2(r.left() + 28.0, r.top() + 1.0), galley, pl().dim);
            };
            if let Status::Failed(e) = &d.status {
                let detail = error_detail(e, &d.url);
                if !detail.is_empty() {
                    let g = wrapped(ui, &detail, 12.0, pl().dim, w, 3);
                    let (r, _) = ui.allocate_exact_size(g.size(), Sense::hover());
                    ui.painter().galley(r.min, g, pl().dim);
                    ui.add_space(4.0);
                }
            }
            fact(ui, Glyph::Folder, &short_dir(&d.save_dir));
            fact(ui, Glyph::Link, &d.url);
            ui.add_space(10.0);

            if confirming {
                ui.label(egui::RichText::new("Delete the file from this phone too?").size(15.0).color(pl().txt));
                ui.add_space(2.0);
            }
            let (row, _) = ui.allocate_exact_size(vec2(w, 50.0), Sense::hover());
            let half = (row.width() - 12.0) / 2.0;
            let left = Rect::from_min_size(row.min, vec2(half, row.height()));
            let right = Rect::from_min_size(pos2(left.right() + 12.0, row.top()), vec2(half, row.height()));
            if confirming {
                if pill(ui, left, egui::Id::new("phone_keep_file"), "Keep the file", false, false) {
                    act = Some(RowAct::Remove);
                }
                if pill(ui, right, egui::Id::new("phone_del_file"), "Delete it", true, true) {
                    act = Some(RowAct::RemoveFile);
                }
            } else {
                let main = match d.status {
                    Status::Downloading | Status::Queued => Some(("Pause", RowAct::Pause)),
                    Status::Paused => Some(("Resume", RowAct::Resume)),
                    Status::Failed(_) => Some(("Try again", RowAct::Resume)),
                    Status::Completed => Some(("Download again", RowAct::Redownload)),
                };
                if pill(ui, left, egui::Id::new("phone_remove"), "Remove", false, true) {
                    if matches!(d.status, Status::Completed) || d.downloaded_bytes > 0 {
                        // A file (or part of one) is on the phone: ask.
                        request_confirm(ui.ctx(), id);
                    } else {
                        act = Some(RowAct::Remove);
                    }
                }
                if let Some((label, a)) = main {
                    let primary = !matches!(d.status, Status::Completed);
                    if pill(ui, right, egui::Id::new("phone_main_act"), label, primary, false) {
                        act = Some(a);
                    }
                }
            }
        });
        if let Some(want) = take_confirm(ctx) {
            self.phone.confirm_delete = Some(want);
        }
        if let Some(a) = act {
            let removing = matches!(a, RowAct::Remove | RowAct::RemoveFile);
            self.do_row_act(a, id);
            if removing {
                close = true;
            }
        }
        if !keep || close {
            self.phone.open = None;
            self.phone.confirm_delete = None;
        }
    }
}

/// The item sheet's "Remove" asks first; the closure that draws it cannot
/// borrow the app, so the request goes through egui's temp memory.
fn request_confirm(ctx: &egui::Context, id: u64) {
    ctx.data_mut(|m| m.insert_temp(egui::Id::new("phone_confirm_delete"), id));
}

fn take_confirm(ctx: &egui::Context) -> Option<u64> {
    ctx.data_mut(|m| m.remove_temp::<u64>(egui::Id::new("phone_confirm_delete")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_type_tiles() {
        assert_eq!(ext_of("movie.mp4"), "MP4");
        assert_eq!(ext_of("archive.tar.gz"), "GZ");
        assert_eq!(ext_of("README"), "FILE");
        assert_eq!(ext_of("odd.name with space"), "FILE");
        assert_eq!(ext_of("x.jpeg"), "JPEG");
    }

    #[test]
    fn failures_in_plain_words() {
        let tls = "error sending request for url (https://a.b/c): client error (SendRequest): connection error: peer closed connection without sending TLS close_notify: https://docs.rs/x [5 tries: 0 cut, 0 stalled, 0 restarted]";
        assert_eq!(friendly_error(tls), "the connection dropped");
        assert_eq!(error_detail(tls, "https://a.b/c").contains("https://"), false);
        assert_eq!(friendly_error("HTTP 404 Not Found"), "the file isn't there any more (404)");
        assert_eq!(friendly_error("operation timed out"), "the site stopped answering");
        assert_eq!(short_dir("/storage/emulated/0/Android/data/x/files/Download/Other"), "Download/Other");
    }
}
