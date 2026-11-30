use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Category {
    Image,
    Audio,
    Document,
    Data,
}

impl Category {
    pub fn label(self) -> &'static str {
        match self {
            Category::Image => "Imagen",
            Category::Audio => "Audio",
            Category::Document => "Documento",
            Category::Data => "Datos",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    // Imagen
    Png,
    Jpeg,
    Webp,
    Gif,
    Bmp,
    Tiff,
    Ico,
    Qoi,
    Tga,
    Pnm,
    // Audio
    Wav,
    Flac,
    Mp3,
    Ogg,
    M4a,
    Aac,
    // Documentos
    Markdown,
    Html,
    Txt,
    // Datos
    Json,
    Csv,
    Yaml,
    Toml,
}

use Format::*;

const ALL: &[Format] = &[
    Png, Jpeg, Webp, Gif, Bmp, Tiff, Ico, Qoi, Tga, Pnm, Wav, Flac, Mp3, Ogg, M4a, Aac, Markdown,
    Html, Txt, Json, Csv, Yaml, Toml,
];

impl Format {
    pub fn all() -> &'static [Format] {
        ALL
    }

    pub fn category(self) -> Category {
        match self {
            Png | Jpeg | Webp | Gif | Bmp | Tiff | Ico | Qoi | Tga | Pnm => Category::Image,
            Wav | Flac | Mp3 | Ogg | M4a | Aac => Category::Audio,
            Markdown | Html | Txt => Category::Document,
            Json | Csv | Yaml | Toml => Category::Data,
        }
    }

    /// Extensión canónica, sin punto.
    pub fn extension(self) -> &'static str {
        match self {
            Png => "png",
            Jpeg => "jpg",
            Webp => "webp",
            Gif => "gif",
            Bmp => "bmp",
            Tiff => "tiff",
            Ico => "ico",
            Qoi => "qoi",
            Tga => "tga",
            Pnm => "ppm",
            Wav => "wav",
            Flac => "flac",
            Mp3 => "mp3",
            Ogg => "ogg",
            M4a => "m4a",
            Aac => "aac",
            Markdown => "md",
            Html => "html",
            Txt => "txt",
            Json => "json",
            Csv => "csv",
            Yaml => "yaml",
            Toml => "toml",
        }
    }

    pub fn mime(self) -> &'static str {
        match self {
            Png => "image/png",
            Jpeg => "image/jpeg",
            Webp => "image/webp",
            Gif => "image/gif",
            Bmp => "image/bmp",
            Tiff => "image/tiff",
            Ico => "image/x-icon",
            Qoi => "image/qoi",
            Tga => "image/x-tga",
            Pnm => "image/x-portable-pixmap",
            Wav => "audio/wav",
            Flac => "audio/flac",
            Mp3 => "audio/mpeg",
            Ogg => "audio/ogg",
            M4a => "audio/mp4",
            Aac => "audio/aac",
            Markdown => "text/markdown",
            Html => "text/html",
            Txt => "text/plain",
            Json => "application/json",
            Csv => "text/csv",
            Yaml => "application/yaml",
            Toml => "application/toml",
        }
    }

    pub fn from_extension(ext: &str) -> Option<Format> {
        Some(
            match ext.trim_start_matches('.').to_ascii_lowercase().as_str() {
                "png" => Png,
                "jpg" | "jpeg" | "jpe" => Jpeg,
                "webp" => Webp,
                "gif" => Gif,
                "bmp" => Bmp,
                "tif" | "tiff" => Tiff,
                "ico" => Ico,
                "qoi" => Qoi,
                "tga" => Tga,
                "ppm" | "pgm" | "pbm" | "pnm" => Pnm,
                "wav" | "wave" => Wav,
                "flac" => Flac,
                "mp3" => Mp3,
                "ogg" | "oga" => Ogg,
                "m4a" | "mp4" => M4a,
                "aac" => Aac,
                "md" | "markdown" => Markdown,
                "html" | "htm" => Html,
                "txt" | "text" => Txt,
                "json" => Json,
                "csv" => Csv,
                "yaml" | "yml" => Yaml,
                "toml" => Toml,
                _ => return None,
            },
        )
    }

    /// Detecta el formato por extensión del nombre y, si no basta, por bytes mágicos.
    pub fn detect(filename: &str, data: &[u8]) -> Option<Format> {
        if let Some((_, ext)) = filename.rsplit_once('.') {
            if let Some(f) = Self::from_extension(ext) {
                return Some(f);
            }
        }
        Self::sniff(data)
    }

    fn sniff(d: &[u8]) -> Option<Format> {
        let starts = |p: &[u8]| d.starts_with(p);
        if starts(b"\x89PNG\r\n\x1a\n") {
            Some(Png)
        } else if starts(&[0xFF, 0xD8, 0xFF]) {
            Some(Jpeg)
        } else if starts(b"GIF87a") || starts(b"GIF89a") {
            Some(Gif)
        } else if d.len() > 12 && &d[..4] == b"RIFF" && &d[8..12] == b"WEBP" {
            Some(Webp)
        } else if d.len() > 12 && &d[..4] == b"RIFF" && &d[8..12] == b"WAVE" {
            Some(Wav)
        } else if starts(b"BM") {
            Some(Bmp)
        } else if starts(b"II*\0") || starts(b"MM\0*") {
            Some(Tiff)
        } else if starts(b"qoif") {
            Some(Qoi)
        } else if starts(b"fLaC") {
            Some(Flac)
        } else if starts(b"OggS") {
            Some(Ogg)
        } else if starts(b"ID3")
            || (d.len() > 1 && d[0] == 0xFF && d[1] & 0xE0 == 0xE0 && d[1] & 0x06 != 0)
        {
            Some(Mp3)
        } else if d.len() > 8 && &d[4..8] == b"ftyp" {
            Some(M4a)
        } else {
            None
        }
    }

    /// Formatos a los que se puede convertir desde este.
    pub fn targets(self) -> Vec<Format> {
        match self.category() {
            Category::Image => ALL
                .iter()
                .copied()
                .filter(|f| f.category() == Category::Image && *f != self)
                .collect(),
            Category::Audio => [Wav, Flac].into_iter().filter(|f| *f != self).collect(),
            Category::Document => match self {
                Markdown => vec![Html, Txt],
                Html => vec![Txt],
                Txt => vec![Html, Markdown],
                _ => vec![],
            },
            Category::Data => ALL
                .iter()
                .copied()
                .filter(|f| f.category() == Category::Data && *f != self)
                .collect(),
        }
    }
}

impl fmt::Display for Format {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.extension().to_ascii_uppercase())
    }
}
