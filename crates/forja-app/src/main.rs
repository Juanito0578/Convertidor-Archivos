// En Windows, no abrir una consola detrás de la ventana.
#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod jobs;

use eframe::egui::{self, Color32, RichText};
use forja_core::Format;
use std::{
    panic::{catch_unwind, AssertUnwindSafe},
    path::PathBuf,
    sync::mpsc::{channel, Receiver, Sender},
};

// Paleta: negro y naranja.
const BLACK: Color32 = Color32::from_rgb(0x0A, 0x0A, 0x0A);
const PANEL: Color32 = Color32::from_rgb(0x15, 0x15, 0x15);
const RAISED: Color32 = Color32::from_rgb(0x20, 0x20, 0x20);
const LINE: Color32 = Color32::from_rgb(0x33, 0x33, 0x33);
const ORANGE: Color32 = Color32::from_rgb(0xFF, 0x7A, 0x1A);
const ORANGE_HOVER: Color32 = Color32::from_rgb(0xFF, 0x96, 0x40);
const ORANGE_DIM: Color32 = Color32::from_rgb(0x5A, 0x2B, 0x08);
const TEXT: Color32 = Color32::from_rgb(0xF2, 0xF2, 0xF2);
const MUTED: Color32 = Color32::from_rgb(0x8E, 0x8E, 0x8E);
const ERROR: Color32 = Color32::from_rgb(0xFF, 0x5C, 0x5C);

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Forja")
            .with_inner_size([780.0, 560.0])
            .with_min_inner_size([560.0, 400.0])
            .with_drag_and_drop(true),
        ..Default::default()
    };
    eframe::run_native(
        "Forja",
        options,
        Box::new(|cc| {
            apply_theme(&cc.egui_ctx);
            let mut app = App::new();
            // Archivos pasados como argumentos (p. ej. «Abrir con Forja»).
            for arg in std::env::args_os().skip(1) {
                app.add_path(PathBuf::from(arg));
            }
            Ok(Box::new(app))
        }),
    )
}

fn apply_theme(ctx: &egui::Context) {
    let mut v = egui::Visuals::dark();
    v.panel_fill = BLACK;
    v.window_fill = PANEL;
    v.extreme_bg_color = BLACK;
    v.faint_bg_color = PANEL;
    v.override_text_color = Some(TEXT);
    v.hyperlink_color = ORANGE;
    v.selection.bg_fill = ORANGE_DIM;
    v.selection.stroke = egui::Stroke::new(1.0, ORANGE);

    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, LINE);
    v.widgets.inactive.bg_fill = RAISED;
    v.widgets.inactive.weak_bg_fill = RAISED;
    v.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, LINE);
    v.widgets.hovered.bg_fill = RAISED;
    v.widgets.hovered.weak_bg_fill = RAISED;
    v.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, ORANGE);
    v.widgets.active.bg_fill = ORANGE_DIM;
    v.widgets.active.weak_bg_fill = ORANGE_DIM;
    v.widgets.active.bg_stroke = egui::Stroke::new(1.0, ORANGE_HOVER);
    v.widgets.open.bg_fill = RAISED;
    v.widgets.open.weak_bg_fill = RAISED;
    ctx.set_visuals(v);
}

enum Status {
    Ready,
    Working,
    Done(PathBuf),
    Failed(String),
}

struct Job {
    id: u64,
    path: PathBuf,
    name: String,
    size: u64,
    from: Option<Format>,
    targets: Vec<Format>,
    to: Option<Format>,
    status: Status,
}

type JobResult = (u64, Result<PathBuf, String>);

struct App {
    jobs: Vec<Job>,
    next_id: u64,
    quality: u8,
    out_dir: Option<PathBuf>,
    tx: Sender<JobResult>,
    rx: Receiver<JobResult>,
}

impl App {
    fn new() -> Self {
        let (tx, rx) = channel();
        Self {
            jobs: Vec::new(),
            next_id: 0,
            quality: 85,
            out_dir: None,
            tx,
            rx,
        }
    }

    fn add_path(&mut self, path: PathBuf) {
        if !path.is_file() || self.jobs.iter().any(|j| j.path == path) {
            return;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        // Con la extensión suele bastar; si no, se miran los primeros bytes.
        let head = read_head(&path);
        let from = Format::detect(&name, &head);
        let targets = from.map(Format::targets).unwrap_or_default();
        let status = if targets.is_empty() {
            Status::Failed("Formato no soportado".into())
        } else {
            Status::Ready
        };
        self.next_id += 1;
        self.jobs.push(Job {
            id: self.next_id,
            path,
            name,
            size,
            from,
            to: targets.first().copied(),
            targets,
            status,
        });
    }

    fn start(&mut self, ctx: &egui::Context, index: usize) {
        let quality = self.quality;
        let out_dir = self.out_dir.clone();
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        let job = &mut self.jobs[index];
        let Some(to) = job.to else { return };
        if matches!(job.status, Status::Working) {
            return;
        }
        job.status = Status::Working;
        let (id, path) = (job.id, job.path.clone());
        std::thread::spawn(move || {
            // Un archivo corrupto no debe dejar la tarea «convirtiendo» para siempre.
            let result = catch_unwind(AssertUnwindSafe(|| {
                jobs::run_job(&path, to, quality, out_dir.as_deref())
            }))
            .unwrap_or_else(|_| Err("error interno al procesar el archivo".into()));
            let _ = tx.send((id, result));
            ctx.request_repaint();
        });
    }

    fn poll(&mut self) {
        while let Ok((id, result)) = self.rx.try_recv() {
            if let Some(job) = self.jobs.iter_mut().find(|j| j.id == id) {
                job.status = match result {
                    Ok(p) => Status::Done(p),
                    Err(e) => Status::Failed(e),
                };
            }
        }
    }

    fn pick_files(&mut self) {
        if let Some(files) = rfd::FileDialog::new()
            .set_title("Elegir archivos")
            .pick_files()
        {
            for f in files {
                self.add_path(f);
            }
        }
    }
}

fn read_head(path: &std::path::Path) -> Vec<u8> {
    use std::io::Read;
    let mut buf = vec![0u8; 64];
    let n = std::fs::File::open(path)
        .and_then(|mut f| f.read(&mut buf))
        .unwrap_or(0);
    buf.truncate(n);
    buf
}

fn primary_button(text: &str) -> egui::Button<'static> {
    egui::Button::new(RichText::new(text.to_owned()).color(BLACK).strong())
        .fill(ORANGE)
        .corner_radius(8.0)
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.poll();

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
        let busy = self
            .jobs
            .iter()
            .any(|j| matches!(j.status, Status::Working));

        egui::Panel::bottom("bar")
            .frame(
                egui::Frame::new()
                    .fill(PANEL)
                    .inner_margin(12.0)
                    .stroke(egui::Stroke::new(1.0, LINE)),
            )
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    ui.label(RichText::new("Calidad JPEG").color(MUTED));
                    ui.add(egui::Slider::new(&mut self.quality, 1..=100));
                    ui.separator();
                    ui.label(RichText::new("Guardar en").color(MUTED));
                    let label = match &self.out_dir {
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
                            self.out_dir = Some(d);
                        }
                    }
                    if self.out_dir.is_some() && ui.small_button("Restablecer").clicked() {
                        self.out_dir = None;
                    }
                });
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if ui.button("Vaciar lista").clicked() {
                        self.jobs.retain(|j| matches!(j.status, Status::Working));
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let any_ready = self.jobs.iter().any(|j| matches!(j.status, Status::Ready));
                        if ui
                            .add_enabled(any_ready, primary_button("Convertir todo"))
                            .clicked()
                        {
                            for i in 0..self.jobs.len() {
                                if matches!(self.jobs[i].status, Status::Ready) {
                                    self.start(&ctx, i);
                                }
                            }
                        }
                        if busy {
                            ui.spinner();
                        }
                    });
                });
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BLACK).inner_margin(16.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("FORJA").size(28.0).strong().color(ORANGE));
                    ui.label(RichText::new("conversor de archivos local").color(MUTED));
                });
                ui.add_space(10.0);

                // Zona de entrega.
                let (stroke, fill) = if hovering {
                    (egui::Stroke::new(2.0, ORANGE), ORANGE_DIM)
                } else {
                    (egui::Stroke::new(1.5, LINE), PANEL)
                };
                let response = egui::Frame::new()
                    .fill(fill)
                    .stroke(stroke)
                    .corner_radius(12.0)
                    .inner_margin(egui::Margin::symmetric(12, 22))
                    .show(ui, |ui| {
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new("Suelta aquí tus archivos")
                                    .size(17.0)
                                    .strong(),
                            );
                            ui.add_space(6.0);
                            if ui.add(primary_button("Elegir archivos…")).clicked() {
                                self.pick_files();
                            }
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new("Todo se procesa en tu equipo")
                                    .color(MUTED)
                                    .small(),
                            );
                        });
                    })
                    .response;
                let _ = response;
                ui.add_space(12.0);

                let mut remove: Option<usize> = None;
                let mut start: Option<usize> = None;
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        if self.jobs.is_empty() {
                            ui.add_space(20.0);
                            ui.vertical_centered(|ui| {
                                ui.label(RichText::new("Aún no hay archivos").color(MUTED))
                            });
                        }
                        for (i, job) in self.jobs.iter_mut().enumerate() {
                            egui::Frame::new()
                                .fill(PANEL)
                                .stroke(egui::Stroke::new(1.0, LINE))
                                .corner_radius(10.0)
                                .inner_margin(10.0)
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        ui.vertical(|ui| {
                                            ui.label(RichText::new(&job.name).strong());
                                            let kind = job
                                                .from
                                                .map(|f| f.category().label())
                                                .unwrap_or("Desconocido");
                                            let from = job
                                                .from
                                                .map(|f| f.to_string())
                                                .unwrap_or_else(|| "?".into());
                                            ui.label(
                                                RichText::new(format!(
                                                    "{kind} · {from} · {}",
                                                    jobs::human_size(job.size)
                                                ))
                                                .color(MUTED)
                                                .small(),
                                            );
                                        });
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui.small_button("Quitar").clicked()
                                                    && !matches!(job.status, Status::Working)
                                                {
                                                    remove = Some(i);
                                                }
                                                match &job.status {
                                                    Status::Ready => {
                                                        if ui
                                                            .add(primary_button("Convertir"))
                                                            .clicked()
                                                        {
                                                            start = Some(i);
                                                        }
                                                    }
                                                    Status::Working => {
                                                        ui.spinner();
                                                    }
                                                    Status::Done(path) => {
                                                        if ui.button("Mostrar").clicked() {
                                                            let _ = opener::reveal(path);
                                                        }
                                                    }
                                                    Status::Failed(_) => {}
                                                }
                                                if !job.targets.is_empty() {
                                                    let enabled =
                                                        !matches!(job.status, Status::Working);
                                                    ui.add_enabled_ui(enabled, |ui| {
                                                        let selected = job
                                                            .to
                                                            .map(|f| f.to_string())
                                                            .unwrap_or_default();
                                                        egui::ComboBox::from_id_salt(job.id)
                                                            .selected_text(selected)
                                                            .show_ui(ui, |ui| {
                                                                for t in job.targets.clone() {
                                                                    let changed = ui
                                                                        .selectable_value(
                                                                            &mut job.to,
                                                                            Some(t),
                                                                            t.to_string(),
                                                                        );
                                                                    if changed.changed()
                                                                        && matches!(
                                                                            job.status,
                                                                            Status::Done(_)
                                                                        )
                                                                    {
                                                                        job.status = Status::Ready;
                                                                    }
                                                                }
                                                            });
                                                        ui.label(
                                                            RichText::new("Formato")
                                                                .color(MUTED)
                                                                .small(),
                                                        );
                                                    });
                                                }
                                            },
                                        );
                                    });
                                    match &job.status {
                                        Status::Done(p) => {
                                            ui.label(
                                                RichText::new(format!("Guardado: {}", p.display()))
                                                    .color(ORANGE)
                                                    .small(),
                                            );
                                        }
                                        Status::Failed(e) => {
                                            ui.label(RichText::new(e).color(ERROR).small());
                                        }
                                        _ => {}
                                    }
                                });
                            ui.add_space(6.0);
                        }
                    });

                if let Some(i) = remove {
                    self.jobs.remove(i);
                }
                if let Some(i) = start {
                    self.start(&ctx, i);
                }
            });
    }
}
