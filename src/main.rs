//! Sync Pro 3.2 — Smart Sync Engine (Rust port).
//!
//! Belépési pont: létrehozza az eframe ablakot a megfelelő címmel, mérettel
//! és ikonnal, telepíti a panic hookot (hogy a kritikus hibák error_log.txt-be
//! kerüljenek, mint a Python traceback), majd elindítja az appot.

// Windows GUI subsystem: nem nyitunk konzolablakot a .exe indításakor
// (megfelel a PyInstaller --windowed flagnek). Hiba esetén a panic hook akkor
// is az error_log.txt-be ír.
#![windows_subsystem = "windows"]

use std::io::Write;

use eframe::egui;

mod app;
mod events;
mod fsutil;
mod hash;
mod i18n;
mod rename;
mod scan;
mod theme;
mod worker;

/// Ablak címe, mérete — megfelel a Python `root.title` + `root.geometry`-nek.
const WIN_TITLE: &str = "Sync Pro • Smart Sync Engine";
const WIN_W: f32 = 1200.0;
const WIN_H: f32 = 850.0;

fn main() -> eframe::Result<()> {
    // Panic hook: minden nem kezelt panic -> error_log.txt, mint a Python
    // `except Exception: write_error_log(traceback.format_exc())`.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        let msg = format!("--- Sync Pro panic ---\n{info}");
        write_error_log(&msg);
        default_hook(info);
    }));

    let icon = load_icon();

    let viewport = egui::ViewportBuilder::default()
        .with_title(WIN_TITLE)
        .with_inner_size([WIN_W, WIN_H])
        .with_min_inner_size([800.0, 600.0]);
    let viewport = if let Some(icon) = icon {
        viewport.with_icon(std::sync::Arc::new(icon))
    } else {
        viewport
    };

    let options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        "Sync Pro V3",
        options,
        Box::new(|cc| Ok(Box::new(app::SyncProApp::new(cc)))),
    )
}

/// Betölti az ikont (icon.png -> RGBA IconData) a binary-ba ágyazott adatból.
/// Ha nem sikerül dekódolni, None-t ad (az ablak az alapértelmezett ikonnal
/// nyílik meg, de a Windows-exe ikontörzset a build.rs külön beállítja).
fn load_icon() -> Option<egui::IconData> {
    let png = include_bytes!("../icon.png");
    let img = image::load_from_memory(png).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some(egui::IconData {
        rgba: img.into_raw(),
        width: w,
        height: h,
    })
}

/// Hibalog fájl írása — megfelel a Python `write_error_log()`-nak.
/// A log az exe mellé (frozen) vagy a fájl mellé (dev) kerül.
pub fn write_error_log(exception_info: &str) {
    let base = exe_base_dir();
    let log_path = base.join("error_log.txt");
    // Hozzáfűzés UTF-8 módon; hiba esetén csendben feladjuk.
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
    {
        let now = chrono::Local::now().format("%Y-%m-%d %H:%M:%S");
        let _ = writeln!(f, "\n--- Sync Pro hiba {now} ---");
        let _ = writeln!(f, "{exception_info}");
    }
}

/// Az exe (vagy dev módban a fájl) könyvtára — megfelel a Python
/// `sys.executable` / `__file__` alapú base_path logikának.
fn exe_base_dir() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| std::path::PathBuf::from("."))
}
