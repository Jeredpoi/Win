//! Значок в трее и окно. Спрятанное окно eframe не перерисовывает, поэтому прячем и показываем сами.
use crate::config::Config;
use crate::engine::{Engine, Live};
use std::cell::RefCell;
use std::ptr::null_mut;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};
use std::time::Duration;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use windows_sys::Win32::Foundation::{CloseHandle, HWND, RECT, WAIT_OBJECT_0};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute};
use windows_sys::Win32::System::Threading::WaitForSingleObject;
use windows_sys::Win32::UI::Shell::{DefSubclassProc, NIF_INFO, NIIF_WARNING, NIM_MODIFY, NOTIFYICONDATAW, SetWindowSubclass, Shell_NotifyIconW};
use windows_sys::Win32::UI::WindowsAndMessaging::*;

static HWND_: AtomicIsize = AtomicIsize::new(0);
/// Окно целиком закрыто другим.
static COVERED: AtomicBool = AtomicBool::new(false);
/// Событие, которым вторая копия просит показать окно.
pub static SHOW: AtomicIsize = AtomicIsize::new(0);
/// Запустились в трей: eframe после первого кадра показывает окно всегда, и мы ему не даём.
pub static HIDDEN: AtomicBool = AtomicBool::new(false);
/// Выходим: новой копии уже нечего просить у старой, пусть дождётся конца и работает сама.
static LEAVING: AtomicBool = AtomicBool::new(false);
/// Путь к программе. Запоминаем при запуске: после замены файлов Windows назовёт уже переименованный.
pub fn exe() -> Option<&'static std::path::PathBuf> {
    static EXE: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
    EXE.get_or_init(|| std::env::current_exe().ok()).as_ref()
}
static ENGINE: OnceLock<Engine> = OnceLock::new();

struct State {
    icon: TrayIcon,
    items: Items,
    tip: String,
    ticks: u32,
    alerts: crate::alerts::Alerts,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

pub fn hide_window() {
    unsafe { ShowWindow(HWND_.load(Relaxed) as _, SW_HIDE) };
}
pub fn hidden() -> bool {
    unsafe { IsWindowVisible(HWND_.load(Relaxed) as _) == 0 }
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

fn show_window() {
    HIDDEN.store(false, Relaxed);
    COVERED.store(false, Relaxed);
    unsafe {
        let h = HWND_.load(Relaxed) as _;
        ShowWindow(h, if IsIconic(h) != 0 { SW_RESTORE } else { SW_SHOW });
        SetForegroundWindow(h);
    }
}

pub fn leave() {
    LEAVING.store(true, Relaxed);
}

/// Вернуть всё, что меняли, и выйти.
fn quit() -> ! {
    finish(|| {})
}

/// Закончить всё и напоследок сделать `last`.
fn finish(last: impl FnOnce()) -> ! {
    leave();
    if let Some(e) = ENGINE.get() {
        e.stop();
    }
    // Убираем значок сами, иначе он висит, пока по нему не проведут мышью.
    STATE.with(|s| {
        if let Ok(mut s) = s.try_borrow_mut() {
            if let Some(s) = s.as_ref() {
                let _ = s.icon.set_visible(false);
            }
            std::mem::forget(s.take());
        }
    });
    last();
    std::process::exit(0);
}

unsafe extern "system" fn window_proc(h: HWND, msg: u32, w: usize, l: isize, _: usize, _: usize) -> isize {
    unsafe {
        match msg {
            WM_WINDOWPOSCHANGING if HIDDEN.load(Relaxed) => {
                let p = &mut *(l as *mut WINDOWPOS);
                if p.flags & SWP_SHOWWINDOW != 0 {
                    p.flags = p.flags & !SWP_SHOWWINDOW | SWP_NOACTIVATE | SWP_NOZORDER;
                }
            }
            // Второй путь, которым окно становится видимым: стиль целиком.
            WM_STYLECHANGING if HIDDEN.load(Relaxed) && w as i32 == GWL_STYLE => (*(l as *mut STYLESTRUCT)).styleNew &= !WS_VISIBLE,
            // Windows выключается или человек выходит. Без этого нас просто убьют, не дав вернуть вентиляторы и питание.
            WM_ENDSESSION if w != 0 => {
                crate::sys::energy::ending();
                quit()
            }
            _ => {}
        }
        DefSubclassProc(h, msg, w, l)
    }
}

type Items = Vec<(String, String, CheckMenuItem)>;

fn menu(cfg: &Config) -> (Menu, Items) {
    let m = Menu::new();
    let _ = m.append(&MenuItem::with_id("open", "Открыть", true, None));
    let _ = m.append(&PredefinedMenuItem::separator());
    let mut items = vec![];
    for p in &cfg.presets {
        let i = CheckMenuItem::with_id(format!("preset:{}", p.id), p.name.replace('&', "&&"), true, p.id == cfg.active, None);
        let _ = m.append(&i);
        items.push((p.id.clone(), p.name.clone(), i));
    }
    let _ = m.append(&PredefinedMenuItem::separator());
    let _ = m.append(&MenuItem::with_id("exit", "Выйти и вернуть вентиляторы BIOS", true, None));
    (m, items)
}

fn tip(cfg: &Config, live: &Live) -> String {
    let name = cfg.preset(&live.preset).map_or("", |p| &p.name);
    let mut s = format!("Тяга: {}", name.chars().take(40).collect::<String>());
    if let crate::hw::Link::Failed(_) = live.link {
        return s + "\nДатчики не отвечают";
    }
    for (name, t) in [("Процессор", live.inputs.cpu), ("Видеокарта", live.inputs.gpu)] {
        if let Some(t) = t {
            s += &format!("\n{name} {t:.0}°");
        }
    }
    s
}

/// Уведомление Windows от имени значка.
fn balloon(h: HWND, title: &str, text: &str) {
    fn put(to: &mut [u16], s: &str) {
        let room = to.len() - 1;
        for (a, b) in to[..room].iter_mut().zip(s.encode_utf16()) {
            *a = b;
        }
    }
    let mut d: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    d.cbSize = size_of::<NOTIFYICONDATAW>() as u32;
    d.hWnd = h;
    // Значок у нас один, а tray-icon нумерует их с единицы.
    d.uID = 1;
    d.uFlags = NIF_INFO;
    d.dwInfoFlags = NIIF_WARNING;
    put(&mut d.szInfoTitle, title);
    put(&mut d.szInfo, text);
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &d) };
}

/// Пример уведомления по кнопке в настройках.
pub fn sample() {
    STATE.with(|s| {
        if let Some(s) = s.try_borrow().ok().as_ref().and_then(|s| s.as_ref()) {
            balloon(s.icon.window_handle() as _, "Так выглядит предупреждение", "Если видите его, уведомления «Тяги» работают");
        }
    });
}

/// Приводит меню, подсказку и сам значок к настоящему положению дел.
fn refresh() {
    let Some(e) = ENGINE.get() else { return };
    STATE.with(|s| {
        let Ok(mut s) = s.try_borrow_mut() else { return };
        let Some(s) = s.as_mut() else { return };
        let (cfg, tip, alert) = {
            let g = e.lock();
            (g.cfg.clone(), tip(&g.cfg, &g.live), s.alerts.step(&g.cfg, &g.live, std::time::Instant::now()))
        };
        // В открытом окне всё и так видно.
        if let Some((title, text)) = alert.filter(|_| !visible() || unsafe { GetForegroundWindow() } != HWND_.load(Relaxed) as HWND) {
            balloon(s.icon.window_handle() as _, title, &text);
        }
        if !s.items.iter().map(|i| (&i.0, &i.1)).eq(cfg.presets.iter().map(|p| (&p.id, &p.name))) {
            let (m, items) = menu(&cfg);
            s.icon.set_menu(Some(Box::new(m)));
            s.items = items;
        }
        for (id, _, i) in &s.items {
            if i.is_checked() != (*id == cfg.active) {
                i.set_checked(*id == cfg.active);
            }
        }
        s.ticks += 1;
        if s.tip == tip && s.ticks > 20 && s.ticks % 10 != 0 {
            return;
        }
        // Сразу после входа Проводник бывает занят и теряет значок. Подсказку такому значку не поменять: ставим его заново.
        if s.icon.set_tooltip(Some(&tip)).is_ok() {
            s.tip = tip;
        } else {
            unsafe {
                let restart = RegisterWindowMessageW(windows_sys::w!("TaskbarCreated"));
                SendMessageW(s.icon.window_handle(), restart, 0, 0);
            }
        }
    });
}

unsafe extern "system" fn tick(_: HWND, _: u32, _: usize, _: u32) {
    if HIDDEN.load(Relaxed) && unsafe { IsWindowVisible(HWND_.load(Relaxed) as _) != 0 } {
        hide_window();
    }
    refresh();
    if crate::update::time_to_go() {
        let tray = hidden();
        finish(|| {
            // Вентиляторы уже у BIOS, помощник датчиков закрыт: самое время менять файлы.
            crate::update::install();
            // Поток, который ждёт просьбы показать окно, сам закрывает своё событие.
            std::thread::sleep(Duration::from_millis(700));
            SHOW.store(0, Relaxed);
            crate::restart(tray);
        });
    }
}

pub struct Tray;

impl Tray {
    pub fn new(cc: &eframe::CreationContext<'_>, engine: Engine, cfg: &Config) -> Option<Self> {
        use raw_window_handle::{HasWindowHandle, RawWindowHandle};
        let _ = ENGINE.set(engine.clone());
        if let Ok(h) = cc.window_handle()
            && let RawWindowHandle::Win32(w) = h.as_raw()
        {
            HWND_.store(w.hwnd.get(), Relaxed);
            unsafe { SetWindowSubclass(w.hwnd.get() as _, Some(window_proc), 1, 0) };
        }
        let ctx = cc.egui_ctx.clone();
        let _ = std::thread::Builder::new().name("watch".into()).spawn(move || watch(ctx));
        let ctx = cc.egui_ctx.clone();
        std::thread::spawn(move || {
            let e = SHOW.load(Relaxed);
            while e != 0 && !LEAVING.load(Relaxed) {
                if unsafe { WaitForSingleObject(e as _, 300) } == WAIT_OBJECT_0 {
                    show_window();
                    ctx.request_repaint();
                }
            }
            unsafe { CloseHandle(e as _) };
        });

        let (rgba, size) = crate::icon();
        let (m, items) = menu(cfg);
        let icon = Icon::from_rgba(rgba, size, size).ok().and_then(|i| {
            TrayIconBuilder::new().with_menu(Box::new(m)).with_menu_on_left_click(false).with_tooltip("Тяга").with_icon(i).build().ok()
        });
        let Some(icon) = icon else {
            // Без значка спрятанное окно было бы не достать.
            HIDDEN.store(false, Relaxed);
            return None;
        };
        STATE.with(|s| *s.borrow_mut() = Some(State { icon, items, tip: String::new(), ticks: 0, alerts: Default::default() }));
        unsafe { SetTimer(null_mut(), 0, 3000, Some(tick)) };

        let ctx = cc.egui_ctx.clone();
        TrayIconEvent::set_event_handler(Some(move |e| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                show_window();
                ctx.request_repaint();
            }
        }));
        let ctx = cc.egui_ctx.clone();
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| match e.id().as_ref() {
            "open" => {
                show_window();
                ctx.request_repaint();
            }
            "exit" => quit(),
            id => {
                if let Some(p) = id.strip_prefix("preset:") {
                    let mut g = engine.lock();
                    if g.cfg.preset(p).is_some() {
                        g.cfg.active = p.to_string();
                    }
                    drop(g);
                    refresh();
                    ctx.request_repaint();
                }
            }
        })));
        Some(Self)
    }

    pub fn sync(&mut self) {
        refresh();
    }
}
