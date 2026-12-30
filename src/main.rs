#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

#[cfg_attr(not(windows), allow(dead_code))]
mod alerts;
mod beat;
mod config;
mod control;
mod engine;
#[cfg_attr(not(windows), allow(dead_code))]
mod game;
mod health;
mod laptop;
mod hw;
mod seek;
#[cfg_attr(not(windows), allow(dead_code))]
mod sys;
#[cfg(windows)]
mod tray;
mod trial;
mod ui;
#[cfg_attr(not(windows), allow(dead_code))]
mod update;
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
    [Cooling, Sensors, Energy, Checkup, Processes, Startup, Services, Programs, Disks, Network, Windows, Rules, Settings]
        .into_iter()
        .find(|p| format!("{p:?}").eq_ignore_ascii_case(name))
}

/// Вторая копия спорила бы с первой за вентиляторы, даже из другого сеанса Windows.
/// Возвращает `true`, если нам работать не нужно: показали уже открытую.
#[cfg(windows)]
fn already_running(quiet: bool) -> bool {
    use windows_sys::Win32::Foundation::{WAIT_ABANDONED, WAIT_OBJECT_0};
    use windows_sys::Win32::System::Threading::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let show = wide("Local\\Tyaga-show");
    unsafe {
        let lock = CreateMutexW(std::ptr::null(), 0, wide("Global\\Tyaga-single-instance").as_ptr());
        let free = |ms| !lock.is_null() && matches!(WaitForSingleObject(lock, ms), WAIT_OBJECT_0 | WAIT_ABANDONED);
        if !free(0) {
            let e = OpenEventW(EVENT_MODIFY_STATE, 0, show.as_ptr());
            if !e.is_null() {
                if !quiet {
                    AllowSetForegroundWindow(ASFW_ANY);
                    SetEvent(e);
                }
                return true;
            }
            // Окна для показа нет: прежняя копия как раз закрывается и возвращает вентиляторы BIOS.
            if !free(15_000) {
                if !quiet {
                    alert("Тяга уже работает у другого пользователя этого ПК. Две копии мешали бы друг другу управлять вентиляторами.");
                }
                return true;
            }
        }
        tray::SHOW.store(CreateEventW(std::ptr::null(), 0, 0, show.as_ptr()) as isize, std::sync::atomic::Ordering::Relaxed);
    }
    false
}

#[cfg(windows)]
fn alert(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MB_ICONWARNING, MB_SETFOREGROUND, MessageBoxW};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    unsafe { MessageBoxW(std::ptr::null_mut(), wide(text).as_ptr(), wide(TITLE).as_ptr(), MB_ICONWARNING | MB_SETFOREGROUND) };
}

/// Вентиляторы, которые раньше были, а сейчас не видны: плата или драйвер ещё не проснулись.
#[cfg_attr(not(windows), allow(dead_code))]
fn missing_fans(cfg: &Config, frame: &hw::Frame) -> bool {
    cfg.fans.iter().any(|(id, f)| f.seen && frame.controls.iter().all(|c| c.id != *id))
}

/// Сразу после входа драйверы могут быть не готовы. Записываем, как прошёл запуск, и пару раз ищем пропавшие вентиляторы.
#[cfg(windows)]
fn watch_start(engine: engine::Engine) {
    use std::time::{Duration, Instant};
    let start = Instant::now();
    let mut rec = sys::autostart::Record { at: sys::stamp(), ..Default::default() };
    rec.save();
    let mut retries = [30, 90].into_iter().peekable();
    while start.elapsed() < Duration::from_secs(180) {
        std::thread::sleep(Duration::from_secs(1));
        let secs = start.elapsed().as_secs() as u32;
        let (link, ready, missing) = {
            let g = engine.lock();
            let f = &g.live.frame;
            (g.live.link.clone(), f.driver && g.live.calibration.is_none(), missing_fans(&g.cfg, f))
        };
        let was = rec.clone();
        match link {
            hw::Link::Ok if rec.secs.is_none() => (rec.secs, rec.error) = (Some(secs), None),
            hw::Link::Failed(e) if rec.secs.is_none() => rec.error = Some(e),
            _ => {}
        }
        if rec != was {
            rec.save();
        }
        if retries.next_if(|t| secs >= *t).is_some() && rec.secs.is_some() && ready && missing {
            engine.send(engine::Cmd::RestartSensors);
        }
    }
}

/// Открывает программу заново. Нынешняя сразу после этого должна закончиться.
#[cfg(windows)]
pub fn restart(tray: bool) {
    // Новая копия не должна принять нас за живую.
    unsafe { windows_sys::Win32::Foundation::CloseHandle(tray::SHOW.swap(0, std::sync::atomic::Ordering::Relaxed) as _) };
    if let Some(exe) = tray::exe() {
        let _ = std::process::Command::new(exe).args(tray.then_some("--tray")).spawn();
    }
}

/// Следит за обновлениями. Сами перезапускаемся, только если окно спрятано и ПК без дела.
#[cfg(windows)]
fn watch_updates(e: engine::Engine) {
    let calm = || {
        let g = e.lock();
        let l = &g.live;
        tray::hidden() && !l.busy && !l.critical && l.calibration.is_none() && l.trial.is_none()
    };
    std::thread::sleep(std::time::Duration::from_secs(20));
    update::started();
    update::watch(|| e.lock().cfg.auto_update, calm);
}

/// Окно не открылось. При входе в Windows видеодрайвер бывает ещё не готов, поэтому пробуем ещё несколько раз.
#[cfg(windows)]
fn no_window(e: &eframe::Error, tray: bool, attempt: u32) {
    if tray && attempt < 6 {
        // Новая копия не должна принять нас за живую.
        unsafe { windows_sys::Win32::Foundation::CloseHandle(tray::SHOW.load(std::sync::atomic::Ordering::Relaxed) as _) };
        std::thread::sleep(std::time::Duration::from_secs(5));
        if let Ok(exe) = std::env::current_exe()
            && std::process::Command::new(exe).args(["--tray", "--attempt", &(attempt + 1).to_string()]).spawn().is_ok()
        {
            return;
        }
    }
    let _ = std::fs::write(Config::dir().join("crash.txt"), format!("{}\n{e}\n", sys::stamp()));
    alert("Окно программы не открылось, вентиляторами управляет BIOS. Обычно помогает обновить драйвер видеокарты.");
}

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x == a);
    let value = |a: &str| args.iter().position(|x| x == a).and_then(|i| args.get(i + 1)).cloned();
    let demo = has("--demo") || cfg!(not(windows));

    let tray = has("--tray");
    #[cfg(windows)]
    if !demo && already_running(tray) {
        return Ok(());
    }

    #[cfg(windows)]
    if !demo && update::starting() {
        restart(tray);
        return Ok(());
    }

    let mut cfg = if demo { Config { active: "balance".into(), ..Config::default() } } else { Config::load() };
    if let Some(t) = value("--theme") {
        cfg.theme = if t == "light" { config::Theme::Light } else { config::Theme::Dark };
    }
    #[cfg(all(windows, not(debug_assertions)))]
    std::panic::set_hook(Box::new(|p| {
        let _ = std::fs::write(Config::dir().join("crash.txt"), format!("{}\n{p}\n", sys::stamp()));
    }));
    let pretend = || if has("--laptop") { hw::demo::Demo::laptop() } else { hw::demo::Demo::default() };
    #[cfg(windows)]
    let backend: Box<dyn hw::Backend> = if demo { Box::new(pretend()) } else { Box::new(hw::sidecar::Sidecar::new()) };
    #[cfg(not(windows))]
    let backend: Box<dyn hw::Backend> = Box::new(pretend());
    let engine = engine::Engine::start(backend, cfg, !demo);

    #[cfg(windows)]
    {
        tray::HIDDEN.store(tray, std::sync::atomic::Ordering::Relaxed);
        if !demo {
            tray::exe();
            let e = engine.clone();
            std::thread::spawn(move || watch_updates(e));
            let e = engine.clone();
            std::thread::spawn(move || {
                if let Some(say) = sys::heal() {
                    e.lock().note = Some(say);
                }
                if tray {
                    watch_start(e);
                }
            });
        }
    }

    let (rgba, n) = icon();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title(TITLE)
            .with_inner_size([1200.0, 780.0])
            .with_min_inner_size([1020.0, 640.0])
            .with_visible(!tray)
            .with_icon(egui::IconData { rgba, width: n, height: n }),
        ..Default::default()
    };
    let start = value("--page").and_then(|p| page(&p)).unwrap_or(ui::Page::Cooling);
    let e = engine.clone();
    let done = eframe::run_native(TITLE, options, Box::new(move |cc| Ok(Box::new(ui::App::new(cc, engine, demo, start)))));
    e.stop();
    #[cfg(windows)]
    if let Err(e) = &done {
        no_window(e, tray, value("--attempt").and_then(|n| n.parse().ok()).unwrap_or(1));
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sleepy_board_is_noticed() {
        let mut cfg = Config::default();
        let c = |id: &str, rpm| hw::Control { id: id.into(), name: id.into(), rpm: Some(rpm), ..Default::default() };
        cfg.meet(&c("a", 900.0));
        cfg.meet(&c("b", 0.0));
        let frame = |v: Vec<hw::Control>| hw::Frame { controls: v, ..Default::default() };
        assert!(missing_fans(&cfg, &frame(vec![c("b", 0.0)])));
        assert!(!missing_fans(&cfg, &frame(vec![c("a", 0.0)])), "пустой разъём не ищем");
    }
}
