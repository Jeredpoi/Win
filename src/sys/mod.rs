//! Всё системное, кроме железа. `win` работает с Windows, `stub` даёт примеры для --demo на других ОС.
pub mod clean;
pub mod energy;
#[cfg(not(windows))]
mod stub;
#[cfg(windows)]
mod win;
#[cfg(not(windows))]
pub use stub::*;
#[cfg(windows)]
pub use win::*;

use std::sync::mpsc::{Receiver, channel};

pub type Res<T> = Result<T, String>;

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub guid: String,
    pub name: String,
    pub active: bool,
}

#[derive(Clone, Debug)]
pub struct Startup {
    pub name: String,
    pub command: String,
    pub enabled: bool,
    pub all_users: bool,
    /// Где лежит отметка «включено», внутреннее.
    pub approved: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Start {
    Auto,
    Manual,
    Disabled,
}

impl Start {
    pub fn name(self) -> &'static str {
        match self {
            Start::Auto => "Автоматически",
            Start::Manual => "Вручную",
            Start::Disabled => "Отключена",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Service {
    pub name: String,
    pub title: String,
    pub running: bool,
    pub start: Start,
    pub microsoft: bool,
}

/// Без этих служб Windows не загрузится, пропадёт вход или защита. Менять их не даём.
pub fn service_is_vital(name: &str) -> bool {
    const VITAL: [&str; 26] = [
        "rpcss", "dcomlaunch", "rpceptmapper", "samss", "plugplay", "power", "profsvc", "eventlog", "schedule", "lsm", "winmgmt",
        "cryptsvc", "bfe", "mpssvc", "windefend", "wscsvc", "nsi", "dhcp", "dnscache", "gpsvc", "usermanager", "coremessagingregistrar",
        "brokerinfrastructure", "systemeventsbroker", "staterepository", "trustedinstaller",
    ];
    VITAL.contains(&name.to_lowercase().as_str())
}

/// Завершение этих процессов роняет систему в синий экран.
pub fn process_is_vital(name: &str) -> bool {
    const VITAL: [&str; 11] = [
        "system", "registry", "smss.exe", "csrss.exe", "wininit.exe", "winlogon.exe", "services.exe", "lsass.exe", "svchost.exe",
        "memory compression", "dwm.exe",
    ];
    VITAL.contains(&name.to_lowercase().as_str())
}

#[derive(Clone, Debug)]
pub struct Program {
    pub name: String,
    pub publisher: String,
    pub version: String,
    pub bytes: u64,
    pub uninstall: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Priority {
    Low,
    Normal,
    High,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerAction {
    Lock,
    Sleep,
    Restart,
    Shutdown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dns {
    Auto,
    Cloudflare,
    Google,
    Quad9,
    Yandex,
}

impl Dns {
    pub const ALL: [Dns; 5] = [Dns::Auto, Dns::Cloudflare, Dns::Google, Dns::Quad9, Dns::Yandex];
    pub fn name(self) -> &'static str {
        match self {
            Dns::Auto => "От провайдера",
            Dns::Cloudflare => "Cloudflare",
            Dns::Google => "Google",
            Dns::Quad9 => "Quad9",
            Dns::Yandex => "Яндекс",
        }
    }
    pub fn servers(self) -> &'static str {
        match self {
            Dns::Auto => "",
            Dns::Cloudflare => "1.1.1.1,1.0.0.1",
            Dns::Google => "8.8.8.8,8.8.4.4",
            Dns::Quad9 => "9.9.9.9,149.112.112.112",
            Dns::Yandex => "77.88.8.8,77.88.8.1",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Root {
    User,
    Machine,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Val {
    Num(u32),
    Text(&'static str),
    /// Значения нет.
    None,
}

pub struct Write {
    pub root: Root,
    pub path: &'static str,
    pub value: &'static str,
    pub on: Val,
    pub off: Val,
}

pub struct Tweak {
    pub group: &'static str,
    pub name: &'static str,
    pub hint: &'static str,
    /// Состояние, если в реестре ничего не записано.
    pub default: bool,
    pub writes: &'static [Write],
}

const fn w(root: Root, path: &'static str, value: &'static str, on: Val, off: Val) -> Write {
    Write { root, path, value, on, off }
}
use Root::*;
use Val::*;
const ADV: &str = r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced";
const CDM: &str = r"Software\Microsoft\Windows\CurrentVersion\ContentDeliveryManager";
const PERS: &str = r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize";

/// Каждый твик обратим: в таблице записаны оба состояния.
pub static TWEAKS: &[Tweak] = &[
    Tweak { group: "Игры", name: "Игровой режим", hint: "Windows отдаёт игре больше ресурсов и не ставит обновления", default: true,
        writes: &[w(User, r"Software\Microsoft\GameBar", "AutoGameModeEnabled", Num(1), Num(0))] },
    Tweak { group: "Игры", name: "Фоновая запись Xbox Game Bar", hint: "Запись клипов. Выключите, если не пользуетесь: она ест часть GPU", default: true,
        writes: &[
            w(User, r"System\GameConfigStore", "GameDVR_Enabled", Num(1), Num(0)),
            w(User, r"Software\Microsoft\Windows\CurrentVersion\GameDVR", "AppCaptureEnabled", Num(1), Num(0)),
        ] },
    Tweak { group: "Игры", name: "Планировщик GPU с аппаратным ускорением", hint: "Нужен для генерации кадров DLSS. После перезагрузки", default: false,
        writes: &[w(Machine, r"SYSTEM\CurrentControlSet\Control\GraphicsDrivers", "HwSchMode", Num(2), Num(1))] },
    Tweak { group: "Игры", name: "Ускорение мыши", hint: "Выключите, чтобы движение прицела зависело только от пути мыши. После повторного входа", default: true,
        writes: &[
            w(User, r"Control Panel\Mouse", "MouseSpeed", Text("1"), Text("0")),
            w(User, r"Control Panel\Mouse", "MouseThreshold1", Text("6"), Text("0")),
            w(User, r"Control Panel\Mouse", "MouseThreshold2", Text("10"), Text("0")),
        ] },
    Tweak { group: "Проводник и вид", name: "Расширения файлов", hint: "Показывать .exe, .txt и остальные", default: false,
        writes: &[w(User, ADV, "HideFileExt", Num(0), Num(1))] },
    Tweak { group: "Проводник и вид", name: "Скрытые файлы", hint: "Показывать скрытые файлы и папки", default: false,
        writes: &[w(User, ADV, "Hidden", Num(1), Num(2))] },
    Tweak { group: "Проводник и вид", name: "Прозрачность окон", hint: "Размытие в меню и на панели задач", default: true,
        writes: &[w(User, PERS, "EnableTransparency", Num(1), Num(0))] },
    Tweak { group: "Проводник и вид", name: "Тёмная тема Windows", hint: "Для системы и приложений сразу", default: false,
        writes: &[
            w(User, PERS, "AppsUseLightTheme", Num(0), Num(1)),
            w(User, PERS, "SystemUsesLightTheme", Num(0), Num(1)),
        ] },
    Tweak { group: "Приватность", name: "Интернет-поиск в меню «Пуск»", hint: "Подсказки Bing вперемешку с вашими файлами. После повторного входа", default: true,
        writes: &[w(User, r"Software\Policies\Microsoft\Windows\Explorer", "DisableSearchBoxSuggestions", None, Num(1))] },
    Tweak { group: "Приватность", name: "Реклама и советы Windows", hint: "Предложения приложений в «Пуске» и настройках", default: true,
        writes: &[
            w(User, CDM, "SystemPaneSuggestionsEnabled", Num(1), Num(0)),
            w(User, CDM, "SubscribedContent-338388Enabled", Num(1), Num(0)),
            w(User, CDM, "SubscribedContent-338389Enabled", Num(1), Num(0)),
            w(User, CDM, "SilentInstalledAppsEnabled", Num(1), Num(0)),
        ] },
    Tweak { group: "Приватность", name: "Рекламный идентификатор", hint: "По нему приложения подбирают рекламу", default: true,
        writes: &[w(User, r"Software\Microsoft\Windows\CurrentVersion\AdvertisingInfo", "Enabled", Num(1), Num(0))] },
    Tweak { group: "Приватность", name: "Расширенная телеметрия", hint: "Выключено: Microsoft получает только обязательные данные", default: true,
        writes: &[w(Machine, r"SOFTWARE\Policies\Microsoft\Windows\DataCollection", "AllowTelemetry", None, Num(1))] },
    Tweak { group: "Загрузка", name: "Быстрый запуск", hint: "Выключите, если после выключения ПК ведёт себя странно или не видит диск из Linux", default: true,
        writes: &[w(Machine, r"SYSTEM\CurrentControlSet\Control\Session Manager\Power", "HiberbootEnabled", Num(1), Num(0))] },
];

/// Долгая работа в отдельном потоке. Интерфейс спрашивает результат каждый кадр.
pub struct Job<T> {
    rx: Option<Receiver<T>>,
    pub value: Option<T>,
}

impl<T> Default for Job<T> {
    fn default() -> Self {
        Self { rx: Option::None, value: Option::None }
    }
}

impl<T: Send + 'static> Job<T> {
    pub fn start(&mut self, ctx: &eframe::egui::Context, f: impl FnOnce() -> T + Send + 'static) {
        let (tx, rx) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(f());
            ctx.request_repaint();
        });
        self.rx = Some(rx);
    }
    /// `true` ровно один раз, когда пришёл новый результат.
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.rx else { return false };
        match rx.try_recv() {
            Ok(v) => {
                self.value = Some(v);
                self.rx = Option::None;
                true
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.rx = Option::None;
                false
            }
            Err(_) => false,
        }
    }
    pub fn busy(&self) -> bool {
        self.rx.is_some()
    }
    pub fn untouched(&self) -> bool {
        self.rx.is_none() && self.value.is_none()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tweaks_are_reversible() {
        for t in TWEAKS {
            assert!(!t.writes.is_empty());
            for w in t.writes {
                assert_ne!(w.on, w.off, "{}", t.name);
            }
        }
    }
}
