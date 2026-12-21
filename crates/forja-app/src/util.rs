//! Utilidades pequeñas y comprobables: nombres de salida y tamaños legibles.

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
};

/// `dir/stem.ext`, o `dir/stem (1).ext`, `(2)`… si ya existe en disco o está reservado por otra tarea.
pub fn unique_path(dir: &Path, stem: &str, ext: &str, reserved: &HashSet<PathBuf>) -> PathBuf {
    let free = |p: &PathBuf| !p.exists() && !reserved.contains(p);
    let first = dir.join(format!("{stem}.{ext}"));
    if free(&first) {
        return first;
    }
    (1..)
        .map(|n| dir.join(format!("{stem} ({n}).{ext}")))
        .find(free)
        .expect("rango infinito")
}

/// Aplica la plantilla de nombre (`%name% %extension% %date% %time% %datetime% %unix%`).
/// `%extension%` es el formato de salida. Si el resultado queda vacío se usa el nombre original.
pub fn apply_name_format(template: &str, stem: &str, out_ext: &str) -> String {
    let now = chrono::Local::now();
    let out = template
        .replace("%name%", stem)
        .replace("%extension%", out_ext)
        .replace("%datetime%", &now.format("%Y-%m-%d_%H-%M-%S").to_string())
        .replace("%date%", &now.format("%Y-%m-%d").to_string())
        .replace("%time%", &now.format("%H-%M-%S").to_string())
        .replace("%unix%", &now.timestamp().to_string());
    let out: String = out
        .chars()
        .filter(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        .collect();
    if out.trim().is_empty() {
        stem.to_string()
    } else {
        out
    }
}

/// Extrae un ZIP en `dest` y devuelve los archivos. Ignora carpetas, archivos ocultos y `__MACOSX`,
/// descarta rutas peligrosas (`..`) y corta si el contenido es desmesurado.
pub fn extract_zip(zip_path: &Path, dest: &Path) -> Result<Vec<PathBuf>, String> {
    use std::io::Read;
    const MAX_FILES: usize = 5000;
    const MAX_TOTAL: u64 = 8 * 1024 * 1024 * 1024;
    let file = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("ZIP no válido: {e}"))?;
    let mut out = Vec::new();
    let mut total = 0u64;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
        if entry.is_dir() {
            continue;
        }
        let Some(rel) = entry.enclosed_name() else {
            continue;
        };
        let hidden = rel.components().any(|c| {
            let n = c.as_os_str().to_string_lossy();
            n.starts_with('.') || n == "__MACOSX"
        });
        if hidden {
            continue;
        }
        total += entry.size();
        if out.len() >= MAX_FILES || total > MAX_TOTAL {
            return Err("el ZIP tiene demasiado contenido".into());
        }
        let target = dest.join(&rel);
        if let Some(dir) = target.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let mut w = std::fs::File::create(&target).map_err(|e| e.to_string())?;
        std::io::copy(&mut (&mut entry).take(MAX_TOTAL), &mut w).map_err(|e| e.to_string())?;
        out.push(target);
    }
    Ok(out)
}

/// Guarda `files` en un ZIP. Los nombres repetidos se numeran.
pub fn write_zip(dst: &Path, files: &[PathBuf]) -> Result<usize, String> {
    use zip::write::SimpleFileOptions;
    let mut zip = zip::ZipWriter::new(std::fs::File::create(dst).map_err(|e| e.to_string())?);
    let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    let mut used: HashSet<String> = HashSet::new();
    for f in files {
        let name = f
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "archivo".into());
        let (stem, ext) = match name.rsplit_once('.') {
            Some((s, e)) => (s.to_string(), format!(".{e}")),
            None => (name.clone(), String::new()),
        };
        let mut candidate = name.clone();
        let mut n = 0;
        while !used.insert(candidate.clone()) {
            n += 1;
            candidate = format!("{stem} ({n}){ext}");
        }
        zip.start_file(candidate, opts).map_err(|e| e.to_string())?;
        let mut r = std::fs::File::open(f).map_err(|e| format!("{}: {e}", f.display()))?;
        std::io::copy(&mut r, &mut zip).map_err(|e| e.to_string())?;
    }
    zip.finish().map_err(|e| e.to_string())?;
    Ok(files.len())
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

/// Todos los archivos de `path` (si es una carpeta, también los de sus subcarpetas, con un límite).
pub fn expand_paths(path: PathBuf) -> Vec<PathBuf> {
    fn walk(dir: &Path, depth: u32, out: &mut Vec<PathBuf>) {
        if depth > 4 || out.len() >= 5000 {
            return;
        }
        let Ok(rd) = std::fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
        entries.sort();
        for p in entries {
            if p.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            {
                continue;
            }
            if p.is_dir() {
                walk(&p, depth + 1, out);
            } else {
                out.push(p);
            }
        }
    }
    if path.is_dir() {
        let mut out = Vec::new();
        walk(&path, 0, &mut out);
        out
    } else {
        vec![path]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("forja-app-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn names_never_collide() {
        let dir = tmp("names");
        let mut reserved = HashSet::new();
        let a = unique_path(&dir, "foto", "png", &reserved);
        assert_eq!(a, dir.join("foto.png"));
        reserved.insert(a);
        let b = unique_path(&dir, "foto", "png", &reserved);
        assert_eq!(b, dir.join("foto (1).png"));
        std::fs::write(&b, b"x").unwrap();
        assert_eq!(
            unique_path(&dir, "foto", "png", &reserved),
            dir.join("foto (2).png")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sizes_are_readable() {
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(1536), "1.5 KB");
        assert_eq!(human_size(5 * 1024 * 1024), "5.0 MB");
    }

    #[test]
    fn folders_are_expanded_and_hidden_files_skipped() {
        let dir = tmp("expand");
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.txt"), b"1").unwrap();
        std::fs::write(dir.join("sub").join("b.txt"), b"2").unwrap();
        std::fs::write(dir.join(".oculto"), b"3").unwrap();
        let found = expand_paths(dir.clone());
        assert_eq!(found.len(), 2);
        assert_eq!(expand_paths(dir.join("a.txt")), vec![dir.join("a.txt")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn name_template_tokens() {
        assert_eq!(apply_name_format("%name%", "foto", "png"), "foto");
        assert_eq!(
            apply_name_format("conv_%name%_%extension%", "a", "mp3"),
            "conv_a_mp3"
        );
        let n = apply_name_format("%name%-%date%-%unix%", "a", "x");
        assert!(n.starts_with("a-20") && !n.contains('%'), "{n}");
        assert_eq!(apply_name_format("  ", "a", "x"), "a");
        assert_eq!(apply_name_format("%name%/..", "a", "x"), "a..");
    }

    #[test]
    fn zip_roundtrip_skips_hidden_and_junk() {
        use std::io::Write;
        let d = std::env::temp_dir().join(format!("forja-zip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let zp = d.join("entrada.zip");
        {
            let mut w = zip::ZipWriter::new(std::fs::File::create(&zp).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            for (n, c) in [
                ("a.txt", "uno"),
                ("sub/b.txt", "dos"),
                ("__MACOSX/._a.txt", "x"),
                (".oculto", "x"),
                ("sub/.DS_Store", "x"),
                ("../fuera.txt", "x"),
            ] {
                w.start_file(n, o).unwrap();
                w.write_all(c.as_bytes()).unwrap();
            }
            w.finish().unwrap();
        }
        let dest = d.join("x");
        let mut got = extract_zip(&zp, &dest).unwrap();
        got.sort();
        assert_eq!(got, vec![dest.join("a.txt"), dest.join("sub/b.txt")]);
        assert!(!d.join("fuera.txt").exists());

        // Dos archivos con el mismo nombre en carpetas distintas no se pisan en el ZIP de salida.
        let out = d.join("salida.zip");
        let n = write_zip(
            &out,
            &[
                dest.join("a.txt"),
                dest.join("sub/b.txt"),
                dest.join("a.txt"),
            ],
        )
        .unwrap();
        assert_eq!(n, 3);
        let mut z = zip::ZipArchive::new(std::fs::File::open(&out).unwrap()).unwrap();
        let mut names: Vec<String> = (0..z.len())
            .map(|i| z.by_index(i).unwrap().name().unwrap().to_string())
            .collect();
        names.sort();
        assert_eq!(names, vec!["a (1).txt", "a.txt", "b.txt"]);
        assert!(extract_zip(&d.join("nada.zip"), &dest).is_err());
        let _ = std::fs::remove_dir_all(&d);
    }
}
