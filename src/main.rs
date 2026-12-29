#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod config;
mod control;
mod engine;
#[cfg_attr(not(windows), allow(dead_code))]
mod hw;
#[cfg_attr(not(windows), allow(dead_code))]
mod sys;
#[cfg(windows)]
mod tray;
mod ui;
mod usage;
mod wall;

use config::Config;
use eframe::egui;

const TITLE: &str = "Тяга";

/// Значок: четыре лопасти на сигнальном фоне. Рисуется кодом, чтобы не возить картинки.
pub fn icon() -> (Vec<u8>, u32) {
    let n = 64u32;
    let mut out = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let (mut fill, mut ink) = (0.0f32, 0.0f32);
            for s in 0..16 {
                let px = x as f32 + (s % 4) as f32 / 4.0 + 0.125 - n as f32 / 2.0;
                let py = y as f32 + (s / 4) as f32 / 4.0 + 0.125 - n as f32 / 2.0;
                // Скруглённый квадрат.
                let (qx, qy) = ((px.abs() - 22.0).max(0.0), (py.abs() - 22.0).max(0.0));
                if qx.hypot(qy) <= 9.0 {
                    fill += 1.0;
                    let r = px.hypot(py);
                    let a = (py.atan2(px) - (r / 27.0).powi(2) * 0.6).rem_euclid(std::f32::consts::TAU / 4.0);
                    if r < 7.0 || (r > 9.0 && r < 26.0 && a < 0.95) {
                        ink += 1.0;
                    }
                }
            }
            let k = if fill > 0.0 { ink / fill } else { 0.0 };
            for (a, b) in [(0xF6 as f32, 0x1B as f32), (0xC4 as f32, 0x1A as f32), (0x1C as f32, 0x0C as f32)] {
                out.push((a + (b - a) * k) as u8);
            }
            out.push((fill / 16.0 * 255.0) as u8);
        }
    }
    (out, n)
}

fn page(name: &str) -> Option<ui::Page> {
    use ui::Page::*;
    [Cooling, Sensors, Energy, Processes, Startup, Services, Programs, Disks, Network, Windows, Rules, Settings]
        .into_iter()
        .find(|p| format!("{p:?}").eq_ignore_ascii_case(name))
}

/// Вторая копия спорила бы с первой за вентиляторы: показываем уже открытую.
#[cfg(windows)]
fn already_running() -> bool {
    use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows_sys::Win32::System::Threading::CreateMutexW;
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    unsafe {
        CreateMutexW(std::ptr::null(), 0, wide("Tyaga-single-instance").as_ptr());
        if GetLastError() != ERROR_ALREADY_EXISTS {
            return false;
        }
        let h = FindWindowW(std::ptr::null(), wide(TITLE).as_ptr());
        if !h.is_null() {
            tray::show_window(h as isize);
        }
        true
    }
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    let value = |a: &str| args.iter().position(|x| x == a).and_then(|i| args.get(i + 1)).cloned();
    let demo = has("--demo") || cfg!(not(windows));

    #[cfg(windows)]
    if already_running() {
        return Ok(());
    }

    let mut cfg = if demo { Config { active: "balance".into(), ..Config::default() } } else { Config::load() };
    if let Some(t) = value("--theme") {
        cfg.theme = if t == "light" { config::Theme::Light } else { config::Theme::Dark };
    }
    #[cfg(windows)]
    let backend: Box<dyn hw::Backend> = if demo { Box::new(hw::demo::Demo::default()) } else { Box::new(hw::sidecar::Sidecar::new()) };
    #[cfg(not(windows))]
    let backend: Box<dyn hw::Backend> = Box::new(hw::demo::Demo::default());
    let engine = engine::Engine::start(backend, cfg, !demo);

    let (rgba, n) = icon();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_inner_size([1200.0, 780.0])
            .with_min_inner_size([1020.0, 640.0])
            .with_visible(!has("--tray"))
            .with_icon(egui::IconData { rgba, width: n, height: n }),
        ..Default::default()
    };
    let start = value("--page").and_then(|p| page(&p)).unwrap_or(ui::Page::Cooling);
    eframe::run_native(TITLE, options, Box::new(move |cc| Ok(Box::new(ui::App::new(cc, engine, demo, start)))))
}
