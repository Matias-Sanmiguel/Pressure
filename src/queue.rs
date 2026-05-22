use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq)]
pub enum Preset {
    High,
    Balanced,
    MaxSavings,
}

impl Preset {
    pub fn label(&self) -> &'static str {
        match self {
            Preset::High => "Alta",
            Preset::Balanced => "Balanceado",
            Preset::MaxSavings => "Máx. ahorro",
        }
    }

    pub fn description(&self) -> &'static str {
        match self {
            Preset::High => "CQ 21 / CRF 19 · ~40% original",
            Preset::Balanced => "CQ 24 / CRF 22 · ~22% original",
            Preset::MaxSavings => "CQ 27 / CRF 25 · ~14% original",
        }
    }

    pub fn nvenc_cq(&self) -> u32 {
        match self { Preset::High => 21, Preset::Balanced => 24, Preset::MaxSavings => 27 }
    }

    pub fn crf(&self) -> u32 {
        match self { Preset::High => 19, Preset::Balanced => 22, Preset::MaxSavings => 25 }
    }

    pub fn vt_quality(&self) -> u32 {
        match self { Preset::High => 65, Preset::Balanced => 50, Preset::MaxSavings => 35 }
    }
}

#[derive(Debug, Clone)]
pub struct VideoInfo {
    pub duration: f64,
    pub size: u64,
    pub width: u32,
    pub height: u32,
    pub codec: String,
    pub fps: f64,
}

#[derive(Debug, Clone)]
pub enum ItemState {
    Pending,
    Probing,
    Ready,
    Processing { progress: f32, speed: f32, eta_secs: u64, size_so_far: u64 },
    Done { size_before: u64, size_after: u64, elapsed_secs: f64 },
    Failed(String),
    Cancelled,
}

impl ItemState {
    pub fn label(&self) -> &'static str {
        match self {
            ItemState::Pending => "pendiente",
            ItemState::Probing => "analizando...",
            ItemState::Ready => "listo",
            ItemState::Processing { .. } => "comprimiendo",
            ItemState::Done { .. } => "listo",
            ItemState::Failed(_) => "error",
            ItemState::Cancelled => "cancelado",
        }
    }
}

#[derive(Debug, Clone)]
pub struct QueueItem {
    pub id: usize,
    pub path: PathBuf,
    pub output_path: Option<PathBuf>,
    pub state: ItemState,
    pub info: Option<VideoInfo>,
}

impl QueueItem {
    pub fn new(id: usize, path: PathBuf) -> Self {
        Self { id, path, output_path: None, state: ItemState::Pending, info: None }
    }

    pub fn filename(&self) -> String {
        self.path.file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default()
    }

    pub fn is_ready(&self) -> bool {
        matches!(self.state, ItemState::Ready)
    }
}

pub fn make_output_path(input: &Path, output_dir: Option<&Path>) -> PathBuf {
    let stem = input.file_stem().unwrap_or_default().to_string_lossy();
    let dir = output_dir.unwrap_or_else(|| input.parent().unwrap_or(Path::new(".")));
    let base = dir.join(format!("{}_pressure.mp4", stem));

    if !base.exists() {
        return base;
    }

    let mut i = 1u32;
    loop {
        let candidate = dir.join(format!("{}_pressure_{}.mp4", stem, i));
        if !candidate.exists() {
            return candidate;
        }
        i += 1;
    }
}

pub fn fmt_size(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * 1024;
    const GB: u64 = MB * 1024;
    if bytes >= GB {
        format!("{:.2} GB", bytes as f64 / GB as f64)
    } else if bytes >= MB {
        format!("{:.1} MB", bytes as f64 / MB as f64)
    } else if bytes >= KB {
        format!("{:.0} KB", bytes as f64 / KB as f64)
    } else {
        format!("{} B", bytes)
    }
}

pub fn fmt_duration(secs: f64) -> String {
    let total = secs as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{:02}:{:02}:{:02}", h, m, s)
    } else {
        format!("{:02}:{:02}", m, s)
    }
}
