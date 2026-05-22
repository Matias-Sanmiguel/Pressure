use egui::Color32;

#[derive(Debug, Clone, PartialEq)]
pub enum LogLevel {
    Info,
    Ok,
    Warn,
    Error,
    Ffmpeg,
    Hw,
}

impl LogLevel {
    pub fn color(&self) -> Color32 {
        match self {
            LogLevel::Info   => Color32::from_rgb(160, 160, 175),
            LogLevel::Ok     => Color32::from_rgb(80,  200, 100),
            LogLevel::Warn   => Color32::from_rgb(255, 180,  40),
            LogLevel::Error  => Color32::from_rgb(220,  60,  60),
            LogLevel::Ffmpeg => Color32::from_rgb(100, 160, 255),
            LogLevel::Hw     => Color32::from_rgb(80,  220, 220),
        }
    }

    pub fn tag(&self) -> &'static str {
        match self {
            LogLevel::Info   => "INFO",
            LogLevel::Ok     => "OK  ",
            LogLevel::Warn   => "WARN",
            LogLevel::Error  => "ERR ",
            LogLevel::Ffmpeg => "FFMP",
            LogLevel::Hw     => "HW  ",
        }
    }
}

#[derive(Clone)]
pub struct LogLine {
    pub timestamp: String,
    pub level: LogLevel,
    pub text: String,
}

impl LogLine {
    pub fn new(level: LogLevel, text: impl Into<String>) -> Self {
        let timestamp = chrono::Local::now().format("%H:%M:%S").to_string();
        Self { timestamp, level, text: text.into() }
    }

    pub fn display(&self) -> String {
        format!("{} [{}] {}", self.timestamp, self.level.tag(), self.text)
    }
}
