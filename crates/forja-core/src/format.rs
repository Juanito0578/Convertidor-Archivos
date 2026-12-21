use crate::catalog::CATALOG;
use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Category {
    Image,
    Audio,
    Video,
    Document,
    Data,
}

impl Category {
    pub const ALL: [Category; 5] = [
        Category::Image,
        Category::Audio,
        Category::Video,
        Category::Document,
        Category::Data,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Category::Image => "Imagen",
            Category::Audio => "Audio",
            Category::Video => "Vídeo",
            Category::Document => "Documento",
            Category::Data => "Datos",
        }
    }
}

/// Motores de conversión. Cada formato declara cuáles lo leen y cuáles lo escriben.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Engine {
    /// Rust puro, siempre disponible.
    Native,
    Ffmpeg,
    Magick,
    Pandoc,
}

impl Engine {
    /// Orden de preferencia: primero las herramientas especializadas, el motor nativo es el respaldo.
    pub const PREFERENCE: [Engine; 4] = [
        Engine::Ffmpeg,
        Engine::Magick,
        Engine::Pandoc,
        Engine::Native,
    ];

    pub(crate) fn bit(self) -> u8 {
        match self {
            Engine::Native => N,
            Engine::Ffmpeg => F,
            Engine::Magick => M,
            Engine::Pandoc => P,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Engine::Native => "Forja",
            Engine::Ffmpeg => "ffmpeg",
            Engine::Magick => "ImageMagick",
            Engine::Pandoc => "pandoc",
        }
    }
}

pub(crate) const N: u8 = 1;
pub(crate) const F: u8 = 2;
pub(crate) const M: u8 = 4;
pub(crate) const P: u8 = 8;

pub(crate) struct Def {
    pub ext: &'static str,
    pub cat: Category,
    pub common: bool,
    pub read: u8,
    pub write: u8,
}

/// Un formato del catálogo. Es un índice, por lo que es barato de copiar y comparar.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Format(u16);

/// Extensiones alternativas que se tratan como el mismo formato.
const ALIASES: &[(&str, &str)] = &[
    ("jpeg", "jpg"),
    ("jpe", "jpg"),
    ("jfif", "jpg"),
    ("pjpeg", "jpg"),
    ("tif", "tiff"),
    ("pnm", "ppm"),
    ("htm", "html"),
    ("markdown", "md"),
    ("text", "txt"),
    ("yml", "yaml"),
    ("wave", "wav"),
    ("aif", "aiff"),
    ("oga", "ogg"),
    ("mp4v", "mp4"),
    ("mpeg", "mpg"),
    ("heif", "heic"),
    ("latex", "tex"),
    ("asciidoc", "adoc"),
    ("typst", "typ"),
];

impl Format {
    fn def(self) -> &'static Def {
        &CATALOG[self.0 as usize]
    }

    /// Todos los formatos, ordenados por categoría y con los más habituales primero.
    pub fn all() -> impl Iterator<Item = Format> {
        (0..CATALOG.len() as u16).map(Format)
    }

    pub fn by_category(cat: Category) -> impl Iterator<Item = Format> {
        Format::all().filter(move |f| f.category() == cat)
    }

    pub fn ext(self) -> &'static str {
        self.def().ext
    }

    pub fn category(self) -> Category {
        self.def().cat
    }

    /// Formato muy habitual: se muestra antes que los exóticos.
    pub fn is_common(self) -> bool {
        self.def().common
    }

    /// Extensión del archivo que se escribe. `alac` se guarda dentro de un contenedor `.m4a`.
    pub fn out_ext(self) -> &'static str {
        match self.ext() {
            "alac" => "m4a",
            e => e,
        }
    }

    pub fn can_read_with(self, e: Engine) -> bool {
        self.def().read & e.bit() != 0
    }

    pub fn can_write_with(self, e: Engine) -> bool {
        self.def().write & e.bit() != 0
    }

    /// Busca por extensión (con o sin punto, sin distinguir mayúsculas) resolviendo alias.
    pub fn from_extension(ext: &str) -> Option<Format> {
        let lower = ext.trim_start_matches('.').to_ascii_lowercase();
        let canon = ALIASES
            .iter()
            .find(|(a, _)| *a == lower)
            .map(|(_, c)| *c)
            .unwrap_or(&lower);
        CATALOG
            .iter()
            .position(|d| d.ext == canon)
            .map(|i| Format(i as u16))
    }

    /// Detecta el formato por la extensión del nombre y, si no basta, por los primeros bytes.
    pub fn detect(filename: &str, head: &[u8]) -> Option<Format> {
        if let Some((_, ext)) = filename.rsplit_once('.') {
            if let Some(f) = Self::from_extension(ext) {
                return Some(f);
            }
        }
        Self::sniff(head).and_then(Self::from_extension)
    }

    /// Como [`Format::detect`], pero fiándose primero del contenido y solo después de la extensión.
    pub fn detect_by_content(filename: &str, head: &[u8]) -> Option<Format> {
        Self::sniff(head)
            .and_then(Self::from_extension)
            .or_else(|| Self::detect(filename, &[]))
    }

    fn sniff(d: &[u8]) -> Option<&'static str> {
        let starts = |p: &[u8]| d.starts_with(p);
        if starts(b"\x89PNG\r\n\x1a\n") {
            Some("png")
        } else if starts(&[0xFF, 0xD8, 0xFF]) {
            Some("jpg")
        } else if starts(b"GIF87a") || starts(b"GIF89a") {
            Some("gif")
        } else if d.len() > 12 && &d[..4] == b"RIFF" && &d[8..12] == b"WEBP" {
            Some("webp")
        } else if d.len() > 12 && &d[..4] == b"RIFF" && &d[8..12] == b"WAVE" {
            Some("wav")
        } else if starts(b"BM") {
            Some("bmp")
        } else if starts(b"II*\0") || starts(b"MM\0*") {
            Some("tiff")
        } else if starts(b"qoif") {
            Some("qoi")
        } else if starts(b"fLaC") {
            Some("flac")
        } else if starts(b"OggS") {
            Some("ogg")
        } else if starts(b"ID3")
            || (d.len() > 1 && d[0] == 0xFF && d[1] & 0xE0 == 0xE0 && d[1] & 0x06 != 0)
        {
            Some("mp3")
        } else if d.len() > 8 && &d[4..8] == b"ftyp" {
            Some("mp4")
        } else if starts(b"\x1a\x45\xdf\xa3") {
            Some("mkv")
        } else if starts(b"%PDF") {
            Some("pdf")
        } else {
            None
        }
    }
}

impl fmt::Debug for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Format({})", self.ext())
    }
}

impl fmt::Display for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.ext().to_ascii_uppercase())
    }
}

/// Pares entre categorías distintas que tienen sentido (extraer audio de un vídeo, etc.).
pub(crate) fn cross_category_ok(from: Format, to: Format) -> bool {
    use Category::*;
    match (from.category(), to.category()) {
        // Estos contenedores solo llevan imagen: no hay audio que extraer.
        (Video, Audio) => !matches!(from.ext(), "ivf" | "h264" | "y4m"),
        (Video, Image) => matches!(
            to.ext(),
            "gif" | "apng" | "webp" | "png" | "jpg" | "bmp" | "tiff"
        ),
        (Image, Video) => matches!(from.ext(), "gif" | "apng" | "webp"),
        (Image, Document) => to.ext() == "pdf",
        (Data, Document) => matches!(from.ext(), "csv" | "tsv"),
        _ => false,
    }
}
