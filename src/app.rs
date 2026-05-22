use std::path::PathBuf;
use std::sync::{Arc, atomic::{AtomicBool, Ordering}, mpsc};
use egui::{Color32, RichText, Vec2, FontId, TextStyle, Stroke, Sense, pos2};

use crate::config::Config;
use crate::ffmpeg::{HwEncoder, EncodeEvent};
use crate::logger::{LogLevel, LogLine};
use crate::queue::{fmt_duration, fmt_size, make_output_path, ItemState, Preset, QueueItem};
use crate::telemetry::TelemetrySnapshot;

// ── palette ──────────────────────────────────────────────────────────────────

const BG:      Color32 = Color32::from_rgb(25, 25, 25);
const SURFACE: Color32 = Color32::from_rgb(32, 32, 32);
const BORDER:  Color32 = Color32::from_rgb(47, 47, 47);
const TEXT:    Color32 = Color32::from_rgb(227, 227, 227);
const MUTED:   Color32 = Color32::from_rgb(126, 126, 126);
const ACCENT:  Color32 = Color32::from_rgb(35, 131, 226);
const DANGER:  Color32 = Color32::from_rgb(220,  55,  55);
const SIDEBAR_WIDTH: f32 = 240.0;

fn paint_dashed_rect(ui: &egui::Ui, rect: egui::Rect, color: Color32) {
    let stroke = Stroke::new(1.0, color);
    let dash = 6.0;
    let gap = 4.0;
    let painter = ui.painter();

    let mut x = rect.left();
    while x < rect.right() {
        let x2 = (x + dash).min(rect.right());
        painter.line_segment([pos2(x, rect.top()), pos2(x2, rect.top())], stroke);
        painter.line_segment([pos2(x, rect.bottom()), pos2(x2, rect.bottom())], stroke);
        x += dash + gap;
    }

    let mut y = rect.top();
    while y < rect.bottom() {
        let y2 = (y + dash).min(rect.bottom());
        painter.line_segment([pos2(rect.left(), y), pos2(rect.left(), y2)], stroke);
        painter.line_segment([pos2(rect.right(), y), pos2(rect.right(), y2)], stroke);
        y += dash + gap;
    }

}

fn ghost_button(label: &str, size: f32, color: Color32) -> egui::Button {
    egui::Button::new(RichText::new(label).size(size).color(color))
        .fill(Color32::TRANSPARENT)
        .rounding(egui::Rounding::same(4.0))
        .stroke(Stroke::new(1.0, BORDER))
}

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
        // Notion-like minimal visuals
        let mut vis = egui::Visuals::dark();
        vis.window_fill         = BG;
        vis.panel_fill          = BG;
        vis.extreme_bg_color    = SURFACE;
        vis.faint_bg_color      = SURFACE;
        vis.override_text_color = Some(TEXT);
        vis.selection.bg_fill   = Color32::from_rgba_unmultiplied(35, 131, 226, 80);
        vis.selection.stroke    = Stroke::new(1.0, ACCENT);
        vis.window_rounding     = egui::Rounding::same(6.0);
        vis.widgets.noninteractive.bg_fill = SURFACE;
        vis.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
        vis.widgets.noninteractive.rounding = egui::Rounding::same(6.0);
        vis.widgets.inactive.bg_fill = SURFACE;
        vis.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER);
        vis.widgets.inactive.rounding = egui::Rounding::same(6.0);
        vis.widgets.hovered.bg_fill = Color32::from_rgb(42, 42, 42);
        vis.widgets.hovered.bg_stroke = Stroke::new(1.0, BORDER);
        vis.widgets.hovered.rounding = egui::Rounding::same(6.0);
        vis.widgets.active.bg_fill = Color32::from_rgb(47, 47, 47);
        vis.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT);
        vis.widgets.active.rounding = egui::Rounding::same(6.0);
        cc.egui_ctx.set_visuals(vis);

        let mut style = (*cc.egui_ctx.style()).clone();
        style.text_styles = [
            (TextStyle::Heading, FontId::proportional(16.0)),
            (TextStyle::Body, FontId::proportional(14.0)),
            (TextStyle::Button, FontId::proportional(14.0)),
            (TextStyle::Small, FontId::proportional(12.0)),
            (TextStyle::Monospace, FontId::monospace(12.0)),
        ].into();
        cc.egui_ctx.set_style(style);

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

    fn sidebar_item(&mut self, ui: &mut egui::Ui, label: &str, icon: &str, active: bool) {
        let fill = if active { Color32::from_rgb(47, 47, 47) } else { Color32::TRANSPARENT };
        let text = RichText::new(format!("{}  {}", icon, label))
            .size(14.0)
            .color(if active { TEXT } else { MUTED });
        let btn = egui::Button::new(text)
            .fill(fill)
            .rounding(egui::Rounding::same(4.0))
            .stroke(Stroke::new(1.0, if active { BORDER } else { Color32::TRANSPARENT }));
        ui.add_sized([ui.available_width(), 28.0], btn);
    }

    fn ui_sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("sidebar")
            .resizable(false)
            .default_width(SIDEBAR_WIDTH)
            .min_width(SIDEBAR_WIDTH)
            .frame(egui::Frame::none().fill(SURFACE))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(6.0, 6.0);
                ui.spacing_mut().button_padding = Vec2::new(12.0, 6.0);
                ui.add_space(12.0);
                ui.label(RichText::new("Pressure").size(16.0).color(TEXT).strong());
                ui.add_space(2.0);
                ui.label(RichText::new("compresión de video").size(12.0).color(MUTED));
                ui.add_space(16.0);

                self.sidebar_item(ui, "Nuevo Compresor", "▣", true);
                self.sidebar_item(ui, "Historial", "◴", false);
                self.sidebar_item(ui, "Cola de procesamiento", "≡", false);

                let footer_height = 32.0;
                let remaining = ui.available_height() - footer_height;
                if remaining > 0.0 {
                    ui.add_space(remaining);
                }

                let settings = egui::Button::new(RichText::new("⚙  Ajustes").size(14.0).color(MUTED))
                    .fill(Color32::TRANSPARENT)
                    .rounding(egui::Rounding::same(4.0))
                    .stroke(Stroke::new(1.0, BORDER));
                if ui.add_sized([ui.available_width(), 28.0], settings).clicked() {
                    self.show_settings = true;
                }

                let rect = ui.max_rect();
                ui.painter().line_segment([rect.right_top(), rect.right_bottom()], Stroke::new(1.0, BORDER));
            });
    }

    fn ui_drop_zone(&mut self, ui: &mut egui::Ui) {
        let is_dragging = ui.ctx().input(|i| !i.raw.hovered_files.is_empty());
        let frame = egui::Frame::none()
            .fill(SURFACE)
            .rounding(egui::Rounding::same(6.0))
            .inner_margin(egui::Margin::same(24.0));

        let inner = frame.show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            ui.vertical_centered(|ui| {
                ui.label(RichText::new("↓").size(32.0).color(MUTED));
                ui.add_space(6.0);
                ui.label(RichText::new("Arrastrá videos acá").size(14.0).color(TEXT));
                let link = ui.add(
                    egui::Label::new(RichText::new("O hacé clic para buscar archivos")
                        .size(12.0)
                        .color(MUTED)
                        .underline())
                        .sense(Sense::click())
                );
                if link.clicked() {
                    self.open_file_dialog();
                }
                ui.add_space(10.0);
                egui::Frame::none()
                    .fill(BG)
                    .rounding(egui::Rounding::same(4.0))
                    .stroke(Stroke::new(1.0, BORDER))
                    .inner_margin(egui::Margin::symmetric(8.0, 3.0))
                    .show(ui, |ui| {
                        ui.label(RichText::new("MP4, MKV, MOV, AVI, WEBM").size(11.0).color(MUTED));
                    });
            });
        });

        let border_color = if is_dragging { ACCENT } else { Color32::from_rgb(63, 63, 63) };
        paint_dashed_rect(ui, inner.response.rect.shrink(1.0), border_color);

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
        ui.horizontal(|ui| {
            ui.label(RichText::new("Cola de archivos").size(14.0).color(TEXT).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.add(ghost_button("Limpiar", 12.0, MUTED)).clicked() {
                    self.queue.retain(|i| matches!(i.state, ItemState::Processing { .. }));
                }
                if ui.add(ghost_button("+ Agregar", 12.0, MUTED)).clicked() {
                    self.open_file_dialog();
                }
            });
        });
        ui.add_space(8.0);

        if self.queue.is_empty() {
            ui.label(RichText::new("No hay archivos en cola.").size(12.0).color(MUTED));
            return;
        }

        let mut to_remove: Option<usize> = None;

        egui::ScrollArea::vertical()
            .max_height(260.0)
            .auto_shrink([false; 2])
            .show(ui, |ui| {
                for item in &self.queue {
                    let name = item.filename();
                    let name_display = if name.len() > 48 {
                        format!("{}…{}", &name[..26], &name[name.len()-18..])
                    } else {
                        name
                    };

                    let size_text = match &item.state {
                        ItemState::Done { size_before, size_after, .. } =>
                            format!("{} / {}", fmt_size(*size_before), fmt_size(*size_after)),
                        ItemState::Processing { size_so_far, .. } => {
                            if let Some(info) = &item.info {
                                format!("{} / {}", fmt_size(info.size), fmt_size(*size_so_far))
                            } else {
                                fmt_size(*size_so_far)
                            }
                        }
                        _ => item.info.as_ref()
                            .map(|info| fmt_size(info.size))
                            .unwrap_or_else(|| "—".into()),
                    };

                    let (progress, pct_text) = match &item.state {
                        ItemState::Processing { progress, .. } =>
                            (*progress, format!("{:.0}%", progress * 100.0)),
                        ItemState::Done { .. } => (1.0, "100%".into()),
                        _ => (0.0, "0%".into()),
                    };
                    let progress_tooltip = match &item.state {
                        ItemState::Processing { speed, eta_secs, .. } => Some(format!(
                            "Velocidad {:.2}x · ETA {}",
                            speed,
                            fmt_duration(*eta_secs as f64)
                        )),
                        ItemState::Done { elapsed_secs, .. } => Some(format!(
                            "Tiempo {}",
                            fmt_duration(*elapsed_secs)
                        )),
                        ItemState::Failed(err) => Some(format!("Error: {}", err)),
                        _ => None,
                    };

                    egui::Frame::none()
                        .fill(SURFACE)
                        .rounding(egui::Rounding::same(6.0))
                        .stroke(Stroke::new(1.0, BORDER))
                        .inner_margin(egui::Margin::same(12.0))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                let name_label = ui.label(RichText::new(name_display).size(14.0).color(TEXT));
                                if let Some(info) = &item.info {
                                    name_label.on_hover_text(format!(
                                        "{} · {}x{} · {:.2} fps",
                                        info.codec.to_uppercase(),
                                        info.width,
                                        info.height,
                                        info.fps
                                    ));
                                }
                                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                    if !self.encoding {
                                        let remove = egui::Button::new(RichText::new("✕").size(12.0).color(MUTED))
                                            .fill(Color32::TRANSPARENT)
                                            .rounding(egui::Rounding::same(4.0))
                                            .stroke(Stroke::new(1.0, BORDER));
                                        if ui.add_sized([22.0, 22.0], remove).clicked() {
                                            to_remove = Some(item.id);
                                        }
                                    }
                                    if let ItemState::Done { .. } = &item.state {
                                        if let Some(out) = &item.output_path {
                                            if let Some(parent) = out.parent() {
                                                let open = egui::Button::new(RichText::new("📁").size(12.0).color(MUTED))
                                                    .fill(Color32::TRANSPARENT)
                                                    .rounding(egui::Rounding::same(4.0))
                                                    .stroke(Stroke::new(1.0, BORDER));
                                                if ui.add_sized([22.0, 22.0], open).clicked() {
                                                    crate::platform::open_folder(parent);
                                                }
                                            }
                                        }
                                    }
                                    ui.label(RichText::new(size_text).size(12.0).color(MUTED));
                                });
                            });
                            ui.add_space(6.0);
                            ui.horizontal(|ui| {
                                let bar_width = (ui.available_width() - 40.0).max(60.0);
                                let (rect, response) = ui.allocate_exact_size(Vec2::new(bar_width, 4.0), Sense::hover());
                                ui.painter().rect_filled(rect, 2.0, BORDER);
                                let fill = rect.width() * progress.clamp(0.0, 1.0);
                                if fill > 0.0 {
                                    let fill_rect = egui::Rect::from_min_size(rect.min, Vec2::new(fill, rect.height()));
                                    ui.painter().rect_filled(fill_rect, 2.0, ACCENT);
                                }
                                if let Some(text) = &progress_tooltip {
                                    response.on_hover_text(text);
                                }
                                ui.add_space(6.0);
                                ui.label(RichText::new(pct_text).size(12.0).color(MUTED));
                            });
                        });
                    ui.add_space(8.0);
                }
            });

        if let Some(id) = to_remove {
            self.queue.retain(|i| i.id != id);
        }

    }

    fn ui_presets(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Calidad").size(12.0).color(MUTED).strong());
        ui.add_space(8.0);
        egui::Frame::none()
            .fill(SURFACE)
            .rounding(egui::Rounding::same(6.0))
            .stroke(Stroke::new(1.0, BORDER))
            .inner_margin(egui::Margin::same(4.0))
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(4.0, 0.0);
                let spacing = ui.spacing().item_spacing.x;
                let btn_w = (ui.available_width() - spacing * 2.0) / 3.0;
                for preset in [Preset::High, Preset::Balanced, Preset::MaxSavings] {
                    let (icon, label) = match preset {
                        Preset::High => ("☆", "Alta"),
                        Preset::Balanced => ("⚖", "Balanceado"),
                        Preset::MaxSavings => ("⚡", "Máx. ahorro"),
                    };
                    let selected = self.preset == preset;
                    let fill     = if selected { Color32::from_rgb(47, 47, 47) } else { Color32::TRANSPARENT };
                    let text_col = if selected { TEXT } else { MUTED };

                    let mut btn = egui::Button::new(
                        RichText::new(format!("{} {}", icon, label)).size(14.0).color(text_col)
                    ).rounding(egui::Rounding::same(4.0))
                        .stroke(Stroke::new(1.0, Color32::TRANSPARENT))
                        .min_size(Vec2::new(0.0, 32.0));
                    if selected {
                        btn = btn.fill(fill);
                    }

                    if ui.add_sized([btn_w, 32.0], btn).on_hover_text(preset.description()).clicked() {
                        self.preset = preset;
                    }
                }
            });
    }

    fn ui_output_dir(&mut self, ui: &mut egui::Ui) {
        ui.label(RichText::new("Destino").size(12.0).color(MUTED).strong());
        ui.add_space(8.0);
        let label = self.output_dir
            .as_ref()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_else(|| "Misma carpeta que el original".into());

        egui::Frame::none()
            .fill(SURFACE)
            .rounding(egui::Rounding::same(6.0))
            .stroke(Stroke::new(1.0, BORDER))
            .inner_margin(egui::Margin::symmetric(12.0, 8.0))
            .show(ui, |ui| {
                ui.set_min_height(40.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("📁").size(14.0).color(MUTED));
                    ui.add_space(6.0);
                    ui.add(egui::Label::new(
                        RichText::new(&label).size(14.0).color(TEXT)
                    ).truncate());

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if self.output_dir.is_some() {
                            let clear = egui::Button::new(RichText::new("✕").size(12.0).color(MUTED))
                                .fill(Color32::TRANSPARENT)
                                .rounding(egui::Rounding::same(4.0))
                                .stroke(Stroke::new(1.0, BORDER));
                            if ui.add_sized([22.0, 22.0], clear).clicked() {
                                self.output_dir = None;
                                self.config.output_dir = None;
                                self.config.save();
                            }
                        }
                        if ui.add(ghost_button("Cambiar", 14.0, TEXT)).clicked() {
                            if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                                self.config.output_dir = Some(dir.clone());
                                self.config.save();
                                self.output_dir = Some(dir);
                            }
                        }
                    });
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
            let btn = egui::Button::new(RichText::new("Cancelar").size(14.0).color(Color32::WHITE))
                .fill(DANGER)
                .rounding(egui::Rounding::same(6.0))
                .min_size(Vec2::new(f32::INFINITY, 40.0));
            if ui.add(btn).clicked() {
                self.cancel_flag.store(true, Ordering::Relaxed);
            }
        } else {
            let label = if self.ffmpeg.is_none() {
                "ffmpeg no encontrado"
            } else if ready_count == 0 {
                "Agregar videos para comprimir"
            } else {
                "Comprimir"
            };
            let fill = if can_start { ACCENT } else { SURFACE };
            let stroke = if can_start { Stroke::NONE } else { Stroke::new(1.0, BORDER) };
            let btn  = egui::Button::new(RichText::new(label).size(14.0).color(if can_start { TEXT } else { MUTED }))
                .fill(fill)
                .stroke(stroke)
                .rounding(egui::Rounding::same(6.0))
                .min_size(Vec2::new(f32::INFINITY, 40.0));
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
                    if ui.add(ghost_button("Limpiar", 12.0, MUTED)).clicked() { self.logs.clear(); }
                    if ui.add(ghost_button("Abrir carpeta", 12.0, MUTED)).clicked() {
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
                .fill(SURFACE)
                .rounding(egui::Rounding::same(6.0))
                .stroke(Stroke::new(1.0, BORDER))
                .inner_margin(egui::Margin::symmetric(10.0, 8.0))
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
        let engine = if self.init_done {
            format!("engine: {}", self.hw_encoder.name())
        } else {
            "inicializando…".into()
        };
        ui.label(RichText::new(engine).size(11.0).color(MUTED));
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

        self.ui_sidebar(ctx);

        egui::TopBottomPanel::bottom("status_bar")
            .exact_height(28.0)
            .frame(egui::Frame::none().fill(BG))
            .show_separator_line(true)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.add_space(16.0);
                    self.ui_footer(ui);
                });
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(BG).inner_margin(egui::Margin::same(0.0)))
            .show(ctx, |ui| {
                ui.spacing_mut().item_spacing = Vec2::new(16.0, 16.0);
                egui::ScrollArea::vertical()
                    .auto_shrink([false; 2])
                    .show(ui, |ui| {
                        let margin = egui::Margin::symmetric(24.0, 20.0);
                        egui::Frame::none().inner_margin(margin).show(ui, |ui| {
                            self.ui_drop_zone(ui);
                            ui.add_space(16.0);
                            self.ui_presets(ui);
                            ui.add_space(16.0);
                            self.ui_output_dir(ui);
                            ui.add_space(16.0);
                            self.ui_queue(ui);
                            ui.add_space(16.0);
                            if self.encoding {
                                self.ui_telemetry(ui);
                                ui.add_space(8.0);
                            }
                            self.ui_action_button(ui);
                            ui.add_space(12.0);
                            self.ui_logs(ui);
                            ui.add_space(8.0);
                        });
                    });
            });

        self.ui_settings_window(ctx);

        if self.encoding {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }
    }
}
