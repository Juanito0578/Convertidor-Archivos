//! Lógica de conversión de la app, separada de la interfaz para poder probarla.

use forja_core::{convert, Format, Options};
use std::path::{Path, PathBuf};

/// Lee `path`, lo convierte a `to` y lo guarda sin pisar archivos existentes.
///
/// Si `out_dir` es `None`, el resultado se guarda junto al original.
pub fn run_job(
    path: &Path,
    to: Format,
    quality: u8,
    out_dir: Option<&Path>,
) -> Result<PathBuf, String> {
    let data = std::fs::read(path).map_err(|e| format!("no se pudo leer el archivo: {e}"))?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let from = Format::detect(name, &data).ok_or("formato de entrada no reconocido")?;
    let out = convert(&data, from, to, &Options { quality }).map_err(|e| e.to_string())?;

    let dir = match out_dir {
        Some(d) => d.to_path_buf(),
        None => path.parent().map(Path::to_path_buf).unwrap_or_default(),
    };
    std::fs::create_dir_all(&dir).map_err(|e| format!("no se pudo crear la carpeta: {e}"))?;

    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("salida");
    let dest = unique_path(&dir, stem, to.extension());
    std::fs::write(&dest, out).map_err(|e| format!("no se pudo guardar: {e}"))?;
    Ok(dest)
}

/// `dir/stem.ext`, o `dir/stem (1).ext`, `(2)`... si ya existe.
pub fn unique_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let first = dir.join(format!("{stem}.{ext}"));
    if !first.exists() {
        return first;
    }
    (1..)
        .map(|n| dir.join(format!("{stem} ({n}).{ext}")))
        .find(|p| !p.exists())
        .expect("rango infinito")
}

pub fn human_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    let b = bytes as f64;
    if b < KB {
        format!("{bytes} B")
    } else if b < KB * KB {
        format!("{:.1} KB", b / KB)
    } else if b < KB * KB * KB {
        format!("{:.1} MB", b / (KB * KB))
    } else {
        format!("{:.2} GB", b / (KB * KB * KB))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("forja-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn converts_and_never_overwrites() {
        let dir = tmp("jobs");
        let src = dir.join("datos.json");
        std::fs::write(&src, br#"[{"a":1}]"#).unwrap();

        let first = run_job(&src, Format::Csv, 85, None).unwrap();
        assert_eq!(first, dir.join("datos.csv"));
        assert_eq!(std::fs::read_to_string(&first).unwrap(), "a\n1\n");

        let second = run_job(&src, Format::Csv, 85, None).unwrap();
        assert_eq!(second, dir.join("datos (1).csv"));
        assert!(first.exists(), "el primer resultado sigue intacto");

        let out = dir.join("sub").join("carpeta");
        let third = run_job(&src, Format::Yaml, 85, Some(&out)).unwrap();
        assert_eq!(third, out.join("datos.yaml"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reports_errors_as_text() {
        let dir = tmp("errors");
        let bad = dir.join("roto.json");
        std::fs::write(&bad, b"{no es json").unwrap();
        assert!(run_job(&bad, Format::Csv, 85, None).is_err());
        assert!(run_job(&dir.join("noexiste.png"), Format::Jpeg, 85, None)
            .unwrap_err()
            .contains("leer"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sizes_are_readable() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(5 * 1024 * 1024), "5.0 MB");
    }
}
