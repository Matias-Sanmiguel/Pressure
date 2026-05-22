use sysinfo::System;

#[derive(Clone, Default)]
pub struct TelemetrySnapshot {
    pub cpu_pct: f32,
    pub ram_used_gb: f64,
    pub ram_total_gb: f64,
}

pub fn sample() -> TelemetrySnapshot {
    let mut sys = System::new();
    sys.refresh_cpu_usage();
    sys.refresh_memory();

    TelemetrySnapshot {
        cpu_pct: sys.global_cpu_usage(),
        ram_used_gb: sys.used_memory() as f64 / 1_073_741_824.0,
        ram_total_gb: sys.total_memory() as f64 / 1_073_741_824.0,
    }
}

pub fn start_loop(
    tx: std::sync::mpsc::Sender<crate::app::AppMessage>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    std::thread::spawn(move || {
        let mut sys = System::new();
        while !stop.load(std::sync::atomic::Ordering::Relaxed) {
            sys.refresh_cpu_usage();
            sys.refresh_memory();

            let snap = TelemetrySnapshot {
                cpu_pct: sys.global_cpu_usage(),
                ram_used_gb: sys.used_memory() as f64 / 1_073_741_824.0,
                ram_total_gb: sys.total_memory() as f64 / 1_073_741_824.0,
            };

            tx.send(crate::app::AppMessage::TelemetryUpdate(snap)).ok();
            std::thread::sleep(std::time::Duration::from_secs(2));
        }
    });
}
