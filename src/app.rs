use std::path::PathBuf;
use std::sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc};
use egui::{Color32, RichText, Vec2};

use crate::config::Config;
use crate::ffmpeg::{HwEncoder, EncodeEvent};
use crate::logger::{LogLevel, LogLine};
use crate::queue::{fmt_duration, fmt_size, make_output_path, ItemState, Preset, QueueItem};
use crate::telemetry::TelemetrySnapshot;

// ── palette ──────────────────────────────────────────────────────────────────

const BG:      Color32 = Color32::from_rgb(18, 18, 26);
const SURFACE: Color32 = Color32::from_rgb(30, 30, 42);
const CARD:    Color32 = Color32::from_rgb(38, 38, 54);
const ACCENT:  Color32 = Color32::from_rgb(88, 130, 230);
const ACCENT_DIM: Color32 = Color32::from_rgb(50, 80, 150);
const TEXT:    Color32 = Color32::from_rgb(220, 220, 238);
const MUTED:   Color32 = Color32::from_rgb(140, 140, 165);
const SUCCESS: Color32 = Color32::from_rgb(72, 199,  92);
const DANGER:  Color32 = Color32::from_rgb(220,  55,  55);
const WARN:    Color32 = Color32::from_rgb(245, 175,  40);

// ── message channel ──────────────────────────────────────────────────────────

pub enum AppMessage {
    FfmpegReady { ffmpeg: PathBuf, ffprobe: PathBuf },
    FfmpegNotFound,
    HwDetected(HwEncoder),
    ProbeOk { id: usize, info: crate::queue::VideoInfo },
    ProbeFail { id: usize, error: String },
    EncodeProgress { id: usize, progress: f32, speed: f32, eta_secs: u64, size: u64 },
    EncodeDone { id: usize, size_after: u64, elapsed: f64 },
    EncodeFail { id: usize, error: String },
    EncodeCancelled { id: usize },
    TelemetryUpdate(TelemetrySnapshot),
    Log(LogLine),
}

// ── app ──────────────────────────────────────────────────────────────────────

pub struct PressureApp {
    queue:       Vec<QueueItem>,
    next_id:     usize,
    encoding:    bool,
    preset:      Preset,
    output_dir:  Option<PathBuf>,
    hw_encoder:  HwEncoder,
    ffmpeg:      Option<PathBuf>,
    ffprobe:     Option<PathBuf>,
    init_done:   bool,
    logs:        Vec<LogLine>,
    logs_open:   bool,
    telemetry:   TelemetrySnapshot,
    config:      Config,
    cancel_flag: Arc<AtomicBool>,
    telem_stop:  Option<Arc<AtomicBool>>,
    tx:          mpsc::Sender<AppMessage>,
    rx:          mpsc::Receiver<AppMessage>,
    show_settings: bool,
}

impl PressureApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // Dark minimal visuals
        let mut vis = egui::Visuals::dark();
        vis.window_fill         = BG;
        vis.panel_fill          = BG;
        vis.extreme_bg_color    = SURFACE;
        vis.faint_bg_color      = SURFACE;
        vis.override_text_color = Some(TEXT);
        vis.selection.bg_fill   = ACCENT_DIM;
        cc.egui_ctx.set_visuals(vis);

        let (tx, rx) = mpsc::channel();
        let config   = Config::load();
        let output_dir = config.output_dir.clone();

        // Spawn ffmpeg detection in background
        let tx2 = tx.clone();
        std::thread::spawn(move || {
            match crate::ffmpeg::find_ffmpeg() {
                Some((ff, fp)) => {
                    tx2.send(AppMessage::FfmpegReady { ffmpeg: ff, ffprobe: fp }).ok();
                }
                None => { tx2.send(AppMessage::FfmpegNotFound).ok(); }
            }
        });

        Self {
            queue:        Vec::new(),
            next_id:      0,
            encoding:     false,
            preset:       Preset::Balanced,
            output_dir,
            hw_encoder:   HwEncoder::None,
            ffmpeg:       None,
            ffprobe:      None,
            init_done:    false,
            logs:         Vec::new(),
            logs_open:    false,
            telemetry:    TelemetrySnapshot::default(),
            config,
            cancel_flag:  Arc::new(AtomicBool::new(false)),
            telem_stop:   None,
            tx,
            rx,
            show_settings: false,
        }
    }

    // ── message processing ────────────────────────────────────────────────────

    fn drain_messages(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                AppMessage::FfmpegReady { ffmpeg, ffprobe } => {
                    self.log(LogLevel::Ok, format!("ffmpeg: {}", ffmpeg.display()));
                    self.ffprobe = Some(ffprobe);
                    let ff = ffmpeg.clone();
                    self.ffmpeg = Some(ffmpeg);
                    self.init_done = true;
                    // Detect hardware encoder
                    let tx = self.tx.clone();
                    std::thread::spawn(move || {
                        let hw = crate::ffmpeg::detect_hw_encoder(&ff);
                        tx.send(AppMessage::HwDetected(hw)).ok();
                    });
                }
                AppMessage::FfmpegNotFound => {
                    self.init_done = true;
                    self.log(LogLevel::Error, "ffmpeg no encontrado — instalar ffmpeg y reiniciar");
                }
                AppMessage::HwDetected(hw) => {
                    self.log(LogLevel::Hw, format!("encoder: {}", hw.name()));
                    self.hw_encoder = hw;
                }
                AppMessage::ProbeOk { id, info } => {
                    let (filename, path) = match self.queue.iter().find(|i| i.id == id) {
                        Some(item) => (item.filename(), item.path.clone()),
                        None => continue,
                    };
                    let out_dir = self.output_dir.clone();
                    self.log(LogLevel::Info, format!(
                        "{} · {}x{} · {} · {}",
                        filename, info.width, info.height,
                        fmt_duration(info.duration), fmt_size(info.size)
                    ));
                    if let Some(item) = self.queue.iter_mut().find(|i| i.id == id) {
                        item.output_path = Some(make_output_path(&path, out_dir.as_deref()));
                        item.info  = Some(info);
                        item.state = ItemState::Ready;
                    }
                }
                AppMessage::ProbeFail { id, error } => {
                    let filename = self.queue.iter().find(|i| i.id == id).map(|i| i.filename()).unwrap_or_default();
                    self.log(LogLevel::Error, format!("{}: {}", filename, error));
                    if let Some(item) = self.queue.iter_mut().find(|i| i.id == id) {
                        item.state = ItemState::Failed(error);
                    }
                }
                AppMessage::EncodeProgress { id, progress, speed, eta_secs, size } => {
                    if let Some(item) = self.queue.iter_mut().find(|i| i.id == id) {
                        item.state = ItemState::Processing { progress, speed, eta_secs, size_so_far: size };
                    }
                    ctx.request_repaint();
                }
                AppMessage::EncodeDone { id, size_after, elapsed } => {
                    let size_before = self.queue.iter().find(|i| i.id == id)
                        .and_then(|i| i.info.as_ref()).map(|i| i.size).unwrap_or(0);
                    let ratio = if size_before > 0 { size_after as f64 / size_before as f64 * 100.0 } else { 100.0 };
                    self.log(LogLevel::Ok, format!(
                        "{} → {} ({:.1}% del original) en {}",
                        fmt_size(size_before), fmt_size(size_after), ratio, fmt_duration(elapsed)
                    ));
                    if let Some(item) = self.queue.iter_mut().find(|i| i.id == id) {
                        item.state = ItemState::Done { size_before, size_after, elapsed_secs: elapsed };
                    }
                    self.advance_queue();
                }
                AppMessage::EncodeFail { id, error } => {
                    let filename = self.queue.iter().find(|i| i.id == id).map(|i| i.filename()).unwrap_or_default();
                    self.log(LogLevel::Error, format!("{}: {}", filename, error));
                    if let Some(item) = self.queue.iter_mut().find(|i| i.id == id) {
                        item.state = ItemState::Failed(error);
                    }
                    if self.cancel_flag.load(Ordering::Relaxed) {
                        self.cancel_remaining();
                        self.finish_encoding();
                    } else {
                        self.advance_queue();
                    }
                }
                AppMessage::EncodeCancelled { id } => {
                    if let Some(item) = self.queue.iter_mut().find(|i| i.id == id) {
                        item.state = ItemState::Cancelled;
                    }
                    self.cancel_remaining();
                    self.finish_encoding();
                }
                AppMessage::TelemetryUpdate(snap) => { self.telemetry = snap; }
                AppMessage::Log(line) => { self.push_log(line); }
            }
        }
    }

    // ── queue logic ───────────────────────────────────────────────────────────

    fn add_files(&mut self, paths: Vec<PathBuf>) {
        let Some(ffprobe) = self.ffprobe.clone() else { return; };
        for path in paths {
            if !path.is_file() { continue; }
            if self.queue.iter().any(|i| i.path == path) { continue; }
            let id   = self.next_id;
            self.next_id += 1;
            let mut item = QueueItem::new(id, path.clone());
            item.state = ItemState::Probing;
            self.queue.push(item);

            let tx = self.tx.clone();
            let fp = ffprobe.clone();
            std::thread::spawn(move || {
                match crate::ffmpeg::probe_video(&fp, &path) {
                    Ok(info) => { tx.send(AppMessage::ProbeOk { id, info }).ok(); }
                    Err(e)   => { tx.send(AppMessage::ProbeFail { id, error: e.to_string() }).ok(); }
                }
            });
        }
    }

    fn start_queue(&mut self) {
        self.cancel_flag.store(false, Ordering::Relaxed);
        self.encoding = true;
        self.start_telemetry();
        self.advance_queue();
    }

    fn advance_queue(&mut self) {
        let Some(item) = self.queue.iter().find(|i| i.is_ready()) else {
            self.finish_encoding();
            return;
        };

        let id      = item.id;
        let path    = item.path.clone();
        let output  = item.output_path.clone().unwrap();
        let dur     = item.info.as_ref().map(|i| i.duration).unwrap_or(0.0);

        if let Some(item) = self.queue.iter_mut().find(|i| i.id == id) {
            item.state = ItemState::Processing { progress: 0.0, speed: 0.0, eta_secs: 0, size_so_far: 0 };
        }

        let ffmpeg      = self.ffmpeg.clone().unwrap();
        let preset      = self.preset.clone();
        let hw          = self.hw_encoder.clone();
        let cancel      = Arc::clone(&self.cancel_flag);
        let tx          = self.tx.clone();

        self.log(LogLevel::Info, format!("iniciando: {}", path.file_name().unwrap_or_default().to_string_lossy()));

        std::thread::spawn(move || {
            let start = std::time::Instant::now();
            crate::ffmpeg::encode_video(&ffmpeg, &path, &output, &preset, &hw, dur, cancel, |ev| {
                let msg = match ev {
                    EncodeEvent::Progress { progress, speed, eta_secs, size } =>
                        AppMessage::EncodeProgress { id, progress, speed, eta_secs, size },
                    EncodeEvent::Done => {
                        let size_after = output.metadata().map(|m| m.len()).unwrap_or(0);
                        AppMessage::EncodeDone { id, size_after, elapsed: start.elapsed().as_secs_f64() }
                    }
                    EncodeEvent::Failed(e)  => AppMessage::EncodeFail { id, error: e },
                    EncodeEvent::Cancelled  => AppMessage::EncodeCancelled { id },
                };
                tx.send(msg).ok();
            });
        });
    }

    fn cancel_remaining(&mut self) {
        for item in self.queue.iter_mut() {
            if matches!(item.state, ItemState::Pending | ItemState::Ready) {
                item.state = ItemState::Cancelled;
            }
        }
    }

    fn finish_encoding(&mut self) {
        self.encoding = false;
        self.stop_telemetry();

        let done: usize = self.queue.iter().filter(|i| matches!(i.state, ItemState::Done { .. })).count();
        let fail: usize = self.queue.iter().filter(|i| matches!(i.state, ItemState::Failed(_))).count();
        let canc: usize = self.queue.iter().filter(|i| matches!(i.state, ItemState::Cancelled)).count();

        self.log(LogLevel::Ok, format!("cola terminada · ✓ {} completados · ✗ {} errores · ⊘ {} cancelados", done, fail, canc));

        if done > 0 {
            crate::platform::send_notification(
                "PRESSURE",
                &format!("{} video(s) comprimidos", done),
            );
        }
    }

    // ── telemetry ─────────────────────────────────────────────────────────────

    fn start_telemetry(&mut self) {
        let stop = Arc::new(AtomicBool::new(false));
        crate::telemetry::start_loop(self.tx.clone(), Arc::clone(&stop));
        self.telem_stop = Some(stop);
    }

    fn stop_telemetry(&mut self) {
        if let Some(flag) = self.telem_stop.take() {
            flag.store(true, Ordering::Relaxed);
        }
    }

    // ── logging ───────────────────────────────────────────────────────────────

    fn log(&mut self, level: LogLevel, text: impl Into<String>) {
        self.push_log(LogLine::new(level, text));
    }

    fn push_log(&mut self, line: LogLine) {
        if self.logs.len() >= 2000 { self.logs.remove(0); }
        self.logs.push(line);
    }

    // ── UI rendering ──────────────────────────────────────────────────────────

    fn ui_header(&self, ui: &mut egui::Ui) {
        ui.add_space(12.0);
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            ui.label(RichText::new("PRESSURE").size(28.0).color(ACCENT).strong());
            ui.add_space(8.0);
            ui.label(RichText::new("compresión de video").size(13.0).color(MUTED));
        });
        ui.add_space(4.0);
    }

    fn ui_drop_zone(&mut self, ui: &mut egui::Ui) {
        let is_dragging = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
        let color = if is_dragging { ACCENT_DIM } else { SURFACE };

        let frame = egui::Frame::none()
            .fill(color)
            .rounding(10.0)
            .inner_margin(egui::Margin::symmetric(16.0, 24.0))
            .stroke(egui::Stroke::new(1.5, if is_dragging { ACCENT } else { CARD }));

        frame.show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("⬇  Arrastrá videos acá").size(15.0).color(if is_dragging { TEXT } else { MUTED }));
                ui.add_space(8.0);
                if ui.add(egui::Button::new(RichText::new("Buscar archivos").color(TEXT))
                    .fill(CARD).rounding(6.0).min_size(Vec2::new(140.0, 30.0))).clicked()
                {
                    self.open_file_dialog();
                }
            });
        });

        // Accept drops
        let dropped: Vec<_> = ui.ctx().input(|i| i.raw.dropped_files.clone());
        if !dropped.is_empty() {
            let paths = dropped.into_iter()
                .filter_map(|f| f.path)
                .collect();
            self.add_files(paths);
        }
    }

    fn open_file_dialog(&mut self) {
        let files = rfd::FileDialog::new()
            .add_filter("Video", &["mp4","mkv","mov","avi","webm","flv","wmv","m4v","ts","mpg","mpeg","m2ts"])
            .pick_files();
        if let Some(paths) = files {
            self.add_files(paths);
        }
    }

    fn ui_queue(&mut self, ui: &mut egui::Ui) {
        let ready = self.queue.iter().filter(|i| i.is_ready()).count();
        ui.horizontal(|ui| {
            ui.add_space(2.0);
            ui.label(RichText::new(format!("Cola · {} archivo(s)", self.queue.len())).size(12.0).color(MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("+ Agregar").clicked() {
                    self.open_file_dialog();
                }
                ui.add_space(4.0);
                if ui.small_button("Limpiar").clicked() {
                    self.queue.retain(|i| matches!(i.state, ItemState::Processing { .. }));
                }
            });
        });
        ui.add_space(4.0);

        let mut to_remove: Option<usize> = None;

        egui::ScrollArea::vertical()
            .max_height(220.0)
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                for item in &self.queue {
                    let bg = match &item.state {
                        ItemState::Done { .. } => Color32::from_rgb(24, 42, 28),
                        ItemState::Failed(_)   => Color32::from_rgb(42, 22, 22),
                        ItemState::Cancelled   => Color32::from_rgb(30, 30, 30),
                        ItemState::Processing { .. } => Color32::from_rgb(24, 30, 50),
                        _ => SURFACE,
                    };

                    egui::Frame::none().fill(bg).rounding(6.0).inner_margin(8.0)
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                // State icon / color
                                let (icon, color) = match &item.state {
                                    ItemState::Pending      => ("○", MUTED),
                                    ItemState::Probing      => ("◌", ACCENT),
                                    ItemState::Ready        => ("●", TEXT),
                                    ItemState::Processing { progress, .. } => {
                                        let pct = (*progress * 100.0) as u32;
                                        let _ = pct; // rendered below
                                        ("▶", ACCENT)
                                    }
                                    ItemState::Done { .. }  => ("✓", SUCCESS),
                                    ItemState::Failed(_)    => ("✗", DANGER),
                                    ItemState::Cancelled    => ("⊘", MUTED),
                                };
                                ui.label(RichText::new(icon).color(color).size(13.0));

                                ui.vertical(|ui| {
                                    // Filename
                                    let name = item.filename();
                                    let name_display = if name.len() > 55 {
                                        format!("{}…{}", &name[..30], &name[name.len()-20..])
                                    } else { name };
                                    ui.label(RichText::new(name_display).size(13.0).color(TEXT));

                                    // Subline
                                    let sub = match &item.state {
                                        ItemState::Probing => "analizando…".to_string(),
                                        ItemState::Ready => {
                                            if let Some(info) = &item.info {
                                                format!("{} · {}x{} · {} · {}",
                                                    item.path.extension().unwrap_or_default().to_string_lossy().to_uppercase(),
                                                    info.width, info.height,
                                                    fmt_duration(info.duration),
                                                    fmt_size(info.size))
                                            } else { "listo".into() }
                                        }
                                        ItemState::Processing { progress, speed, eta_secs, size_so_far } => {
                                            format!("{:.0}%  ·  {:.2}x  ·  ETA {}  ·  {}",
                                                progress * 100.0, speed,
                                                fmt_duration(*eta_secs as f64),
                                                fmt_size(*size_so_far))
                                        }
                                        ItemState::Done { size_before, size_after, elapsed_secs } => {
                                            let ratio = if *size_before > 0 {
                                                *size_after as f64 / *size_before as f64 * 100.0
                                            } else { 100.0 };
                                            format!("{} → {}  ({:.1}% del original)  en {}",
                                                fmt_size(*size_before), fmt_size(*size_after),
                                                ratio, fmt_duration(*elapsed_secs))
                                        }
                                        ItemState::Failed(e)  => format!("error: {}", e),
                                        ItemState::Cancelled  => "cancelado".into(),
                                        ItemState::Pending    => "pendiente".into(),
                                    };
                                    ui.label(RichText::new(sub).size(11.0).color(MUTED));

                                    // Progress bar during encode
                                    if let ItemState::Processing { progress, .. } = item.state {
                                        ui.add(egui::ProgressBar::new(progress)
                                            .desired_width(f32::INFINITY)
                                            .desired_height(4.0));
                                    }
                                });

                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if !self.encoding {
                                        if ui.small_button("✕").clicked() {
                                            to_remove = Some(item.id);
                                        }
                                    }
                                    // Open output folder on Done
                                    if let ItemState::Done { .. } = &item.state {
                                        if let Some(out) = &item.output_path {
                                            if let Some(parent) = out.parent() {
                                                if ui.small_button("📁").clicked() {
                                                    crate::platform::open_folder(parent);
                                                }
                                            }
                                        }
                                    }
                                });
                            });
                        });
                    ui.add_space(3.0);
                }
            });

        if let Some(id) = to_remove {
            self.queue.retain(|i| i.id != id);
        }

        let _ = ready;
    }

    fn ui_presets(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Calidad").size(12.0).color(MUTED));
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            for preset in [Preset::High, Preset::Balanced, Preset::MaxSavings] {
                let selected = self.preset == preset;
                let fill     = if selected { ACCENT } else { CARD };
                let text_col = if selected { Color32::WHITE } else { MUTED };

                let btn = egui::Button::new(
                    RichText::new(preset.label()).size(13.0).color(text_col)
                ).fill(fill).rounding(6.0).min_size(Vec2::new(0.0, 44.0));

                if ui.add(btn).on_hover_text(preset.description()).clicked() {
                    self.preset = preset;
                }
            }
        });
    }

    fn ui_output_dir(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Destino").size(12.0).color(MUTED));
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let label = self.output_dir
                .as_ref()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_else(|| "Misma carpeta que el original".into());

            ui.add(egui::Label::new(
                RichText::new(&label).size(12.0).color(TEXT)
            ).truncate());

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if !self.output_dir.is_none() {
                    if ui.small_button("✕").clicked() {
                        self.output_dir = None;
                        self.config.output_dir = None;
                        self.config.save();
                    }
                }
                if ui.add(egui::Button::new("Cambiar").fill(CARD).rounding(6.0)).clicked() {
                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                        self.config.output_dir = Some(dir.clone());
                        self.config.save();
                        self.output_dir = Some(dir);
                    }
                }
            });
        });
    }

    fn ui_telemetry(&self, ui: &mut egui::Ui) {
        if !self.encoding { return; }
        let snap = &self.telemetry;
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!(
                "CPU {:.0}%  ·  RAM {:.1}/{:.1} GB",
                snap.cpu_pct, snap.ram_used_gb, snap.ram_total_gb
            )).size(11.0).color(MUTED));
        });
    }

    fn ui_action_button(&mut self, ui: &mut egui::Ui) {
        let ready_count = self.queue.iter().filter(|i| i.is_ready()).count();
        let can_start   = !self.encoding && ready_count > 0 && self.ffmpeg.is_some();

        if self.encoding {
            let btn = egui::Button::new(RichText::new("  Cancelar  ").size(15.0).color(Color32::WHITE))
                .fill(DANGER).rounding(8.0).min_size(Vec2::new(f32::INFINITY, 48.0));
            if ui.add(btn).clicked() {
                self.cancel_flag.store(true, Ordering::Relaxed);
            }
        } else {
            let label = if self.ffmpeg.is_none() {
                "ffmpeg no encontrado"
            } else if ready_count == 0 {
                "Agregar videos para comprimir"
            } else {
                "  Comprimir  "
            };
            let fill = if can_start { ACCENT } else { CARD };
            let btn  = egui::Button::new(RichText::new(label).size(15.0).color(if can_start { Color32::WHITE } else { MUTED }))
                .fill(fill).rounding(8.0).min_size(Vec2::new(f32::INFINITY, 48.0));
            if ui.add(btn).clicked() && can_start {
                self.start_queue();
            }
        }
    }

    fn ui_logs(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            let toggle = if self.logs_open { "▾ Logs" } else { "▸ Logs" };
            if ui.selectable_label(false, RichText::new(toggle).size(12.0).color(MUTED)).clicked() {
                self.logs_open = !self.logs_open;
            }
            if self.logs_open {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Limpiar").clicked() { self.logs.clear(); }
                    if ui.small_button("Abrir carpeta").clicked() {
                        let dir = Config::logs_dir();
                        std::fs::create_dir_all(&dir).ok();
                        crate::platform::open_folder(&dir);
                    }
                    ui.label(RichText::new(format!("{} líneas", self.logs.len())).size(11.0).color(MUTED));
                });
            }
        });

        if self.logs_open {
            egui::Frame::none()
                .fill(Color32::from_rgb(12, 12, 18))
                .rounding(6.0)
                .inner_margin(8.0)
                .show(ui, |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt("logs")
                        .max_height(180.0)
                        .stick_to_bottom(true)
                        .auto_shrink([false; 2])
                        .show(ui, |ui| {
                            let font = egui::FontId::monospace(11.0);
                            for line in &self.logs {
                                let text = egui::RichText::new(line.display())
                                    .font(font.clone())
                                    .color(line.level.color());
                                ui.label(text);
                            }
                        });
                });
        }
    }

    fn ui_footer(&self, ui: &mut egui::Ui) {
        ui.separator();
        ui.horizontal(|ui| {
            ui.add_space(4.0);
            let engine = if self.init_done {
                format!("engine: {}", self.hw_encoder.name())
            } else {
                "inicializando…".into()
            };
            ui.label(RichText::new(engine).size(11.0).color(MUTED));
        });
    }

    fn ui_settings_window(&mut self, ctx: &egui::Context) {
        if !self.show_settings { return; }
        let mut open = self.show_settings;
        egui::Window::new("Configuración")
            .open(&mut open)
            .resizable(false)
            .default_width(300.0)
            .show(ctx, |ui| {
                ui.heading("Menú contextual (Windows)");
                ui.add_space(8.0);
                if ui.button("Registrar → clic derecho en videos").clicked() {
                    if let Ok(exe) = std::env::current_exe() {
                        match crate::platform::register_context_menu(&exe) {
                            Ok(_)  => self.log(LogLevel::Ok, "menú contextual registrado"),
                            Err(e) => self.log(LogLevel::Error, e.to_string()),
                        }
                    }
                }
                if ui.button("Desregistrar").clicked() {
                    match crate::platform::unregister_context_menu() {
                        Ok(_)  => self.log(LogLevel::Ok, "menú contextual desregistrado"),
                        Err(e) => self.log(LogLevel::Error, e.to_string()),
                    }
                }
                ui.add_space(12.0);
                ui.separator();
                ui.label(RichText::new(format!("v{}", env!("CARGO_PKG_VERSION"))).size(11.0).color(MUTED));
            });
        self.show_settings = open;
    }
}

impl eframe::App for PressureApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.drain_messages(ctx);

        // CLI args → add on first frame
        static LOADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        if !LOADED.swap(true, Ordering::Relaxed) && self.init_done {
            let args: Vec<PathBuf> = std::env::args().skip(1).map(PathBuf::from).collect();
            if !args.is_empty() { self.add_files(args); }
        }

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(BG).inner_margin(egui::Margin::same(0.0)))
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false; 2])
                    .show(ui, |ui| {
                        let margin = egui::Margin::symmetric(20.0, 0.0);
                        egui::Frame::none().inner_margin(margin).show(ui, |ui| {
                            self.ui_header(ui);
                            ui.add_space(8.0);

                            if self.queue.is_empty() {
                                self.ui_drop_zone(ui);
                            } else {
                                self.ui_queue(ui);
                            }

                            ui.add_space(12.0);
                            self.ui_presets(ui);
                            ui.add_space(12.0);
                            self.ui_output_dir(ui);
                            ui.add_space(8.0);
                            self.ui_telemetry(ui);
                            ui.add_space(8.0);
                            self.ui_action_button(ui);
                            ui.add_space(12.0);
                            self.ui_logs(ui);
                            ui.add_space(4.0);
                            self.ui_footer(ui);
                            ui.add_space(8.0);
                        });
                    });
            });

        self.ui_settings_window(ctx);

        // Top menu bar
        egui::TopBottomPanel::top("menu_bar")
            .frame(egui::Frame::none().fill(BG))
            .show_separator_line(false)
            .show(ctx, |ui| {
                egui::menu::bar(ui, |ui| {
                    ui.add_space(4.0);
                    ui.menu_button("⚙", |ui| {
                        if ui.button("Configuración").clicked() {
                            self.show_settings = true;
                            ui.close_menu();
                        }
                    });
                });
            });

        if self.encoding {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }
}
