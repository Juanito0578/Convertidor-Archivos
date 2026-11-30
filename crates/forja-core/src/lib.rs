//! Motor de conversión de Forja, escrito en Rust puro.
//!
//! No depende de binarios externos (ffmpeg, ImageMagick, pandoc...), por lo que
//! todo se ejecuta en local y el código es portable.
//!
//! ```
//! use forja_core::{convert, Format, Options};
//! let json = br#"[{"a":1,"b":"x"}]"#;
//! let csv = convert(json, Format::Json, Format::Csv, &Options::default()).unwrap();
//! assert_eq!(String::from_utf8(csv).unwrap(), "a,b\n1,x\n");
//! ```

mod audio;
mod data;
mod doc;
mod error;
mod format;
mod image_conv;

pub use error::{Error, Result};
pub use format::{Category, Format};

/// Opciones de conversión.
#[derive(Debug, Clone)]
pub struct Options {
    /// Calidad de compresión con pérdida (1-100). Solo afecta a JPEG.
    pub quality: u8,
}

impl Default for Options {
    fn default() -> Self {
        Self { quality: 85 }
    }
}

/// Convierte `input` de un formato a otro.
pub fn convert(input: &[u8], from: Format, to: Format, opts: &Options) -> Result<Vec<u8>> {
    if from == to {
        return Ok(input.to_vec());
    }
    if !from.targets().contains(&to) {
        return Err(Error::Unsupported { from, to });
    }
    match from.category() {
        Category::Image => image_conv::convert(input, from, to, opts),
        Category::Audio => audio::convert(input, from, to),
        Category::Document => doc::convert(input, from, to),
        Category::Data => data::convert(input, from, to),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn png_to_every_image_format_roundtrips_dimensions() {
        let png = sample_png();
        for to in Format::all()
            .iter()
            .copied()
            .filter(|f| f.category() == Category::Image)
        {
            if to == Format::Png {
                continue;
            }
            let out =
                convert(&png, Format::Png, to, &opts()).unwrap_or_else(|e| panic!("{to:?}: {e}"));
            // Se decodifica con el propio motor para comprobar el ciclo completo.
            let back = convert(&out, to, Format::Png, &opts())
                .unwrap_or_else(|e| panic!("{to:?} no decodifica: {e}"));
            let img = image::load_from_memory(&back).unwrap();
            assert_eq!((img.width(), img.height()), (32, 24), "{to:?}");
        }
    }

    #[test]
    fn large_image_to_ico_is_downscaled() {
        let img = image::RgbImage::new(512, 300);
        let mut c = std::io::Cursor::new(Vec::new());
        img.write_to(&mut c, image::ImageFormat::Png).unwrap();
        let ico = convert(&c.into_inner(), Format::Png, Format::Ico, &opts()).unwrap();
        let back = image::load_from_memory(&ico).unwrap();
        assert!(back.width() <= 256 && back.height() <= 256);
    }

    #[test]
    fn jpeg_quality_changes_size() {
        let png = sample_png();
        let lo = convert(&png, Format::Png, Format::Jpeg, &Options { quality: 10 }).unwrap();
        let hi = convert(&png, Format::Png, Format::Jpeg, &Options { quality: 95 }).unwrap();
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

        let flac = convert(&wav, Format::Wav, Format::Flac, &opts()).unwrap();
        assert_eq!(&flac[..4], b"fLaC");
        assert!(flac.len() < wav.len());

        let wav2 = convert(&flac, Format::Flac, Format::Wav, &opts()).unwrap();
        let mut r = hound::WavReader::new(std::io::Cursor::new(wav2)).unwrap();
        assert_eq!(r.spec().channels, 2);
        assert_eq!(r.spec().sample_rate, 44100);
        let decoded: Vec<i16> = r.samples::<i16>().map(|s| s.unwrap()).collect();
        assert_eq!(decoded.len(), original.len(), "longitud");
        let first = decoded.iter().zip(&original).position(|(a, b)| a != b);
        assert_eq!(first, None, "FLAC es sin pérdida: primera diferencia");
    }

    #[test]
    fn data_conversions() {
        let json = br#"[{"name":"Ana","age":30},{"name":"Luis","age":25,"city":"BCN"}]"#;
        let csv =
            String::from_utf8(convert(json, Format::Json, Format::Csv, &opts()).unwrap()).unwrap();
        assert_eq!(csv, "name,age,city\nAna,30,\nLuis,25,BCN\n");

        let back = convert(csv.as_bytes(), Format::Csv, Format::Json, &opts()).unwrap();
        let v: serde_json::Value = serde_json::from_slice(&back).unwrap();
        assert_eq!(v[0]["age"], 30);
        assert_eq!(v[1]["city"], "BCN");

        let yaml = convert(json, Format::Json, Format::Yaml, &opts()).unwrap();
        let j2 = convert(&yaml, Format::Yaml, Format::Json, &opts()).unwrap();
        assert_eq!(
            serde_json::from_slice::<serde_json::Value>(&j2).unwrap(),
            serde_json::from_slice::<serde_json::Value>(json).unwrap()
        );

        let toml = convert(
            br#"{"title":"x","owner":{"name":"y"}}"#,
            Format::Json,
            Format::Toml,
            &opts(),
        )
        .unwrap();
        let t = String::from_utf8(toml).unwrap();
        assert!(t.contains("title = \"x\"") && t.contains("[owner]"));
    }

    #[test]
    fn documents() {
        let html = String::from_utf8(
            convert(
                b"# Hola\n\nUn **texto**.",
                Format::Markdown,
                Format::Html,
                &opts(),
            )
            .unwrap(),
        )
        .unwrap();
        assert!(html.contains("<h1>Hola</h1>") && html.contains("<strong>texto</strong>"));

        let txt = String::from_utf8(
            convert(html.as_bytes(), Format::Html, Format::Txt, &opts()).unwrap(),
        )
        .unwrap();
        assert!(txt.contains("Hola") && txt.contains("Un texto."));
        assert!(!txt.contains('<'));

        let md_txt = String::from_utf8(
            convert(b"# T\n\nA *b* `c`", Format::Markdown, Format::Txt, &opts()).unwrap(),
        )
        .unwrap();
        assert!(md_txt.contains("A b c"));
    }

    #[test]
    fn unsupported_pair_errors() {
        assert!(matches!(
            convert(b"x", Format::Png, Format::Mp3, &opts()),
            Err(Error::Unsupported { .. })
        ));
    }

    #[test]
    fn detect_by_extension_and_magic() {
        assert_eq!(Format::from_extension("JPG"), Some(Format::Jpeg));
        assert_eq!(Format::from_extension(".md"), Some(Format::Markdown));
        assert_eq!(
            Format::detect("sin_extension", &sample_png()),
            Some(Format::Png)
        );
    }
}
