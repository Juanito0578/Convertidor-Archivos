//! Ajustes de la app (se guardan en JSON) y paleta de colores.

use eframe::egui::{self, Color32};
use forja_core::{Category, Options};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theme {
    Black,
    Graphite,
    Light,
}

impl Theme {
    pub const ALL: [Theme; 3] = [Theme::Black, Theme::Graphite, Theme::Light];
    pub fn label(self) -> &'static str {
        match self {
            Theme::Black => "Negro",
            Theme::Graphite => "Grafito",
            Theme::Light => "Claro",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AppSettings {
    // Apariencia
    pub theme: Theme,
    pub accent: [u8; 3],
    pub ui_scale: f32,
    // Conversión (valores por defecto de todos los archivos)
    pub opts: Options,
    /// Detectar el tipo de archivo por su contenido y no solo por la extensión.
    pub detect_by_content: bool,
    /// Usar un formato de destino por defecto para cada tipo de archivo.
    pub defaults_on: bool,
    /// Formato por defecto de cada tipo: "Image" -> "png".
    pub defaults: BTreeMap<String, String>,
    // Salida
    pub out_dir: Option<PathBuf>,
    /// Plantilla del nombre: %name% %extension% %date% %time% %datetime% %unix%
    pub name_format: String,
    pub parallel: usize,
    /// Carpeta adicional donde buscar ffmpeg, ImageMagick y pandoc.
    pub tools_dir: Option<PathBuf>,
    /// Último destino elegido para cada formato de origen (p. ej. "mp4" -> "mp3").
    pub last_target: BTreeMap<String, String>,
}

impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: Theme::Black,
            accent: [0xFF, 0x7A, 0x1A],
            ui_scale: 1.0,
            opts: Options::default(),
            detect_by_content: true,
            defaults_on: false,
            defaults: BTreeMap::new(),
            out_dir: None,
            name_format: "%name%".into(),
            parallel: 2,
            tools_dir: None,
            last_target: BTreeMap::new(),
        }
    }
}

impl AppSettings {
    /// Formato de destino por defecto para un tipo de archivo, si está activado.
    pub fn default_target(&self, cat: Category) -> Option<&str> {
        if !self.defaults_on {
            return None;
        }
        self.defaults.get(&format!("{cat:?}")).map(String::as_str)
    }

    /// Corrige valores fuera de rango (por ejemplo, de un archivo editado a mano).
    pub fn sanitized(mut self) -> Self {
        self.ui_scale = self.ui_scale.clamp(0.7, 2.0);
        sanitize_options(&mut self.opts);
        self.parallel = self.parallel.clamp(1, 16);
        if self.name_format.trim().is_empty() {
            self.name_format = "%name%".into();
        }
        // Evita nombres con separadores de ruta.
        self.name_format
            .retain(|c| !matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'));
        self
    }

    /// Modo portable: si junto al ejecutable hay un `portable.txt` (o ya un `settings.json`),
    /// los ajustes viajan en esa carpeta. Si no, van a la carpeta de configuración del usuario.
    pub fn file_path() -> Option<PathBuf> {
        if let Some(dir) = std::env::current_exe()
            .ok()
            .and_then(|e| e.parent().map(|p| p.to_path_buf()))
        {
            if dir.join("portable.txt").exists() || dir.join("forja-settings.json").exists() {
                return Some(dir.join("forja-settings.json"));
            }
        }
        let base = if cfg!(windows) {
            std::env::var_os("APPDATA").map(PathBuf::from)
        } else if cfg!(target_os = "macos") {
            std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
        } else {
            std::env::var_os("XDG_CONFIG_HOME")
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        };
        base.map(|b| b.join("Forja").join("settings.json"))
    }

    pub fn load() -> Self {
        Self::file_path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<AppSettings>(&s).ok())
            .map(AppSettings::sanitized)
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = Self::file_path() else {
            return;
        };
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(path, json);
        }
    }
}

/// Deja las opciones dentro de rangos que las herramientas aceptan.
pub fn sanitize_options(o: &mut Options) {
    o.quality = o.quality.clamp(1, 100);
    o.audio_kbps = o.audio_kbps.clamp(32, 512);
    o.video_crf = o.video_crf.clamp(0, 51);
    o.anim_fps = o.anim_fps.clamp(1, 60);
    o.anim_width = o.anim_width.min(8000);
    o.img_width = o.img_width.min(20000);
    o.img_height = o.img_height.min(20000);
    o.video_width = o.video_width.min(8192);
    o.video_height = o.video_height.min(8192);
    o.video_fps = o.video_fps.min(240);
    o.video_kbps = o.video_kbps.min(200_000);
    o.channels = o.channels.min(8);
    o.sample_rate = o.sample_rate.min(192_000);
    if !matches!(o.color_depth, 0 | 8 | 16) {
        o.color_depth = 0;
    }
    let pick = |v: &mut String, list: &[&str], d: &str| {
        if !list.contains(&v.as_str()) {
            *v = d.into();
        }
    };
    pick(&mut o.resize_mode, forja_core::RESIZE_MODES, "fit");
    pick(&mut o.color_space, forja_core::COLOR_SPACES, "auto");
    pick(&mut o.video_preset, forja_core::VIDEO_PRESETS, "medium");
    pick(&mut o.video_codec, forja_core::VIDEO_CODECS, "auto");
    pick(&mut o.vector_mode, forja_core::VECTOR_MODES, "poster");
}

/// Colores de la interfaz derivados del tema y del color de acento.
#[derive(Clone, Copy)]
pub struct Palette {
    pub bg: Color32,
    pub panel: Color32,
    pub raised: Color32,
    pub line: Color32,
    pub text: Color32,
    pub muted: Color32,
    pub accent: Color32,
    pub accent_dim: Color32,
    /// Color del texto sobre un botón de acento.
    pub ink: Color32,
    pub error: Color32,
    pub warn: Color32,
}

impl Palette {
    pub fn new(theme: Theme, accent: [u8; 3]) -> Self {
        let accent_c = Color32::from_rgb(accent[0], accent[1], accent[2]);
        let (bg, panel, raised, line, text, muted, error) = match theme {
            Theme::Black => (
                rgb(0x0A0A0A),
                rgb(0x151515),
                rgb(0x202020),
                rgb(0x333333),
                rgb(0xF2F2F2),
                rgb(0x8E8E8E),
                rgb(0xFF5C5C),
            ),
            Theme::Graphite => (
                rgb(0x16181C),
                rgb(0x1E2126),
                rgb(0x2A2E35),
                rgb(0x3A3F48),
                rgb(0xECEEF1),
                rgb(0x959BA6),
                rgb(0xFF6B6B),
            ),
            Theme::Light => (
                rgb(0xF4F4F2),
                rgb(0xFFFFFF),
                rgb(0xECECE8),
                rgb(0xD6D6D0),
                rgb(0x1B1B1B),
                rgb(0x6B6B66),
                rgb(0xC62828),
            ),
        };
        let dim_base = if theme == Theme::Light {
            Color32::WHITE
        } else {
            bg
        };
        Self {
            bg,
            panel,
            raised,
            line,
            text,
            muted,
            accent: accent_c,
            accent_dim: mix(
                accent_c,
                dim_base,
                if theme == Theme::Light { 0.82 } else { 0.72 },
            ),
            ink: if luminance(accent_c) > 0.55 {
                rgb(0x111111)
            } else {
                Color32::WHITE
            },
            error,
            warn: rgb(0xFFB020),
        }
    }
}

fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

/// Mezcla `a` con `b`; `t` es la parte de `b` (0 = solo `a`, 1 = solo `b`).
fn mix(a: Color32, b: Color32, t: f32) -> Color32 {
    let f = |x: u8, y: u8| (x as f32 * (1.0 - t) + y as f32 * t).round() as u8;
    Color32::from_rgb(f(a.r(), b.r()), f(a.g(), b.g()), f(a.b(), b.b()))
}

fn luminance(c: Color32) -> f32 {
    (0.2126 * c.r() as f32 + 0.7152 * c.g() as f32 + 0.0722 * c.b() as f32) / 255.0
}

/// Color de cada tipo de archivo (insignias y chips).
pub fn category_color(cat: Category) -> Color32 {
    match cat {
        Category::Image => rgb(0xFFB020),
        Category::Audio => rgb(0xFF7A1A),
        Category::Video => rgb(0xFF4D5E),
        Category::Document => rgb(0x4FC3A1),
        Category::Data => rgb(0x6EA8FF),
    }
}

pub fn apply_theme(ctx: &egui::Context, theme: Theme, p: &Palette) {
    let mut v = if theme == Theme::Light {
        egui::Visuals::light()
    } else {
        egui::Visuals::dark()
    };
    v.panel_fill = p.bg;
    v.window_fill = p.panel;
    v.window_stroke = egui::Stroke::new(1.0, p.line);
    v.extreme_bg_color = p.bg;
    v.faint_bg_color = p.panel;
    v.override_text_color = Some(p.text);
    v.hyperlink_color = p.accent;
    v.selection.bg_fill = p.accent_dim;
    v.selection.stroke = egui::Stroke::new(1.0, p.accent);

    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, p.line);
    for w in [&mut v.widgets.inactive, &mut v.widgets.open] {
        w.bg_fill = p.raised;
        w.weak_bg_fill = p.raised;
        w.bg_stroke = egui::Stroke::new(1.0, p.line);
    }
    v.widgets.hovered.bg_fill = p.raised;
    v.widgets.hovered.weak_bg_fill = p.raised;
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, p.accent);
    v.widgets.active.bg_fill = p.accent_dim;
    v.widgets.active.weak_bg_fill = p.accent_dim;
    v.widgets.active.bg_stroke = egui::Stroke::new(1.0, p.accent);
    ctx.set_visuals(v);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_roundtrip_and_sanitize() {
        let mut s = AppSettings {
            accent: [10, 200, 30],
            ..AppSettings::default()
        };
        s.last_target.insert("mp4".into(), "mp3".into());
        let json = serde_json::to_string(&s).unwrap();
        let back: AppSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(back, s);

        // Un archivo antiguo o incompleto sigue cargando con valores por defecto.
        let partial: AppSettings =
            serde_json::from_str(r#"{"opts": {"quality": 250, "video_preset": "x"}, "name_format": "a/b", "parallel": 0}"#).unwrap();
        let ok = partial.sanitized();
        assert_eq!(
            (ok.opts.quality, ok.parallel, ok.name_format.as_str()),
            (100, 1, "ab")
        );
        assert_eq!(ok.theme, Theme::Black);
        assert_eq!(ok.opts.video_preset, "medium");
        assert_eq!(
            ok.opts.audio_kbps, 192,
            "lo no indicado conserva el valor por defecto"
        );
    }

    #[test]
    fn ink_contrasts_with_accent() {
        assert_eq!(
            Palette::new(Theme::Black, [0xFF, 0xE0, 0x40]).ink,
            rgb(0x111111)
        );
        assert_eq!(
            Palette::new(Theme::Black, [0x20, 0x20, 0xC0]).ink,
            Color32::WHITE
        );
    }
}
