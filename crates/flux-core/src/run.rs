//! Reparto de conversiones entre motores y construcción de las órdenes externas.

use crate::{
    format::cross_category_ok, native, tools::command, Category, Engine, Error, Format, Options,
    Result, Tools, VIDEO_PRESETS,
};
use std::{
    ffi::OsString,
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::Stdio,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc,
    },
    time::Duration,
};

/// Motores que se prueban, por orden, según el tipo de conversión.
fn preference(from: Format, to: Format) -> &'static [Engine] {
    use Category::*;
    use Engine::*;
    match (from.category(), to.category()) {
        (Image, Image) => &[Magick, Native, Ffmpeg],
        (Image, Document) => &[Magick],
        (Video, _) | (_, Video) | (Audio, _) => &[Ffmpeg, Native],
        _ => &[Pandoc, Native],
    }
}

/// Motores que pueden hacer la conversión `from → to` con las herramientas disponibles, por orden
/// de preferencia. Si el primero falla se prueba el siguiente.
pub fn engines_for(tools: &Tools, from: Format, to: Format) -> Vec<Engine> {
    if from == to {
        return Vec::new();
    }
    if from.category() != to.category() && !cross_category_ok(from, to) {
        return Vec::new();
    }
    preference(from, to)
        .iter()
        .copied()
        .filter(|&e| {
            tools.engine_reads(e, from)
                && tools.engine_writes(e, to)
                && (e != Engine::Native || native::supports(from, to))
        })
        .collect()
}

/// Motor que haría la conversión `from → to` con las herramientas disponibles, si hay alguno.
pub fn engine_for(tools: &Tools, from: Format, to: Format) -> Option<Engine> {
    engines_for(tools, from, to).into_iter().next()
}

/// Permite cancelar una conversión en marcha desde otro hilo. Es barato de clonar.
#[derive(Debug, Clone, Default)]
pub struct CancelToken(Arc<AtomicBool>);

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.0.load(Ordering::SeqCst)
    }
}

/// Formatos a los que se puede convertir `from` con las herramientas disponibles.
pub fn targets(tools: &Tools, from: Format) -> Vec<Format> {
    Format::all()
        .filter(|&to| engine_for(tools, from, to).is_some())
        .collect()
}

/// Convierte el archivo `src` y deja el resultado en `dst`.
///
/// El resultado se escribe primero en un archivo temporal junto a `dst`, así que un fallo nunca deja
/// un archivo a medias ni pisa uno existente por error.
pub fn convert_file(
    tools: &Tools,
    src: &Path,
    from: Format,
    to: Format,
    opts: &Options,
    dst: &Path,
) -> Result<()> {
    convert_file_ctl(tools, src, from, to, opts, dst, &CancelToken::new()).map(|_| ())
}

/// Como [`convert_file`], pero cancelable y con respaldo: si el primer motor falla se prueba el
/// siguiente compatible. Devuelve el motor que terminó el trabajo.
pub fn convert_file_ctl(
    tools: &Tools,
    src: &Path,
    from: Format,
    to: Format,
    opts: &Options,
    dst: &Path,
    cancel: &CancelToken,
) -> Result<Engine> {
    let engines = engines_for(tools, from, to);
    if engines.is_empty() {
        return Err(Error::Unsupported { from, to });
    }
    if let Some(dir) = dst.parent().filter(|d| !d.as_os_str().is_empty()) {
        fs::create_dir_all(dir).map_err(Error::io)?;
    }
    let mut first_err = None;
    for engine in engines {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        match run_engine(tools, engine, src, from, to, opts, dst, cancel) {
            Ok(()) => return Ok(engine),
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(e) => {
                first_err.get_or_insert(e);
            }
        }
    }
    Err(first_err.expect("había al menos un motor"))
}

#[allow(clippy::too_many_arguments)]
fn run_engine(
    tools: &Tools,
    engine: Engine,
    src: &Path,
    from: Format,
    to: Format,
    opts: &Options,
    dst: &Path,
    cancel: &CancelToken,
) -> Result<()> {
    if engine == Engine::Native {
        let data = fs::read(src).map_err(Error::io)?;
        let out = native::convert_bytes(&data, from, to, opts)?;
        return fs::write(dst, out).map_err(Error::io);
    }

    let tmp = temp_sibling(dst, to.out_ext());
    // pandoc no lee PDF: se extrae el texto primero y pandoc parte de ese texto.
    let mut pdf_text_file: Option<PathBuf> = None;
    let (src, from) = if engine == Engine::Pandoc && from.ext() == "pdf" {
        let data = fs::read(src).map_err(Error::io)?;
        let text = native::pdf_text(&data, from)?;
        let txt = Format::from_extension("txt").expect("txt está en el catálogo");
        let file = temp_sibling(dst, "txt");
        fs::write(&file, text).map_err(Error::io)?;
        pdf_text_file = Some(file.clone());
        (file, txt)
    } else {
        (src.to_path_buf(), from)
    };
    let src = src.as_path();
    let result = run_tool(tools, engine, src, from, to, opts, &tmp, dst, cancel);
    if let Some(f) = pdf_text_file {
        let _ = fs::remove_file(f);
    }
    result
}

#[allow(clippy::too_many_arguments)]
fn run_tool(
    tools: &Tools,
    engine: Engine,
    src: &Path,
    from: Format,
    to: Format,
    opts: &Options,
    tmp: &Path,
    dst: &Path,
    cancel: &CancelToken,
) -> Result<()> {
    let tmp = tmp.to_path_buf();
    let (program, args) = match engine {
        Engine::Ffmpeg => (tools.ffmpeg.clone(), ffmpeg_args(from, to, src, &tmp, opts)),
        Engine::Magick => (tools.magick.clone(), magick_args(from, to, src, &tmp, opts)),
        Engine::Pandoc => (tools.pandoc.clone(), pandoc_args(from, to, src, &tmp)),
        Engine::Native => unreachable!(),
    };
    let program = program.expect("engines_for solo elige herramientas presentes");

    let mut child = command(&program)
        .args(&args)
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| Error::Tool {
            engine: engine.label(),
            msg: format!("no se pudo ejecutar: {e}"),
        })?;
    // La salida de error se lee en otro hilo para que el proceso nunca se bloquee al llenarse.
    let mut stderr_pipe = child.stderr.take();
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(p) = stderr_pipe.as_mut() {
            let _ = p.read_to_end(&mut buf);
        }
        buf
    });
    let status = loop {
        if cancel.is_cancelled() {
            let _ = child.kill();
            let _ = child.wait();
            let _ = reader.join();
            let _ = fs::remove_file(&tmp);
            return Err(Error::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => std::thread::sleep(Duration::from_millis(40)),
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                return Err(Error::io(e));
            }
        }
    };
    let stderr = reader.join().unwrap_or_default();
    let produced = fs::metadata(&tmp).map(|m| m.len() > 0).unwrap_or(false);
    if !status.success() || !produced {
        let _ = fs::remove_file(&tmp);
        return Err(Error::Tool {
            engine: engine.label(),
            msg: tail(&String::from_utf8_lossy(&stderr)),
        });
    }
    fs::rename(&tmp, dst).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        Error::io(e)
    })
}

fn temp_sibling(dst: &Path, ext: &str) -> PathBuf {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let name = format!(".flux-{}-{n}.{ext}", std::process::id());
    dst.parent()
        .map(|d| d.join(&name))
        .unwrap_or_else(|| PathBuf::from(name))
}

/// Últimas líneas de la salida de error de una herramienta, para mostrarlas al usuario.
fn tail(stderr: &str) -> String {
    if stderr.contains("matches no streams") || stderr.contains("Stream map") {
        return "el archivo no contiene la pista necesaria (por ejemplo, un vídeo sin audio)"
            .into();
    }
    if stderr.contains("Invalid data found when processing input") {
        return "el archivo está dañado o no es del formato que indica su extensión".into();
    }
    let lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    let start = lines.len().saturating_sub(4);
    let mut msg = lines[start..].join(" / ");
    if msg.is_empty() {
        msg = "la herramienta terminó con error sin dar detalles".into();
    }
    if msg.chars().count() > 400 {
        msg = msg.chars().take(400).collect::<String>() + "…";
    }
    msg
}

// ---------------------------------------------------------------------------------------------
// Argumentos
// ---------------------------------------------------------------------------------------------

fn os(parts: &[&str]) -> Vec<OsString> {
    parts.iter().map(OsString::from).collect()
}

/// Códecs (vídeo, audio) por contenedor. `"none"` = el contenedor no lleva ese flujo.
fn video_codecs(ext: &str) -> (&'static str, &'static str) {
    match ext {
        "mp4" | "mkv" | "mov" | "mts" | "ts" | "m2ts" | "flv" | "f4v" | "m4v" | "3gp" | "3g2"
        | "nut" => ("libx264", "aac"),
        "wmv" | "asf" => ("wmv2", "wmav2"),
        "webm" => ("libvpx-vp9", "libopus"),
        "ogv" | "ogx" => ("libtheora", "libvorbis"),
        "avi" | "divx" => ("mpeg4", "libmp3lame"),
        "mpg" | "vob" => ("mpeg2video", "mp2"),
        "mxf" | "gxf" => ("mpeg2video", "pcm_s16le"),
        "h264" => ("libx264", "none"),
        "swf" => ("flv1", "libmp3lame"),
        "amv" => ("amv", "adpcm_ima_amv"),
        "ivf" => ("libvpx", "none"),
        "y4m" => ("rawvideo", "none"),
        _ => ("libx264", "aac"),
    }
}

fn audio_codec(ext: &str) -> Option<&'static str> {
    Some(match ext {
        "mp3" => "libmp3lame",
        "flac" => "flac",
        "wav" => "pcm_s16le",
        "ogg" => "libvorbis",
        "opus" => "libopus",
        "aac" | "m4a" | "m4b" => "aac",
        "alac" => "alac",
        "wma" => "wmav2",
        "aiff" | "aifc" | "au" => "pcm_s16be",
        "voc" => "pcm_u8",
        "tta" => "tta",
        "ac3" => "ac3",
        "mp2" => "mp2",
        _ => return None,
    })
}

fn is_lossy_audio(codec: &str) -> bool {
    matches!(
        codec,
        "libmp3lame" | "libvorbis" | "libopus" | "aac" | "wmav2" | "ac3" | "mp2"
    )
}

/// Mapea una calidad 1-100 a la escala 2-31 de `-q:v` (menor = mejor).
fn qscale(quality: u8) -> String {
    let q = quality.clamp(1, 100) as f32;
    (2.0 + (100.0 - q) * 29.0 / 99.0).round().to_string()
}

pub(crate) fn ffmpeg_args(
    from: Format,
    to: Format,
    src: &Path,
    dst: &Path,
    o: &Options,
) -> Vec<OsString> {
    let mut a = os(&["-hide_banner", "-loglevel", "error", "-nostdin", "-y"]);
    if matches!(from.ext(), "ts" | "mts" | "m2ts" | "flv" | "nut") {
        a.extend(os(&["-fflags", "+genpts"]));
    }
    a.push("-i".into());
    a.push(src.into());

    let te = to.ext();
    match to.category() {
        Category::Audio => {
            a.extend(os(&["-vn", "-map", "0:a:0"]));
            if let Some(codec) = audio_codec(te) {
                a.extend(os(&["-c:a", codec]));
                if is_lossy_audio(codec) {
                    a.extend(os(&["-b:a", &format!("{}k", o.audio_kbps.clamp(32, 512))]));
                }
            }
            audio_extras(&mut a, o);
            if te == "m4b" {
                a.extend(os(&["-f", "ipod"]));
            }
        }
        Category::Video => {
            let (mut vc, ac) = video_codecs(te);
            vc = forced_video_codec(te, vc, &o.video_codec);
            a.extend(os(&["-map", "0:v:0", "-map", "0:a:0?", "-c:v", vc]));
            let crf = o.video_crf.min(51);
            let by_bitrate = o.video_kbps > 0;
            let preset = if VIDEO_PRESETS.contains(&o.video_preset.as_str()) {
                o.video_preset.as_str()
            } else {
                "medium"
            };
            match vc {
                "libx264" | "libx265" => {
                    a.extend(os(&["-preset", preset]));
                    if by_bitrate {
                        a.extend(os(&["-b:v", &format!("{}k", o.video_kbps)]));
                    } else {
                        a.extend(os(&["-crf", &crf.to_string()]));
                    }
                    a.extend(os(&["-pix_fmt", "yuv420p"]));
                    if vc == "libx265" && matches!(te, "mp4" | "mov" | "m4v") {
                        a.extend(os(&["-tag:v", "hvc1"]));
                    }
                }
                "libvpx-vp9" => {
                    if by_bitrate {
                        a.extend(os(&["-b:v", &format!("{}k", o.video_kbps)]));
                    } else {
                        a.extend(os(&[
                            "-crf",
                            &(crf as u32 + 7).min(63).to_string(),
                            "-b:v",
                            "0",
                        ]));
                    }
                    a.extend(os(&["-row-mt", "1", "-pix_fmt", "yuv420p"]));
                }
                "mpeg4" | "mpeg2video" | "wmv2" | "flv1" | "libtheora" => {
                    if by_bitrate {
                        a.extend(os(&["-b:v", &format!("{}k", o.video_kbps)]));
                    } else {
                        let q = 2 + crf as u32 * 29 / 51;
                        a.extend(os(&["-q:v", &q.to_string()]));
                    }
                }
                _ => {}
            }
            // Casi todos los códecs (H.264, VP9, WMV, MPEG…) exigen dimensiones pares.
            a.extend(os(&["-vf", &video_scale(o)]));
            if o.video_fps > 0 {
                a.extend(os(&["-r", &o.video_fps.clamp(1, 240).to_string()]));
            }
            audio_extras(&mut a, o);
            if ac == "none" {
                a.push("-an".into());
            } else {
                a.extend(os(&["-c:a", ac]));
                if is_lossy_audio(ac) {
                    a.extend(os(&["-b:a", &format!("{}k", o.audio_kbps.clamp(32, 512))]));
                }
            }
            match te {
                "divx" => a.extend(os(&["-f", "avi"])),
                "ogx" => a.extend(os(&["-f", "ogg"])),
                "h264" => a.extend(os(&["-f", "h264"])),
                "y4m" => a.extend(os(&["-f", "yuv4mpegpipe", "-pix_fmt", "yuv420p"])),
                "ivf" => a.extend(os(&["-auto-alt-ref", "0"])),
                "swf" => a.extend(os(&["-ar", "44100"])),
                "mxf" => a.extend(os(&[
                    "-timecode",
                    "00:00:00:00",
                    "-g",
                    "128",
                    "-ar",
                    "48000",
                    "-strict",
                    "unofficial",
                ])),
                "mp4" | "mov" | "m4v" | "3gp" | "3g2" | "f4v" => {
                    a.extend(os(&["-movflags", "+faststart"]))
                }
                _ => {}
            }
        }
        Category::Image => {
            // De vídeo (o imagen animada) a imagen: animación o un solo fotograma.
            let from_video = from.category() == Category::Video;
            let mut chain: Vec<String> = Vec::new();
            if from_video {
                chain.push(format!("fps={}", o.anim_fps.clamp(1, 60)));
            }
            if o.anim_width > 0 {
                chain.push(format!("scale=min({}\\,iw):-2:flags=lanczos", o.anim_width));
            }
            let vf = chain.join(",");
            match te {
                "gif" => {
                    let head = if vf.is_empty() {
                        String::new()
                    } else {
                        format!("{vf},")
                    };
                    a.extend(os(&[
                        "-an",
                        "-filter_complex",
                        &format!("{head}split[s0][s1];[s0]palettegen[p];[s1][p]paletteuse"),
                        "-loop",
                        "0",
                    ]));
                }
                "webp" => {
                    a.push("-an".into());
                    if !vf.is_empty() {
                        a.extend(os(&["-vf", &vf]));
                    }
                    a.extend(os(&[
                        "-c:v",
                        "libwebp",
                        "-loop",
                        "0",
                        "-q:v",
                        &o.quality.clamp(1, 100).to_string(),
                    ]));
                }
                "apng" => {
                    a.push("-an".into());
                    if !vf.is_empty() {
                        a.extend(os(&["-vf", &vf]));
                    }
                    a.extend(os(&["-plays", "0", "-f", "apng"]));
                }
                _ => {
                    a.extend(os(&["-an", "-frames:v", "1"]));
                    if te == "jpg" {
                        a.extend(os(&["-q:v", &qscale(o.quality)]));
                    }
                }
            }
        }
        Category::Document | Category::Data => {}
    }
    if o.strip_metadata {
        a.extend(os(&["-map_metadata", "-1"]));
    }
    a.push(dst.into());
    a
}

/// Frecuencia de muestreo y canales pedidos por el usuario.
fn audio_extras(a: &mut Vec<OsString>, o: &Options) {
    if o.sample_rate > 0 {
        a.extend(os(&["-ar", &o.sample_rate.to_string()]));
    }
    if o.channels > 0 {
        a.extend(os(&["-ac", &o.channels.min(8).to_string()]));
    }
}

/// Códec de vídeo forzado por el usuario, solo si el contenedor lo admite.
fn forced_video_codec(ext: &str, default: &'static str, wanted: &str) -> &'static str {
    match (wanted, ext) {
        ("h264", "mp4" | "mkv" | "mov" | "m4v" | "ts" | "mts" | "m2ts" | "flv") => "libx264",
        ("h265", "mp4" | "mkv" | "mov" | "m4v" | "ts" | "mts" | "m2ts") => "libx265",
        ("vp9", "mkv" | "webm") => "libvpx-vp9",
        _ => default,
    }
}

fn even(n: u32) -> u32 {
    (n.max(2) / 2) * 2
}

/// Filtro `scale` del vídeo: tamaño pedido o, si no, solo forzar dimensiones pares.
fn video_scale(o: &Options) -> String {
    match (o.video_width, o.video_height) {
        (0, 0) => "scale=trunc(iw/2)*2:trunc(ih/2)*2".into(),
        (w, 0) => format!("scale={}:-2", even(w)),
        (0, h) => format!("scale=-2:{}", even(h)),
        (w, h) => format!("scale={}:{}", even(w), even(h)),
    }
}

/// Formatos de salida que admiten varios fotogramas/páginas. Para el resto se toma solo el primero.
fn is_multi_frame(ext: &str) -> bool {
    matches!(
        ext,
        "gif"
            | "webp"
            | "apng"
            | "tiff"
            | "avif"
            | "jxl"
            | "mng"
            | "psd"
            | "miff"
            | "pdf"
            | "ico"
            | "cur"
    )
}

fn lacks_alpha(ext: &str) -> bool {
    matches!(ext, "jpg" | "bmp" | "ppm" | "pgm" | "pbm" | "pfm" | "pdf")
}

fn is_lossy_image(ext: &str) -> bool {
    matches!(
        ext,
        "jpg" | "webp" | "avif" | "heic" | "jxl" | "jp2" | "j2k" | "jpc" | "jpm"
    )
}

pub(crate) fn magick_args(
    from: Format,
    to: Format,
    src: &Path,
    dst: &Path,
    o: &Options,
) -> Vec<OsString> {
    let (fe, te) = (from.ext(), to.ext());
    let mut a: Vec<OsString> = Vec::new();

    if lacks_alpha(te) {
        a.extend(os(&["-background", "white"]));
    } else if matches!(fe, "svg" | "svgz") {
        a.extend(os(&["-background", "none"]));
    }
    if matches!(fe, "svg" | "svgz") {
        a.extend(os(&["-density", "192"]));
    }

    let mut input = OsString::from(src);
    if !is_multi_frame(te) {
        input.push("[0]");
    }
    a.push(input);
    a.push("-auto-orient".into());
    if o.strip_metadata {
        a.push("-strip".into());
    }

    if lacks_alpha(te) || !o.keep_alpha {
        a.extend(os(&[
            "-background",
            "white",
            "-alpha",
            "remove",
            "-alpha",
            "off",
        ]));
    }
    if matches!(te, "ico" | "cur") {
        if o.ico_size > 0 {
            let n = o.ico_size.clamp(8, 512);
            a.extend(os(&[
                "-resize",
                &format!("{n}x{n}"),
                "-background",
                "none",
                "-gravity",
                "center",
                "-extent",
                &format!("{n}x{n}"),
            ]));
        } else {
            a.extend(os(&["-resize", "256x256>"]));
        }
    } else {
        magick_resize(&mut a, o);
    }
    match o.color_space.as_str() {
        "srgb" => a.extend(os(&["-colorspace", "sRGB"])),
        "cmyk" if matches!(te, "jpg" | "tiff" | "psd" | "pdf") => {
            a.extend(os(&["-colorspace", "CMYK"]))
        }
        "gray" => a.extend(os(&["-colorspace", "Gray"])),
        "lab" if matches!(te, "tiff" | "miff") => a.extend(os(&["-colorspace", "Lab"])),
        "xyz" if matches!(te, "tiff" | "miff") => a.extend(os(&["-colorspace", "XYZ"])),
        _ => {}
    }
    if matches!(o.color_depth, 8 | 16) {
        a.extend(os(&["-depth", &o.color_depth.to_string()]));
    }
    if is_lossy_image(te) {
        a.extend(os(&["-quality", &o.quality.clamp(1, 100).to_string()]));
    }
    a.push(dst.into());
    a
}

fn magick_resize(a: &mut Vec<OsString>, o: &Options) {
    let (w, h) = (o.img_width, o.img_height);
    if w == 0 && h == 0 {
        return;
    }
    let dim = |n: u32| if n == 0 { String::new() } else { n.to_string() };
    let geo = format!("{}x{}", dim(w), dim(h));
    match (o.resize_mode.as_str(), w > 0 && h > 0) {
        ("cover", true) => a.extend(os(&[
            "-resize",
            &format!("{geo}^"),
            "-gravity",
            "center",
            "-extent",
            &geo,
        ])),
        ("stretch", true) => a.extend(os(&["-resize", &format!("{geo}!")])),
        _ => a.extend(os(&["-resize", &geo])),
    }
}

fn pandoc_reader(ext: &str) -> &'static str {
    match ext {
        // Un PDF llega a pandoc ya convertido a texto (ver `run_engine`).
        "md" | "txt" | "pdf" => "markdown",
        "tex" => "latex",
        "typ" => "typst",
        "docx" => "docx",
        "html" => "html",
        "rtf" => "rtf",
        "csv" => "csv",
        "tsv" => "tsv",
        "rst" => "rst",
        "epub" => "epub",
        "odt" => "odt",
        "docbook" => "docbook",
        "ipynb" => "ipynb",
        "opml" => "opml",
        "org" => "org",
        "fb2" => "fb2",
        "man" => "man",
        "jats" => "jats",
        other => unreachable!("pandoc no lee {other}"),
    }
}

fn pandoc_writer(ext: &str) -> &'static str {
    match ext {
        "md" => "gfm",
        "txt" => "plain",
        "tex" => "latex",
        "typ" => "typst",
        "adoc" => "asciidoc",
        "docx" => "docx",
        "html" => "html",
        "rtf" => "rtf",
        "rst" => "rst",
        "epub" => "epub",
        "odt" => "odt",
        "docbook" => "docbook",
        "ipynb" => "ipynb",
        "opml" => "opml",
        "org" => "org",
        "fb2" => "fb2",
        "man" => "man",
        "jats" => "jats",
        other => unreachable!("pandoc no escribe {other}"),
    }
}

pub(crate) fn pandoc_args(from: Format, to: Format, src: &Path, dst: &Path) -> Vec<OsString> {
    let writer = pandoc_writer(to.ext());
    let mut a = os(&["-f", pandoc_reader(from.ext()), "-t", writer]);
    if matches!(
        writer,
        "html" | "epub" | "latex" | "rtf" | "docbook" | "jats" | "typst"
    ) {
        a.push("-s".into());
    }
    if matches!(writer, "html" | "epub") {
        let title = src
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "documento".into());
        a.extend(os(&["--metadata", &format!("title={title}")]));
    }
    if matches!(writer, "gfm" | "plain") {
        a.push("--wrap=none".into());
    }
    // Para resolver imágenes enlazadas con ruta relativa.
    if let Some(dir) = src.parent().filter(|d| !d.as_os_str().is_empty()) {
        a.push("--resource-path".into());
        a.push(dir.into());
    }
    a.push(src.into());
    a.push("-o".into());
    a.push(dst.into());
    a
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(ext: &str) -> Format {
        Format::from_extension(ext).unwrap_or_else(|| panic!("{ext} no está en el catálogo"))
    }
    fn strs(v: Vec<OsString>) -> Vec<String> {
        v.into_iter()
            .map(|s| s.to_string_lossy().into_owned())
            .collect()
    }
    fn contains_seq(v: &[String], seq: &[&str]) -> bool {
        v.windows(seq.len())
            .any(|w| w.iter().zip(seq).all(|(a, b)| a == b))
    }
    fn all_tools() -> Tools {
        Tools {
            ffmpeg: Some("ffmpeg".into()),
            magick: Some("magick".into()),
            pandoc: Some("pandoc".into()),
            ..Tools::default()
        }
    }

    #[test]
    fn engine_choice_follows_available_tools() {
        let none = Tools::none();
        assert_eq!(engine_for(&none, f("png"), f("jpg")), Some(Engine::Native));
        assert_eq!(engine_for(&none, f("mp4"), f("mp3")), None);
        assert_eq!(engine_for(&none, f("png"), f("avif")), None);
        assert_eq!(engine_for(&none, f("md"), f("docx")), None);
        assert_eq!(
            engine_for(&none, f("html"), f("md")),
            None,
            "el nativo no sabe html→md"
        );

        let all = all_tools();
        assert_eq!(engine_for(&all, f("png"), f("jpg")), Some(Engine::Magick));
        assert_eq!(engine_for(&all, f("mp4"), f("mp3")), Some(Engine::Ffmpeg));
        assert_eq!(engine_for(&all, f("mp4"), f("gif")), Some(Engine::Ffmpeg));
        assert_eq!(engine_for(&all, f("gif"), f("mp4")), Some(Engine::Ffmpeg));
        assert_eq!(engine_for(&all, f("mp3"), f("ogg")), Some(Engine::Ffmpeg));
        assert_eq!(engine_for(&all, f("md"), f("docx")), Some(Engine::Pandoc));
        assert_eq!(engine_for(&all, f("csv"), f("html")), Some(Engine::Pandoc));
        assert_eq!(engine_for(&all, f("png"), f("pdf")), Some(Engine::Magick));
        assert_eq!(engine_for(&all, f("json"), f("yaml")), Some(Engine::Native));
        // Combinaciones sin sentido
        assert_eq!(engine_for(&all, f("mp3"), f("mp4")), None);
        assert_eq!(engine_for(&all, f("png"), f("mp3")), None);
        assert_eq!(engine_for(&all, f("docx"), f("png")), None);
        assert_eq!(engine_for(&all, f("png"), f("png")), None);
    }

    #[test]
    fn jpeg_alias_is_same_format() {
        assert_eq!(f("jpeg"), f("jpg"));
        assert_eq!(f("JPG"), f("jpg"));
        assert_eq!(f(".yml"), f("yaml"));
    }

    #[test]
    fn every_reachable_pair_builds_arguments() {
        // Recorre todo el catálogo: ninguna combinación ofrecida puede hacer `panic!`.
        let tools = all_tools();
        let o = Options::default();
        let (src, dst) = (Path::new("/in/a.x"), Path::new("/out/b.y"));
        let mut pairs = 0;
        for from in Format::all() {
            for to in targets(&tools, from) {
                pairs += 1;
                match engine_for(&tools, from, to).unwrap() {
                    Engine::Ffmpeg => drop(ffmpeg_args(from, to, src, dst, &o)),
                    Engine::Magick => drop(magick_args(from, to, src, dst, &o)),
                    Engine::Pandoc => drop(pandoc_args(from, to, src, dst)),
                    Engine::Native => assert!(native::supports(from, to)),
                }
            }
        }
        assert!(
            pairs > 5000,
            "se esperaban miles de combinaciones, hay {pairs}"
        );
    }

    #[test]
    fn ffmpeg_audio_args() {
        let o = Options {
            audio_kbps: 256,
            ..Options::default()
        };
        let a = strs(ffmpeg_args(
            f("mp4"),
            f("mp3"),
            Path::new("in.mp4"),
            Path::new("out.mp3"),
            &o,
        ));
        assert!(contains_seq(&a, &["-i", "in.mp4"]));
        assert!(a.contains(&"-vn".to_string()));
        assert!(contains_seq(&a, &["-c:a", "libmp3lame", "-b:a", "256k"]));
        assert_eq!(a.last().unwrap(), "out.mp3");

        let flac = strs(ffmpeg_args(
            f("wav"),
            f("flac"),
            Path::new("a.wav"),
            Path::new("a.flac"),
            &o,
        ));
        assert!(!flac.contains(&"-b:a".to_string()), "FLAC no lleva bitrate");
    }

    #[test]
    fn ffmpeg_video_and_animation_args() {
        let o = Options {
            video_crf: 20,
            anim_fps: 10,
            anim_width: 320,
            ..Options::default()
        };
        let mp4 = strs(ffmpeg_args(
            f("mkv"),
            f("mp4"),
            Path::new("a.mkv"),
            Path::new("a.mp4"),
            &o,
        ));
        assert!(contains_seq(
            &mp4,
            &["-c:v", "libx264", "-preset", "medium", "-crf", "20"]
        ));
        assert!(
            mp4.iter().any(|s| s.contains("trunc(iw/2)*2")),
            "dimensiones pares"
        );
        assert!(
            contains_seq(&mp4, &["-map", "0:a:0?"]),
            "el audio es opcional"
        );

        let gif = strs(ffmpeg_args(
            f("mp4"),
            f("gif"),
            Path::new("a.mp4"),
            Path::new("a.gif"),
            &o,
        ));
        let graph = gif
            .iter()
            .find(|s| s.contains("palettegen"))
            .expect("usa paleta");
        assert!(graph.starts_with("fps=10,scale=min(320\\,iw):-2"));

        let png = strs(ffmpeg_args(
            f("mp4"),
            f("png"),
            Path::new("a.mp4"),
            Path::new("a.png"),
            &o,
        ));
        assert!(contains_seq(&png, &["-frames:v", "1"]));

        let webm = strs(ffmpeg_args(
            f("mp4"),
            f("webm"),
            Path::new("a.mp4"),
            Path::new("a.webm"),
            &o,
        ));
        assert!(contains_seq(&webm, &["-c:v", "libvpx-vp9"]));
        assert!(contains_seq(&webm, &["-c:a", "libopus"]));
    }

    #[test]
    fn magick_args_handle_alpha_and_frames() {
        let o = Options {
            quality: 70,
            ..Options::default()
        };
        let jpg = strs(magick_args(
            f("png"),
            f("jpg"),
            Path::new("a.png"),
            Path::new("a.jpg"),
            &o,
        ));
        assert!(contains_seq(&jpg, &["-background", "white"]));
        assert!(contains_seq(&jpg, &["-alpha", "remove", "-alpha", "off"]));
        assert!(contains_seq(&jpg, &["-quality", "70"]));
        assert!(
            jpg.contains(&"a.png[0]".to_string()),
            "solo el primer fotograma"
        );

        let gif = strs(magick_args(
            f("webp"),
            f("gif"),
            Path::new("a.webp"),
            Path::new("a.gif"),
            &o,
        ));
        assert!(
            gif.contains(&"a.webp".to_string()),
            "las animaciones se conservan"
        );

        let ico = strs(magick_args(
            f("png"),
            f("ico"),
            Path::new("a.png"),
            Path::new("a.ico"),
            &o,
        ));
        assert!(contains_seq(&ico, &["-resize", "256x256>"]));

        let svg = strs(magick_args(
            f("svg"),
            f("png"),
            Path::new("a.svg"),
            Path::new("a.png"),
            &o,
        ));
        assert!(contains_seq(&svg, &["-density", "192"]));
    }

    #[test]
    fn pandoc_args_choose_readers_and_writers() {
        let a = strs(pandoc_args(
            f("md"),
            f("html"),
            Path::new("/d/nota.md"),
            Path::new("/o/nota.html"),
        ));
        assert!(contains_seq(&a, &["-f", "markdown", "-t", "html", "-s"]));
        assert!(a.contains(&"title=nota".to_string()));
        let t = strs(pandoc_args(
            f("tex"),
            f("docx"),
            Path::new("a.tex"),
            Path::new("a.docx"),
        ));
        assert!(contains_seq(&t, &["-f", "latex", "-t", "docx"]));
    }

    #[test]
    fn friendly_messages_for_common_failures() {
        assert!(tail("Stream map '0:a:0' matches no streams.").contains("sin audio"));
        assert!(tail("x: Invalid data found when processing input").contains("dañado"));
    }

    #[test]
    fn silent_containers_do_not_offer_audio_extraction() {
        let tools = all_tools();
        assert_eq!(engine_for(&tools, f("ivf"), f("mp3")), None);
        assert_eq!(engine_for(&tools, f("mp4"), f("mp3")), Some(Engine::Ffmpeg));
    }

    #[test]
    fn tail_keeps_only_the_useful_end() {
        let msg = tail("a\n\nb\nc\nd\ne\nf\n");
        assert_eq!(msg, "c / d / e / f");
        assert!(tail("").contains("sin dar detalles"));
    }

    #[test]
    fn advanced_options_reach_the_command_lines() {
        let o = Options {
            img_width: 800,
            img_height: 600,
            resize_mode: "cover".into(),
            color_space: "gray".into(),
            color_depth: 8,
            keep_alpha: false,
            strip_metadata: true,
            ..Options::default()
        };
        let m = strs(magick_args(
            f("png"),
            f("webp"),
            Path::new("a.png"),
            Path::new("a.webp"),
            &o,
        ));
        assert!(contains_seq(
            &m,
            &["-resize", "800x600^", "-gravity", "center", "-extent", "800x600"]
        ));
        assert!(contains_seq(&m, &["-colorspace", "Gray"]));
        assert!(contains_seq(&m, &["-depth", "8"]));
        assert!(m.contains(&"-strip".to_string()) && m.contains(&"remove".to_string()));
        let one = Options {
            img_width: 300,
            ..Options::default()
        };
        let m = strs(magick_args(
            f("png"),
            f("jpg"),
            Path::new("a.png"),
            Path::new("a.jpg"),
            &one,
        ));
        assert!(contains_seq(&m, &["-resize", "300x"]));

        let v = Options {
            video_preset: "ultrafast".into(),
            video_fps: 24,
            video_width: 1281,
            video_kbps: 2500,
            video_codec: "h265".into(),
            sample_rate: 48000,
            channels: 1,
            strip_metadata: true,
            ..Options::default()
        };
        let a = strs(ffmpeg_args(
            f("mkv"),
            f("mp4"),
            Path::new("a.mkv"),
            Path::new("a.mp4"),
            &v,
        ));
        assert!(contains_seq(&a, &["-c:v", "libx265"]));
        assert!(contains_seq(&a, &["-preset", "ultrafast"]));
        assert!(contains_seq(&a, &["-b:v", "2500k"]));
        assert!(contains_seq(&a, &["-vf", "scale=1280:-2"]));
        assert!(contains_seq(&a, &["-r", "24"]));
        assert!(contains_seq(&a, &["-ar", "48000"]) && contains_seq(&a, &["-ac", "1"]));
        assert!(contains_seq(&a, &["-map_metadata", "-1"]));
        // VP9 no cabe en MP4: se ignora la petición.
        let vp9 = Options {
            video_codec: "vp9".into(),
            ..Options::default()
        };
        let a = strs(ffmpeg_args(
            f("mkv"),
            f("mp4"),
            Path::new("a.mkv"),
            Path::new("a.mp4"),
            &vp9,
        ));
        assert!(contains_seq(&a, &["-c:v", "libx264"]));
    }
}
