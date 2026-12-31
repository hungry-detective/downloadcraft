//! A post of pictures with a song, made into one video (MP4): the pictures
//! one after another for as long as the song plays.
//!
//! On a computer FFmpeg makes the picture track; on a phone Android's own
//! encoder does (`still_video` in Platform.java). The song goes in as it is.

use super::*;
use image::imageops::FilterType;
use std::path::Path;

/// Pictures a second. They stand still: enough for every player to jump
/// about in, and quick to make.
const FPS: u32 = if cfg!(target_os = "android") { 2 } else { 10 };

/// The video's frame for a picture: its own size, at most Full HD's number
/// of dots and 1920 on the long side (what every phone plays and records),
/// in steps an encoder takes (16 for a phone's).
fn frame_size(w: u32, h: u32) -> (u32, u32) {
    let (w, h) = (w.max(1) as f64, h.max(1) as f64);
    let k = (1920.0 / w.max(h)).min((1920.0 * 1080.0 / (w * h)).sqrt()).min(1.0);
    let by = if cfg!(target_os = "android") { 16 } else { 2 };
    let step = |v: f64| (((v * k / by as f64).round() as u32) * by).clamp(64, 1920);
    (step(w), step(h))
}

/// The picture in a frame of `w` x `h`: filling it when it has (nearly) the
/// frame's shape, else whole on black.
fn in_frame(img: &image::DynamicImage, w: u32, h: u32) -> image::RgbImage {
    let shape = |w: u32, h: u32| w.max(1) as f64 / h.max(1) as f64;
    let off = shape(img.width(), img.height()) / shape(w, h);
    if (0.94..1.06).contains(&off) {
        return img.resize_to_fill(w, h, FilterType::Lanczos3).to_rgb8();
    }
    let small = img.resize(w, h, FilterType::Lanczos3).to_rgb8();
    let mut out = image::RgbImage::new(w, h);
    let at = |all: u32, part: u32| (all.saturating_sub(part) / 2) as i64;
    image::imageops::overlay(&mut out, &small, at(w, small.width()), at(h, small.height()));
    out
}

/// The frame as planar YUV 4:2:0 (BT.709, the usual range): what Android's
/// encoder is fed.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn yuv420(img: &image::RgbImage) -> Vec<u8> {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let px = |x: usize, y: usize| {
        let p = img.get_pixel(x.min(w - 1) as u32, y.min(h - 1) as u32).0;
        [p[0] as f32, p[1] as f32, p[2] as f32]
    };
    let mut out = Vec::with_capacity(w * h * 3 / 2);
    for y in 0..h {
        for x in 0..w {
            let [r, g, b] = px(x, y);
            out.push((16.5 + 0.1826 * r + 0.6142 * g + 0.0620 * b) as u8);
        }
    }
    for c in [[-0.1006f32, -0.3386, 0.4392], [0.4392, -0.3989, -0.0403]] {
        for y in (0..h).step_by(2) {
            for x in (0..w).step_by(2) {
                let mut sum = 0.0;
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let [r, g, b] = px(x + dx, y + dy);
                    sum += c[0] * r + c[1] * g + c[2] * b;
                }
                out.push((128.5 + sum / 4.0) as u8);
            }
        }
    }
    out
}

/// How long the song plays, in seconds.
async fn song_secs(song: &Path) -> Option<f64> {
    if let Some(d) = own_facts(song).await.and_then(|f| f.duration).filter(|d| *d > 0.5) {
        return Some(d);
    }
    #[cfg(target_os = "android")]
    {
        let p = song.to_string_lossy().into_owned();
        let said = tokio::task::spawn_blocking(move || crate::android::call("sound_secs", &[&p])).await.ok().flatten();
        return said.and_then(|s| s.parse().ok()).filter(|d: &f64| *d > 0.5);
    }
    #[allow(unreachable_code)]
    ffmpeg_facts(song).await.and_then(|f| f.duration).filter(|d| *d > 0.5)
}

/// Make `out` (an MP4) of the pictures and the song. `work`: a folder of
/// this download's own, for the pieces.
pub(crate) async fn photo_video(photos: Vec<Vec<u8>>, song: &Path, work: &Path, out: &PathBuf) -> Result<()> {
    #[cfg(not(target_os = "android"))]
    let ff = ensure_ffmpeg(&reqwest::Client::new()).await.map_err(|e| anyhow!("the video needs FFmpeg, and {e:#}"))?;
    let secs = song_secs(song).await.ok_or_else(|| anyhow!("the song's length could not be read"))?;
    let dir = work.to_path_buf();
    let (frames, w, h) = tokio::task::spawn_blocking(move || -> Result<(Vec<PathBuf>, u32, u32)> {
        let mut frames = Vec::new();
        let mut size = None;
        for raw in photos {
            // One picture that cannot be read does not cost the others.
            let Ok(img) = image::load_from_memory(&raw) else { continue };
            let (w, h) = *size.get_or_insert_with(|| frame_size(img.width(), img.height()));
            let f = in_frame(&img, w, h);
            let to = dir.join(format!("p{}.{}", frames.len(), if cfg!(target_os = "android") { "yuv" } else { "png" }));
            #[cfg(target_os = "android")]
            std::fs::write(&to, yuv420(&f))?;
            #[cfg(not(target_os = "android"))]
            f.save(&to)?;
            frames.push(to);
        }
        let (w, h) = size.ok_or_else(|| anyhow!("the picture could not be read"))?;
        Ok((frames, w, h))
    })
    .await
    .map_err(|e| anyhow!("{e}"))??;
    let silent = work.join("pictures.mp4");
    #[cfg(target_os = "android")]
    {
        let list = frames.iter().map(|f| f.to_string_lossy().into_owned()).collect::<Vec<_>>().join("\n");
        let (to, w, h, secs) = (silent.to_string_lossy().into_owned(), w.to_string(), h.to_string(), secs.to_string());
        let said = tokio::task::spawn_blocking(move || crate::android::call("still_video", &[&list, &w, &h, &secs, &FPS.to_string(), &to])).await.map_err(|e| anyhow!("{e}"))?;
        if let Some(e) = said.filter(|s| !s.is_empty()) {
            return Err(anyhow!("the phone could not make the video: {}", e.trim_start_matches("error: ")));
        }
    }
    #[cfg(not(target_os = "android"))]
    {
        let _ = (w, h);
        let each = secs / frames.len() as f64;
        let mut list = String::from("ffconcat version 1.0\n");
        for f in &frames {
            list += &format!("file {}\nduration {each:.3}\n", f.file_name().unwrap_or_default().to_string_lossy());
        }
        // The last one once more: its time counts only when one follows.
        list += &format!("file {}\n", frames[frames.len() - 1].file_name().unwrap_or_default().to_string_lossy());
        let names = work.join("list.txt");
        tokio::fs::write(&names, list).await?;
        let mut why = String::new();
        // A copy of FFmpeg without x264 has its own MPEG-4 encoder.
        for codec in [&["libx264", "-preset", "veryfast", "-tune", "stillimage", "-crf", "18"][..], &["mpeg4", "-q:v", "2"][..]] {
            let mut cmd = tokio::process::Command::new(&ff);
            cmd.kill_on_drop(true);
            #[cfg(windows)]
            cmd.creation_flags(0x08000000);
            cmd.args(["-v", "error", "-y", "-f", "concat", "-safe", "0", "-i"]).arg(&names);
            cmd.args(["-vf", &format!("fps={FPS},scale=out_color_matrix=bt709:out_range=tv,format=yuv420p"), "-t", &format!("{secs:.3}"), "-c:v"]);
            cmd.args(codec).args(["-g", "50", "-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-an"]).arg(&silent);
            let o = cmd.output().await.map_err(|e| anyhow!("FFmpeg could not be started: {e}"))?;
            if o.status.success() {
                why.clear();
                break;
            }
            why = String::from_utf8_lossy(&o.stderr).trim().chars().take(300).collect();
        }
        if !why.is_empty() {
            return Err(anyhow!("FFmpeg could not make the video: {why}"));
        }
    }
    ffmpeg_mux(&silent, Some(song), out).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_fit_every_player() {
        assert_eq!(frame_size(600, 1067), (600, 1068));
        assert_eq!(frame_size(1080, 1920), (1080, 1920));
        assert_eq!(frame_size(4000, 3000), (1662, 1248));
        assert_eq!(frame_size(1, 9000), (64, 1920));
        // A wide picture in a tall frame stays whole, on black.
        let red = image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(200, 100, image::Rgb([255, 0, 0])));
        let f = in_frame(&red, 160, 320);
        assert_eq!((f.dimensions(), f.get_pixel(80, 0).0, f.get_pixel(80, 160).0), ((160, 320), [0, 0, 0], [255, 0, 0]));
        let y = yuv420(&f);
        assert_eq!((y.len(), y[0], y[160 * 160 + 80]), (160 * 320 * 3 / 2, 16, 63));
        assert_eq!((y[160 * 320], *y.last().unwrap()), (128, 128));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn pictures_and_a_song_become_one_video() {
        let Some(ff) = ffmpeg_path() else { return };
        let dir = std::env::temp_dir().join(format!("dce-slides-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let song = dir.join("song.m4a");
        let mut c = std::process::Command::new(&ff);
        crate::app::quiet(&mut c);
        // In pieces, as Facebook sends it.
        assert!(c.args(["-v", "error", "-y", "-f", "lavfi", "-i", "sine=d=6", "-c:a", "aac", "-movflags", "+empty_moov+default_base_moof+frag_keyframe", "-frag_duration", "1000000"]).arg(&song).status().unwrap().success());
        let pic = |w, h, c| {
            let mut b = std::io::Cursor::new(Vec::new());
            image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(w, h, image::Rgb(c))).write_to(&mut b, image::ImageFormat::Jpeg).unwrap();
            b.into_inner()
        };
        let out = dir.join("post.mp4");
        photo_video(vec![pic(600, 800, [200, 30, 30]), b"not a picture".to_vec(), pic(800, 600, [30, 30, 200])], &song, &dir, &out).await.unwrap();
        let f = crate::mediainfo::read(&out).unwrap();
        assert!(f.has_audio && (f.duration.unwrap() - 6.0).abs() < 0.3, "{f:?}");
        let v = f.moving_video().unwrap();
        assert_eq!((v.width, v.height), (600, 800));
        assert!(v.frames.is_none_or(|n| (55..=65).contains(&n)), "{v:?}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
