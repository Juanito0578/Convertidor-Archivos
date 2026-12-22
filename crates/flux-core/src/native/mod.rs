//! Motor nativo: Rust puro, sin programas externos. Es el respaldo cuando no hay herramientas.

mod audio;
mod data;
mod doc;

mod image_conv;

use crate::{Category, Error, Format, Options, Result};

pub(crate) use doc::pdf_text;

const IMAGE: &[&str] = &[
    "png", "jpg", "webp", "gif", "bmp", "tiff", "ico", "qoi", "tga", "ppm",
];
const AUDIO_IN: &[&str] = &["wav", "flac", "mp3", "ogg", "m4a", "aac"];
const AUDIO_OUT: &[&str] = &["wav", "flac"];
const DOC_PAIRS: &[(&str, &str)] = &[
    ("pdf", "txt"),
    ("pdf", "md"),
    ("pdf", "html"),
    ("md", "html"),
    ("md", "txt"),
    ("html", "txt"),
    ("txt", "html"),
    ("txt", "md"),
];

/// ¿Sabe el motor nativo hacer esta conversión concreta?
pub(crate) fn supports(from: Format, to: Format) -> bool {
    if from.category() != to.category() {
        return false;
    }
    let (f, t) = (from.ext(), to.ext());
    match from.category() {
        Category::Image => IMAGE.contains(&f) && (IMAGE.contains(&t) || t == "svg"),
        Category::Audio => AUDIO_IN.contains(&f) && AUDIO_OUT.contains(&t),
        Category::Document => DOC_PAIRS.contains(&(f, t)),
        Category::Data => true,
        Category::Video => false,
    }
}

/// Convierte en memoria con el motor nativo.
pub fn convert_bytes(input: &[u8], from: Format, to: Format, opts: &Options) -> Result<Vec<u8>> {
    if !supports(from, to) {
        return Err(Error::Unsupported { from, to });
    }
    match from.category() {
        Category::Image => image_conv::convert(input, from, to, opts),
        Category::Audio => audio::convert(input, from, to),
        Category::Document => doc::convert(input, from, to),
        Category::Data => data::convert(input, from, to),
        Category::Video => Err(Error::Unsupported { from, to }),
    }
}
