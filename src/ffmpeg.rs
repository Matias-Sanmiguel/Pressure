use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, atomic::{AtomicBool, Ordering}};
use anyhow::{anyhow, Result};
use crate::queue::{Preset, VideoInfo};

#[derive(Debug, Clone, PartialEq)]
pub enum HwEncoder {
    Nvenc,
    VideoToolbox,
    None,
}

impl HwEncoder {
    pub fn name(&self) -> &'static str {
        match self {
            HwEncoder::Nvenc        => "NVENC (h264_nvenc)",
            HwEncoder::VideoToolbox => "VideoToolbox (h264_videotoolbox)",
            HwEncoder::None         => "libx264 (CPU)",
        }
    }
}

pub fn find_ffmpeg() -> Option<(PathBuf, PathBuf)> {
    let bin = if cfg!(windows) { ("ffmpeg.exe", "ffprobe.exe") } else { ("ffmpeg", "ffprobe") };

    // 1. Alongside executable
    if let Ok(exe_dir) = std::env::current_exe().map(|p| p.parent().unwrap().to_path_buf()) {
        let ff = exe_dir.join(bin.0);
        let fp = exe_dir.join(bin.1);
        if ff.exists() && fp.exists() {
            return Some((ff, fp));
        }
    }

    // 2. System PATH
    let ff = which(bin.0)?;
    let fp = which(bin.1)?;
    Some((ff, fp))
}

fn which(name: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths).find_map(|dir| {
            let candidate = dir.join(name);
            if candidate.exists() { Some(candidate) } else { None }
        })
    })
}

pub fn detect_hw_encoder(ffmpeg: &Path) -> HwEncoder {
    let candidates: &[(&str, HwEncoder)] = &[
        ("h264_nvenc",        HwEncoder::Nvenc),
        ("h264_videotoolbox", HwEncoder::VideoToolbox),
    ];

    let Ok(out) = cmd(ffmpeg).args(["-hide_banner", "-encoders"]).output() else {
        return HwEncoder::None;
    };
    let list = String::from_utf8_lossy(&out.stdout);

    for (encoder_name, variant) in candidates {
        if !list.contains(encoder_name) {
            continue;
        }
        // Smoke-test: encode 0.1 s of synthetic black video
        let ok = cmd(ffmpeg)
            .args([
                "-f", "lavfi", "-i", "color=black:s=256x144:d=0.1",
                "-c:v", encoder_name,
                "-t", "0.1",
                "-f", "null", "-",
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false);

        if ok {
            return variant.clone();
        }
    }

    HwEncoder::None
}

pub fn probe_video(ffprobe: &Path, path: &Path) -> Result<VideoInfo> {
    let out = cmd(ffprobe)
        .args(["-v", "quiet", "-print_format", "json", "-show_format", "-show_streams"])
        .arg(path)
        .output()?;

    if !out.status.success() {
        return Err(anyhow!("ffprobe failed"));
    }

    let json: serde_json::Value = serde_json::from_slice(&out.stdout)?;

    let video = json["streams"].as_array()
        .and_then(|s| s.iter().find(|s| s["codec_type"] == "video"))
        .ok_or_else(|| anyhow!("no video stream"))?;

    let duration = json["format"]["duration"].as_str()
        .and_then(|d| d.parse::<f64>().ok()).unwrap_or(0.0);
    let size = json["format"]["size"].as_str()
        .and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let width  = video["width"].as_u64().unwrap_or(0) as u32;
    let height = video["height"].as_u64().unwrap_or(0) as u32;
    let codec  = video["codec_name"].as_str().unwrap_or("?").to_string();
    let fps    = video["r_frame_rate"].as_str().and_then(parse_frac).unwrap_or(30.0);

    Ok(VideoInfo { duration, size, width, height, codec, fps })
}

fn parse_frac(s: &str) -> Option<f64> {
    let (a, b) = s.split_once('/')?;
    let n: f64 = a.parse().ok()?;
    let d: f64 = b.parse().ok()?;
    if d != 0.0 { Some(n / d) } else { None }
}

pub enum EncodeEvent {
    Progress { progress: f32, speed: f32, eta_secs: u64, size: u64 },
    Done,
    Failed(String),
    Cancelled,
}

pub fn encode_video(
    ffmpeg: &Path,
    input: &Path,
    output: &Path,
    preset: &Preset,
    hw: &HwEncoder,
    duration: f64,
    cancel: Arc<AtomicBool>,
    mut on_event: impl FnMut(EncodeEvent),
) {
    if let Some(parent) = output.parent() {
        std::fs::create_dir_all(parent).ok();
    }

    let mut args: Vec<String> = vec![
        "-y".into(),
        "-i".into(), input.to_string_lossy().into(),
    ];

    match hw {
        HwEncoder::Nvenc => args.extend([
            "-c:v".into(), "h264_nvenc".into(),
            "-preset".into(), "p7".into(),
            "-tune".into(), "hq".into(),
            "-profile:v".into(), "high".into(),
            "-rc".into(), "vbr".into(),
            "-cq".into(), preset.nvenc_cq().to_string(),
            "-b:v".into(), "0".into(),
            "-multipass".into(), "fullres".into(),
            "-spatial-aq".into(), "1".into(),
            "-temporal-aq".into(), "1".into(),
            "-bf".into(), "3".into(),
        ]),
        HwEncoder::VideoToolbox => args.extend([
            "-c:v".into(), "h264_videotoolbox".into(),
            "-profile:v".into(), "high".into(),
            "-q:v".into(), preset.vt_quality().to_string(),
        ]),
        HwEncoder::None => args.extend([
            "-c:v".into(), "libx264".into(),
            "-preset".into(), "medium".into(),
            "-profile:v".into(), "high".into(),
            "-crf".into(), preset.crf().to_string(),
            "-bf".into(), "3".into(),
        ]),
    }

    args.extend([
        "-c:a".into(), "aac".into(),
        "-b:a".into(), "128k".into(),
        "-movflags".into(), "+faststart".into(),
        "-progress".into(), "pipe:1".into(),
        "-nostats".into(),
        output.to_string_lossy().into(),
    ]);

    let mut child = match cmd(ffmpeg)
        .args(&args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(c)  => c,
        Err(e) => { on_event(EncodeEvent::Failed(e.to_string())); return; }
    };

    let stdout = child.stdout.take().unwrap();
    let reader = BufReader::new(stdout);
    let mut kv: HashMap<String, String> = HashMap::new();
    let _start = std::time::Instant::now();

    for line in reader.lines().flatten() {
        if cancel.load(Ordering::Relaxed) {
            child.kill().ok();
            if output.exists() { std::fs::remove_file(output).ok(); }
            on_event(EncodeEvent::Cancelled);
            return;
        }

        if let Some((k, v)) = line.split_once('=') {
            kv.insert(k.trim().to_string(), v.trim().to_string());
        }

        if line.starts_with("progress=") {
            let out_us = kv.get("out_time_us").or_else(|| kv.get("out_time_ms"))
                .and_then(|v| v.parse::<i64>().ok()).unwrap_or(0);
            let out_secs = out_us as f64 / 1_000_000.0;

            let total_size = kv.get("total_size")
                .and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);

            let speed = kv.get("speed")
                .and_then(|v| v.trim_end_matches('x').parse::<f32>().ok())
                .unwrap_or(0.0);

            let progress = if duration > 0.0 {
                (out_secs / duration).clamp(0.0, 1.0) as f32
            } else { 0.0 };

            let eta_secs = if speed > 0.01 && duration > 0.0 {
                ((duration - out_secs) / speed as f64) as u64
            } else { 0 };

            on_event(EncodeEvent::Progress { progress, speed, eta_secs, size: total_size });

            if kv.get("progress").map(|s| s.as_str()) == Some("end") {
                break;
            }
        }
    }

    match child.wait() {
        Ok(s) if s.success() => on_event(EncodeEvent::Done),
        Ok(_)  => on_event(EncodeEvent::Failed("ffmpeg returned error".into())),
        Err(e) => on_event(EncodeEvent::Failed(e.to_string())),
    }
}

fn cmd(program: &Path) -> Command {
    #[allow(unused_mut)]
    let mut c = Command::new(program);
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    c
}
