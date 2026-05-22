use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Serialize, Deserialize, Default, Clone)]
pub struct Config {
    pub output_dir: Option<PathBuf>,
}

impl Config {
    pub fn load() -> Self {
        Self::path()
            .and_then(|p| std::fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        if let Some(path) = Self::path() {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).ok();
            }
            if let Ok(json) = serde_json::to_string_pretty(self) {
                std::fs::write(path, json).ok();
            }
        }
    }

    fn path() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("pressure").join("config.json"))
    }

    pub fn logs_dir() -> PathBuf {
        dirs::config_dir()
            .map(|d| d.join("pressure").join("logs"))
            .unwrap_or_else(|| PathBuf::from("logs"))
    }
}
