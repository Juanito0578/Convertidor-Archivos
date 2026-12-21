//! Miniaturas de imágenes y vídeos, generadas en segundo plano.

use eframe::egui;
use forja_core::Category;
use std::{
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::mpsc::{channel, Receiver, Sender},
};

const SIZE: u32 = 96;
/// No se decodifican imágenes mayores que esto con la librería interna (se usa ImageMagick).
const MAX_INTERNAL_BYTES: u64 = 64 * 1024 * 1024;

pub struct Request {
    pub id: u64,
    pub path: PathBuf,
    pub ext: String,
    pub category: Category,
    pub ffmpeg: Option<PathBuf>,
    pub magick: Option<PathBuf>,
}

pub type Reply = (u64, Option<egui::ColorImage>);

/// Arranca el hilo de miniaturas. Se procesan de una en una para no saturar el equipo.
pub fn spawn_worker(ctx: egui::Context) -> (Sender<Request>, Receiver<Reply>) {
    let (req_tx, req_rx) = channel::<Request>();
    let (rep_tx, rep_rx) = channel::<Reply>();
    std::thread::spawn(move || {
        while let Ok(req) = req_rx.recv() {
            let img = std::panic::catch_unwind(|| make(&req)).unwrap_or(None);
            if rep_tx.send((req.id, img)).is_err() {
                break;
            }
            ctx.request_repaint();
        }
    });
    (req_tx, rep_rx)
}

fn quiet(program: &Path) -> Command {
    let mut c = Command::new(program);
    c.stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // sin ventana de consola
    }
    c
}

pub fn make(req: &Request) -> Option<egui::ColorImage> {
    let png_bytes = match req.category {
        Category::Image => {
            let small = std::fs::metadata(&req.path).ok()?.len() <= MAX_INTERNAL_BYTES;
            if small && matches!(req.ext.as_str(), "png" | "jpg" | "gif" | "webp" | "bmp") {
                return load_internal(&req.path);
            }
            magick_png(req.magick.as_deref()?, &req.path)?
        }
        Category::Video => ffmpeg_png(req.ffmpeg.as_deref()?, &req.path)?,
        _ => return None,
    };
    to_color_image(&image::load_from_memory(&png_bytes).ok()?)
}

fn load_internal(path: &Path) -> Option<egui::ColorImage> {
    let img = image::open(path).ok()?;
    to_color_image(&img)
}

fn to_color_image(img: &image::DynamicImage) -> Option<egui::ColorImage> {
    let sq = img.resize_to_fill(SIZE, SIZE, image::imageops::FilterType::Triangle);
    let rgba = sq.to_rgba8();
    Some(egui::ColorImage::from_rgba_unmultiplied(
        [rgba.width() as usize, rgba.height() as usize],
        rgba.as_raw(),
    ))
}

fn magick_png(magick: &Path, src: &Path) -> Option<Vec<u8>> {
    let mut input = src.as_os_str().to_owned();
    input.push("[0]");
    let geo = format!("{SIZE}x{SIZE}");
    let out = quiet(magick)
        .arg(input)
        .args([
            "-thumbnail",
            &format!("{geo}^"),
            "-gravity",
            "center",
            "-extent",
            &geo,
            "png:-",
        ])
        .output()
        .ok()?;
    (out.status.success() && !out.stdout.is_empty()).then_some(out.stdout)
}

fn ffmpeg_png(ffmpeg: &Path, src: &Path) -> Option<Vec<u8>> {
    let vf = format!("scale={SIZE}:{SIZE}:force_original_aspect_ratio=increase,crop={SIZE}:{SIZE}");
    // Un segundo dentro del vídeo suele evitar el fotograma negro inicial; si el vídeo es más
    // corto se reintenta desde el principio.
    for seek in [Some("1"), None] {
        let mut c = quiet(ffmpeg);
        c.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
        if let Some(s) = seek {
            c.args(["-ss", s]);
        }
        let out = c
            .arg("-i")
            .arg(src)
            .args([
                "-frames:v",
                "1",
                "-vf",
                &vf,
                "-f",
                "image2pipe",
                "-c:v",
                "png",
                "-",
            ])
            .output()
            .ok()?;
        if out.status.success() && !out.stdout.is_empty() {
            return Some(out.stdout);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("forja-thumbs-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn image_thumbnail_is_square_and_small() {
        let d = dir("img");
        let p = d.join("a.png");
        image::RgbaImage::from_pixel(400, 100, image::Rgba([200, 50, 10, 255]))
            .save(&p)
            .unwrap();
        let req = Request {
            id: 1,
            path: p,
            ext: "png".into(),
            category: Category::Image,
            ffmpeg: None,
            magick: None,
        };
        let t = make(&req).expect("miniatura");
        assert_eq!(t.size, [96, 96]);
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn broken_or_unsupported_files_give_none() {
        let d = dir("bad");
        let p = d.join("roto.png");
        std::fs::write(&p, b"no es una imagen").unwrap();
        let req = Request {
            id: 1,
            path: p.clone(),
            ext: "png".into(),
            category: Category::Image,
            ffmpeg: None,
            magick: None,
        };
        assert!(make(&req).is_none());
        let req = Request {
            id: 2,
            path: p,
            ext: "mp3".into(),
            category: Category::Audio,
            ffmpeg: None,
            magick: None,
        };
        assert!(make(&req).is_none());
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn video_thumbnail_with_real_ffmpeg() {
        let tools = forja_core::Tools::discover();
        let Some(ff) = tools.ffmpeg.clone() else {
            return;
        };
        let d = dir("vid");
        let p = d.join("v.mp4");
        let st = Command::new(&ff)
            .args([
                "-hide_banner",
                "-loglevel",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=320x180:rate=10:duration=2",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&p)
            .status()
            .unwrap();
        assert!(st.success());
        let req = Request {
            id: 1,
            path: p,
            ext: "mp4".into(),
            category: Category::Video,
            ffmpeg: Some(ff),
            magick: None,
        };
        assert_eq!(make(&req).expect("miniatura de vídeo").size, [96, 96]);
        let _ = std::fs::remove_dir_all(d);
    }
}
