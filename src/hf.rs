//! Hugging Face models (`--hf [name, link or search]`): a window that finds
//! a model by its name (`Qwen/Qwen3-8B`), its page's link or a search, lists
//! its files, ticks the ones a person needs (one GGUF version, or the weights
//! in one format with their config and tokenizer files), and queues them.
//! Each file is downloaded over many connections like any other, into
//! `<download folder>/AI models/<model>/`, and checked against the SHA-256
//! Hugging Face lists for it.
//!
//! Gated and private models need an access token: the one typed here, or
//! the one `hf auth login` saved. It is sent to Hugging Face only (the
//! engine replays it to the same site, never to the servers the files come
//! from). Mirrors such as hf-mirror.com work the same way.

use crate::app::pl;
use crate::dm::*;
use crate::shaped::ShapeText;
use std::sync::mpsc::{channel, Receiver};

const HF: &str = "https://huggingface.co";

/// One file of a model.
#[derive(Clone, Debug)]
pub struct HfFile {
    pub path: String,
    pub size: u64,
    /// The file's SHA-256 (large files only, which Hugging Face lists).
    pub sha256: String,
}

/// A model named by `input`: ("https://huggingface.co", "owner/name"). A
/// link to one file (`/resolve/`) is not a model: it downloads as itself.
pub fn parse_repo(input: &str) -> Option<(String, String)> {
    let t = input.trim();
    let t = t.strip_prefix("hf:").unwrap_or(t).trim();
    let ok_part = |s: &str| !s.is_empty() && s.len() <= 96 && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    if let Some(rest) = t.strip_prefix("https://").or_else(|| t.strip_prefix("http://")) {
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        let host = host.to_ascii_lowercase();
        let base = match host.as_str() {
            "huggingface.co" | "www.huggingface.co" | "hf.co" => HF.to_string(),
            "hf-mirror.com" => "https://hf-mirror.com".to_string(),
            _ => return None,
        };
        let path = path.split(['?', '#']).next().unwrap_or("");
        let mut parts = path.split('/').filter(|p| !p.is_empty());
        let owner = parts.next()?;
        if matches!(owner, "datasets" | "spaces" | "api" | "docs" | "models" | "blog" | "papers" | "settings" | "login" | "join") {
            return None;
        }
        let name = parts.next()?;
        if parts.next() == Some("resolve") {
            return None;
        }
        return (ok_part(owner) && ok_part(name)).then(|| (base, format!("{owner}/{name}")));
    }
    let (owner, name) = t.split_once('/')?;
    (ok_part(owner) && ok_part(name) && !owner.contains('.')).then(|| (HF.to_string(), format!("{owner}/{name}")))
}

/// A link to a model's page (the Add URL box sends it here).
pub fn is_model_page(url: &str) -> bool {
    let t = url.trim();
    (t.starts_with("https://") || t.starts_with("http://")) && parse_repo(t).is_some()
}

/// The access token: typed in this window, else `HF_TOKEN`, else the one
/// `hf auth login` saved.
pub fn token() -> String {
    let own = crate::model::ui_pref_str("hf_token", "");
    if !own.trim().is_empty() {
        return own.trim().to_string();
    }
    if let Ok(t) = std::env::var("HF_TOKEN") {
        if !t.trim().is_empty() {
            return t.trim().to_string();
        }
    }
    let home = std::env::var_os("HF_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| dirs::home_dir().map(|h| h.join(".cache").join("huggingface")));
    home.and_then(|h| std::fs::read_to_string(h.join("token")).ok()).map(|s| s.trim().to_string()).unwrap_or_default()
}

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(crate::engine::BROWSER_USER_AGENT)
        .timeout(std::time::Duration::from_secs(30))
        .build()
        .unwrap_or_default()
}

fn with_token(req: reqwest::RequestBuilder, token: &str) -> reqwest::RequestBuilder {
    if token.is_empty() {
        req
    } else {
        req.bearer_auth(token)
    }
}

/// Every file of the model (the main branch), page after page.
pub async fn list_files(base: &str, repo: &str, token: &str) -> Result<Vec<HfFile>, String> {
    let c = client();
    let mut url = format!("{base}/api/models/{repo}/tree/main?recursive=true&expand=false");
    let mut out = Vec::new();
    for _ in 0..50 {
        let r = with_token(c.get(&url), token).send().await.map_err(|e| format!("could not reach Hugging Face: {e}"))?;
        match r.status().as_u16() {
            200 => {}
            401 | 403 => {
                return Err(if token.is_empty() {
                    "This model is gated or private: accept its terms on its page, then add an access token below.".into()
                } else {
                    "The access token was refused for this model: accept its terms on its page, or check the token.".into()
                })
            }
            404 => return Err(format!("No model called {repo} was found.")),
            s => return Err(format!("Hugging Face answered HTTP {s}.")),
        }
        let next = r
            .headers()
            .get(reqwest::header::LINK)
            .and_then(|v| v.to_str().ok())
            .and_then(next_link);
        let list: Vec<serde_json::Value> = r.json().await.map_err(|e| format!("unexpected answer: {e}"))?;
        for v in list {
            if v.get("type").and_then(|t| t.as_str()) != Some("file") {
                continue;
            }
            let Some(path) = v.get("path").and_then(|p| p.as_str()) else { continue };
            let lfs = v.get("lfs");
            let size = lfs.and_then(|l| l.get("size")).or_else(|| v.get("size")).and_then(|s| s.as_u64()).unwrap_or(0);
            let sha256 = lfs.and_then(|l| l.get("oid")).and_then(|o| o.as_str()).filter(|o| o.len() == 64).unwrap_or("").to_string();
            out.push(HfFile { path: path.to_string(), size, sha256 });
        }
        match next {
            Some(n) => url = n,
            None => break,
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(out)
}

/// `<https://…>; rel="next"` from a Link header.
fn next_link(v: &str) -> Option<String> {
    v.split(',').find(|p| p.contains("rel=\"next\"")).and_then(|p| {
        let a = p.find('<')? + 1;
        let b = p.find('>')?;
        (b > a).then(|| p[a..b].to_string())
    })
}

/// Models matching `q`, most downloaded first: (name, downloads).
pub async fn search(q: &str, token: &str) -> Result<Vec<(String, u64)>, String> {
    let c = client();
    let r = with_token(c.get(format!("{HF}/api/models")).query(&[("search", q), ("limit", "30"), ("sort", "downloads"), ("direction", "-1")]), token)
        .send()
        .await
        .map_err(|e| format!("could not reach Hugging Face: {e}"))?;
    if !r.status().is_success() {
        return Err(format!("Hugging Face answered HTTP {}.", r.status().as_u16()));
    }
    let list: Vec<serde_json::Value> = r.json().await.map_err(|e| format!("unexpected answer: {e}"))?;
    Ok(list
        .iter()
        .filter_map(|v| Some((v.get("id")?.as_str()?.to_string(), v.get("downloads").and_then(|d| d.as_u64()).unwrap_or(0))))
        .collect())
}

const WEIGHTS: &[&str] = &["safetensors", "bin", "pt", "pth", "h5", "msgpack", "onnx", "ckpt", "gguf", "tflite", "ot", "mlmodel", "pb", "npz", "onnx_data"];
/// Folders that hold the same model again in another format.
const OTHER_FORMATS: &[&str] = &["onnx/", "openvino/", "original/", "coreml/", "tflite/", "flax/", "tf/", "mlx/", "gguf/"];

fn ext(p: &str) -> String {
    p.rsplit('/').next().unwrap_or(p).rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default()
}

/// A split GGUF's parts share one name: "x-00001-of-00003.gguf" → "x.gguf".
fn gguf_group(p: &str) -> String {
    let lower = p.to_ascii_lowercase();
    if let Some(i) = lower.find("-of-") {
        let head = &lower[..i];
        if let Some(j) = head.rfind('-') {
            if head[j + 1..].chars().all(|c| c.is_ascii_digit()) {
                return format!("{}{}", &lower[..j], lower[i + 4..].trim_start_matches(|c: char| c.is_ascii_digit()));
            }
        }
    }
    lower
}

/// The files most people want, ticked: one GGUF version (Q4_K_M when there
/// is one, else the smallest 4-bit, else the smallest), or the weights in one
/// format (safetensors before .bin) with the small files beside them
/// (config, tokenizer, chat template). Other formats and copies are left out.
pub fn default_pick(files: &[HfFile]) -> Vec<bool> {
    let ggufs: Vec<usize> = (0..files.len()).filter(|i| ext(&files[*i].path) == "gguf" && !files[*i].path.to_ascii_lowercase().contains("mmproj")).collect();
    if !ggufs.is_empty() {
        let mut groups: Vec<(String, u64)> = Vec::new();
        for i in &ggufs {
            let g = gguf_group(&files[*i].path);
            match groups.iter_mut().find(|x| x.0 == g) {
                Some(x) => x.1 += files[*i].size,
                None => groups.push((g, files[*i].size)),
            }
        }
        let by = |want: &str| groups.iter().filter(|g| g.0.contains(want)).min_by_key(|g| g.1).map(|g| g.0.clone());
        let chosen = by("q4_k_m")
            .or_else(|| by("q4"))
            .or_else(|| groups.iter().min_by_key(|g| g.1).map(|g| g.0.clone()))
            .unwrap_or_default();
        return files.iter().map(|f| ext(&f.path) == "gguf" && gguf_group(&f.path) == chosen).collect();
    }
    let main_dir = |p: &str| !OTHER_FORMATS.iter().any(|d| p.to_ascii_lowercase().starts_with(d));
    let has = |e: &str| files.iter().any(|f| ext(&f.path) == e && main_dir(&f.path));
    let weight = if has("safetensors") {
        "safetensors"
    } else if has("bin") {
        "bin"
    } else if has("pth") {
        "pth"
    } else {
        "pt"
    };
    files
        .iter()
        .map(|f| {
            let e = ext(&f.path);
            if !main_dir(&f.path) {
                return false;
            }
            if WEIGHTS.contains(&e.as_str()) {
                // The index of the weights' parts goes with them.
                return e == weight;
            }
            let name = f.path.rsplit('/').next().unwrap_or(&f.path).to_ascii_lowercase();
            if name == ".gitattributes" {
                return false;
            }
            f.size < 64 * 1024 * 1024 || name.ends_with(".index.json")
        })
        .collect()
}

/// A file's address on the model: `{base}/{repo}/resolve/main/{path}`.
pub fn file_url(base: &str, repo: &str, path: &str) -> String {
    let enc: Vec<String> = path.split('/').map(|seg| {
        seg.bytes()
            .map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") })
            .collect()
    }).collect();
    format!("{base}/{repo}/resolve/main/{}", enc.join("/"))
}

/// Queue the picked files: one row each, into `folder` (sub-folders kept),
/// checked against their SHA-256, and started.
fn queue(base: &str, repo: &str, files: &[HfFile], on: &[bool], folder: &str, token: &str) -> Result<usize, String> {
    let prefs = crate::confirm::load_prefs();
    let mut ids = Vec::new();
    for (f, _) in files.iter().zip(on).filter(|(_, o)| **o) {
        let (sub, name) = match f.path.rsplit_once('/') {
            Some((d, n)) => (d.to_string(), n.to_string()),
            None => (String::new(), f.path.clone()),
        };
        let mut dir = std::path::PathBuf::from(folder);
        for part in sub.split('/').filter(|p| !p.is_empty() && *p != "." && *p != "..") {
            dir.push(crate::engine::sanitize_filename(part));
        }
        let mut item = crate::model::DownloadItem::new(
            0,
            file_url(base, repo, &f.path),
            crate::engine::sanitize_filename(&name),
            dir.to_string_lossy().to_string(),
            prefs.connections,
        );
        item.total_bytes = (f.size > 0).then_some(f.size);
        item.checksum_sha256 = f.sha256.clone();
        item.description = format!("Hugging Face: {repo}");
        if !token.is_empty() {
            item.extra_headers.insert("Authorization".into(), format!("Bearer {token}"));
        }
        match crate::model::append_to_queue(&mut item) {
            crate::model::AppendResult::Added(id) | crate::model::AppendResult::AlreadyQueued(id) => ids.push(id),
            crate::model::AppendResult::Error(e) => return Err(e),
        }
    }
    crate::confirm::request_start(&ids);
    Ok(ids.len())
}

pub fn spawn(input: &str) {
    let Ok(exe) = crate::platform::launch_path() else { return };
    let mut cmd = std::process::Command::new(exe);
    cmd.arg("--hf");
    if !input.trim().is_empty() {
        cmd.arg(input.trim());
    }
    let _ = cmd.spawn();
}

enum Answer {
    Found(Vec<(String, u64)>),
    Files(String, String, Vec<HfFile>),
    Failed(String),
}

struct HfApp {
    input: String,
    token: String,
    show_token: bool,
    rx: Option<Receiver<Answer>>,
    busy: String,
    error: String,
    results: Vec<(String, u64)>,
    base: String,
    repo: String,
    files: Vec<HfFile>,
    on: Vec<bool>,
    folder: String,
    note: String,
    placed: bool,
    done: bool,
}

impl HfApp {
    fn find(&mut self) {
        let q = self.input.trim().to_string();
        if q.is_empty() {
            return;
        }
        let token = self.token.trim().to_string();
        let (tx, rx) = channel();
        self.rx = Some(rx);
        self.error.clear();
        self.note.clear();
        match parse_repo(&q) {
            Some((base, repo)) => {
                self.busy = format!("Reading the files of {repo}…");
                std::thread::spawn(move || {
                    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build();
                    let a = match rt {
                        Ok(rt) => match rt.block_on(list_files(&base, &repo, &token)) {
                            Ok(f) => Answer::Files(base, repo, f),
                            Err(e) => Answer::Failed(e),
                        },
                        Err(e) => Answer::Failed(e.to_string()),
                    };
                    let _ = tx.send(a);
                });
            }
            None => {
                self.busy = format!("Searching for \u{201c}{q}\u{201d}…");
                std::thread::spawn(move || {
                    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build();
                    let a = match rt {
                        Ok(rt) => match rt.block_on(search(&q, &token)) {
                            Ok(r) if r.is_empty() => Answer::Failed(format!("No model matches \u{201c}{q}\u{201d}.")),
                            Ok(r) => Answer::Found(r),
                            Err(e) => Answer::Failed(e),
                        },
                        Err(e) => Answer::Failed(e.to_string()),
                    };
                    let _ = tx.send(a);
                });
            }
        }
    }

    fn take_answer(&mut self) {
        let Some(a) = self.rx.as_ref().and_then(|rx| rx.try_recv().ok()) else { return };
        self.rx = None;
        self.busy.clear();
        match a {
            Answer::Found(r) => {
                self.results = r;
                self.files.clear();
            }
            Answer::Files(base, repo, files) => {
                self.on = default_pick(&files);
                let name = repo.rsplit('/').next().unwrap_or(&repo).to_string();
                let root = crate::confirm::load_prefs().save_dir;
                self.folder = std::path::Path::new(&root).join("AI models").join(crate::engine::sanitize_filename(&name)).to_string_lossy().to_string();
                self.base = base;
                self.repo = repo;
                self.files = files;
                self.results.clear();
            }
            Answer::Failed(e) => self.error = e,
        }
    }
}

const W: f32 = 640.0;
const H: f32 = 580.0;

pub fn run(input: &str) -> eframe::Result<()> {
    let mut app = HfApp {
        input: input.trim().to_string(),
        token: crate::model::ui_pref_str("hf_token", ""),
        show_token: false,
        rx: None,
        busy: String::new(),
        error: String::new(),
        results: Vec::new(),
        base: String::new(),
        repo: String::new(),
        files: Vec::new(),
        on: Vec::new(),
        folder: String::new(),
        note: String::new(),
        placed: false,
        done: false,
    };
    if !app.input.is_empty() {
        app.find();
    }
    let own = !crate::platform::system_title_bar();
    let mut viewport = egui::ViewportBuilder::default()
        .with_title("Hugging Face model")
        .with_app_id(crate::platform::app_id())
        .with_inner_size([W, if own { H } else { H - 40.0 }])
        .with_resizable(false)
        .with_decorations(!own)
        .with_transparent(own);
    if let Ok(icon) = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")) {
        viewport = viewport.with_icon(std::sync::Arc::new(icon));
    }
    eframe::run_native(
        crate::model::APP_NAME,
        crate::platform::native_options(viewport),
        Box::new(|cc| {
            crate::platform::guard_gpu(cc);
            crate::fonts::install(cc, true);
            crate::app::apply_theme(&cc.egui_ctx, &crate::app::stored_theme());
            Ok(Box::new(app))
        }),
    )
}

impl eframe::App for HfApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        [0.0, 0.0, 0.0, 0.0]
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.done {
            return;
        }
        if !self.placed {
            self.placed = crate::model::center_window(ctx, egui::vec2(W, H));
            if self.placed {
                crate::platform::bring_to_front();
            }
            ctx.request_repaint();
        }
        self.take_answer();
        if self.rx.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) || ctx.input(|i| i.viewport().close_requested()) {
            self.close(ctx);
            return;
        }
        let own = !crate::platform::system_title_bar();
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| self.draw(ui, own));
    }
}

impl HfApp {
    fn close(&mut self, ctx: &egui::Context) {
        if self.done {
            return;
        }
        self.done = true;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(400));
            std::process::exit(0);
        });
    }

    fn draw(&mut self, ui: &mut egui::Ui, own: bool) {
        let ctx = ui.ctx().clone();
        let card = ui.max_rect();
        let o = card.min - egui::vec2(0.0, if own { 0.0 } else { 40.0 });
        let p = ui.painter().clone();
        let at = |x: f32, y: f32, w: f32, h: f32| egui::Rect::from_min_size(egui::pos2(o.x + x, o.y + y), egui::vec2(w, h));
        p.rect(card, if own { 8.0 } else { 0.0 }, pl().dm_card, egui::Stroke::new(1.0_f32, pl().dm_line), egui::StrokeKind::Inside);
        let x0 = DM_X;
        let wi = W - 2.0 * DM_X;

        if own {
            dm_mark(&p, at(15.0, 11.0, 18.0, 18.0));
            p.stext(egui::pos2(o.x + 41.0, o.y + 20.0), egui::Align2::LEFT_CENTER, "Hugging Face model", semi(13.0), pl().dm_txt);
            p.line_segment([egui::pos2(o.x + 1.0, o.y + 39.5), egui::pos2(o.x + W - 1.0, o.y + 39.5)], egui::Stroke::new(1.0_f32, pl().dm_line));
            if ui.interact(at(0.0, 0.0, W - 50.0, 39.0), egui::Id::new("hf-head"), egui::Sense::click_and_drag()).drag_started() {
                crate::platform::start_drag(&ctx);
            }
            let close_r = egui::Rect::from_center_size(egui::pos2(o.x + W - 21.0, o.y + 20.0), egui::Vec2::splat(12.0));
            let close_b = ui.interact(close_r.expand(6.0), egui::Id::new("hf-close"), egui::Sense::click());
            if close_b.hovered() {
                p.rect_filled(close_r.expand(4.0), DM_RAD, pl().dm_hover2);
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            dm_icon(&p, close_r, DmIcon::Close, pl().dm_dim, 2.0);
            if close_b.clicked() {
                self.close(&ctx);
                return;
            }
        }

        // ---- the model: a name, a link or words to search for ----
        let row = at(x0, 52.0, wi - 108.0, DM_BOX_H);
        dm_field(ui, "hf-input", row, row.max.x - 13.0, &mut self.input, "Model name (Qwen/Qwen3-8B), its link, or words to search", false);
        let go_r = at(x0 + wi - 100.0, 52.0, 100.0, DM_BOX_H);
        let go = ui.interact(go_r, egui::Id::new("hf-find"), egui::Sense::click());
        dm_gradient(&p, go_r, DM_RAD, DM_ACC(), DM_ACC2());
        if go.hovered() {
            p.rect_filled(go_r, DM_RAD, egui::Color32::from_white_alpha(22));
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        p.stext(go_r.center(), egui::Align2::CENTER_CENTER, "Find", semi(13.0), egui::Color32::WHITE);
        let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter)) && self.files.is_empty();
        if (go.clicked() || enter) && self.rx.is_none() {
            self.find();
        }

        // ---- what was found ----
        let list_top = 100.0;
        let list_r = at(x0, list_top + 30.0, wi, H - list_top - 30.0 - 120.0);
        let head = at(x0, list_top, wi, 26.0);
        if !self.files.is_empty() {
            let total: u64 = self.files.iter().map(|f| f.size).sum();
            p.stext(egui::pos2(head.min.x, head.center().y), egui::Align2::LEFT_CENTER, format!("{}  ·  {} files, {}", self.repo, self.files.len(), crate::model::format_bytes(total)), semi(12.0), pl().dm_txt);
            let mut right = head.max.x;
            for label in ["Suggested", "None", "All"] {
                let w = p.layout_no_wrap(label.to_string(), reg(11.0), pl().dm_dim).size().x + 16.0;
                let r = egui::Rect::from_min_max(egui::pos2(right - w, head.min.y + 1.0), egui::pos2(right, head.max.y - 1.0));
                let b = ui.interact(r, egui::Id::new(("hf-link", label)), egui::Sense::click());
                if b.hovered() {
                    p.rect_filled(r, DM_RAD, pl().dm_hover);
                    ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                p.stext(r.center(), egui::Align2::CENTER_CENTER, label, reg(11.0), if b.hovered() { pl().dm_txt } else { pl().dm_dim });
                if b.clicked() {
                    match label {
                        "All" => self.on.iter_mut().for_each(|o| *o = true),
                        "None" => self.on.iter_mut().for_each(|o| *o = false),
                        _ => self.on = default_pick(&self.files),
                    }
                }
                right -= w + 4.0;
            }
        } else if !self.results.is_empty() {
            p.stext(egui::pos2(head.min.x, head.center().y), egui::Align2::LEFT_CENTER, "Models found: pick one", semi(12.0), pl().dm_txt);
        }
        dm_box(&p, list_r);
        let inner = list_r.shrink2(egui::vec2(2.0, 3.0));
        if !self.busy.is_empty() || !self.error.is_empty() || (self.files.is_empty() && self.results.is_empty()) {
            let c = list_r.center();
            if !self.busy.is_empty() {
                let t = ctx.input(|i| i.time) as f32;
                let a = (t * 360.0) % 360.0;
                dm_arc(&p, c - egui::vec2(0.0, 14.0), 9.0, a, a + 270.0, egui::Stroke::new(2.0_f32, DM_ACC()));
                p.stext(c + egui::vec2(0.0, 14.0), egui::Align2::CENTER_CENTER, self.busy.clone(), reg(11.0), pl().dm_dim);
                ctx.request_repaint();
            } else if !self.error.is_empty() {
                let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner.shrink(16.0)));
                child.vertical_centered(|ui| {
                    ui.add_space(inner.height() / 2.0 - 30.0);
                    ui.label(egui::RichText::new(&self.error).color(pl().dm_warn));
                });
            } else {
                p.stext(c, egui::Align2::CENTER_CENTER, "Type a model's name, paste its link, or search, then press Find.", reg(11.0), pl().dm_dim);
            }
        } else if !self.results.is_empty() {
            let mut pick: Option<String> = None;
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(&mut child, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let w = ui.available_width();
                for (id, downloads) in &self.results {
                    let (r, resp) = ui.allocate_exact_size(egui::vec2(w, 30.0), egui::Sense::click());
                    let pp = ui.painter();
                    if resp.hovered() {
                        pp.rect_filled(r.shrink2(egui::vec2(2.0, 1.0)), 4.0, pl().dm_hover);
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    pp.stext(egui::pos2(r.min.x + 12.0, r.center().y), egui::Align2::LEFT_CENTER, id.clone(), reg(12.0), pl().dm_txt);
                    pp.stext(egui::pos2(r.max.x - 10.0, r.center().y), egui::Align2::RIGHT_CENTER, format!("{} downloads", fmt_count(*downloads)), reg(11.0), pl().dm_dim);
                    if resp.clicked() {
                        pick = Some(id.clone());
                    }
                }
            });
            if let Some(id) = pick {
                self.input = id;
                self.find();
            }
        } else {
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(inner));
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(&mut child, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                let w = ui.available_width();
                for i in 0..self.files.len() {
                    let (r, resp) = ui.allocate_exact_size(egui::vec2(w, 28.0), egui::Sense::click());
                    let pp = ui.painter();
                    if resp.hovered() {
                        pp.rect_filled(r.shrink2(egui::vec2(2.0, 1.0)), 4.0, pl().dm_hover);
                        ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.clicked() {
                        self.on[i] = !self.on[i];
                    }
                    dm_check(pp, egui::Rect::from_min_size(egui::pos2(r.min.x + 10.0, r.center().y - 8.0), egui::Vec2::splat(16.0)), self.on[i]);
                    let f = &self.files[i];
                    pp.stext(egui::pos2(r.min.x + 36.0, r.center().y), egui::Align2::LEFT_CENTER, elide_left(&f.path, 66), reg(12.0), if self.on[i] { pl().dm_txt } else { pl().dm_dim });
                    pp.stext(egui::pos2(r.max.x - 10.0, r.center().y), egui::Align2::RIGHT_CENTER, crate::model::format_bytes(f.size), reg(11.0), pl().dm_dim);
                }
            });
        }

        // ---- where the files go ----
        let fy = H - 112.0;
        if !self.files.is_empty() {
            p.stext(egui::pos2(o.x + x0, o.y + fy + 10.0), egui::Align2::LEFT_CENTER, "Save to", reg(11.0), pl().dm_dim);
            p.stext(egui::pos2(o.x + x0 + 60.0, o.y + fy + 10.0), egui::Align2::LEFT_CENTER, elide_left(&self.folder, 64), reg(11.0), pl().dm_txt);
            let ch_r = at(W - DM_X - 70.0, fy, 70.0, 22.0);
            let ch = ui.interact(ch_r, egui::Id::new("hf-folder"), egui::Sense::click());
            if ch.hovered() {
                p.rect_filled(ch_r, DM_RAD, pl().dm_hover);
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            p.stext(ch_r.center(), egui::Align2::CENTER_CENTER, "Change…", reg(11.0), pl().dm_dim);
            if ch.clicked() {
                if let Some(d) = rfd::FileDialog::new().set_directory(&self.folder).pick_folder() {
                    self.folder = d.to_string_lossy().to_string();
                }
            }
        }
        // ---- the access token (gated and private models) ----
        let ty = H - 84.0;
        let tok_r = at(x0, ty, 180.0, 22.0);
        let tb = ui.interact(tok_r, egui::Id::new("hf-tok"), egui::Sense::click());
        if tb.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        let has = !token().is_empty();
        p.stext(
            egui::pos2(tok_r.min.x, tok_r.center().y),
            egui::Align2::LEFT_CENTER,
            if has { "Access token: set ▾" } else { "Access token (gated models) ▾" },
            reg(11.0),
            if tb.hovered() { pl().dm_txt } else { pl().dm_dim },
        );
        if tb.clicked() {
            self.show_token = !self.show_token;
        }
        if self.show_token {
            let tr = at(x0 + 190.0, ty - 4.0, wi - 190.0, 28.0);
            let mut child = ui.new_child(egui::UiBuilder::new().max_rect(tr));
            let r = child.add(egui::TextEdit::singleline(&mut self.token).password(true).hint_text("hf_… (saved on this PC, sent to Hugging Face only)").desired_width(tr.width()));
            if r.changed() {
                crate::model::ui_pref_set_str("hf_token", self.token.trim());
            }
        }

        // ---- actions ----
        let act_y = H - 54.0;
        let chosen: Vec<usize> = self.on.iter().enumerate().filter(|(_, o)| **o).map(|(i, _)| i).collect();
        let size: u64 = chosen.iter().map(|i| self.files[*i].size).sum();
        let status = if !self.note.is_empty() {
            self.note.clone()
        } else if !self.files.is_empty() {
            format!("{} of {} selected · {}", chosen.len(), self.files.len(), crate::model::format_bytes(size))
        } else {
            String::new()
        };
        p.stext(egui::pos2(o.x + x0, o.y + act_y + 18.0), egui::Align2::LEFT_CENTER, status, reg(11.0), pl().dm_dim);
        let cancel_r = at(W - DM_X - 100.0, act_y, 100.0, 36.0);
        let dl_r = egui::Rect::from_min_size(egui::pos2(cancel_r.min.x - 8.0 - 140.0, cancel_r.min.y), egui::vec2(140.0, 36.0));
        let ok = !chosen.is_empty() && self.rx.is_none();
        let dl = ui.interact(dl_r, egui::Id::new("hf-dl"), if ok { egui::Sense::click() } else { egui::Sense::hover() });
        let x_b = ui.interact(cancel_r, egui::Id::new("hf-cancel"), egui::Sense::click());
        if ok {
            dm_gradient(&p, dl_r, DM_RAD, DM_ACC(), DM_ACC2());
            if dl.hovered() {
                p.rect_filled(dl_r, DM_RAD, egui::Color32::from_white_alpha(22));
                ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        } else {
            p.rect_filled(dl_r, DM_RAD, pl().dm_box_bd);
        }
        p.stext(dl_r.center(), egui::Align2::CENTER_CENTER, "Download", semi(13.0), if ok { egui::Color32::WHITE } else { pl().dm_dim });
        btn_flat(&p, cancel_r, x_b.hovered(), "Cancel");
        if x_b.hovered() {
            ctx.set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        if ok && dl.clicked() {
            let token = token();
            match queue(&self.base, &self.repo, &self.files, &self.on, &self.folder, &token) {
                Ok(_) => self.close(&ctx),
                Err(e) => self.note = format!("Could not add the files: {e}"),
            }
        } else if x_b.clicked() {
            self.close(&ctx);
        }
    }
}

fn fmt_count(n: u64) -> String {
    match n {
        0..=999 => n.to_string(),
        1_000..=999_999 => format!("{:.1}K", n as f64 / 1e3),
        _ => format!("{:.1}M", n as f64 / 1e6),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(path: &str, size: u64) -> HfFile {
        HfFile { path: path.into(), size, sha256: String::new() }
    }

    #[test]
    fn models_are_named_by_name_or_link() {
        assert_eq!(parse_repo("Qwen/Qwen3-8B"), Some((HF.into(), "Qwen/Qwen3-8B".into())));
        assert_eq!(parse_repo("hf:Qwen/Qwen3-8B"), Some((HF.into(), "Qwen/Qwen3-8B".into())));
        assert_eq!(parse_repo("https://huggingface.co/Qwen/Qwen3-8B/tree/main"), Some((HF.into(), "Qwen/Qwen3-8B".into())));
        assert_eq!(parse_repo("https://hf-mirror.com/Qwen/Qwen3-8B"), Some(("https://hf-mirror.com".into(), "Qwen/Qwen3-8B".into())));
        // One file's link downloads as itself; datasets and plain words are not models.
        assert_eq!(parse_repo("https://huggingface.co/Qwen/Qwen3-8B/resolve/main/config.json"), None);
        assert_eq!(parse_repo("https://huggingface.co/datasets/x/y"), None);
        assert_eq!(parse_repo("qwen 8b"), None);
        assert_eq!(parse_repo("example.com/file"), None);
        assert!(!is_model_page("Qwen/Qwen3-8B"));
        assert!(is_model_page("https://huggingface.co/Qwen/Qwen3-8B"));
    }

    #[test]
    fn one_gguf_version_is_suggested() {
        let files = vec![
            f("README.md", 5_000),
            f("model-Q8_0.gguf", 8_000),
            f("model-Q4_K_M.gguf", 4_500),
            f("model-Q4_K_S.gguf", 4_300),
            f("mmproj-F16.gguf", 600),
        ];
        assert_eq!(default_pick(&files), vec![false, false, true, false, false]);
        // A version split in parts comes whole.
        let split = vec![f("big-Q4_K_M-00001-of-00002.gguf", 50), f("big-Q4_K_M-00002-of-00002.gguf", 50), f("big-Q8_0.gguf", 90)];
        assert_eq!(default_pick(&split), vec![true, true, false]);
    }

    #[test]
    fn weights_come_in_one_format_with_their_small_files() {
        let files = vec![
            f(".gitattributes", 1_500),
            f("config.json", 700),
            f("model-00001-of-00002.safetensors", 4_000_000_000),
            f("model-00002-of-00002.safetensors", 3_000_000_000),
            f("model.safetensors.index.json", 30_000),
            f("onnx/model.onnx", 2_000_000_000),
            f("original/consolidated.pth", 7_000_000_000),
            f("pytorch_model.bin", 7_000_000_000),
            f("tokenizer.json", 9_000_000),
        ];
        assert_eq!(default_pick(&files), vec![false, true, true, true, true, false, false, false, true]);
    }

    #[test]
    fn file_links_are_encoded() {
        assert_eq!(file_url(HF, "a/b", "sub dir/x+y.gguf"), "https://huggingface.co/a/b/resolve/main/sub%20dir/x%2By.gguf");
        assert_eq!(next_link("<https://huggingface.co/api/x?cursor=2>; rel=\"next\""), Some("https://huggingface.co/api/x?cursor=2".into()));
    }
}
