use crate::{Error, Format, Options, Result};
use image::{codecs::jpeg::JpegEncoder, DynamicImage, ImageFormat};
use std::io::Cursor;

pub(crate) fn convert(input: &[u8], from: Format, to: Format, opts: &Options) -> Result<Vec<u8>> {
    let img = load(input, from)?;
    let img = adjust(img, opts);
    if to.ext() == "svg" {
        return vectorize(&img, opts).map_err(|e| Error::encode(to, e));
    }
    let img = normalize(img, to);
    let mut out = Cursor::new(Vec::new());

    match to.ext() {
        "jpg" => {
            JpegEncoder::new_with_quality(&mut out, opts.quality.clamp(1, 100))
                .encode_image(&img)
                .map_err(|e| Error::encode(to, e))?;
        }
        _ => {
            let fmt = image_format(to);
            img.write_to(&mut out, fmt)
                .map_err(|e| Error::encode(to, e))?;
        }
    }
    Ok(out.into_inner())
}

/// Redimensiona y aplana la transparencia según los ajustes del usuario.
fn adjust(img: DynamicImage, o: &Options) -> DynamicImage {
    use image::imageops::FilterType::Lanczos3;
    let (w, h) = (o.img_width, o.img_height);
    let mut img = match (w, h, o.resize_mode.as_str()) {
        (0, 0, _) => img,
        (w, h, "cover") if w > 0 && h > 0 => img.resize_to_fill(w, h, Lanczos3),
        (w, h, "stretch") if w > 0 && h > 0 => img.resize_exact(w, h, Lanczos3),
        (w, h, _) => img.resize(
            if w == 0 { u32::MAX } else { w },
            if h == 0 { u32::MAX } else { h },
            Lanczos3,
        ),
    };
    if !o.keep_alpha && img.color().has_alpha() {
        let mut rgba = img.to_rgba8();
        for p in rgba.pixels_mut() {
            let a = p[3] as u32;
            for c in &mut p.0[..3] {
                *c = ((*c as u32 * a + 255 * (255 - a)) / 255) as u8;
            }
            p[3] = 255;
        }
        img = DynamicImage::ImageRgba8(rgba);
    }
    img
}

/// Imagen de mapa de bits a SVG con vtracer. Las imágenes enormes se reducen antes para no tardar
/// minutos.
fn vectorize(img: &DynamicImage, o: &Options) -> std::result::Result<Vec<u8>, String> {
    let img = if img.width().max(img.height()) > 2000 {
        img.resize(2000, 2000, image::imageops::FilterType::Triangle)
    } else {
        img.clone()
    };
    let rgba = img.to_rgba8();
    let color_img = vtracer::ColorImage {
        pixels: rgba.as_raw().clone(),
        width: rgba.width() as usize,
        height: rgba.height() as usize,
    };
    let preset = match o.vector_mode.as_str() {
        "bw" => vtracer::Preset::Bw,
        "photo" => vtracer::Preset::Photo,
        _ => vtracer::Preset::Poster,
    };
    vtracer::Config::from_preset(preset)
        .build()
        .and_then(|p| p.to_svg(&color_img))
        .map(String::into_bytes)
        .map_err(|e| e.to_string())
}

/// Ajusta el modelo de color a lo que cada códec admite.
fn normalize(img: DynamicImage, to: Format) -> DynamicImage {
    let img = match to.ext() {
        // ICO admite como máximo 256x256.
        "ico" if img.width() > 256 || img.height() > 256 => {
            img.resize(256, 256, image::imageops::FilterType::Lanczos3)
        }
        _ => img,
    };
    match to.ext() {
        // Sin canal alfa.
        "jpg" | "ppm" => DynamicImage::ImageRgb8(img.to_rgb8()),
        // El decodificador de ICO exige PNG con canal alfa.
        "ico" => DynamicImage::ImageRgba8(img.to_rgba8()),
        _ if img.color().has_alpha() => DynamicImage::ImageRgba8(img.to_rgba8()),
        _ => DynamicImage::ImageRgb8(img.to_rgb8()),
    }
}

/// TGA no tiene firma reconocible, así que el formato de entrada se indica
/// explícitamente en lugar de adivinarlo.
fn load(input: &[u8], from: Format) -> Result<DynamicImage> {
    image::load_from_memory_with_format(input, image_format(from))
        .map_err(|e| Error::decode(from, e))
}

fn image_format(f: Format) -> ImageFormat {
    match f.ext() {
        "png" => ImageFormat::Png,
        "jpg" => ImageFormat::Jpeg,
        "webp" => ImageFormat::WebP,
        "gif" => ImageFormat::Gif,
        "bmp" => ImageFormat::Bmp,
        "tiff" => ImageFormat::Tiff,
        "ico" => ImageFormat::Ico,
        "qoi" => ImageFormat::Qoi,
        "tga" => ImageFormat::Tga,
        "ppm" => ImageFormat::Pnm,
        other => unreachable!("{other} no es un formato de imagen nativo"),
    }
}
