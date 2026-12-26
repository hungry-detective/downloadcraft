//! The phone's sheets for what the PC has windows for: a whole playlist
//! with ticks (the PC's "pick links" window) and "Refresh download address".

use super::phone::{choice_chip, line, menu_row, pill, put, wrapped, Glyph};
use super::*;
use egui::{pos2, vec2, Align2, Color32, CornerRadius, FontId, Rect, Sense, Stroke, StrokeKind};

/// A playlist read, its videos waiting to be picked.
pub(crate) struct PhoneList {
    title: String,
    rows: Vec<(String, String)>,
    stems: Vec<String>,
    ticked: Vec<bool>,
    here: Vec<bool>,
    quality: String,
    number: bool,
}

const QUALITIES: [(&str, &str); 7] = [("", "Best"), ("1080p", "1080p"), ("720p", "720p"), ("480p", "480p"), ("360p", "360p"), ("m4a", "M4A"), ("mp3", "MP3")];
const ROW: f32 = 46.0;

impl PhoneList {
    pub(crate) fn new(title: String, rows: Vec<(String, String)>) -> Self {
        let titles: Vec<String> = rows.iter().map(|r| r.1.clone()).collect();
        let stems = crate::playlist::names(&title, &titles);
        let dir = folder(&title);
        let here = crate::playlist::have(&dir, &rows, &stems);
        let quality = crate::model::ui_pref_str("phone_list_quality", "");
        let quality = if QUALITIES.iter().any(|q| q.0 == quality) { quality } else { String::new() };
        Self { ticked: here.iter().map(|h| !h).collect(), here, title, rows, stems, quality, number: true }
    }
}

/// The playlist's own folder.
fn folder(title: &str) -> std::path::PathBuf {
    let base = crate::model::ui_pref_str("save_dir", "");
    let base = if base.is_empty() { crate::model::default_download_dir() } else { base.into() };
    base.join(crate::engine::sanitize_filename(title))
}

impl CraftApp {
    pub(crate) fn phone_open_list(&mut self, title: String, rows: Vec<(String, String)>) {
        self.phone.list = Some(PhoneList::new(title, rows));
        self.phone.adding = false;
        self.phone.sheet_since = -1.0;
    }

    /// The answer of `list_playlist`, on the phone.
    pub(crate) fn phone_list_tick(&mut self) {
        let Some((url, r)) = self.playlist_rx.as_ref().and_then(|(u, rx)| rx.try_recv().ok().map(|r| (u.clone(), r))) else { return };
        self.playlist_rx = None;
        match r {
            Ok((title, items)) if !items.is_empty() => self.phone_open_list(title, items),
            Ok(_) => self.phone_note("The playlist is empty (or private)."),
            Err(e) => {
                self.push_log(format!("Playlist {url}: {e}"));
                self.phone_note("The playlist could not be read.");
            }
        }
    }

    pub(crate) fn phone_list_sheet(&mut self, ctx: &egui::Context) {
        let Some(mut l) = self.phone.list.take() else { return };
        if self.phone.sheet_since < 0.0 {
            self.phone.sheet_since = ctx.input(|i| i.time);
        }
        let mut go = false;
        let keep = self.phone_sheet(ctx, "phone_list", |_app, ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            let w = ui.available_width();
            let g = wrapped(ui, &l.title, 20.0, pl().txt, w, 2);
            let (r, _) = ui.allocate_exact_size(vec2(w, g.size().y), Sense::hover());
            put(ui.painter(), r.min, g, pl().txt);
            // How many, and all or none.
            let n = l.ticked.iter().filter(|t| **t).count();
            let here = l.here.iter().filter(|h| **h).count();
            let (row, _) = ui.allocate_exact_size(vec2(w, 36.0), Sense::hover());
            let text = if here > 0 { format!("{n} of {} · {here} here already", l.rows.len()) } else { format!("{n} of {}", l.rows.len()) };
            ui.painter().text(row.left_center(), Align2::LEFT_CENTER, text, FontId::proportional(14.0), pl().dim);
            let all = Rect::from_min_max(pos2(row.right() - 88.0, row.top()), row.max);
            if pill(ui, all, egui::Id::new("phone_list_all"), if n == 0 { "All" } else { "None" }, false, false) {
                let on = n == 0;
                l.ticked.iter_mut().for_each(|t| *t = on);
            }
            egui::ScrollArea::horizontal()
                .id_salt("phone_list_q")
                .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        for (key, label) in QUALITIES {
                            if choice_chip(ui, label, l.quality == key) {
                                l.quality = key.to_string();
                                crate::model::ui_pref_set_str("phone_list_quality", key);
                            }
                        }
                    });
                });
            // The list scrolls by itself: the sheet stays while it does.
            let tall = (ui.ctx().screen_rect().height() * 0.45).min(l.rows.len() as f32 * ROW).max(ROW);
            let area = egui::ScrollArea::vertical().id_salt("phone_list_rows").max_height(tall).auto_shrink([false, true]).show_rows(ui, ROW, l.rows.len(), |ui, range| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for i in range {
                    let (row, r) = ui.allocate_exact_size(vec2(ui.available_width(), ROW), Sense::click());
                    let p = ui.painter().clone();
                    let b = Rect::from_center_size(pos2(row.left() + 12.0, row.center().y), vec2(22.0, 22.0));
                    if l.ticked[i] {
                        p.rect_filled(b, CornerRadius::same(6), pl().primary);
                        super::phone::glyph(&p, b.shrink(4.0), Glyph::Check, Color32::WHITE);
                    } else {
                        p.rect_stroke(b, CornerRadius::same(6), Stroke::new(1.5_f32, pl().card_bd), StrokeKind::Inside);
                    }
                    let name = if l.number { l.stems[i].as_str() } else { l.rows[i].1.as_str() };
                    let g = line(ui, name, 14.5, if l.here[i] { pl().dim } else { pl().txt }, row.width() - 36.0);
                    let at = pos2(row.left() + 36.0, row.center().y - g.size().y / 2.0);
                    put(&p, at, g, if l.here[i] { pl().dim } else { pl().txt });
                    if r.clicked() {
                        l.ticked[i] = !l.ticked[i];
                    }
                }
            });
            ui.ctx().data_mut(|m| m.insert_temp(egui::Id::new("sheet_scrolls"), Some(area.inner_rect)));
            if menu_row(ui, "phone_list_number", Glyph::Check, if l.number { "Number the names: on" } else { "Number the names: off" }, false) {
                l.number = !l.number;
            }
            let (row, _) = ui.allocate_exact_size(vec2(w, 50.0), Sense::hover());
            go = pill(ui, row, egui::Id::new("phone_list_go"), &format!("Download {n}"), true, false) && n > 0;
        });
        if go {
            self.phone_list_add(&l);
        } else if keep {
            self.phone.list = Some(l);
        }
    }

    fn phone_list_add(&mut self, l: &PhoneList) {
        let dir = folder(&l.title).to_string_lossy().into_owned();
        let ext = if matches!(l.quality.as_str(), "mp3" | "m4a") { l.quality.as_str() } else { "mp4" };
        let mut added = 0;
        for i in (0..l.rows.len()).filter(|i| l.ticked[*i]) {
            let (url, title) = &l.rows[i];
            let stem = if l.number { l.stems[i].clone() } else { crate::engine::sanitize_filename(title) };
            let mut item = DownloadItem::new(0, url.clone(), format!("{stem}.{ext}"), dir.clone(), self.connections_default);
            item.own_dir = true;
            item.quality_pref = l.quality.clone();
            if let Some(id) = crate::engine::youtube_id(url) {
                item.thumb = format!("https://i.ytimg.com/vi/{id}/mqdefault.jpg");
            }
            if self.persist_new_item(&mut item) {
                let id = item.id;
                self.downloads.retain(|d| d.id != id);
                self.downloads.push(item);
                added += 1;
            }
        }
        self.queue_running = true;
        self.save_queue();
        self.phone_note(&format!("{added} videos added"));
    }

    /// "Refresh download address": find it again in the browser (the next
    /// video or file taken there becomes this row's link) or paste a new one.
    pub(crate) fn phone_refresh_sheet(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.refresh_dlg.take() else { return };
        if !self.downloads.iter().any(|d| d.id == dlg.id) || crate::model::refresh_wait().is_none_or(|w| w.id != dlg.id) {
            return;
        }
        if dlg.opened.elapsed().as_millis() < 60 {
            self.phone.sheet_since = ctx.input(|i| i.time);
        }
        let (mut open, mut paste) = (false, false);
        let keep = self.phone_sheet(ctx, "phone_refresh", |_app, ui| {
            ui.spacing_mut().item_spacing.y = 10.0;
            let w = ui.available_width();
            ui.label(egui::RichText::new("Refresh download address").size(20.0).color(pl().txt));
            let say = |ui: &mut egui::Ui, t: &str, c: Color32| {
                let g = wrapped(ui, t, 13.5, c, w, 4);
                let (r, _) = ui.allocate_exact_size(vec2(w, g.size().y), Sense::hover());
                put(ui.painter(), r.min, g, c);
            };
            say(ui, &dlg.name, pl().txt);
            if let Some(why) = &dlg.reason {
                say(ui, why, pl().dim);
            }
            say(ui, "Open the page, play the video or tap the file again, and take it there: the download goes on with the new link. What came already is kept.", pl().dim);
            if let Some(e) = &dlg.error {
                say(ui, e, pl().error);
            }
            let (row, _) = ui.allocate_exact_size(vec2(w, 50.0), Sense::hover());
            let half = (w - 12.0) / 2.0;
            paste = pill(ui, Rect::from_min_size(row.min, vec2(half, 50.0)), egui::Id::new("phone_rf_paste"), "Paste a link", false, false);
            open = pill(ui, Rect::from_min_size(pos2(row.left() + half + 12.0, row.top()), vec2(half, 50.0)), egui::Id::new("phone_rf_open"), "Open the page", true, false);
        });
        if !keep {
            crate::model::set_refresh_wait(None);
            return;
        }
        let page = dlg.page.clone();
        if paste {
            dlg.new_url = super::phone::clip_text().trim().to_string();
        }
        self.refresh_dlg = Some(dlg);
        if paste {
            self.apply_typed_link();
        }
        if open {
            super::phone::os_browser(&page);
        }
    }
}
