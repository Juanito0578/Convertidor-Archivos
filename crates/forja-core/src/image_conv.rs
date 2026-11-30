use crate::{Error, Format, Options, Result};
use image::{codecs::jpeg::JpegEncoder, DynamicImage, ImageFormat};
use std::io::Cursor;

pub(crate) fn convert(input: &[u8], from: Format, to: Format, opts: &Options) -> Result<Vec<u8>> {
    let img = load(input, from)?;
    let img = normalize(img, to);
    let mut out = Cursor::new(Vec::new());

    match to {
        Format::Jpeg => {
            JpegEncoder::new_with_quality(&mut out, opts.quality.clamp(1, 100))
                .encode_image(&img)
                .map_err(|e| Error::encode(to, e))?;
        }
        _ => {
            let fmt = match to {
                Format::Png => ImageFormat::Png,
                Format::Webp => ImageFormat::WebP,
                Format::Gif => ImageFormat::Gif,
                Format::Bmp => ImageFormat::Bmp,
                Format::Tiff => ImageFormat::Tiff,
                Format::Ico => ImageFormat::Ico,
                Format::Qoi => ImageFormat::Qoi,
                Format::Tga => ImageFormat::Tga,
                Format::Pnm => ImageFormat::Pnm,
                _ => unreachable!("no es un formato de imagen"),
            };
            img.write_to(&mut out, fmt)
                .map_err(|e| Error::encode(to, e))?;
        }
    }
    Ok(out.into_inner())
}

/// Ajusta el modelo de color a lo que cada códec admite.
fn normalize(img: DynamicImage, to: Format) -> DynamicImage {
    let img = match to {
        // ICO admite como máximo 256x256.
        Format::Ico if img.width() > 256 || img.height() > 256 => {
            img.resize(256, 256, image::imageops::FilterType::Lanczos3)
        }
        _ => img,
    };
    match to {
        // Sin canal alfa.
        Format::Jpeg | Format::Pnm => DynamicImage::ImageRgb8(img.to_rgb8()),
        // El decodificador de ICO exige PNG con canal alfa.
        Format::Ico => DynamicImage::ImageRgba8(img.to_rgba8()),
        _ if img.color().has_alpha() => DynamicImage::ImageRgba8(img.to_rgba8()),
        _ => DynamicImage::ImageRgb8(img.to_rgb8()),
    }
}

/// TGA no tiene firma reconocible, así que el formato de entrada se indica
/// explícitamente en lugar de adivinarlo.
fn load(input: &[u8], from: Format) -> Result<DynamicImage> {
    let fmt = match from {
        Format::Png => ImageFormat::Png,
        Format::Jpeg => ImageFormat::Jpeg,
        Format::Webp => ImageFormat::WebP,
        Format::Gif => ImageFormat::Gif,
        Format::Bmp => ImageFormat::Bmp,
        Format::Tiff => ImageFormat::Tiff,
        Format::Ico => ImageFormat::Ico,
        Format::Qoi => ImageFormat::Qoi,
        Format::Tga => ImageFormat::Tga,
        Format::Pnm => ImageFormat::Pnm,
        _ => unreachable!("no es un formato de imagen"),
    };
    image::load_from_memory_with_format(input, fmt).map_err(|e| Error::decode(from, e))
}
