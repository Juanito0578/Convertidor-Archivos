//! Motor de conversión de Flux.
//!
//! Reparte cada conversión entre varios motores según el tipo de archivo:
//! **ffmpeg** (audio y vídeo), **ImageMagick** (imágenes), **pandoc** (documentos) y un motor
//! **nativo** en Rust puro (datos, y respaldo para lo más habitual cuando no hay herramientas).
//!
//! ```
//! use flux_core::{convert_bytes, Format, Options};
//! let json = Format::from_extension("json").unwrap();
//! let csv = Format::from_extension("csv").unwrap();
//! let out = convert_bytes(br#"[{"a":1,"b":"x"}]"#, json, csv, &Options::default()).unwrap();
//! assert_eq!(String::from_utf8(out).unwrap(), "a,b\n1,x\n");
//! ```

mod catalog;
mod error;
mod format;
mod native;
mod run;
mod tools;

pub use error::{Error, Result};
pub use format::{Category, Engine, Format};
pub use native::convert_bytes;
pub use run::{convert_file, convert_file_ctl, engine_for, engines_for, targets, CancelToken};
pub use tools::Tools;

/// Espacios de color que se pueden pedir a las imágenes (`"auto"` = no tocar).
pub const COLOR_SPACES: &[&str] = &["auto", "srgb", "cmyk", "gray", "lab", "xyz"];
/// Velocidades de codificación de vídeo, de la más lenta (mejor compresión) a la más rápida.
pub const VIDEO_PRESETS: &[&str] = &[
    "veryslow",
    "slower",
    "slow",
    "medium",
    "fast",
    "faster",
    "veryfast",
    "superfast",
    "ultrafast",
];
/// Códecs de vídeo que se pueden forzar (`"auto"` = el habitual del contenedor).
pub const VIDEO_CODECS: &[&str] = &["auto", "h264", "h265", "vp9"];
/// Detalle al vectorizar una imagen (PNG/JPG… a SVG).
pub const VECTOR_MODES: &[&str] = &["bw", "poster", "photo"];
/// Modos de redimensionado de imágenes.
pub const RESIZE_MODES: &[&str] = &["fit", "cover", "stretch"];

/// Ajustes de conversión. Un `0` en una medida significa «como el original».
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Options {
    /// Calidad 1-100 de imágenes con pérdida (JPG, WebP, AVIF…).
    pub quality: u8,
    /// Bitrate de audio con pérdida, en kbps.
    pub audio_kbps: u32,
    /// Calidad de vídeo: 0 (la mejor) a 51 (la peor).
    pub video_crf: u8,
    /// Fotogramas por segundo al convertir un vídeo en GIF/WebP/APNG.
    pub anim_fps: u8,
    /// Ancho máximo en píxeles de los GIF/WebP/APNG animados (0 = original).
    pub anim_width: u32,

    // --- Imagen ---
    /// Ancho/alto de salida de las imágenes (0 = sin cambiar).
    pub img_width: u32,
    pub img_height: u32,
    /// `fit` (caber dentro), `cover` (rellenar y recortar) o `stretch` (deformar).
    pub resize_mode: String,
    /// Uno de [`COLOR_SPACES`].
    pub color_space: String,
    /// Profundidad de color por canal: 0 = original, 8 o 16.
    pub color_depth: u8,
    /// Si es `false`, la transparencia se rellena de blanco.
    pub keep_alpha: bool,
    /// Lado en píxeles del icono (ICO/CUR); 0 = 256 como máximo.
    pub ico_size: u32,
    /// Uno de [`VECTOR_MODES`]: cómo se vectoriza al convertir a SVG.
    pub vector_mode: String,

    // --- Audio (también en la pista de audio de los vídeos) ---
    /// Frecuencia de muestreo en Hz (0 = original).
    pub sample_rate: u32,
    /// Canales (0 = original, 1 = mono, 2 = estéreo).
    pub channels: u8,

    // --- Vídeo ---
    /// Uno de [`VIDEO_PRESETS`].
    pub video_preset: String,
    /// Fotogramas por segundo del vídeo (0 = original).
    pub video_fps: u32,
    /// Resolución de salida del vídeo (0 = original; una sola medida conserva la proporción).
    pub video_width: u32,
    pub video_height: u32,
    /// Bitrate de vídeo en kbps (0 = usar la calidad `video_crf`).
    pub video_kbps: u32,
    /// Uno de [`VIDEO_CODECS`].
    pub video_codec: String,

    // --- Común ---
    /// Eliminar metadatos (EXIF, etiquetas, etc.).
    pub strip_metadata: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            quality: 85,
            audio_kbps: 192,
            video_crf: 23,
            anim_fps: 12,
            anim_width: 480,
            img_width: 0,
            img_height: 0,
            resize_mode: "fit".into(),
            color_space: "auto".into(),
            color_depth: 0,
            keep_alpha: true,
            ico_size: 0,
            vector_mode: "poster".into(),
            sample_rate: 0,
            channels: 0,
            video_preset: "medium".into(),
            video_fps: 0,
            video_width: 0,
            video_height: 0,
            video_kbps: 0,
            video_codec: "auto".into(),
            strip_metadata: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};

    fn f(ext: &str) -> Format {
        Format::from_extension(ext).unwrap()
    }
    fn opts() -> Options {
        Options::default()
    }

    fn sample_png() -> Vec<u8> {
        let img = image::RgbaImage::from_fn(32, 24, |x, y| {
            image::Rgba([x as u8 * 8, y as u8 * 10, 128, 200])
        });
        let mut out = std::io::Cursor::new(Vec::new());
        img.write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn native_images_roundtrip_dimensions() {
        let png = sample_png();
        for to in [
            "jpg", "webp", "gif", "bmp", "tiff", "ico", "qoi", "tga", "ppm",
        ] {
            let out = convert_bytes(&png, f("png"), f(to), &opts())
                .unwrap_or_else(|e| panic!("{to}: {e}"));
            let back = convert_bytes(&out, f(to), f("png"), &opts())
                .unwrap_or_else(|e| panic!("{to} no decodifica: {e}"));
            let img = image::load_from_memory(&back).unwrap();
            assert_eq!((img.width(), img.height()), (32, 24), "{to}");
        }
    }

    #[test]
    fn large_image_to_ico_is_downscaled() {
        let img = image::RgbImage::new(512, 300);
        let mut c = std::io::Cursor::new(Vec::new());
        img.write_to(&mut c, image::ImageFormat::Png).unwrap();
        let ico = convert_bytes(&c.into_inner(), f("png"), f("ico"), &opts()).unwrap();
        let back = image::load_from_memory(&ico).unwrap();
        assert!(back.width() <= 256 && back.height() <= 256);
    }

    #[test]
    fn jpeg_quality_changes_size() {
        let png = sample_png();
        let lo = convert_bytes(
            &png,
            f("png"),
            f("jpg"),
            &Options {
                quality: 10,
                ..opts()
            },
        )
        .unwrap();
        let hi = convert_bytes(
            &png,
            f("png"),
            f("jpg"),
            &Options {
                quality: 95,
                ..opts()
            },
        )
        .unwrap();
        assert!(lo.len() < hi.len());
    }

    #[test]
    fn wav_to_flac_and_back_preserves_samples() {
        let spec = hound::WavSpec {
            channels: 2,
            sample_rate: 44100,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut cur = std::io::Cursor::new(Vec::new());
        let mut w = hound::WavWriter::new(&mut cur, spec).unwrap();
        let mut original = Vec::new();
        for i in 0..8820 {
            let s = ((i as f32 * 0.05).sin() * 12000.0) as i16;
            w.write_sample(s).unwrap();
            w.write_sample(s / 2).unwrap();
            original.push(s);
            original.push(s / 2);
        }
        w.finalize().unwrap();
        let wav = cur.into_inner();

        let flac = convert_bytes(&wav, f("wav"), f("flac"), &opts()).unwrap();
        assert_eq!(&flac[..4], b"fLaC");
        let wav2 = convert_bytes(&flac, f("flac"), f("wav"), &opts()).unwrap();
        let mut r = hound::WavReader::new(std::io::Cursor::new(wav2)).unwrap();
        let decoded: Vec<i16> = r.samples::<i16>().map(|s| s.unwrap()).collect();
        assert_eq!(decoded, original, "FLAC es sin pérdida");
    }

    #[test]
    fn data_conversions() {
        let json = br#"[{"name":"Ana","age":30},{"name":"Luis","age":25,"city":"BCN"}]"#;
        let csv =
            String::from_utf8(convert_bytes(json, f("json"), f("csv"), &opts()).unwrap()).unwrap();
        assert_eq!(csv, "name,age,city\nAna,30,\nLuis,25,BCN\n");

        let tsv =
            String::from_utf8(convert_bytes(json, f("json"), f("tsv"), &opts()).unwrap()).unwrap();
        assert_eq!(tsv, "name\tage\tcity\nAna\t30\t\nLuis\t25\tBCN\n");
        let back = convert_bytes(tsv.as_bytes(), f("tsv"), f("json"), &opts()).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&back).unwrap();
        assert_eq!(v[1]["city"], "BCN");

        let yaml = convert_bytes(json, f("json"), f("yaml"), &opts()).unwrap();
        let j2 = convert_bytes(&yaml, f("yaml"), f("json"), &opts()).unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&j2).unwrap(),
            serde_json::from_slice::<serde_json::Value>(json).unwrap()
        );

        let toml = convert_bytes(
            br#"{"title":"x","owner":{"name":"y"}}"#,
            f("json"),
            f("toml"),
            &opts(),
        )
        .unwrap();
        let t = String::from_utf8(toml).unwrap();
        assert!(t.contains("title = \"x\"") && t.contains("[owner]"));

        // Raíz que es una lista y valores nulos: se envuelven/omiten en lugar de fallar.
        let arr = convert_bytes(
            br#"[{"a":1,"b":null},{"a":2}]"#,
            f("json"),
            f("toml"),
            &opts(),
        )
        .unwrap();
        let t = String::from_utf8(arr).unwrap();
        assert!(
            t.contains("[[data]]") && t.contains("a = 1") && !t.contains("null"),
            "{t}"
        );
        // Tabla antes que valor simple (orden que TOML exige reordenar).
        let t = convert_bytes(
            br#"{"owner":{"n":1},"title":"x"}"#,
            f("json"),
            f("toml"),
            &opts(),
        )
        .unwrap();
        assert!(String::from_utf8(t).unwrap().contains("title"));
    }

    #[test]
    fn native_documents() {
        let html = String::from_utf8(
            convert_bytes(b"# Hola\n\nUn **texto**.", f("md"), f("html"), &opts()).unwrap(),
        )
        .unwrap();
        assert!(html.contains("<h1>Hola</h1>") && html.contains("<strong>texto</strong>"));
        let txt = String::from_utf8(
            convert_bytes(html.as_bytes(), f("html"), f("txt"), &opts()).unwrap(),
        )
        .unwrap();
        assert!(txt.contains("Hola") && txt.contains("Un texto.") && !txt.contains('<'));
    }

    #[test]
    fn unsupported_pair_errors() {
        assert!(matches!(
            convert_bytes(b"x", f("png"), f("mp3"), &opts()),
            Err(Error::Unsupported { .. })
        ));
    }

    #[test]
    fn detect_by_extension_and_magic() {
        assert_eq!(Format::from_extension("JPG"), Some(f("jpg")));
        assert_eq!(Format::from_extension(".md"), Some(f("md")));
        assert_eq!(
            Format::detect("sin_extension", &sample_png()),
            Some(f("png"))
        );
        assert_eq!(Format::detect("raro.zzz", b"%PDF-1.7"), Some(f("pdf")));
        assert_eq!(Format::from_extension("zzz"), None);
    }

    #[test]
    fn catalog_is_consistent() {
        let mut seen = std::collections::HashSet::new();
        let mut shadowed = Vec::new();
        for fm in Format::all() {
            assert!(seen.insert(fm.ext()), "extensión duplicada: {}", fm.ext());
            if Format::from_extension(fm.ext()) != Some(fm) {
                shadowed.push(fm.ext());
            }
        }
        assert!(
            shadowed.is_empty(),
            "entradas del catálogo tapadas por un alias: {shadowed:?}"
        );
        assert!(
            Format::all().count() >= 150,
            "el catálogo debería tener cientos de formatos"
        );
        // Lo básico debe estar siempre, con o sin herramientas.
        let none = Tools::none();
        assert!(targets(&none, f("png")).contains(&f("jpg")));
        assert!(targets(&none, f("json")).contains(&f("csv")));
    }

    // ---------------------------------------------------------------------------------------
    // Pruebas con las herramientas reales. Se omiten si no están instaladas en esta máquina.
    // ---------------------------------------------------------------------------------------

    fn scratch(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("flux-core-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn run_ffmpeg(tools: &Tools, args: &[&str]) {
        let st = tools::command(tools.ffmpeg.as_ref().unwrap())
            .args(["-hide_banner", "-loglevel", "error", "-y"])
            .args(args)
            .status()
            .unwrap();
        assert!(st.success(), "ffmpeg no pudo preparar el archivo de prueba");
    }

    fn check(tools: &Tools, dir: &Path, src: &Path, to: &str) -> PathBuf {
        let from = Format::detect(&src.to_string_lossy(), &[]).unwrap();
        let dst = dir.join(format!(
            "{}-out.{}",
            src.file_stem().unwrap().to_string_lossy(),
            f(to).out_ext()
        ));
        convert_file(tools, src, from, f(to), &opts(), &dst)
            .unwrap_or_else(|e| panic!("{from} → {to}: {e}"));
        assert!(
            std::fs::metadata(&dst).unwrap().len() > 0,
            "{from} → {to} dejó un archivo vacío"
        );
        dst
    }

    #[test]
    fn real_ffmpeg_audio_and_video() {
        let tools = Tools::discover();
        if tools.ffmpeg.is_none() {
            eprintln!("OMITIDA: no hay ffmpeg");
            return;
        }
        let d = scratch("ffmpeg");
        // Dimensiones impares a propósito: la conversión a H.264 tiene que corregirlas.
        // FFV1 + FLAC en MKV admite cualquier tamaño, así que sirve de origen.
        let clip = d.join("clip.mkv");
        run_ffmpeg(
            &tools,
            &[
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=321x201:rate=10:duration=2",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=2",
                "-c:v",
                "ffv1",
                "-c:a",
                "flac",
                "-shortest",
                clip.to_str().unwrap(),
            ],
        );

        // Vídeo → audio, vídeo → vídeo, vídeo → animación y fotograma.
        for to in [
            "mp3", "flac", "wav", "ogg", "opus", "m4a", "mp4", "webm", "avi", "mov", "wmv", "mpg",
            "gif", "webp", "png", "jpg",
        ] {
            check(&tools, &d, &clip, to);
        }
        // Audio → audio, y de vuelta de varios contenedores.
        let mp3 = check(&tools, &d, &clip, "mp3");
        let renamed = d.join("tono.mp3");
        std::fs::rename(&mp3, &renamed).unwrap();
        for to in ["ogg", "flac", "wav", "aiff", "wma", "ac3", "opus", "aac"] {
            check(&tools, &d, &renamed, to);
        }
        // GIF animado → vídeo.
        let gif = check(&tools, &d, &clip, "gif");
        let gif2 = d.join("anim.gif");
        std::fs::rename(&gif, &gif2).unwrap();
        check(&tools, &d, &gif2, "mp4");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn real_magick_images() {
        let tools = Tools::discover();
        if tools.magick.is_none() {
            eprintln!("OMITIDA: no hay ImageMagick");
            return;
        }
        let d = scratch("magick");
        let png = d.join("foto.png");
        std::fs::write(&png, sample_png()).unwrap();
        for to in [
            "jpg", "webp", "gif", "bmp", "tiff", "ico", "tga", "ppm", "qoi", "jp2", "pcx", "xpm",
        ] {
            if engine_for(&tools, f("png"), f(to)).is_none() {
                eprintln!("(ImageMagick local no escribe {to})");
                continue;
            }
            check(&tools, &d, &png, to);
        }
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn real_pandoc_documents() {
        let tools = Tools::discover();
        if tools.pandoc.is_none() {
            eprintln!("OMITIDA: no hay pandoc");
            return;
        }
        let d = scratch("pandoc");
        let md = d.join("nota.md");
        std::fs::write(
            &md,
            "# Título\n\nTexto con **negrita** y una lista:\n\n- uno\n- dos\n",
        )
        .unwrap();
        for to in [
            "docx", "odt", "epub", "html", "rtf", "rst", "tex", "org", "txt", "docbook", "fb2",
            "adoc", "typ", "ipynb",
        ] {
            if engine_for(&tools, f("md"), f(to)).is_none() {
                continue;
            }
            check(&tools, &d, &md, to);
        }
        // Documento → documento, y CSV → documento.
        let docx = check(&tools, &d, &md, "docx");
        let docx2 = d.join("otro.docx");
        std::fs::rename(&docx, &docx2).unwrap();
        let back = check(&tools, &d, &docx2, "md");
        assert!(std::fs::read_to_string(back).unwrap().contains("Título"));
        let csv = d.join("tabla.csv");
        std::fs::write(&csv, "a,b\n1,2\n3,4\n").unwrap();
        let html = check(&tools, &d, &csv, "html");
        assert!(std::fs::read_to_string(html).unwrap().contains("<table"));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn failed_conversion_leaves_no_partial_file() {
        let tools = Tools::discover();
        if tools.ffmpeg.is_none() {
            return;
        }
        let d = scratch("fail");
        let bad = d.join("roto.mp4");
        std::fs::write(&bad, b"esto no es un video").unwrap();
        let dst = d.join("roto.mp3");
        let err = convert_file(&tools, &bad, f("mp4"), f("mp3"), &opts(), &dst).unwrap_err();
        assert!(matches!(err, Error::Tool { .. }), "{err}");
        assert!(!dst.exists());
        let leftovers: Vec<_> = std::fs::read_dir(&d)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(leftovers.len(), 1, "sin temporales: {leftovers:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn raster_to_svg_vectorizes_and_resizes() {
        let png = sample_png();
        let svg = convert_bytes(&png, f("png"), f("svg"), &opts()).unwrap();
        let text = String::from_utf8(svg).unwrap();
        assert!(text.contains("<svg") && text.contains("<path"), "{text}");
        // Redimensionar (cover) en el motor nativo.
        let o = Options {
            img_width: 10,
            img_height: 10,
            resize_mode: "cover".into(),
            ..opts()
        };
        let out = convert_bytes(&png, f("png"), f("bmp"), &o).unwrap();
        let img = image::load_from_memory(&out).unwrap();
        assert_eq!((img.width(), img.height()), (10, 10));
        let o = Options {
            img_width: 16,
            ..opts()
        };
        let out = convert_bytes(&png, f("png"), f("bmp"), &o).unwrap();
        let img = image::load_from_memory(&out).unwrap();
        assert_eq!(
            (img.width(), img.height()),
            (16, 12),
            "conserva la proporción"
        );
    }

    #[test]
    fn cancelled_token_stops_before_running() {
        let tools = Tools::none();
        let d = scratch("cancel");
        let src = d.join("a.png");
        std::fs::write(&src, sample_png()).unwrap();
        let tok = CancelToken::new();
        tok.cancel();
        let r = convert_file_ctl(
            &tools,
            &src,
            f("png"),
            f("jpg"),
            &opts(),
            &d.join("a.jpg"),
            &tok,
        );
        assert!(matches!(r, Err(Error::Cancelled)));
        assert!(!d.join("a.jpg").exists());
        let tok = CancelToken::new();
        let used = convert_file_ctl(
            &tools,
            &src,
            f("png"),
            f("jpg"),
            &opts(),
            &d.join("a.jpg"),
            &tok,
        )
        .unwrap();
        assert_eq!(used, Engine::Native);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn real_ffmpeg_cancel_kills_process() {
        let tools = Tools::discover();
        if tools.ffmpeg.is_none() {
            return;
        }
        let d = scratch("kill");
        let clip = d.join("largo.mkv");
        run_ffmpeg(
            &tools,
            &[
                "-f",
                "lavfi",
                "-i",
                "testsrc2=size=1280x720:rate=30:duration=60",
                "-c:v",
                "ffv1",
                clip.to_str().unwrap(),
            ],
        );
        let tok = CancelToken::new();
        let t2 = tok.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(400));
            t2.cancel();
        });
        let started = std::time::Instant::now();
        let dst = d.join("largo.mp4");
        let o = Options {
            video_preset: "veryslow".into(),
            ..opts()
        };
        let r = convert_file_ctl(&tools, &clip, f("mkv"), f("mp4"), &o, &dst, &tok);
        assert!(matches!(r, Err(Error::Cancelled)), "{r:?}");
        assert!(started.elapsed().as_secs() < 5);
        let left: Vec<_> = std::fs::read_dir(&d)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left.len(), 1, "sin temporales: {left:?}");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn spreadsheet_converts_to_csv_and_json() {
        let xlsx = include_bytes!("../tests/fixtures/hoja.xlsx");
        let csv = convert_bytes(xlsx, f("xlsx"), f("csv"), &opts()).unwrap();
        assert_eq!(
            String::from_utf8(csv).unwrap(),
            "Nombre,Cantidad,Precio,Listo\nTrigo,12,3.5,true\nMaiz,,2.25,false\nAvena,7,1.1,true\n"
        );
        let json = convert_bytes(xlsx, f("xlsx"), f("json"), &opts()).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&json).unwrap();
        assert_eq!(v[0]["Cantidad"], 12);
        assert_eq!(v[2]["Nombre"], "Avena");
        // Es solo de lectura y se detecta por extensión.
        let none = Tools::none();
        let t = targets(&none, f("xlsx"));
        assert!(t.contains(&f("csv")) && t.contains(&f("yaml")) && !t.contains(&f("png")));
        assert!(!targets(&none, f("csv")).contains(&f("xlsx")));
        assert!(convert_bytes(b"no es excel", f("xlsx"), f("csv"), &opts()).is_err());
    }

    /// PDF mínimo (una línea de texto por página, en Latin-1) construido en memoria, para que la
    /// prueba no dependa de un archivo que Git pueda alterar al cambiar los saltos de línea.
    fn make_pdf(lines: &[&str]) -> Vec<u8> {
        let latin1 = |s: &str| -> Vec<u8> { s.chars().map(|c| c as u32 as u8).collect() };
        let n = lines.len();
        let mut objs: Vec<Vec<u8>> = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            format!(
                "<< /Type /Pages /Count {n} /Kids [{}] >>",
                (0..n)
                    .map(|i| format!("{} 0 R", 4 + i * 2))
                    .collect::<Vec<_>>()
                    .join(" ")
            )
            .into_bytes(),
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /Encoding /WinAnsiEncoding >>"
                .to_vec(),
        ];
        for (i, l) in lines.iter().enumerate() {
            objs.push(
                format!(
                    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 3 0 R >> >> /Contents {} 0 R >>",
                    5 + i * 2
                )
                .into_bytes(),
            );
            let mut stream = b"BT /F1 14 Tf 72 720 Td (".to_vec();
            stream.extend(latin1(l));
            stream.extend(b") Tj ET");
            let mut o = format!("<< /Length {} >>\nstream\n", stream.len()).into_bytes();
            o.extend(stream);
            o.extend(b"\nendstream");
            objs.push(o);
        }
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (i, o) in objs.iter().enumerate() {
            offsets.push(out.len());
            out.extend(format!("{} 0 obj\n", i + 1).into_bytes());
            out.extend(o);
            out.extend(b"\nendobj\n");
        }
        let xref = out.len();
        out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).into_bytes());
        for off in offsets {
            out.extend(format!("{off:010} 00000 n \n").into_bytes());
        }
        out.extend(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objs.len() + 1
            )
            .into_bytes(),
        );
        out
    }

    fn pdf_text_of(pdf: &[u8]) -> String {
        String::from_utf8(convert_bytes(pdf, f("pdf"), f("txt"), &opts()).unwrap()).unwrap()
    }

    #[test]
    fn pdf_text_converts_natively_and_through_pandoc() {
        let pdf = &make_pdf(&[
            "Informe de prueba",
            "Primera linea con acentos: canci\u{f3}n.",
        ]);
        let pdf2 = make_pdf(&["Segunda pagina: total 42."]);
        assert!(pdf_text_of(&pdf2).contains("total 42"));
        let txt =
            String::from_utf8(convert_bytes(pdf, f("pdf"), f("txt"), &opts()).unwrap()).unwrap();
        assert!(
            txt.contains("Informe de prueba") && txt.contains("canción"),
            "{txt}"
        );
        let html =
            String::from_utf8(convert_bytes(pdf, f("pdf"), f("html"), &opts()).unwrap()).unwrap();
        assert!(html.contains("<p>Informe de prueba"));
        assert!(convert_bytes(b"%PDF-1.4 roto", f("pdf"), f("txt"), &opts()).is_err());
        // Sin motores externos solo hay salida de texto.
        let t = targets(&Tools::none(), f("pdf"));
        assert!(t.contains(&f("md")) && !t.contains(&f("docx")));

        let tools = Tools::discover();
        if tools.pandoc.is_none() {
            return;
        }
        let d = scratch("pdf");
        let src = d.join("doc.pdf");
        std::fs::write(&src, pdf).unwrap();
        for to in ["docx", "odt", "epub"] {
            let dst = d.join(format!("doc.{to}"));
            let used = convert_file_ctl(
                &tools,
                &src,
                f("pdf"),
                f(to),
                &opts(),
                &dst,
                &CancelToken::new(),
            )
            .unwrap_or_else(|e| panic!("pdf → {to}: {e}"));
            assert_eq!(used, Engine::Pandoc);
            assert!(std::fs::metadata(&dst).unwrap().len() > 0);
        }
        let left: Vec<_> = std::fs::read_dir(&d)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(left.len(), 4, "sin temporales: {left:?}");
        let _ = std::fs::remove_dir_all(&d);
    }
}
