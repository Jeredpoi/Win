//! Значок в трее и окно. Спрятанное окно eframe не перерисовывает, поэтому прячем и показываем сами.
use crate::config::Config;
use crate::engine::Engine;
use std::cell::RefCell;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use std::time::Duration;
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows_sys::Win32::Foundation::{HWND, RECT};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

static HWND_: AtomicIsize = AtomicIsize::new(0);
/// Окно целиком закрыто другим.
static COVERED: AtomicBool = AtomicBool::new(false);

thread_local! {
    static ICON: RefCell<Option<TrayIcon>> = const { RefCell::new(None) };
}

pub fn hide_window() {
    unsafe { ShowWindow(HWND_.load(Relaxed) as _, SW_HIDE) };
}
/// Спрятанное и целиком закрытое окно не рисуем: незачем греть процессор.
pub fn visible() -> bool {
    !COVERED.load(Relaxed) && unsafe { IsWindowVisible(HWND_.load(Relaxed) as _) != 0 }
}

/// Лежит ли поверх окна другое, которое закрывает его целиком. winit на Windows об этом не сообщает.
fn covered(me: HWND) -> bool {
    let frame = |h: HWND| unsafe {
        let mut r = RECT::default();
        // Без невидимых полей, за которые окно тянут мышью.
        let ok = DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS as u32, &mut r as *mut RECT as _, size_of::<RECT>() as u32) == 0;
        (ok || GetWindowRect(h, &mut r) != 0).then_some(r)
    };
    let cloaked = |h: HWND| unsafe {
        let mut c = 0u32;
        DwmGetWindowAttribute(h, DWMWA_CLOAKED as u32, &mut c as *mut u32 as _, 4) == 0 && c != 0
    };
    // Окно на другом рабочем столе.
    if cloaked(me) {
        return true;
    }
    let Some(m) = frame(me) else { return false };
    let mut h = me;
    for _ in 0..500 {
        h = unsafe { GetWindow(h, GW_HWNDPREV) };
        if h.is_null() {
            return false;
        }
        let solid = unsafe { IsWindowVisible(h) != 0 && IsIconic(h) == 0 && GetWindowLongW(h, GWL_EXSTYLE) as u32 & (WS_EX_LAYERED | WS_EX_TRANSPARENT) == 0 };
        if solid
            && let Some(r) = frame(h)
            && r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom
            && !cloaked(h)
        {
            return true;
        }
    }
    false
}

/// Следит, не закрыто ли окно, и будит его, как только оно открылось.
fn watch(ctx: eframe::egui::Context) {
    loop {
        let h = HWND_.load(Relaxed) as HWND;
        let up = unsafe { IsWindowVisible(h) != 0 && IsIconic(h) == 0 };
        let hid = up && unsafe { GetForegroundWindow() } != h && covered(h);
        if COVERED.swap(hid, Relaxed) && !hid {
            ctx.request_repaint();
        }
        std::thread::sleep(Duration::from_millis(if up { 250 } else { 1000 }));
    }
}

pub fn show_window(h: isize) {
    COVERED.store(false, Relaxed);
    unsafe {
        let h = h as _;
        ShowWindow(h, if IsIconic(h) != 0 { SW_RESTORE } else { SW_SHOW });
        SetForegroundWindow(h);
    }
}

pub struct Tray {
    names: Vec<(String, String)>,
}

fn menu(cfg: &Config) -> Menu {
    let m = Menu::new();
    let _ = m.append(&MenuItem::with_id("open", "Открыть", true, None));
    let _ = m.append(&PredefinedMenuItem::separator());
    for p in &cfg.presets {
        let _ = m.append(&MenuItem::with_id(format!("preset:{}", p.id), p.name.replace('&', "&&"), true, None));
    }
    let _ = m.append(&PredefinedMenuItem::separator());
    let _ = m.append(&MenuItem::with_id("exit", "Выйти и вернуть вентиляторы BIOS", true, None));
    m
}

fn names(cfg: &Config) -> Vec<(String, String)> {
    cfg.presets.iter().map(|p| (p.id.clone(), p.name.clone())).collect()
}

impl Tray {
    pub fn new(cc: &eframe::CreationContext<'_>, engine: Engine, cfg: &Config) -> Option<Self> {
        use eframe::egui::ViewportCommand;
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        if let Ok(h) = cc.window_handle()
            && let RawWindowHandle::Win32(w) = h.as_raw()
        {
            HWND_.store(w.hwnd.get(), Relaxed);
        }
        let ctx = cc.egui_ctx.clone();
        let _ = std::thread::Builder::new().name("watch".into()).spawn(move || watch(ctx));
        let (rgba, size) = crate::icon();
        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu(cfg)))
            .with_menu_on_left_click(false)
            .with_tooltip("Тяга")
            .with_icon(Icon::from_rgba(rgba, size, size).ok()?)
            .build()
            .ok()?;
        ICON.with(|i| *i.borrow_mut() = Some(icon));

        let ctx = cc.egui_ctx.clone();
        TrayIconEvent::set_event_handler(Some(move |e| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                show_window(HWND_.load(Relaxed));
                ctx.request_repaint();
            }
        }));
        let ctx = cc.egui_ctx.clone();
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| match e.id().as_ref() {
            "open" => {
                show_window(HWND_.load(Relaxed));
                ctx.request_repaint();
                ctx.send_viewport_cmd(ViewportCommand::Focus);
            }
            "exit" => {
                engine.stop();
                // Убираем значок сами, иначе он висит, пока по нему не проведут мышью.
                ICON.with(|i| {
                    if let Ok(mut i) = i.try_borrow_mut() {
                        if let Some(t) = i.as_ref() {
                            let _ = t.set_visible(false);
                        }
                        std::mem::forget(i.take());
                    }
                });
                std::process::exit(0);
            }
            id => {
                if let Some(p) = id.strip_prefix("preset:") {
                    let mut g = engine.lock();
                    if g.cfg.preset(p).is_some() {
                        g.cfg.active = p.to_string();
                    }
                    drop(g);
                    ctx.request_repaint();
                }
            }
        })));
        Some(Self { names: names(cfg) })
    }

    pub fn sync(&mut self, cfg: &Config) {
        if self.names != names(cfg) {
            self.names = names(cfg);
            ICON.with(|i| {
                if let Some(t) = i.borrow().as_ref() {
                    t.set_menu(Some(Box::new(menu(cfg))));
                }
            });
        }
    }
}
