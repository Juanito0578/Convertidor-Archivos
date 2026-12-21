//! Localiza las herramientas externas (ffmpeg, ImageMagick, pandoc).
//!
//! En la versión portable viajan en una carpeta `tools/` junto al ejecutable, así que no hay que
//! instalar nada. Si no están, Forja sigue funcionando con su motor nativo (menos formatos).

use crate::{Engine, Format};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

#[derive(Debug, Clone, Default)]
pub struct Tools {
    pub ffmpeg: Option<PathBuf>,
    pub magick: Option<PathBuf>,
    pub pandoc: Option<PathBuf>,
    /// Formatos que ImageMagick dice soportar en esta instalación: extensión -> (lee, escribe).
    pub(crate) magick_formats: Option<HashMap<String, (bool, bool)>>,
}

impl Tools {
    /// Sin herramientas externas: solo el motor nativo.
    pub fn none() -> Self {
        Self::default()
    }

    /// Busca en `<exe>/tools` (y sus subcarpetas), junto al ejecutable y, por último, en el `PATH`.
    pub fn discover() -> Self {
        Self::discover_in(&Self::default_dirs())
    }

    /// Carpetas donde la versión portable lleva sus herramientas. Cada programa puede ir suelto en
    /// `tools/` o en su propia subcarpeta (ImageMagick necesita sus DLL junto a `magick.exe`).
    pub fn default_dirs() -> Vec<PathBuf> {
        let mut dirs = Vec::new();
        if let Some(exe_dir) = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(Path::to_path_buf))
        {
            let tools = exe_dir.join("tools");
            dirs.push(tools.clone());
            if let Ok(rd) = std::fs::read_dir(&tools) {
                let mut subs: Vec<PathBuf> = rd
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| p.is_dir())
                    .collect();
                subs.sort();
                dirs.extend(subs);
            }
            dirs.push(exe_dir);
        }
        dirs
    }

    pub fn discover_in(dirs: &[PathBuf]) -> Self {
        let mut t = Tools {
            ffmpeg: find(dirs, &["ffmpeg"]),
            // En Windows `convert.exe` es una utilidad del sistema, nunca la de ImageMagick.
            magick: find(
                dirs,
                if cfg!(windows) {
                    &["magick"]
                } else {
                    &["magick", "convert"]
                },
            ),
            pandoc: find(dirs, &["pandoc"]),
            magick_formats: None,
        };
        if let Some(m) = &t.magick {
            t.magick_formats = list_magick_formats(m);
        }
        t
    }

    pub fn has(&self, e: Engine) -> bool {
        match e {
            Engine::Native => true,
            Engine::Ffmpeg => self.ffmpeg.is_some(),
            Engine::Magick => self.magick.is_some(),
            Engine::Pandoc => self.pandoc.is_some(),
        }
    }

    /// ¿Algún motor disponible puede leer este formato?
    pub fn can_read(&self, f: Format) -> bool {
        ALL_ENGINES.iter().any(|&e| self.engine_reads(e, f))
    }

    /// ¿Algún motor disponible puede escribir este formato?
    pub fn can_write(&self, f: Format) -> bool {
        ALL_ENGINES.iter().any(|&e| self.engine_writes(e, f))
    }

    /// Motores disponibles que pueden leer este formato.
    pub fn engines_reading(&self, f: Format) -> Vec<Engine> {
        ALL_ENGINES
            .into_iter()
            .filter(|&e| self.engine_reads(e, f))
            .collect()
    }

    /// Motores disponibles que pueden escribir este formato.
    pub fn engines_writing(&self, f: Format) -> Vec<Engine> {
        ALL_ENGINES
            .into_iter()
            .filter(|&e| self.engine_writes(e, f))
            .collect()
    }

    /// ¿Puede el motor `e` realmente leer este formato en esta máquina?
    pub(crate) fn engine_reads(&self, e: Engine, f: Format) -> bool {
        self.has(e) && f.can_read_with(e) && self.magick_ok(e, f, |(r, _)| r)
    }

    pub(crate) fn engine_writes(&self, e: Engine, f: Format) -> bool {
        self.has(e) && f.can_write_with(e) && self.magick_ok(e, f, |(_, w)| w)
    }

    /// Si ImageMagick informó de sus formatos, solo se confía en los que declara.
    fn magick_ok(&self, e: Engine, f: Format, pick: impl Fn((bool, bool)) -> bool) -> bool {
        if e != Engine::Magick {
            return true;
        }
        match &self.magick_formats {
            Some(map) => map
                .get(&f.ext().to_ascii_uppercase())
                .copied()
                .map(pick)
                .unwrap_or(false),
            None => true,
        }
    }
}

const ALL_ENGINES: [Engine; 4] = [
    Engine::Native,
    Engine::Ffmpeg,
    Engine::Magick,
    Engine::Pandoc,
];

fn find(dirs: &[PathBuf], names: &[&str]) -> Option<PathBuf> {
    let exe_suffix = if cfg!(windows) { ".exe" } else { "" };
    for name in names {
        for d in dirs {
            let p = d.join(format!("{name}{exe_suffix}"));
            if p.is_file() {
                return Some(p);
            }
        }
        if let Some(p) = which(name) {
            return Some(p);
        }
    }
    None
}

fn which(name: &str) -> Option<PathBuf> {
    let exe_suffix = if cfg!(windows) { ".exe" } else { "" };
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|d| d.join(format!("{name}{exe_suffix}")))
            .find(|p| p.is_file())
    })
}

/// Crea un `Command` que no abre una ventana de consola en Windows.
pub(crate) fn command(program: &Path) -> Command {
    let mut c = Command::new(program);
    c.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    c
}

fn list_magick_formats(magick: &Path) -> Option<HashMap<String, (bool, bool)>> {
    let mut c = command(magick);
    // ImageMagick 7 usa `magick -list format`; la 6 (`convert`) acepta lo mismo.
    c.args(["-list", "format"]);
    let out = c.output().ok()?;
    parse_magick_list(&String::from_utf8_lossy(&out.stdout))
}

/// Líneas de la forma `      PNG* PNG       rw-   Portable Network Graphics`.
pub(crate) fn parse_magick_list(text: &str) -> Option<HashMap<String, (bool, bool)>> {
    let mut map = HashMap::new();
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(name), Some(_module), Some(mode)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let b = mode.as_bytes();
        if b.len() != 3 || !b.iter().all(|c| matches!(c, b'r' | b'w' | b'-' | b'+')) {
            continue;
        }
        let name = name.trim_end_matches('*').to_ascii_uppercase();
        map.insert(name, (b[0] == b'r', b[1] == b'w'));
    }
    // Una lista demasiado corta indica que no se pudo interpretar: mejor no filtrar nada.
    (map.len() > 20).then_some(map)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_magick_listing() {
        let mut text = String::from("   Format  Module    Mode  Description\n------\n");
        for i in 0..30 {
            text.push_str(&format!("      FMT{i}* PNG       rw+   algo\n"));
        }
        text.push_str(
            "      3FR  DNG       r--   Hasselblad\n      PNG* PNG       rw-   Portable\n",
        );
        let m = parse_magick_list(&text).unwrap();
        assert_eq!(m["3FR"], (true, false));
        assert_eq!(m["PNG"], (true, true));
        assert!(parse_magick_list("nada util").is_none());
    }
}
