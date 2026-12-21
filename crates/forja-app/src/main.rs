// En Windows, no abrir una consola detrás de la ventana.
#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod settings;
mod thumbs;
mod util;

use eframe::egui::{
    self, Align, Align2, Color32, FontId, RichText, Sense, Stroke, StrokeKind, Vec2,
};
use forja_core::{
    convert_file_ctl, engine_for, targets, CancelToken, Category, Engine, Error as CoreError,
    Format, Options, Tools,
};
use settings::{apply_theme, category_color, AppSettings, Palette, Theme};
use std::{
    collections::{HashMap, HashSet},
    panic::{catch_unwind, AssertUnwindSafe},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc::{channel, Receiver, Sender},
        Arc,
    },
};

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Forja")
            .with_inner_size([860.0, 640.0])
            .with_min_inner_size([620.0, 460.0])
            .with_icon(app_icon())
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "Forja",
        options,
        Box::new(|cc| {
            let mut app = App::new(&cc.egui_ctx);
            // Archivos pasados como argumentos (p. ej. «Abrir con Forja»).
            for arg in std::env::args_os().skip(1) {
                app.add_path(PathBuf::from(arg));
            }
            // Ayuda para pruebas y capturas: FORJA_OPEN=picker | settings[:look|convert|output|engines]
            if let Ok(what) = std::env::var("FORJA_OPEN") {
                app.open_for_demo(&what);
            }
            Ok(Box::new(app))
        }),
    )
}

/// Icono de la ventana dibujado a mano: una «F» sobre un cuadrado naranja.
fn app_icon() -> egui::IconData {
    const S: usize = 64;
    let mut rgba = vec![0u8; S * S * 4];
    let mut put = |x0: usize, y0: usize, x1: usize, y1: usize, c: [u8; 4]| {
        for y in y0..y1 {
            for x in x0..x1 {
                rgba[(y * S + x) * 4..(y * S + x) * 4 + 4].copy_from_slice(&c);
            }
        }
    };
    put(2, 2, 62, 62, [0xFF, 0x7A, 0x1A, 0xFF]);
    for (x0, y0, x1, y1) in [(20, 14, 30, 50), (20, 14, 46, 24), (20, 29, 40, 38)] {
        put(x0, y0, x1, y1, [0x0A, 0x0A, 0x0A, 0xFF]);
    }
    egui::IconData {
        rgba,
        width: S as u32,
        height: S as u32,
    }
}

enum State {
    Idle,
    Queued,
    Working,
    Done(Finished),
    Failed(String),
}

/// Resultado de una conversión terminada.
struct Finished {
    path: PathBuf,
    secs: f32,
    engine: &'static str,
}

enum Outcome {
    Done { engine: &'static str, secs: f32 },
    Cancelled,
    Failed(String),
}

struct Job {
    id: u64,
    path: PathBuf,
    /// Carpeta de la que viene el archivo si se sacó de un ZIP («junto al original»).
    origin_dir: Option<PathBuf>,
    name: String,
    size: u64,
    from: Option<Format>,
    to: Option<Format>,
    state: State,
    cancel: Option<CancelToken>,
    /// Ajustes propios de este archivo (si no, valen los generales).
    opts: Option<Options>,
    thumb: Option<egui::TextureHandle>,
}

enum Action {
    Remove(usize),
    Pick(u64),
    Start(usize),
    Reveal(PathBuf),
    Settings(u64),
}

/// Ventana de ajustes de conversión abierta sobre un archivo.
struct Dlg {
    job_id: u64,
    cat: Category,
    opts: Options,
}

type JobResult = (u64, PathBuf, Outcome);

#[derive(PartialEq, Clone, Copy)]
enum Page {
    Convert,
    Formats,
    Settings,
    About,
}

#[derive(PartialEq, Clone, Copy)]
enum Tab {
    Look,
    Convert,
    Output,
    Engines,
}

struct App {
    jobs: Vec<Job>,
    next_id: u64,
    st: AppSettings,
    saved: AppSettings,
    pal: Palette,
    pal_key: (Theme, [u8; 3]),
    scale_applied: f32,
    tools: Arc<Tools>,
    targets_cache: HashMap<Format, Vec<Format>>,
    reach: Option<(usize, usize)>,
    tx: Sender<JobResult>,
    rx: Receiver<JobResult>,
    reserved: HashSet<PathBuf>,
    picker: Option<u64>,
    picker_all: bool,
    /// El selector de formato pone el destino de todos los archivos a la vez.
    picker_for_all: bool,
    dlg: Option<Dlg>,
    formats_search: String,
    tmp_dirs: Vec<PathBuf>,
    note: Option<String>,
    note_tx: Sender<String>,
    note_rx: Receiver<String>,
    thumb_tx: Sender<thumbs::Request>,
    thumb_rx: Receiver<thumbs::Reply>,
    picker_search: String,
    page: Page,
    tab: Tab,
}

fn find_tools(st: &AppSettings) -> Tools {
    let mut dirs = Vec::new();
    if let Some(d) = &st.tools_dir {
        dirs.push(d.clone());
    }
    dirs.extend(Tools::default_dirs());
    Tools::discover_in(&dirs)
}

impl App {
    fn new(ctx: &egui::Context) -> Self {
        let st = AppSettings::load();
        let pal = Palette::new(st.theme, st.accent);
        apply_theme(ctx, st.theme, &pal);
        ctx.set_zoom_factor(st.ui_scale);
        let (tx, rx) = channel();
        let (note_tx, note_rx) = channel();
        let (thumb_tx, thumb_rx) = thumbs::spawn_worker(ctx.clone());
        Self {
            jobs: Vec::new(),
            next_id: 0,
            pal_key: (st.theme, st.accent),
            scale_applied: st.ui_scale,
            tools: Arc::new(find_tools(&st)),
            saved: st.clone(),
            st,
            pal,
            targets_cache: HashMap::new(),
            reach: None,
            tx,
            rx,
            reserved: HashSet::new(),
            picker: None,
            picker_all: true,
            picker_for_all: false,
            dlg: None,
            formats_search: String::new(),
            tmp_dirs: Vec::new(),
            note: None,
            note_tx,
            note_rx,
            thumb_tx,
            thumb_rx,
            picker_search: String::new(),
            page: Page::Convert,
            tab: Tab::Look,
        }
    }

    fn open_for_demo(&mut self, what: &str) {
        match what.split_once(':').unwrap_or((what, "")) {
            ("formats", _) => self.page = Page::Formats,
            ("about", _) => self.page = Page::About,
            ("picker", _) => self.picker = self.jobs.first().map(|j| j.id),
            ("dialog", cat) => {
                if let Some(j) = self.jobs.first() {
                    let cat = match cat {
                        "video" => Category::Video,
                        "audio" => Category::Audio,
                        _ => Category::Image,
                    };
                    self.dlg = Some(Dlg {
                        job_id: j.id,
                        cat,
                        opts: self.st.opts.clone(),
                    });
                }
            }
            ("settings", tab) => {
                self.page = Page::Settings;
                self.tab = match tab {
                    "convert" => Tab::Convert,
                    "output" => Tab::Output,
                    "engines" => Tab::Engines,
                    _ => Tab::Look,
                };
            }
            _ => {}
        }
    }

    fn targets_of(&mut self, from: Format) -> Vec<Format> {
        let tools = self.tools.clone();
        self.targets_cache
            .entry(from)
            .or_insert_with(|| targets(&tools, from))
            .clone()
    }

    fn rediscover(&mut self) {
        self.tools = Arc::new(find_tools(&self.st));
        self.targets_cache.clear();
        self.reach = None;
        // Los archivos que no tenían conversiones pueden tenerlas ahora.
        for i in 0..self.jobs.len() {
            let from = self.jobs[i].from;
            let t = from.map(|f| self.targets_of(f)).unwrap_or_default();
            let job = &mut self.jobs[i];
            if let Some(to) = job.to {
                if !t.contains(&to) {
                    job.to = None;
                }
            }
            if matches!(job.state, State::Failed(_)) && job.to.is_none() && !t.is_empty() {
                job.state = State::Idle;
            }
        }
    }

    fn add_path(&mut self, path: PathBuf) {
        for p in util::expand_paths(path) {
            let is_zip = p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"));
            if is_zip {
                self.add_zip(p);
            } else {
                self.add_file(p, None);
            }
        }
    }

    /// Un ZIP no se convierte: se abre y se añaden sus archivos.
    fn add_zip(&mut self, zip: PathBuf) {
        static N: AtomicU64 = AtomicU64::new(0);
        let dest = std::env::temp_dir().join(format!(
            "forja-zip-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let origin = zip.parent().map(Path::to_path_buf);
        match util::extract_zip(&zip, &dest) {
            Ok(files) if !files.is_empty() => {
                self.tmp_dirs.push(dest);
                let n = files.len();
                for f in files {
                    self.add_file(f, origin.clone());
                }
                self.note = Some(format!("{n} archivo(s) sacados de {}", zip.display()));
            }
            Ok(_) => {
                let _ = std::fs::remove_dir_all(&dest);
                self.note = Some("El ZIP no contiene archivos que convertir".into());
            }
            Err(e) => {
                let _ = std::fs::remove_dir_all(&dest);
                self.note = Some(format!("No se pudo abrir el ZIP: {e}"));
            }
        }
    }

    /// Reúne las conversiones terminadas en un único ZIP elegido por el usuario.
    fn download_all(&mut self, ctx: &egui::Context) {
        let files: Vec<PathBuf> = self
            .jobs
            .iter()
            .filter_map(|j| match &j.state {
                State::Done(d) => Some(d.path.clone()),
                _ => None,
            })
            .collect();
        if files.is_empty() {
            return;
        }
        let name = format!(
            "{}.zip",
            util::apply_name_format(&self.st.name_format, "convertidos", "zip")
        );
        let mut dlg = rfd::FileDialog::new()
            .set_title("Guardar todo en un ZIP")
            .set_file_name(name)
            .add_filter("ZIP", &["zip"]);
        if let Some(d) = &self.st.out_dir {
            dlg = dlg.set_directory(d);
        }
        let Some(dst) = dlg.save_file() else { return };
        self.note = Some("Creando ZIP…".into());
        let (tx, ctx) = (self.note_tx.clone(), ctx.clone());
        std::thread::spawn(move || {
            let msg = match util::write_zip(&dst, &files) {
                Ok(n) => format!("ZIP guardado con {n} archivo(s): {}", dst.display()),
                Err(e) => format!("No se pudo crear el ZIP: {e}"),
            };
            let _ = tx.send(msg);
            ctx.request_repaint();
        });
    }

    fn add_file(&mut self, path: PathBuf, origin_dir: Option<PathBuf>) {
        if !path.is_file() || self.jobs.iter().any(|j| j.path == path) {
            return;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        let head = read_head(&path);
        let from = if self.st.detect_by_content {
            Format::detect_by_content(&name, &head)
        } else {
            // Sin detección por contenido, solo cuenta la extensión.
            name.rsplit_once('.')
                .and_then(|(_, ext)| Format::from_extension(ext))
        };
        let avail = from.map(|f| self.targets_of(f)).unwrap_or_default();
        let default = from
            .and_then(|f| self.st.default_target(f.category()))
            .and_then(Format::from_extension)
            .filter(|t| avail.contains(t));
        let to = default.or_else(|| {
            from.and_then(|f| self.st.last_target.get(f.ext()))
                .and_then(|e| Format::from_extension(e))
                .filter(|t| avail.contains(t))
        });
        let state = match from {
            None => State::Failed("Formato no reconocido".into()),
            Some(_) if avail.is_empty() => State::Failed(
                "No hay conversiones disponibles para este formato con los motores instalados"
                    .into(),
            ),
            Some(_) => State::Idle,
        };
        self.next_id += 1;
        self.jobs.push(Job {
            id: self.next_id,
            path,
            origin_dir,
            name,
            size,
            from,
            to,
            state,
            cancel: None,
            opts: None,
            thumb: None,
        });
        if let Some(f) = from {
            if matches!(f.category(), Category::Image | Category::Video) {
                let _ = self.thumb_tx.send(thumbs::Request {
                    id: self.next_id,
                    path: self.jobs.last().map(|j| j.path.clone()).unwrap_or_default(),
                    ext: f.ext().to_string(),
                    category: f.category(),
                    ffmpeg: self.tools.ffmpeg.clone(),
                    magick: self.tools.magick.clone(),
                });
            }
        }
    }

    fn can_start(j: &Job) -> bool {
        j.to.is_some() && matches!(j.state, State::Idle | State::Failed(_))
    }

    fn pump(&mut self, ctx: &egui::Context) {
        let working = self
            .jobs
            .iter()
            .filter(|j| matches!(j.state, State::Working))
            .count();
        let mut free = self.st.parallel.saturating_sub(working);
        for i in 0..self.jobs.len() {
            if free == 0 {
                break;
            }
            if matches!(self.jobs[i].state, State::Queued) {
                self.spawn(ctx, i);
                free -= 1;
            }
        }
    }

    fn spawn(&mut self, ctx: &egui::Context, i: usize) {
        let job = &self.jobs[i];
        let (Some(from), Some(to)) = (job.from, job.to) else {
            return;
        };
        let dir = self
            .st
            .out_dir
            .clone()
            .or_else(|| job.origin_dir.clone())
            .or_else(|| job.path.parent().map(Path::to_path_buf))
            .unwrap_or_default();
        let stem = job
            .path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "salida".into());
        let name = util::apply_name_format(&self.st.name_format, &stem, to.out_ext());
        let dst = util::unique_path(&dir, &name, to.out_ext(), &self.reserved);
        self.reserved.insert(dst.clone());

        let (id, src) = (job.id, job.path.clone());
        let (tools, opts, tx, ctx) = (
            self.tools.clone(),
            self.jobs[i]
                .opts
                .clone()
                .unwrap_or_else(|| self.st.opts.clone()),
            self.tx.clone(),
            ctx.clone(),
        );
        let cancel = CancelToken::new();
        self.jobs[i].cancel = Some(cancel.clone());
        self.jobs[i].state = State::Working;
        std::thread::spawn(move || {
            let started = std::time::Instant::now();
            // Un archivo corrupto no debe dejar la tarea «convirtiendo» para siempre.
            let result = catch_unwind(AssertUnwindSafe(|| {
                convert_file_ctl(&tools, &src, from, to, &opts, &dst, &cancel)
            }))
            .unwrap_or_else(|_| Err(CoreError::Io("error interno al procesar el archivo".into())));
            let outcome = match result {
                Ok(engine) => Outcome::Done {
                    engine: engine.label(),
                    secs: started.elapsed().as_secs_f32(),
                },
                Err(CoreError::Cancelled) => Outcome::Cancelled,
                Err(e) => Outcome::Failed(e.to_string()),
            };
            let _ = tx.send((id, dst, outcome));
            ctx.request_repaint();
        });
    }

    /// Cancela lo que se está convirtiendo y saca de la cola lo que no ha empezado.
    fn stop_all(&mut self) {
        for j in &mut self.jobs {
            match j.state {
                State::Queued => j.state = State::Idle,
                State::Working => {
                    if let Some(c) = &j.cancel {
                        c.cancel();
                    }
                }
                _ => {}
            }
        }
    }

    /// Convierte las miniaturas terminadas en texturas.
    fn poll_thumbs(&mut self, ctx: &egui::Context) {
        while let Ok((id, img)) = self.thumb_rx.try_recv() {
            if let (Some(img), Some(job)) = (img, self.jobs.iter_mut().find(|j| j.id == id)) {
                job.thumb = Some(ctx.load_texture(
                    format!("thumb-{id}"),
                    img,
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
    }

    fn poll(&mut self) {
        while let Ok(m) = self.note_rx.try_recv() {
            self.note = Some(m);
        }
        while let Ok((id, dst, outcome)) = self.rx.try_recv() {
            self.reserved.remove(&dst);
            if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) {
                job.cancel = None;
                job.state = match outcome {
                    Outcome::Done { engine, secs } => State::Done(Finished {
                        path: dst,
                        secs,
                        engine,
                    }),
                    Outcome::Cancelled => State::Idle,
                    Outcome::Failed(e) => State::Failed(e),
                };
            }
        }
    }

    /// Pone el formato de destino a todos los archivos que lo admiten.
    fn set_target_all(&mut self, to: Format) {
        for i in 0..self.jobs.len() {
            if matches!(self.jobs[i].state, State::Working | State::Queued) {
                continue;
            }
            let Some(jf) = self.jobs[i].from else {
                continue;
            };
            if self.targets_of(jf).contains(&to) {
                self.st
                    .last_target
                    .insert(jf.ext().to_string(), to.ext().to_string());
                self.jobs[i].to = Some(to);
                if matches!(self.jobs[i].state, State::Done(_) | State::Failed(_)) {
                    self.jobs[i].state = State::Idle;
                }
            }
        }
    }

    fn choose_target(&mut self, job_id: u64, to: Format) {
        let Some(idx) = self.jobs.iter().position(|j| j.id == job_id) else {
            return;
        };
        let Some(from) = self.jobs[idx].from else {
            return;
        };
        let category = from.category();
        let apply_all = self.picker_all;
        self.st
            .last_target
            .insert(from.ext().to_string(), to.ext().to_string());
        for i in 0..self.jobs.len() {
            let same = self.jobs[i].id == job_id;
            if !same && !(apply_all && self.jobs[i].from.map(|f| f.category()) == Some(category)) {
                continue;
            }
            if matches!(self.jobs[i].state, State::Working | State::Queued) {
                continue;
            }
            let Some(jf) = self.jobs[i].from else {
                continue;
            };
            if self.targets_of(jf).contains(&to) {
                self.jobs[i].to = Some(to);
                if matches!(self.jobs[i].state, State::Done(_) | State::Failed(_)) {
                    self.jobs[i].state = State::Idle;
                }
            }
        }
    }

    fn missing_tools(&self) -> Vec<&'static str> {
        [Engine::Ffmpeg, Engine::Magick, Engine::Pandoc]
            .into_iter()
            .filter(|&e| !self.tools.has(e))
            .map(Engine::label)
            .collect()
    }

    // ───────────────────────────── interfaz ─────────────────────────────

    fn header(&mut self, ui: &mut egui::Ui) {
        let pal = self.pal;
        ui.horizontal(|ui| {
            ui.label(RichText::new("FORJA").size(28.0).strong().color(pal.accent));
            ui.add_space(14.0);
            for (p, label) in [
                (Page::Convert, "Convertir"),
                (Page::Formats, "Formatos"),
                (Page::Settings, "Ajustes"),
                (Page::About, "Acerca de"),
            ] {
                let selected = self.page == p;
                let text = RichText::new(label).strong().color(if selected {
                    pal.accent
                } else {
                    pal.muted
                });
                if ui.selectable_label(selected, text).clicked() {
                    self.page = p;
                }
            }
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                let missing = self.missing_tools();
                let (text, color) = if missing.is_empty() {
                    ("Motores completos".to_string(), pal.accent)
                } else {
                    (format!("Faltan: {}", missing.join(", ")), pal.warn)
                };
                if ui
                    .add(egui::Button::new(RichText::new(text).small().color(color)).frame(false))
                    .clicked()
                {
                    self.page = Page::Settings;
                    self.tab = Tab::Engines;
                }
            });
        });
    }

    fn formats_page(&mut self, ui: &mut egui::Ui) {
        let pal = self.pal;
        let tools = self.tools.clone();
        ui.add(
            egui::TextEdit::singleline(&mut self.formats_search)
                .hint_text("Buscar formato (mp3, png, docx…)")
                .desired_width(f32::INFINITY),
        );
        ui.add_space(4.0);
        ui.label(
            RichText::new(
                "Color pleno: se puede leer y escribir · Apagado: solo entrada o solo salida · Muy tenue: falta un motor",
            )
            .small()
            .color(pal.muted),
        );
        ui.add_space(8.0);
        let needle = self
            .formats_search
            .trim()
            .trim_start_matches('.')
            .to_ascii_lowercase();
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for cat in Category::ALL {
                    let all: Vec<Format> = Format::by_category(cat).collect();
                    let list: Vec<Format> = all
                        .iter()
                        .copied()
                        .filter(|f| f.ext().contains(&needle))
                        .collect();
                    if list.is_empty() {
                        continue;
                    }
                    let color = category_color(cat);
                    let readable = all.iter().filter(|&&f| tools.can_read(f)).count();
                    let writable = all.iter().filter(|&&f| tools.can_write(f)).count();
                    let engines: &[Engine] = match cat {
                        Category::Image => &[Engine::Magick, Engine::Native],
                        Category::Audio | Category::Video => &[Engine::Ffmpeg, Engine::Native],
                        Category::Document => &[Engine::Pandoc, Engine::Native],
                        Category::Data => &[Engine::Native],
                    };
                    egui::Frame::new()
                        .fill(pal.panel)
                        .stroke(Stroke::new(1.0, pal.line))
                        .corner_radius(10.0)
                        .inner_margin(12.0)
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(cat.label()).size(18.0).strong().color(color));
                                ui.label(
                                    RichText::new(format!(
                                        "{} formatos · {readable} de entrada · {writable} de salida",
                                        all.len()
                                    ))
                                    .color(pal.muted),
                                );
                            });
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new("Motores:").small().color(pal.muted));
                                for &e in engines {
                                    let ok = e == Engine::Native || tools.has(e);
                                    let (t, c) = if ok {
                                        (format!("{} · listo", e.label()), pal.accent)
                                    } else {
                                        (format!("{} (no encontrado)", e.label()), pal.warn)
                                    };
                                    ui.label(RichText::new(t).small().color(c));
                                }
                            });
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                for f in list {
                                    let (r, w) = (tools.can_read(f), tools.can_write(f));
                                    let (text_c, fill, tip) = match (r, w) {
                                        (true, true) => (color, color.gamma_multiply(0.16), format!("Entrada: {} · Salida: {}", names(&tools.engines_reading(f)), names(&tools.engines_writing(f)))),
                                        (true, false) => (color.gamma_multiply(0.55), color.gamma_multiply(0.06), format!("Solo entrada ({}): se puede abrir pero no crear", names(&tools.engines_reading(f)))),
                                        (false, true) => (color.gamma_multiply(0.55), color.gamma_multiply(0.06), format!("Solo salida ({}): se puede crear pero no abrir", names(&tools.engines_writing(f)))),
                                        (false, false) => (pal.muted.gamma_multiply(0.5), Color32::TRANSPARENT, "No disponible con los motores instalados".to_string()),
                                    };
                                    let mut label = RichText::new(f.to_string()).strong().color(text_c);
                                    if !r && w {
                                        label = label.italics();
                                    }
                                    ui.add(
                                        egui::Button::new(label)
                                            .fill(fill)
                                            .stroke(Stroke::new(1.0, text_c.gamma_multiply(0.6)))
                                            .corner_radius(12.0)
                                            .sense(Sense::hover()),
                                    )
                                    .on_hover_text(tip);
                                }
                            });
                        });
                    ui.add_space(8.0);
                }
            });
    }

    fn about_page(&mut self, ui: &mut egui::Ui) {
        let pal = self.pal;
        ui.add_space(8.0);
        ui.label(RichText::new("Forja").size(26.0).strong().color(pal.accent));
        ui.label(RichText::new(format!("versión {}", env!("CARGO_PKG_VERSION"))).color(pal.muted));
        ui.add_space(10.0);
        ui.label("Convierte imágenes, audio, vídeo, documentos y datos sin salir de tu equipo: nada se sube a internet.");
        ui.add_space(8.0);
        ui.label("Usa ffmpeg (audio y vídeo), ImageMagick (imágenes) y pandoc (documentos), más un motor propio en Rust para datos y para lo más habitual cuando faltan las herramientas.");
        ui.add_space(8.0);
        ui.label(RichText::new("Licencia: AGPL-3.0-or-later. Las herramientas incluidas en la versión portable conservan sus propias licencias (carpeta «licencias»).").small().color(pal.muted));
        ui.add_space(6.0);
        ui.label(RichText::new("Inspirada en el proyecto de código abierto VERT (AGPL-3.0). Forja no copia su código; solo parte de sus listas de formatos.").small().color(pal.muted));
        ui.add_space(12.0);
        if let Some(path) = AppSettings::file_path() {
            ui.label(
                RichText::new(format!("Ajustes guardados en: {}", path.display()))
                    .small()
                    .color(pal.muted),
            );
        }
    }

    fn drop_zone(&mut self, ui: &mut egui::Ui, hovering: bool) {
        let pal = self.pal;
        let (stroke, fill) = if hovering {
            (Stroke::new(2.0, pal.accent), pal.accent_dim)
        } else {
            (Stroke::new(1.5, pal.line), pal.panel)
        };
        egui::Frame::new()
            .fill(fill)
            .stroke(stroke)
            .corner_radius(12.0)
            .inner_margin(egui::Margin::symmetric(12, 18))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new("Suelta aquí tus archivos o carpetas")
                            .size(17.0)
                            .strong(),
                    );
                    ui.add_space(6.0);
                    if ui.add(primary(&pal, "Elegir archivos…")).clicked() {
                        if let Some(files) = rfd::FileDialog::new()
                            .set_title("Elegir archivos")
                            .pick_files()
                        {
                            for f in files {
                                self.add_path(f);
                            }
                        }
                    }
                    ui.add_space(4.0);
                    ui.label(
                        RichText::new("Imágenes, audio, vídeo, documentos y datos")
                            .color(pal.muted)
                            .small(),
                    );
                });
            });
    }

    // Dibujar un botón dentro de la rama es intencionado: así solo se muestra en ese estado.
    #[allow(clippy::collapsible_match)]
    fn job_card(
        ui: &mut egui::Ui,
        pal: &Palette,
        idx: usize,
        job: &Job,
        actions: &mut Vec<Action>,
    ) {
        egui::Frame::new()
            .fill(pal.panel)
            .stroke(Stroke::new(1.0, pal.line))
            .corner_radius(10.0)
            .inner_margin(10.0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    badge(ui, job.from, job.thumb.as_ref());
                    ui.vertical(|ui| {
                        ui.set_max_width((ui.available_width() - 340.0).max(120.0));
                        ui.add(egui::Label::new(RichText::new(&job.name).strong()).truncate());
                        let kind = job.from.map(|f| f.category().label()).unwrap_or("Desconocido");
                        ui.label(RichText::new(format!("{kind} · {}", util::human_size(job.size))).color(pal.muted).small());
                    });
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        let busy = matches!(job.state, State::Working | State::Queued);
                        if ui.add_enabled(!matches!(job.state, State::Working), secondary(pal, "Quitar")).clicked() {
                            actions.push(Action::Remove(idx));
                        }
                        match &job.state {
                            State::Working => {
                                ui.spinner();
                            }
                            State::Queued => {
                                ui.label(RichText::new("En cola").color(pal.muted));
                            }
                            State::Done(d) => {
                                if ui.add(secondary(pal, "Mostrar")).clicked() {
                                    actions.push(Action::Reveal(d.path.clone()));
                                }
                            }
                            State::Idle | State::Failed(_) if job.to.is_some() => {
                                if ui.add(primary(pal, "Convertir")).clicked() {
                                    actions.push(Action::Start(idx));
                                }
                            }
                            _ => {}
                        }
                        let tunable = job.from.is_some_and(|f| matches!(f.category(), Category::Image | Category::Audio | Category::Video));
                        if tunable {
                            let label = if job.opts.is_some() { "Ajustes •" } else { "Ajustes" };
                            if ui
                                .add_enabled(!busy, secondary(pal, label))
                                .on_hover_text(if job.opts.is_some() {
                                    "Este archivo tiene ajustes propios"
                                } else {
                                    "Calidad, tamaño, códecs…"
                                })
                                .clicked()
                            {
                                actions.push(Action::Settings(job.id));
                            }
                        }
                        if job.from.is_some() && !matches!(&job.state, State::Failed(m) if job.to.is_none() && m.starts_with("No hay")) {
                            let button = match job.to {
                                Some(t) => egui::Button::new(RichText::new(format!("a {t}")).strong().color(pal.accent))
                                    .stroke(Stroke::new(1.0, pal.accent))
                                    .corner_radius(8.0),
                                None => primary(pal, "Elegir formato"),
                            };
                            if ui.add_enabled(!busy, button).clicked() {
                                actions.push(Action::Pick(job.id));
                            }
                        }
                    });
                });
                match &job.state {
                    State::Done(d) => {
                        ui.label(
                            RichText::new(format!(
                                "Guardado: {} · {:.1} s · {}",
                                d.path.display(),
                                d.secs,
                                d.engine
                            ))
                            .color(pal.accent)
                            .small(),
                        );
                    }
                    State::Failed(e) => {
                        ui.label(RichText::new(e).color(pal.error).small());
                    }
                    _ => {}
                }
            });
    }

    fn bottom_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let pal = self.pal;
        let ready = self.jobs.iter().filter(|j| Self::can_start(j)).count();
        let missing_target = self
            .jobs
            .iter()
            .filter(|j| j.from.is_some() && j.to.is_none() && matches!(j.state, State::Idle))
            .count();
        let done = self
            .jobs
            .iter()
            .filter(|j| matches!(j.state, State::Done(_)))
            .count();
        let failed = self
            .jobs
            .iter()
            .filter(|j| matches!(j.state, State::Failed(_)))
            .count();
        let busy = self
            .jobs
            .iter()
            .any(|j| matches!(j.state, State::Working | State::Queued));

        ui.horizontal_wrapped(|ui| {
            ui.label(RichText::new("Guardar en").color(pal.muted));
            let label = match &self.st.out_dir {
                Some(d) => d.display().to_string(),
                None => "junto al original".to_string(),
            };
            if ui
                .button(label)
                .on_hover_text("Elegir carpeta de destino")
                .clicked()
            {
                if let Some(d) = rfd::FileDialog::new()
                    .set_title("Carpeta de destino")
                    .pick_folder()
                {
                    self.st.out_dir = Some(d);
                }
            }
            if self.st.out_dir.is_some() && ui.small_button("Restablecer").clicked() {
                self.st.out_dir = None;
            }
        });
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            let mut summary = format!("{} archivo(s)", self.jobs.len());
            if done > 0 {
                summary += &format!(" · {done} convertido(s)");
            }
            if failed > 0 {
                summary += &format!(" · {failed} con error");
            }
            ui.label(RichText::new(summary).color(pal.muted));
            if let Some(n) = &self.note {
                ui.label(RichText::new(n).small().color(pal.accent));
            }
            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                if busy {
                    if ui.add(primary(&pal, "Detener todo")).clicked() {
                        self.stop_all();
                    }
                    let total = self
                        .jobs
                        .iter()
                        .filter(|j| {
                            matches!(
                                j.state,
                                State::Working | State::Queued | State::Done(_) | State::Failed(_)
                            )
                        })
                        .count();
                    let finished = done + failed;
                    ui.add(
                        egui::ProgressBar::new(finished as f32 / total.max(1) as f32)
                            .desired_width(130.0)
                            .text(format!("{finished}/{total}")),
                    );
                } else {
                    let label = if ready > 0 {
                        format!("Convertir todo ({ready})")
                    } else {
                        "Convertir todo".to_string()
                    };
                    let enabled = ready > 0 || missing_target > 0;
                    if ui.add_enabled(enabled, primary(&pal, &label)).clicked() {
                        if ready > 0 {
                            for j in self.jobs.iter_mut().filter(|j| Self::can_start(j)) {
                                j.state = State::Queued;
                            }
                            self.pump(ctx);
                        } else if let Some(j) = self
                            .jobs
                            .iter()
                            .find(|j| j.from.is_some() && j.to.is_none())
                        {
                            self.picker = Some(j.id);
                            self.picker_for_all = false;
                        }
                    }
                }
            });
        });
    }

    /// Acciones sobre toda la lista: formato común y limpieza.
    fn toolbar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let pal = self.pal;
        let idle = |j: &Job| !matches!(j.state, State::Working | State::Queued);
        let has_done = self.jobs.iter().any(|j| matches!(j.state, State::Done(_)));
        let has_failed = self
            .jobs
            .iter()
            .any(|j| matches!(j.state, State::Failed(_)));
        let can_set = self.jobs.iter().any(|j| idle(j) && j.from.is_some());
        ui.horizontal(|ui| {
            if ui
                .add_enabled(can_set, secondary(&pal, "Poner todos en…"))
                .on_hover_text("Elegir el mismo formato de destino para todos los archivos")
                .clicked()
            {
                self.picker = Some(0);
                self.picker_for_all = true;
            }
            if ui
                .add_enabled(has_done, secondary(&pal, "Descargar todo (.zip)"))
                .on_hover_text("Guardar todos los archivos convertidos en un ZIP")
                .clicked()
            {
                self.download_all(ctx);
            }
            ui.menu_button("Limpiar", |ui| {
                if ui
                    .add_enabled(has_done, egui::Button::new("Los convertidos"))
                    .clicked()
                {
                    self.jobs.retain(|j| !matches!(j.state, State::Done(_)));
                    ui.close();
                }
                if ui
                    .add_enabled(has_failed, egui::Button::new("Los que fallaron"))
                    .clicked()
                {
                    self.jobs.retain(|j| !matches!(j.state, State::Failed(_)));
                    ui.close();
                }
                if ui
                    .add_enabled(!self.jobs.is_empty(), egui::Button::new("Todos"))
                    .clicked()
                {
                    self.jobs.retain(|j| !idle(j));
                    ui.close();
                }
            });
        });
    }

    fn dlg_window(&mut self, ctx: &egui::Context) {
        let Some(mut dlg) = self.dlg.take() else {
            return;
        };
        let Some(name) = self
            .jobs
            .iter()
            .find(|j| j.id == dlg.job_id)
            .map(|j| j.name.clone())
        else {
            return;
        };
        let has_own = self
            .jobs
            .iter()
            .any(|j| j.id == dlg.job_id && j.opts.is_some());
        let pal = self.pal;
        let mut open = true;
        let mut close = false;
        egui::Window::new(format!("Ajustes de {name}"))
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .fixed_size([520.0, 470.0])
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .max_height(370.0)
                    .auto_shrink([false, false])
                    .show(ui, |ui| options_editor(ui, &pal, dlg.cat, &mut dlg.opts));
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    if ui.add(primary(&pal, "Solo este archivo")).clicked() {
                        settings::sanitize_options(&mut dlg.opts);
                        if let Some(j) = self.jobs.iter_mut().find(|j| j.id == dlg.job_id) {
                            j.opts = Some(dlg.opts.clone());
                        }
                        close = true;
                    }
                    if ui
                        .add(secondary(&pal, "Todos los archivos"))
                        .on_hover_text("Guardar como ajustes generales")
                        .clicked()
                    {
                        settings::sanitize_options(&mut dlg.opts);
                        self.st.opts = dlg.opts.clone();
                        for j in &mut self.jobs {
                            if j.from.map(|f| f.category()) == Some(dlg.cat) {
                                j.opts = None;
                            }
                        }
                        close = true;
                    }
                    if has_own && ui.add(secondary(&pal, "Quitar ajustes propios")).clicked() {
                        if let Some(j) = self.jobs.iter_mut().find(|j| j.id == dlg.job_id) {
                            j.opts = None;
                        }
                        close = true;
                    }
                });
            });
        if open && !close {
            self.dlg = Some(dlg);
        }
    }

    fn picker_window(&mut self, ctx: &egui::Context) {
        let Some(id) = self.picker else { return };
        let for_all = self.picker_for_all;
        let (from, name) = if for_all {
            (None, String::new())
        } else {
            let Some(idx) = self.jobs.iter().position(|j| j.id == id) else {
                self.picker = None;
                return;
            };
            let Some(from) = self.jobs[idx].from else {
                self.picker = None;
                return;
            };
            (Some(from), self.jobs[idx].name.clone())
        };
        let pal = self.pal;
        let avail: Vec<Format> = match from {
            Some(f) => self.targets_of(f),
            None => {
                let froms: HashSet<Format> = self
                    .jobs
                    .iter()
                    .filter(|j| !matches!(j.state, State::Working | State::Queued))
                    .filter_map(|j| j.from)
                    .collect();
                let mut set = HashSet::new();
                for f in froms {
                    set.extend(self.targets_of(f));
                }
                Format::all().filter(|f| set.contains(f)).collect()
            }
        };
        let tools = self.tools.clone();
        // ¿Cuántos formatos más habría con todos los motores instalados?
        let mut full = Tools::none();
        full.ffmpeg = Some(PathBuf::from("ffmpeg"));
        full.magick = Some(PathBuf::from("magick"));
        full.pandoc = Some(PathBuf::from("pandoc"));
        let extra = from
            .map(|f| targets(&full, f).len().saturating_sub(avail.len()))
            .unwrap_or(0);
        let missing = self.missing_tools();

        let mut open = true;
        let mut chosen: Option<Format> = None;
        let title = if for_all {
            "Poner todos los archivos en…".to_string()
        } else {
            format!("Convertir {name} a…")
        };
        egui::Window::new(title)
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .fixed_size([620.0, 470.0])
            .show(ctx, |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut self.picker_search)
                        .hint_text("Buscar formato (mp3, png, docx…)")
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(6.0);
                let needle = self
                    .picker_search
                    .trim()
                    .trim_start_matches('.')
                    .to_ascii_lowercase();
                egui::ScrollArea::vertical()
                    .max_height(330.0)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let mut any = false;
                        for cat in Category::ALL {
                            let list: Vec<Format> = avail
                                .iter()
                                .copied()
                                .filter(|f| f.category() == cat && f.ext().contains(&needle))
                                .collect();
                            if list.is_empty() {
                                continue;
                            }
                            any = true;
                            let color = category_color(cat);
                            ui.label(
                                RichText::new(format!("{} ({})", cat.label(), list.len()))
                                    .strong()
                                    .color(color),
                            );
                            let (common, rest): (Vec<Format>, Vec<Format>) =
                                list.into_iter().partition(|f| f.is_common());
                            let mut chips = |ui: &mut egui::Ui, fs: &[Format]| {
                                ui.horizontal_wrapped(|ui| {
                                    for &f in fs {
                                        let b = egui::Button::new(
                                            RichText::new(f.to_string()).strong().color(color),
                                        )
                                        .fill(color.gamma_multiply(0.16))
                                        .stroke(Stroke::new(1.0, color.gamma_multiply(0.55)))
                                        .corner_radius(14.0)
                                        .min_size(Vec2::new(58.0, 28.0));
                                        let r = ui.add(b);
                                        let r = match from
                                            .and_then(|from| engine_for(&tools, from, f))
                                        {
                                            Some(e) => r.on_hover_text(format!(
                                                "Se convierte con {}",
                                                e.label()
                                            )),
                                            None => r,
                                        };
                                        if r.clicked() {
                                            chosen = Some(f);
                                        }
                                    }
                                });
                            };
                            chips(ui, &common);
                            if !rest.is_empty() {
                                egui::CollapsingHeader::new(
                                    RichText::new(format!(
                                        "Más formatos de {} ({})",
                                        cat.label().to_lowercase(),
                                        rest.len()
                                    ))
                                    .color(pal.muted),
                                )
                                .id_salt(("more", cat))
                                .default_open(!needle.is_empty() || common.is_empty())
                                .show(ui, |ui| chips(ui, &rest));
                            }
                            ui.add_space(8.0);
                        }
                        if !any {
                            ui.label(RichText::new("Ningún formato coincide").color(pal.muted));
                        }
                    });
                ui.separator();
                if for_all {
                    ui.label(
                        RichText::new("Solo se cambian los archivos que admiten ese formato.")
                            .small()
                            .color(pal.muted),
                    );
                } else {
                    ui.checkbox(
                        &mut self.picker_all,
                        "Aplicar también a los demás archivos del mismo tipo",
                    );
                }
                if extra > 0 && !missing.is_empty() {
                    ui.label(
                        RichText::new(format!(
                            "Con {} habría {extra} formatos más.",
                            missing.join(", ")
                        ))
                        .small()
                        .color(pal.warn),
                    );
                }
            });
        if let Some(f) = chosen {
            if for_all {
                self.set_target_all(f);
            } else {
                self.choose_target(id, f);
            }
            open = false;
        }
        if !open {
            self.picker = None;
            self.picker_for_all = false;
            self.picker_search.clear();
        }
    }

    fn settings_page(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let pal = self.pal;
        let mut rediscover = false;
        let reach = self.reach_counts();
        let tools = self.tools.clone();
        let mut body = |ui: &mut egui::Ui| {
            ui.horizontal(|ui| {
                for (t, label) in [
                    (Tab::Look, "Apariencia"),
                    (Tab::Convert, "Conversión"),
                    (Tab::Output, "Salida"),
                    (Tab::Engines, "Motores"),
                ] {
                    if ui
                        .selectable_label(self.tab == t, RichText::new(label).strong())
                        .clicked()
                    {
                        self.tab = t;
                    }
                }
            });
            ui.separator();
            ui.add_space(4.0);
            match self.tab {
                Tab::Look => {
                    ui.label(RichText::new("Tema").strong());
                    ui.horizontal(|ui| {
                        for t in Theme::ALL {
                            ui.selectable_value(&mut self.st.theme, t, t.label());
                        }
                    });
                    ui.add_space(10.0);
                    ui.label(RichText::new("Color de acento").strong());
                    ui.horizontal_wrapped(|ui| {
                        for c in ACCENTS {
                            let selected = self.st.accent == c;
                            let b = egui::Button::new("")
                                .fill(Color32::from_rgb(c[0], c[1], c[2]))
                                .corner_radius(14.0)
                                .min_size(Vec2::splat(28.0))
                                .stroke(if selected {
                                    Stroke::new(2.5, pal.text)
                                } else {
                                    Stroke::new(1.0, pal.line)
                                });
                            if ui.add(b).clicked() {
                                self.st.accent = c;
                            }
                        }
                        ui.label(RichText::new("Otro:").color(pal.muted));
                        egui::color_picker::color_edit_button_srgb(ui, &mut self.st.accent);
                    });
                    ui.add_space(10.0);
                    ui.label(RichText::new("Tamaño de la interfaz").strong());
                    let r = ui.add(
                        egui::Slider::new(&mut self.st.ui_scale, 0.8..=1.6)
                            .step_by(0.05)
                            .fixed_decimals(2),
                    );
                    if r.drag_stopped() || (r.changed() && !r.dragged()) {
                        ctx.set_zoom_factor(self.st.ui_scale);
                        self.scale_applied = self.st.ui_scale;
                    }
                    ui.add_space(12.0);
                    if ui.button("Restaurar apariencia").clicked() {
                        let d = AppSettings::default();
                        self.st.theme = d.theme;
                        self.st.accent = d.accent;
                        self.st.ui_scale = d.ui_scale;
                        ctx.set_zoom_factor(d.ui_scale);
                        self.scale_applied = d.ui_scale;
                    }
                }
                Tab::Convert => {
                    egui::ScrollArea::vertical()
                        .auto_shrink([false, false])
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(RichText::new("Perfiles:").color(pal.muted));
                                for (name, q, a, c) in [
                                    ("Máxima calidad", 95u8, 320u32, 17u8),
                                    ("Equilibrado", 85, 192, 23),
                                    ("Archivos pequeños", 70, 128, 28),
                                ] {
                                    if ui.button(name).clicked() {
                                        self.st.opts.quality = q;
                                        self.st.opts.audio_kbps = a;
                                        self.st.opts.video_crf = c;
                                    }
                                }
                            });
                            ui.add_space(6.0);
                            ui.label(RichText::new("Ajustes por defecto de cada tipo").strong());
                            for (cat, title) in [
                                (Category::Image, "Imágenes"),
                                (Category::Audio, "Audio"),
                                (Category::Video, "Vídeo"),
                            ] {
                                egui::CollapsingHeader::new(title)
                                    .id_salt(("opts", cat))
                                    .default_open(cat == Category::Image)
                                    .show(ui, |ui| {
                                        options_editor(ui, &pal, cat, &mut self.st.opts)
                                    });
                            }
                            ui.add_space(8.0);
                            ui.separator();
                            ui.checkbox(
                                &mut self.st.detect_by_content,
                                "Detectar el tipo de archivo por su contenido",
                            )
                            .on_hover_text("Útil si la extensión es incorrecta o falta");
                            ui.add_space(6.0);
                            ui.checkbox(
                                &mut self.st.defaults_on,
                                "Usar un formato de destino por defecto para cada tipo",
                            );
                            if self.st.defaults_on {
                                egui::Grid::new("defaults")
                                    .num_columns(2)
                                    .spacing([18.0, 8.0])
                                    .show(ui, |ui| {
                                        for cat in Category::ALL {
                                            ui.label(
                                                RichText::new(cat.label())
                                                    .color(category_color(cat)),
                                            );
                                            let key = format!("{cat:?}");
                                            let mut cur = self
                                                .st
                                                .defaults
                                                .get(&key)
                                                .cloned()
                                                .unwrap_or_default();
                                            let shown = if cur.is_empty() {
                                                "Sin elegir".to_string()
                                            } else {
                                                cur.to_ascii_uppercase()
                                            };
                                            egui::ComboBox::from_id_salt(("def", cat))
                                                .selected_text(shown)
                                                .show_ui(ui, |ui| {
                                                    ui.selectable_value(
                                                        &mut cur,
                                                        String::new(),
                                                        "Sin elegir",
                                                    );
                                                    for f in Format::by_category(cat)
                                                        .filter(|f| tools.can_write(*f))
                                                    {
                                                        ui.selectable_value(
                                                            &mut cur,
                                                            f.ext().to_string(),
                                                            f.to_string(),
                                                        );
                                                    }
                                                });
                                            if cur.is_empty() {
                                                self.st.defaults.remove(&key);
                                            } else {
                                                self.st.defaults.insert(key, cur);
                                            }
                                            ui.end_row();
                                        }
                                    });
                                ui.label(
                                    RichText::new(
                                        "Se aplica a los archivos nuevos que admitan ese formato.",
                                    )
                                    .small()
                                    .color(pal.muted),
                                );
                            }
                        });
                }
                Tab::Output => {
                    egui::Grid::new("output").num_columns(2).spacing([18.0, 12.0]).show(ui, |ui| {
                            ui.label("Carpeta de salida");
                            ui.horizontal(|ui| {
                                let label = self.st.out_dir.as_ref().map(|d| d.display().to_string()).unwrap_or_else(|| "Junto al original".into());
                                if ui.button(label).clicked() {
                                    if let Some(d) = rfd::FileDialog::new().pick_folder() {
                                        self.st.out_dir = Some(d);
                                    }
                                }
                                if self.st.out_dir.is_some() && ui.small_button("Restablecer").clicked() {
                                    self.st.out_dir = None;
                                }
                            });
                            ui.end_row();
                            ui.label("Nombre del archivo");
                            ui.add(egui::TextEdit::singleline(&mut self.st.name_format).hint_text("%name%").desired_width(240.0))
                                .on_hover_text("%name% nombre original · %extension% formato de salida · %date% · %time% · %datetime% · %unix%");
                            ui.end_row();
                            ui.label("Conversiones a la vez");
                            ui.add(egui::Slider::new(&mut self.st.parallel, 1..=8));
                            ui.end_row();
                        });
                    ui.add_space(4.0);
                    ui.label(
                            RichText::new(format!(
                                "Ejemplo: {}.png    (tokens: %name% %extension% %date% %time% %datetime% %unix%)",
                                util::apply_name_format(&self.st.name_format, "foto", "png")
                            ))
                            .small()
                            .color(pal.accent),
                        );
                    ui.add_space(8.0);
                    ui.label(RichText::new("Nunca se sobrescribe nada: si el archivo existe, se crea «nombre (1)».").small().color(pal.muted));
                    if let Some(path) = AppSettings::file_path() {
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new(format!("Ajustes guardados en: {}", path.display()))
                                .small()
                                .color(pal.muted),
                        );
                    }
                }
                Tab::Engines => {
                    ui.label(
                            RichText::new("Forja usa estos programas para leer y escribir cada formato. La versión portable los lleva en la carpeta «tools».")
                                .small()
                                .color(pal.muted),
                        );
                    ui.add_space(8.0);
                    egui::Grid::new("engines")
                        .num_columns(3)
                        .spacing([14.0, 10.0])
                        .show(ui, |ui| {
                            for (e, what) in [
                                (Engine::Ffmpeg, "audio y vídeo"),
                                (Engine::Magick, "imágenes"),
                                (Engine::Pandoc, "documentos"),
                            ] {
                                ui.label(RichText::new(e.label()).strong());
                                ui.label(RichText::new(what).color(pal.muted));
                                let path = match e {
                                    Engine::Ffmpeg => &tools.ffmpeg,
                                    Engine::Magick => &tools.magick,
                                    _ => &tools.pandoc,
                                };
                                match path {
                                    Some(p) => ui.label(
                                        RichText::new(p.display().to_string())
                                            .small()
                                            .color(pal.accent),
                                    ),
                                    None => ui.label(
                                        RichText::new("no encontrado").small().color(pal.warn),
                                    ),
                                };
                                ui.end_row();
                            }
                            ui.label(RichText::new("Forja").strong());
                            ui.label(RichText::new("datos y respaldo").color(pal.muted));
                            ui.label(RichText::new("incluido").small().color(pal.accent));
                            ui.end_row();
                        });
                    ui.add_space(10.0);
                    if let Some((ok, total)) = reach {
                        ui.label(format!(
                            "Formatos que se pueden convertir ahora: {ok} de {total}"
                        ));
                    }
                    ui.add_space(10.0);
                    ui.horizontal(|ui| {
                        if ui.button("Buscar de nuevo").clicked() {
                            rediscover = true;
                        }
                        if ui.button("Elegir carpeta de herramientas…").clicked() {
                            if let Some(d) = rfd::FileDialog::new()
                                .set_title("Carpeta con ffmpeg, magick y pandoc")
                                .pick_folder()
                            {
                                self.st.tools_dir = Some(d);
                                rediscover = true;
                            }
                        }
                        if self.st.tools_dir.is_some() && ui.small_button("Quitar").clicked() {
                            self.st.tools_dir = None;
                            rediscover = true;
                        }
                    });
                    if let Some(d) = &self.st.tools_dir {
                        ui.label(
                            RichText::new(format!("Carpeta extra: {}", d.display()))
                                .small()
                                .color(pal.muted),
                        );
                    }
                }
            }
        };
        body(ui);
        if rediscover {
            self.rediscover();
        }
    }

    /// (formatos desde los que se puede convertir, total), calculado una vez por conjunto de herramientas.
    fn reach_counts(&mut self) -> Option<(usize, usize)> {
        if self.tab != Tab::Engines || self.page != Page::Settings {
            return self.reach;
        }
        if self.reach.is_none() {
            let tools = self.tools.clone();
            let ok = Format::all()
                .filter(|&f| !targets(&tools, f).is_empty())
                .count();
            self.reach = Some((ok, Format::all().count()));
        }
        self.reach
    }
}

const ACCENTS: [[u8; 3]; 8] = [
    [0xFF, 0x7A, 0x1A],
    [0xFF, 0xB0, 0x20],
    [0xFF, 0x4D, 0x5E],
    [0xE9, 0x4B, 0xA0],
    [0x8B, 0x6C, 0xFF],
    [0x3B, 0x9E, 0xFF],
    [0x2D, 0xD4, 0xA7],
    [0x7C, 0xD9, 0x3B],
];

fn read_head(path: &Path) -> Vec<u8> {
    use std::io::Read;
    let mut buf = vec![0u8; 64];
    let n = std::fs::File::open(path)
        .and_then(|mut f| f.read(&mut buf))
        .unwrap_or(0);
    buf.truncate(n);
    buf
}

fn primary(pal: &Palette, text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_owned()).color(pal.ink).strong())
        .fill(pal.accent)
        .corner_radius(8.0)
}

fn secondary(pal: &Palette, text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_owned()).color(pal.text)).corner_radius(8.0)
}

/// Insignia cuadrada con la extensión de origen, coloreada por tipo de archivo.
fn badge(ui: &mut egui::Ui, from: Option<Format>, thumb: Option<&egui::TextureHandle>) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(46.0), Sense::hover());
    if let Some(t) = thumb {
        egui::Image::new(t).corner_radius(9.0).paint_at(ui, rect);
        return;
    }
    let (color, text) = match from {
        Some(f) => (category_color(f.category()), f.ext().to_ascii_uppercase()),
        None => (Color32::GRAY, "?".to_string()),
    };
    let size = if text.len() > 4 { 10.5 } else { 13.0 };
    ui.painter()
        .rect_filled(rect, 9.0, color.gamma_multiply(0.18));
    ui.painter().rect_stroke(
        rect,
        9.0,
        Stroke::new(1.0, color.gamma_multiply(0.7)),
        StrokeKind::Inside,
    );
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        text,
        FontId::proportional(size),
        color,
    );
}

impl Drop for App {
    fn drop(&mut self) {
        for d in &self.tmp_dirs {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll();
        self.poll_thumbs(&ctx);

        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .map(|f| f.path().to_path_buf())
                .collect()
        });
        for p in dropped {
            self.add_path(p);
        }
        let hovering = ctx.input(|i| !i.raw.hovered_files.is_empty());

        // Tema y color pueden cambiar desde Ajustes.
        if self.pal_key != (self.st.theme, self.st.accent) {
            self.pal = Palette::new(self.st.theme, self.st.accent);
            self.pal_key = (self.st.theme, self.st.accent);
            apply_theme(&ctx, self.st.theme, &self.pal);
        }
        self.pump(&ctx);

        let pal = self.pal;
        if self.page == Page::Convert {
            egui::Panel::bottom("bar")
                .frame(
                    egui::Frame::new()
                        .fill(pal.panel)
                        .inner_margin(12.0)
                        .stroke(Stroke::new(1.0, pal.line)),
                )
                .show(ui, |ui| self.bottom_bar(ui, &ctx));
        }

        let mut actions: Vec<Action> = Vec::new();
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(pal.bg).inner_margin(16.0))
            .show(ui, |ui| {
                self.header(ui);
                ui.add_space(10.0);
                match self.page {
                    Page::Formats => return self.formats_page(ui),
                    Page::Settings => return self.settings_page(ui, &ctx),
                    Page::About => return self.about_page(ui),
                    Page::Convert => {}
                }
                self.drop_zone(ui, hovering);
                ui.add_space(8.0);
                if !self.jobs.is_empty() {
                    self.toolbar(ui, &ctx);
                    ui.add_space(6.0);
                }
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if self.jobs.is_empty() {
                            ui.add_space(20.0);
                            ui.vertical_centered(|ui| {
                                ui.label(RichText::new("Aún no hay archivos").color(pal.muted))
                            });
                        }
                        for (i, job) in self.jobs.iter().enumerate() {
                            Self::job_card(ui, &pal, i, job, &mut actions);
                            ui.add_space(6.0);
                        }
                    });
            });

        // Los cambios que dependen de qué botón se pulsó se aplican fuera del bucle de dibujo.
        let mut remove: Vec<usize> = Vec::new();
        for a in actions {
            match a {
                Action::Remove(i) => remove.push(i),
                Action::Pick(id) => {
                    self.picker = Some(id);
                    self.picker_for_all = false;
                }
                Action::Start(i) => {
                    if let Some(j) = self.jobs.get_mut(i) {
                        j.state = State::Queued;
                    }
                }
                Action::Settings(id) => {
                    if let Some(j) = self.jobs.iter().find(|j| j.id == id) {
                        if let Some(f) = j.from {
                            self.dlg = Some(Dlg {
                                job_id: id,
                                cat: f.category(),
                                opts: j.opts.clone().unwrap_or_else(|| self.st.opts.clone()),
                            });
                        }
                    }
                }
                Action::Reveal(p) => {
                    let _ = opener::reveal(p);
                }
            }
        }
        remove.sort_unstable_by(|a, b| b.cmp(a));
        for i in remove {
            if i < self.jobs.len() {
                self.jobs.remove(i);
            }
        }

        self.picker_window(&ctx);
        self.dlg_window(&ctx);

        // Guarda los ajustes cuando cambian, sin escribir en cada fotograma mientras se arrastra un control.
        if self.st != self.saved && !ctx.input(|i| i.pointer.any_down()) {
            self.st = self.st.clone().sanitized();
            self.st.save();
            self.saved = self.st.clone();
        }
        if self
            .jobs
            .iter()
            .any(|j| matches!(j.state, State::Working | State::Queued))
        {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }
}

fn combo_num(ui: &mut egui::Ui, id: &str, val: &mut u32, items: &[(u32, &str)]) {
    let text = items
        .iter()
        .find(|(v, _)| v == val)
        .map(|(_, t)| t.to_string())
        .unwrap_or_else(|| val.to_string());
    egui::ComboBox::from_id_salt(id)
        .selected_text(text)
        .show_ui(ui, |ui| {
            for (v, t) in items {
                ui.selectable_value(val, *v, *t);
            }
        });
}

fn combo_str(ui: &mut egui::Ui, id: &str, val: &mut String, items: &[(&str, &str)]) {
    let text = items
        .iter()
        .find(|(v, _)| v == val)
        .map(|(_, t)| t.to_string())
        .unwrap_or_else(|| val.clone());
    egui::ComboBox::from_id_salt(id)
        .selected_text(text)
        .show_ui(ui, |ui| {
            for (v, t) in items {
                ui.selectable_value(val, v.to_string(), *t);
            }
        });
}

const RATES: &[(u32, &str)] = &[
    (0, "Original"),
    (8000, "8000 Hz"),
    (22050, "22 050 Hz"),
    (44100, "44 100 Hz"),
    (48000, "48 000 Hz"),
    (96000, "96 000 Hz"),
];
const CHANNELS: &[(u32, &str)] = &[(0, "Original"), (1, "Mono"), (2, "Estéreo")];

fn px_drag(ui: &mut egui::Ui, v: &mut u32, max: u32) {
    ui.add(
        egui::DragValue::new(v)
            .range(0..=max)
            .speed(4)
            .custom_formatter(|n, _| {
                if n == 0.0 {
                    "auto".to_string()
                } else {
                    format!("{n} px")
                }
            }),
    );
}

/// Opciones de conversión que tienen sentido para un tipo de archivo.
fn options_editor(ui: &mut egui::Ui, pal: &Palette, cat: Category, o: &mut Options) {
    let hint = |ui: &mut egui::Ui, t: &str| {
        ui.label(RichText::new(t).small().color(pal.muted));
    };
    match cat {
        Category::Image => {
            egui::Grid::new("opt_img")
                .num_columns(2)
                .spacing([18.0, 10.0])
                .show(ui, |ui| {
                    ui.label("Calidad (JPG, WebP, AVIF…)");
                    let mut q = o.quality as u32;
                    ui.add(egui::Slider::new(&mut q, 1..=100).suffix(" %"));
                    o.quality = q as u8;
                    ui.end_row();
                    ui.label("Ancho");
                    px_drag(ui, &mut o.img_width, 20000);
                    ui.end_row();
                    ui.label("Alto");
                    px_drag(ui, &mut o.img_height, 20000);
                    ui.end_row();
                    ui.label("Al redimensionar");
                    combo_str(
                        ui,
                        "rz",
                        &mut o.resize_mode,
                        &[
                            ("fit", "Ajustar (sin recortar)"),
                            ("cover", "Rellenar (recorta)"),
                            ("stretch", "Estirar"),
                        ],
                    );
                    ui.end_row();
                    ui.label("Profundidad de color");
                    let mut d = o.color_depth as u32;
                    combo_num(
                        ui,
                        "depth",
                        &mut d,
                        &[(0, "Original"), (8, "8 bits"), (16, "16 bits")],
                    );
                    o.color_depth = d as u8;
                    ui.end_row();
                    ui.label("Espacio de color");
                    combo_str(
                        ui,
                        "cs",
                        &mut o.color_space,
                        &[
                            ("auto", "Automático"),
                            ("srgb", "sRGB"),
                            ("cmyk", "CMYK (JPG, TIFF, PDF)"),
                            ("gray", "Grises"),
                            ("lab", "Lab (TIFF)"),
                            ("xyz", "XYZ (TIFF)"),
                        ],
                    );
                    ui.end_row();
                    ui.label("Tamaño de icono (ICO)");
                    combo_num(
                        ui,
                        "ico",
                        &mut o.ico_size,
                        &[
                            (0, "Hasta 256"),
                            (16, "16"),
                            (32, "32"),
                            (48, "48"),
                            (64, "64"),
                            (128, "128"),
                            (256, "256"),
                        ],
                    );
                    ui.end_row();
                    ui.label("Vectorizar (a SVG)");
                    combo_str(
                        ui,
                        "vec",
                        &mut o.vector_mode,
                        &[
                            ("bw", "Blanco y negro"),
                            ("poster", "Color plano"),
                            ("photo", "Foto"),
                        ],
                    );
                    ui.end_row();
                });
            ui.checkbox(
                &mut o.keep_alpha,
                "Mantener la transparencia (si no, fondo blanco)",
            );
            ui.checkbox(&mut o.strip_metadata, "Quitar metadatos (EXIF…)");
            hint(ui, "Ancho o alto en «auto» conserva la proporción.");
        }
        Category::Audio => {
            egui::Grid::new("opt_aud")
                .num_columns(2)
                .spacing([18.0, 10.0])
                .show(ui, |ui| {
                    ui.label("Bitrate (MP3, AAC, OGG…)");
                    ui.add(egui::Slider::new(&mut o.audio_kbps, 64..=320).suffix(" kbps"));
                    ui.end_row();
                    ui.label("Frecuencia de muestreo");
                    combo_num(ui, "sr", &mut o.sample_rate, RATES);
                    ui.end_row();
                    ui.label("Canales");
                    let mut c = o.channels as u32;
                    combo_num(ui, "ch", &mut c, CHANNELS);
                    o.channels = c as u8;
                    ui.end_row();
                });
            ui.checkbox(
                &mut o.strip_metadata,
                "Quitar metadatos (etiquetas, carátula…)",
            );
        }
        Category::Video => {
            egui::Grid::new("opt_vid")
                .num_columns(2)
                .spacing([18.0, 10.0])
                .show(ui, |ui| {
                    ui.label("Velocidad de codificación");
                    combo_str(
                        ui,
                        "pre",
                        &mut o.video_preset,
                        &[
                            ("veryslow", "Muy lenta (mejor compresión)"),
                            ("slower", "Más lenta"),
                            ("slow", "Lenta"),
                            ("medium", "Media"),
                            ("fast", "Rápida"),
                            ("faster", "Más rápida"),
                            ("veryfast", "Muy rápida"),
                            ("superfast", "Superrápida"),
                            ("ultrafast", "Ultrarrápida"),
                        ],
                    );
                    ui.end_row();
                    ui.label("Calidad (menos = mejor)");
                    let mut c = o.video_crf as u32;
                    ui.add(egui::Slider::new(&mut c, 14..=35));
                    o.video_crf = c as u8;
                    ui.end_row();
                    ui.label("Bitrate de vídeo");
                    ui.add(
                        egui::DragValue::new(&mut o.video_kbps)
                            .range(0..=200_000)
                            .speed(50)
                            .custom_formatter(|n, _| {
                                if n == 0.0 {
                                    "según calidad".into()
                                } else {
                                    format!("{n} kbps")
                                }
                            }),
                    );
                    ui.end_row();
                    ui.label("Códec de vídeo");
                    combo_str(
                        ui,
                        "vc",
                        &mut o.video_codec,
                        &[
                            ("auto", "Automático"),
                            ("h264", "H.264"),
                            ("h265", "H.265 (HEVC)"),
                            ("vp9", "VP9 (MKV, WebM)"),
                        ],
                    );
                    ui.end_row();
                    ui.label("Fotogramas por segundo");
                    ui.add(
                        egui::DragValue::new(&mut o.video_fps)
                            .range(0..=240)
                            .custom_formatter(|n, _| {
                                if n == 0.0 {
                                    "original".into()
                                } else {
                                    format!("{n}")
                                }
                            }),
                    );
                    ui.end_row();
                    ui.label("Ancho");
                    px_drag(ui, &mut o.video_width, 8192);
                    ui.end_row();
                    ui.label("Alto");
                    px_drag(ui, &mut o.video_height, 8192);
                    ui.end_row();
                    ui.label("Bitrate de audio");
                    ui.add(egui::Slider::new(&mut o.audio_kbps, 64..=320).suffix(" kbps"));
                    ui.end_row();
                    ui.label("Frecuencia de muestreo");
                    combo_num(ui, "vsr", &mut o.sample_rate, RATES);
                    ui.end_row();
                    ui.label("Canales de audio");
                    let mut c = o.channels as u32;
                    combo_num(ui, "vch", &mut c, CHANNELS);
                    o.channels = c as u8;
                    ui.end_row();
                    ui.label("GIF/WebP animado: fps");
                    let mut f = o.anim_fps as u32;
                    ui.add(egui::Slider::new(&mut f, 5..=30));
                    o.anim_fps = f as u8;
                    ui.end_row();
                    ui.label("GIF/WebP animado: ancho");
                    px_drag(ui, &mut o.anim_width, 3840);
                    ui.end_row();
                });
            ui.checkbox(&mut o.strip_metadata, "Quitar metadatos");
            hint(ui, "Con un bitrate fijo se ignora la calidad. Un tamaño en «auto» conserva la proporción.");
        }
        Category::Document | Category::Data => {
            hint(ui, "Este tipo de archivo no tiene ajustes.");
        }
    }
}

fn names(engines: &[Engine]) -> String {
    engines
        .iter()
        .map(|e| e.label())
        .collect::<Vec<_>>()
        .join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("forja-app-flow-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn wait_all(app: &mut App, ctx: &egui::Context) {
        let end = Instant::now() + Duration::from_secs(20);
        while app
            .jobs
            .iter()
            .any(|j| matches!(j.state, State::Queued | State::Working))
        {
            assert!(Instant::now() < end, "las conversiones no terminaron");
            app.poll();
            app.pump(ctx);
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    #[test]
    fn queue_converts_and_never_overwrites() {
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx);
        app.st.out_dir = None;
        let (a, b) = (tmp("a"), tmp("b"));
        let out = tmp("out");
        std::fs::write(a.join("datos.json"), br#"[{"x":1}]"#).unwrap();
        std::fs::write(b.join("datos.json"), br#"[{"x":2}]"#).unwrap();
        app.st.out_dir = Some(out.clone());
        app.add_path(a.join("datos.json"));
        app.add_path(b.join("datos.json"));
        app.add_path(a.join("datos.json")); // duplicado: se ignora
        assert_eq!(app.jobs.len(), 2);

        let csv = Format::from_extension("csv").unwrap();
        let id = app.jobs[0].id;
        app.choose_target(id, csv); // «aplicar a los demás» está activo por defecto
        assert!(app.jobs.iter().all(|j| j.to == Some(csv)));

        for j in app.jobs.iter_mut() {
            j.state = State::Queued;
        }
        wait_all(&mut app, &ctx);

        let mut outputs: Vec<String> = app
            .jobs
            .iter()
            .map(|j| match &j.state {
                State::Done(d) => std::fs::read_to_string(&d.path).unwrap(),
                State::Failed(e) => panic!("falló: {e}"),
                _ => unreachable!(),
            })
            .collect();
        outputs.sort();
        assert_eq!(outputs, vec!["x\n1\n".to_string(), "x\n2\n".to_string()]);
        assert!(out.join("datos.csv").exists() && out.join("datos (1).csv").exists());
        assert!(
            app.reserved.is_empty(),
            "las rutas reservadas se liberan al terminar"
        );

        // Con el mismo nombre ya existente, repetir crea otro archivo en vez de pisarlo.
        app.jobs[0].state = State::Queued;
        wait_all(&mut app, &ctx);
        assert!(out.join("datos (2).csv").exists());
        for d in [a, b, out] {
            let _ = std::fs::remove_dir_all(d);
        }
    }

    #[test]
    fn broken_file_reports_error_instead_of_hanging() {
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx);
        let dir = tmp("broken");
        app.st.out_dir = None;
        std::fs::write(dir.join("roto.json"), b"{no es json").unwrap();
        app.add_path(dir.join("roto.json"));
        let id = app.jobs[0].id;
        app.choose_target(id, Format::from_extension("csv").unwrap());
        app.jobs[0].state = State::Queued;
        wait_all(&mut app, &ctx);
        assert!(matches!(app.jobs[0].state, State::Failed(_)));
        assert!(!dir.join("roto.csv").exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn unknown_files_are_flagged_and_have_no_target_button() {
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx);
        let dir = tmp("unknown");
        std::fs::write(dir.join("raro.xyz"), b"hola").unwrap();
        app.add_path(dir.clone()); // una carpeta se expande a sus archivos
        assert_eq!(app.jobs.len(), 1);
        assert!(app.jobs[0].from.is_none() && matches!(app.jobs[0].state, State::Failed(_)));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn set_all_and_stop_all() {
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx);
        let dir = tmp("setall");
        app.st.out_dir = Some(dir.join("out"));
        std::fs::write(dir.join("a.json"), br#"[{"x":1}]"#).unwrap();
        std::fs::write(dir.join("b.csv"), "x\n2\n").unwrap();
        std::fs::write(dir.join("c.png"), b"no es png").unwrap();
        for n in ["a.json", "b.csv", "c.png"] {
            app.add_path(dir.join(n));
        }
        let yaml = Format::from_extension("yaml").unwrap();
        app.set_target_all(yaml);
        // JSON y CSV admiten YAML; la imagen no, así que se queda sin destino.
        assert_eq!(app.jobs[0].to, Some(yaml));
        assert_eq!(app.jobs[1].to, Some(yaml));
        assert_eq!(app.jobs[2].to, None);
        // Detener saca de la cola lo que no ha empezado.
        for j in app.jobs.iter_mut().take(2) {
            j.state = State::Queued;
        }
        app.stop_all();
        assert!(app
            .jobs
            .iter()
            .all(|j| matches!(j.state, State::Idle | State::Failed(_))));
        // Y la limpieza solo quita lo pedido.
        for j in app.jobs.iter_mut().take(2) {
            j.state = State::Queued;
        }
        wait_all(&mut app, &ctx);
        let done = app
            .jobs
            .iter()
            .filter(|j| matches!(j.state, State::Done(_)))
            .count();
        assert_eq!(done, 2);
        if let State::Done(d) = &app.jobs[0].state {
            assert!(d.secs >= 0.0 && !d.engine.is_empty());
        }
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn per_file_options_override_global() {
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx);
        let dir = tmp("perfile");
        app.st.out_dir = Some(dir.join("out"));
        let png = {
            let img = image::RgbaImage::from_pixel(40, 30, image::Rgba([9, 9, 9, 255]));
            let mut c = std::io::Cursor::new(Vec::new());
            img.write_to(&mut c, image::ImageFormat::Png).unwrap();
            c.into_inner()
        };
        std::fs::write(dir.join("a.png"), &png).unwrap();
        std::fs::write(dir.join("b.png"), &png).unwrap();
        app.add_path(dir.join("a.png"));
        app.add_path(dir.join("b.png"));
        let bmp = Format::from_extension("bmp").unwrap();
        app.set_target_all(bmp);
        // Global: 20 px de ancho. Solo el primero: 10 px.
        app.st.opts.img_width = 20;
        app.jobs[0].opts = Some(Options {
            img_width: 10,
            ..app.st.opts.clone()
        });
        for j in app.jobs.iter_mut() {
            j.state = State::Queued;
        }
        wait_all(&mut app, &ctx);
        let width = |j: &Job| match &j.state {
            State::Done(d) => image::open(&d.path).unwrap().width(),
            State::Failed(e) => panic!("{e}"),
            _ => unreachable!(),
        };
        assert_eq!((width(&app.jobs[0]), width(&app.jobs[1])), (10, 20));
        let _ = std::fs::remove_dir_all(dir);
    }
    #[test]
    fn content_detection_and_default_targets() {
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx);
        let dir = tmp("defaults");
        let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([1, 2, 3, 255]));
        let mut c = std::io::Cursor::new(Vec::new());
        img.write_to(&mut c, image::ImageFormat::Png).unwrap();
        // Un PNG con extensión equivocada.
        std::fs::write(dir.join("foto.dat"), c.into_inner()).unwrap();
        let png = Format::from_extension("png");

        app.st.detect_by_content = true;
        app.add_path(dir.join("foto.dat"));
        assert_eq!(app.jobs[0].from, png);

        app.jobs.clear();
        app.st.detect_by_content = false;
        app.add_path(dir.join("foto.dat"));
        assert_eq!(app.jobs[0].from, None);

        app.jobs.clear();
        app.st.detect_by_content = true;
        app.st.last_target.clear();
        app.st.defaults_on = true;
        app.st.defaults.insert("Image".into(), "bmp".into());
        app.add_path(dir.join("foto.dat"));
        assert_eq!(app.jobs[0].to, Format::from_extension("bmp"));
        app.jobs.clear();
        app.st.defaults_on = false;
        app.add_path(dir.join("foto.dat"));
        assert_eq!(
            app.jobs[0].to, None,
            "sin la opción activada no se elige destino"
        );
        let _ = std::fs::remove_dir_all(dir);
    }
    #[test]
    fn zip_input_is_unpacked_and_outputs_go_next_to_the_zip() {
        use std::io::Write;
        let ctx = egui::Context::default();
        let mut app = App::new(&ctx);
        app.st.out_dir = None;
        let dir = tmp("zipin");
        let zp = dir.join("lote.zip");
        {
            let mut w = zip::ZipWriter::new(std::fs::File::create(&zp).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            w.start_file("datos/uno.json", o).unwrap();
            w.write_all(br#"[{"a":1}]"#).unwrap();
            w.start_file("__MACOSX/._uno.json", o).unwrap();
            w.write_all(b"basura").unwrap();
            w.finish().unwrap();
        }
        app.add_path(zp.clone());
        assert_eq!(app.jobs.len(), 1);
        assert_eq!(app.jobs[0].name, "uno.json");
        let csv = Format::from_extension("csv").unwrap();
        app.set_target_all(csv);
        app.jobs[0].state = State::Queued;
        wait_all(&mut app, &ctx);
        match &app.jobs[0].state {
            State::Done(d) => assert_eq!(d.path, dir.join("uno.csv")),
            State::Failed(e) => panic!("{e}"),
            _ => unreachable!(),
        }
        let extracted = app.tmp_dirs[0].clone();
        assert!(extracted.exists());
        drop(app);
        assert!(!extracted.exists(), "se limpian los temporales al cerrar");
        let _ = std::fs::remove_dir_all(dir);
    }
}
