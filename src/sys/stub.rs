//! Примеры вместо настоящей системы: чтобы посмотреть интерфейс не на Windows.
use super::*;
use std::cell::RefCell;
use std::sync::Mutex;

const DEMO: &str = "В демо-режиме система не меняется";

pub fn plans() -> Vec<Plan> {
    let p = |g: &str, n: &str, active| Plan { guid: g.into(), name: n.into(), active };
    vec![p("a", "Экономия энергии", false), p("b", "Сбалансированная", true), p("c", "Высокая производительность", false)]
}
pub fn set_plan(_: &str) -> Res<()> {
    Err(DEMO.into())
}
pub fn power(_: PowerAction, _: u32) -> Res<()> {
    Err(DEMO.into())
}
pub fn cancel_power() -> Res<()> {
    Err(DEMO.into())
}

pub fn startup() -> Vec<Startup> {
    let s = |n: &str, c: &str, enabled, all_users| Startup { name: n.into(), command: c.into(), enabled, all_users, approved: String::new() };
    vec![
        s("Discord", r"C:\Users\user\AppData\Local\Discord\Update.exe --processStart Discord.exe", true, false),
        s("Steam", r"C:\Program Files (x86)\Steam\steam.exe -silent", true, false),
        s("OneDrive", r"C:\Program Files\Microsoft OneDrive\OneDrive.exe /background", false, false),
        s("RtkAudUService", r"C:\Windows\System32\RtkAudUService64.exe -background", true, true),
    ]
}
pub fn set_startup(_: &Startup, _: bool) -> Res<()> {
    Err(DEMO.into())
}

pub fn services() -> Res<Vec<Service>> {
    let s = |n: &str, t: &str, running, start, microsoft| Service { name: n.into(), title: t.into(), running, start, microsoft };
    Ok(vec![
        s("SteamService", "Steam Client Service", false, Start::Manual, false),
        s("AdobeUpdateService", "Adobe Update Service", true, Start::Auto, false),
        s("NVDisplay", "NVIDIA Display Container LS", true, Start::Auto, false),
        s("SysMain", "SysMain", true, Start::Auto, true),
        s("Spooler", "Диспетчер печати", true, Start::Auto, true),
        s("RpcSs", "Удалённый вызов процедур (RPC)", true, Start::Auto, true),
    ])
}
pub fn run_service(_: &str, _: bool) -> Res<()> {
    Err(DEMO.into())
}
pub fn set_service_start(_: &str, _: Start) -> Res<()> {
    Err(DEMO.into())
}

pub fn programs() -> Vec<Program> {
    let p = |n: &str, pb: &str, v: &str, gb: f64| Program {
        name: n.into(),
        publisher: pb.into(),
        version: v.into(),
        bytes: (gb * 1e9) as u64,
        uninstall: "x".into(),
    };
    vec![
        p("Blender", "Blender Foundation", "5.0.1", 1.4),
        p("Steam", "Valve Corporation", "2.10.91", 0.9),
        p("OBS Studio", "OBS Project", "32.0", 0.6),
        p("7-Zip 25.01 (x64)", "Igor Pavlov", "25.01", 0.006),
    ]
}
pub fn uninstall(_: &Program) -> Res<()> {
    Err(DEMO.into())
}

pub fn set_priority(_: u32, _: Priority) -> Res<()> {
    Err(DEMO.into())
}

pub fn kill(_: u32) -> Res<()> {
    Err(DEMO.into())
}

pub fn flush_dns() -> Res<()> {
    Err(DEMO.into())
}

static TWEAKED: Mutex<RefCell<Vec<usize>>> = Mutex::new(RefCell::new(vec![]));
pub fn tweak_state(i: usize) -> bool {
    TWEAKS[i].default ^ TWEAKED.lock().unwrap().borrow().contains(&i)
}
pub fn set_tweak(i: usize, on: bool) -> Res<()> {
    let g = TWEAKED.lock().unwrap();
    let mut v = g.borrow_mut();
    v.retain(|x| *x != i);
    if on != TWEAKS[i].default {
        v.push(i);
    }
    Ok(())
}

pub fn refresh_rates() -> (u32, Vec<u32>) {
    (144, vec![60, 120, 144, 165])
}
pub fn set_refresh_rate(_: u32, _: bool) -> Res<()> {
    Ok(())
}

pub fn checkup() -> Res<checkup::Facts> {
    Ok(checkup::sample())
}
pub fn front_app() -> crate::game::Front {
    Option::None
}
pub fn alive(_: u32) -> bool {
    false
}

pub fn recycle_bin_bytes() -> u64 {
    1_840_000_000
}
pub fn empty_recycle_bin() -> Res<()> {
    Err(DEMO.into())
}

static AUTOSTART: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);
pub fn autostart() -> autostart::Status {
    if !AUTOSTART.load(std::sync::atomic::Ordering::Relaxed) {
        return Default::default();
    }
    let exe = std::path::Path::new(r"C:\Tyaga\tyaga.exe");
    let task = autostart::Task::read(&autostart::xml(exe, "S-1-5-21"), true, 0);
    let last = autostart::Record { at: "2026-12-29 09:14:05".into(), secs: Some(8), ..Default::default() };
    autostart::status(Some(&task), exe, Option::None, Some(&last))
}
pub fn set_autostart(on: bool) -> Res<()> {
    AUTOSTART.store(on, std::sync::atomic::Ordering::Relaxed);
    Ok(())
}
pub fn install_driver() -> Res<()> {
    Err(DEMO.into())
}
pub fn open(_: &str) {}
pub fn tool(_: &str) {}

pub fn minute_of_day() -> u16 {
    let s = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    (s / 60 % 1440) as u16
}
pub fn stamp() -> String {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs().to_string()
}
pub fn fetch(_: &str) -> Res<Vec<u8>> {
    Err(DEMO.into())
}
pub fn download(_: &str, _: &std::path::Path) -> Res<()> {
    Err(DEMO.into())
}
pub fn unzip(_: &std::path::Path, _: &std::path::Path) -> Res<()> {
    Err(DEMO.into())
}
