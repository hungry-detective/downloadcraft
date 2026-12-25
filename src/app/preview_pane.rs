//! The preview pane beside the list (View → Show preview pane): the chosen
//! download's picture (a frame FFmpeg takes from what has arrived, through
//! `crate::preview`'s address while it downloads), its state, and Play.

use super::*;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

const PANE_W: f32 = 300.0;
/// The window must be this wide for the pane to show.
const PANE_FROM: f32 = 900.0;

#[derive(Default)]
struct Thumb {
    /// Decoded, waiting to become a texture on the UI thread.
    image: Option<egui::ColorImage>,
    tex: Option<egui::TextureHandle>,
    busy: bool,
    tried: Option<Instant>,
}

static THUMBS: Mutex<Option<HashMap<u64, Thumb>>> = Mutex::new(None);

fn is_video(name: &str) -> bool {
    const V: &[&str] = &["mp4", "m4v", "mkv", "webm", "mov", "avi", "ts", "flv", "wmv", "3gp"];
    let ext = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    V.contains(&ext.as_str())
}

/// One frame (a few seconds in) as a picture; None when FFmpeg is missing
/// or the bytes it needs are not there within 25 s.
fn grab_frame(input: &str) -> Option<egui::ColorImage> {
    let ffmpeg = crate::engine::ffmpeg_path()?;
    let mut cmd = std::process::Command::new(ffmpeg);
    cmd.args(["-v", "error", "-ss", "3", "-i", input, "-frames:v", "1", "-vf", "scale=480:-2", "-f", "image2pipe", "-vcodec", "png", "-"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let mut child = cmd.spawn().ok()?;
    let mut out = child.stdout.take()?;
    let reader = std::thread::spawn(move || {
        let mut v = Vec::new();
        let _ = std::io::Read::read_to_end(&mut out, &mut v);
        v
    });
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < Duration::from_secs(25) => std::thread::sleep(Duration::from_millis(100)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                break;
            }
        }
    }
    let png = reader.join().ok()?;
    let img = image::load_from_memory(&png).ok()?.to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw()))
}

/// The picture for `d` (asked for in the background when there is none).
fn picture(ctx: &egui::Context, d: &DownloadItem) -> Option<egui::TextureHandle> {
    let mut g = THUMBS.lock().ok()?;
    let map = g.get_or_insert_with(HashMap::new);
    let t = map.entry(d.id).or_default();
    if let Some(img) = t.image.take() {
        t.tex = Some(ctx.load_texture(format!("preview-{}", d.id), img, egui::TextureOptions::LINEAR));
    }
    if t.tex.is_some() || t.busy || !is_video(&d.filename) {
        return t.tex.clone();
    }
    // Something must be on disk; tried again every 15 s until one comes.
    let has_bytes = matches!(d.status, Status::Completed) || d.downloaded_bytes > 512 * 1024;
    if !has_bytes || t.tried.is_some_and(|w| w.elapsed() < Duration::from_secs(15)) {
        return None;
    }
    t.busy = true;
    t.tried = Some(Instant::now());
    let (id, done, path, ctx) = (d.id, matches!(d.status, Status::Completed), d.dest_path(), ctx.clone());
    crate::threads::go(move || {
        let input = if done { Some(path.to_string_lossy().to_string()) } else { crate::preview::address(id) };
        let img = input.and_then(|i| grab_frame(&i));
        if let Ok(mut g) = THUMBS.lock() {
            if let Some(t) = g.get_or_insert_with(HashMap::new).get_mut(&id) {
                t.busy = false;
                t.image = img;
            }
        }
        ctx.request_repaint();
    });
    None
}

/// Draw the picture (or a plain box with the file's kind) `w` wide.
pub(crate) fn picture_box(ui: &mut egui::Ui, d: &DownloadItem, w: f32, fill: egui::Color32, dim: egui::Color32) {
    let tex = picture(ui.ctx(), d);
    let h = match &tex {
        Some(t) => (w * t.size()[1] as f32 / t.size()[0].max(1) as f32).clamp(60.0, w * 1.2),
        None => w * 9.0 / 16.0,
    };
    let (r, _) = ui.allocate_exact_size(egui::vec2(w, h), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(r, 8.0, fill);
    match tex {
        Some(t) => {
            p.add(egui::Shape::image(t.id(), r.shrink(1.0), egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), egui::Color32::WHITE));
        }
        None => {
            let busy = THUMBS.lock().ok().and_then(|g| g.as_ref().and_then(|m| m.get(&d.id).map(|t| t.busy))).unwrap_or(false);
            let word = if busy {
                crate::i18n::t("Taking a picture…")
            } else if is_video(&d.filename) {
                crate::i18n::t("No picture yet")
            } else if crate::preview::can_preview(&d.filename) {
                crate::i18n::t("Sound")
            } else {
                crate::i18n::t("No preview for this kind of file")
            };
            p.text(r.center(), egui::Align2::CENTER_CENTER, word, egui::FontId::proportional(12.0), dim);
        }
    }
}

/// Play, or open the finished file; a message for the log when it cannot.
pub(crate) fn play(d: &DownloadItem) -> Option<String> {
    if matches!(d.status, Status::Completed) {
        open_path(&d.dest_path(), false);
        return None;
    }
    crate::preview::open(d.id).err().map(|e| format!("Preview: {e}"))
}

impl CraftApp {
    /// The pane at the right of the list (not in Pelican: its details
    /// column has the picture).
    pub(crate) fn preview_pane(&mut self, ctx: &egui::Context) {
        if ctx.screen_rect().width() < PANE_FROM || !crate::model::ui_pref_bool("preview_pane", false) {
            return;
        }
        let ids = self.selected_ids();
        let one = if ids.len() == 1 { self.downloads.iter().find(|d| d.id == ids[0]).cloned() } else { None };
        let mut play_it = None;
        egui::SidePanel::right("preview_pane")
            .resizable(false)
            .exact_width(PANE_W)
            .frame(egui::Frame::new().fill(pl().bg).inner_margin(egui::Margin { left: 0, right: 12, top: 12, bottom: 12 }))
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(pl().central_bg)
                    .stroke(egui::Stroke::new(1.0_f32, pl().card_bd))
                    .corner_radius(radius())
                    .inner_margin(egui::Margin::same(12))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.set_min_height(ui.available_height());
                        ui.spacing_mut().item_spacing.y = 8.0;
                        let Some(d) = one else {
                            ui.label(egui::RichText::new(crate::i18n::t("Select a download to preview it.")).color(pl().dim));
                            return;
                        };
                        let w = ui.available_width();
                        picture_box(ui, &d, w, pl().bg, pl().dim);
                        ui.add(egui::Label::new(egui::RichText::new(&d.filename).strong().color(pl().txt)).wrap());
                        let state = match d.status {
                            Status::Completed => crate::i18n::t("Finished").to_string(),
                            _ => match d.total_bytes {
                                Some(t) if t > 0 => format!("{:.0}% · {} of {}", d.progress() * 100.0, crate::model::format_bytes(d.downloaded_bytes), crate::model::format_bytes(t)),
                                _ => crate::model::format_bytes(d.downloaded_bytes),
                            },
                        };
                        ui.label(egui::RichText::new(state).color(pl().dim));
                        if crate::preview::can_preview(&d.filename) && !crate::torrent::is_torrent(&d.url) {
                            let label = if matches!(d.status, Status::Completed) { crate::i18n::t("Play") } else { crate::i18n::t("Play while downloading") };
                            if ui.add(egui::Button::new(format!("\u{25B6}  {label}")).min_size(egui::vec2(w, 30.0))).clicked() {
                                play_it = Some(d.clone());
                            }
                        }
                    });
            });
        if let Some(d) = play_it {
            self.save_queue();
            if let Some(msg) = play(&d) {
                self.push_log(msg);
            }
        }
    }
}
