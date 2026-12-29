//! Запуск вместе с Windows через Планировщик: обычный автозапуск не умеет права администратора без вопроса UAC.
#[cfg(windows)]
use super::Res;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Меняется вместе с описанием задачи: по нему старые задачи узнают себя и переписываются.
const MARK: &str = "Тяга: управление вентиляторами сразу после входа, версия 2";

/// Что записано в Планировщике на самом деле.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Task {
    pub enabled: bool,
    pub command: String,
    pub mark: String,
    /// Итог последнего запуска глазами Планировщика.
    pub result: u32,
}

impl Task {
    pub fn read(xml: &str, enabled: bool, result: u32) -> Self {
        let mark = tag(xml, "Description").unwrap_or_default();
        Self { enabled, command: tag(xml, "Command").unwrap_or_default().trim_matches('"').into(), mark, result }
    }
    fn leads_to(&self, exe: &Path) -> bool {
        self.command.to_lowercase() == exe.to_string_lossy().to_lowercase()
    }
    /// Папку перенесли или задачу создала старая версия. Выключенную руками не трогаем.
    pub fn outdated(&self, exe: &Path) -> bool {
        self.enabled && (!self.leads_to(exe) || self.mark != MARK)
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}
fn tag(xml: &str, name: &str) -> Option<String> {
    let from = xml.find(&format!("<{name}>"))? + name.len() + 2;
    let to = from + xml[from..].find(&format!("</{name}>"))?;
    Some(xml[from..to].trim().replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&"))
}

/// Всё, что Планировщик по умолчанию решает не в нашу пользу, задано явно: запуск только от розетки,
/// остановка через 72 часа, пониженный приоритет 7.
pub fn xml(exe: &Path, sid: &str) -> String {
    let dir = escape(&exe.parent().unwrap_or(Path::new("")).to_string_lossy());
    let (exe, sid) = (escape(&exe.to_string_lossy()), escape(sid));
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>{MARK}</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>{sid}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="A"><UserId>{sid}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>HighestAvailable</RunLevel></Principal></Principals>
  <Settings>
    <Enabled>true</Enabled>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <IdleSettings><StopOnIdleEnd>false</StopOnIdleEnd><RestartOnIdle>false</RestartOnIdle></IdleSettings>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>4</Priority>
    <RestartOnFailure><Interval>PT1M</Interval><Count>3</Count></RestartOnFailure>
  </Settings>
  <Actions Context="A"><Exec><Command>{exe}</Command><Arguments>--tray</Arguments><WorkingDirectory>{dir}</WorkingDirectory></Exec></Actions>
</Task>"#
    )
}

/// Откуда запущена программа, если это место ненадёжное.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    Archive,
    Downloads,
    Removable,
    Network,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Drive {
    Fixed,
    Removable,
    Network,
}

pub fn place(exe: &str, temp: &[PathBuf], downloads: Option<&Path>, drive: Drive) -> Option<Place> {
    let low = |p: &Path| format!("{}\\", p.to_string_lossy().to_lowercase().trim_end_matches('\\'));
    let exe = exe.to_lowercase();
    // Проводник, 7-Zip и WinRAR открывают файл из архива во временной папке.
    if temp.iter().any(|t| exe.starts_with(&low(t))) || exe.contains(".zip\\") || exe.contains(".rar\\") || exe.contains(".7z\\") {
        Some(Place::Archive)
    } else if drive == Drive::Network || exe.starts_with(r"\\") && !exe.starts_with(r"\\?\") {
        Some(Place::Network)
    } else if drive == Drive::Removable {
        Some(Place::Removable)
    } else if downloads.is_some_and(|d| exe.starts_with(&low(d))) {
        Some(Place::Downloads)
    } else {
        None
    }
}

impl Place {
    /// Отсюда автозапуск точно не сработает.
    pub fn forbids(self) -> bool {
        matches!(self, Place::Archive | Place::Network)
    }
    pub fn text(self) -> &'static str {
        match self {
            Place::Archive => "Программа открыта прямо из архива. Распакуйте его в постоянную папку, например C:\\Tyaga, и запустите оттуда",
            Place::Network => "Программа лежит на сетевом диске, а при входе в Windows он ещё не подключён. Перенесите папку на диск этого ПК",
            Place::Removable => "Программа лежит на съёмном диске. Без него автозапуск не сработает",
            Place::Downloads => "Программа лежит в «Загрузках». Если их почистить, автозапуск пропадёт. Лучше перенести папку и один раз запустить программу с нового места",
        }
    }
}

/// Как прошёл последний запуск вместе с Windows. Пишет сама программа.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub at: String,
    /// Через сколько секунд ответили датчики.
    pub secs: Option<u32>,
    #[serde(default)]
    pub error: Option<String>,
}

impl Record {
    fn file() -> PathBuf {
        crate::config::Config::dir().join("autostart.json")
    }
    pub fn load() -> Option<Self> {
        serde_json::from_slice(&std::fs::read(Self::file()).ok()?).ok()
    }
    pub fn save(&self) {
        let _ = std::fs::create_dir_all(crate::config::Config::dir());
        let _ = std::fs::write(Self::file(), serde_json::to_vec_pretty(self).unwrap_or_default());
    }
}

/// «2026-12-29 09:14:05» превращается в «29 декабря в 09:14».
fn when(stamp: &str) -> String {
    const M: [&str; 12] =
        ["января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря"];
    let part = |r: std::ops::Range<usize>| stamp.get(r).and_then(|s| s.parse::<usize>().ok());
    match (part(5..7).and_then(|m| M.get(m.wrapping_sub(1))), part(8..10), stamp.get(11..16)) {
        (Some(m), Some(d), Some(t)) => format!("{d} {m} в {t}"),
        _ => stamp.into(),
    }
}

/// Состояние для настроек.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub on: bool,
    pub note: String,
    pub bad: bool,
}

pub fn status(task: Option<&Task>, exe: &Path, place: Option<Place>, last: Option<&Record>) -> Status {
    let s = |on, bad, note: String| Status { on, bad, note };
    let warn = place.map(|p| format!("{}.", p.text()));
    let Some(t) = task else { return s(false, place.is_some(), warn.unwrap_or_default()) };
    if !t.enabled {
        return s(false, true, "Задачу выключили в Планировщике Windows. Включите здесь, и она снова заработает.".into());
    }
    if !t.leads_to(exe) {
        return s(false, true, format!("Автозапуск ведёт в другую папку: {}. Включите здесь, чтобы исправить.", t.command));
    }
    if let Some(w) = warn {
        return s(true, true, w);
    }
    // 0x8007…: Windows не смогла даже запустить файл. Остальные коды оставляет обычное закрытие и выключение ПК.
    if t.result >> 16 == 0x8007 {
        return s(true, true, format!("В последний раз Windows не смогла запустить программу, код {:#x}. Выключите и включите автозапуск.", t.result));
    }
    match last {
        None => s(true, false, "Включён и ведёт в эту папку. Сработает при следующем входе в Windows.".into()),
        Some(Record { at, secs: Some(n), .. }) => {
            s(true, false, format!("Исправен. Последний раз сработал {}, датчики ответили через {n} сек.", when(at)))
        }
        Some(Record { at, error: Some(e), .. }) => s(true, true, format!("Последний раз сработал {}, но датчики не ответили. {e}", when(at))),
        Some(Record { at, .. }) => s(true, false, format!("Последний раз сработал {}, датчики ещё не ответили.", when(at))),
    }
}

#[cfg(windows)]
mod com {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize};
    use windows::Win32::System::TaskScheduler::*;
    use windows::Win32::System::Variant::VARIANT;
    use windows::core::BSTR;

    const NAME: &str = "Tyaga";
    const NOT_FOUND: i32 = 0x8007_0002_u32 as i32;

    fn say(e: windows::core::Error) -> String {
        match e.code().0 as u32 {
            0x8007_0005 => "Планировщик не принял задачу: нет прав администратора".into(),
            0x8007_0422 | 0x8004_1315 | 0x8007_06BA => "Служба «Планировщик заданий» выключена. Без неё автозапуск не работает".into(),
            c => format!("Планировщик Windows отказал: {} ({c:#x})", e.message().trim_end_matches(['.', ' '])),
        }
    }

    fn folder<T>(f: impl FnOnce(ITaskFolder) -> windows::core::Result<T>) -> Res<T> {
        struct Com(bool);
        impl Drop for Com {
            fn drop(&mut self) {
                if self.0 {
                    unsafe { CoUninitialize() };
                }
            }
        }
        // Объекты должны исчезнуть раньше, чем закроется COM.
        let _com = Com(unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok());
        let open = || unsafe {
            let s: ITaskService = CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER)?;
            let no = VARIANT::default();
            s.Connect(&no, &no, &no, &no)?;
            s.GetFolder(&BSTR::from("\\"))
        };
        open().and_then(f).map_err(say)
    }

    fn task(name: &str) -> Res<Option<Task>> {
        folder(|f| unsafe {
            let t = match f.GetTask(&BSTR::from(name)) {
                Err(e) if e.code().0 == NOT_FOUND => return Ok(None),
                t => t?,
            };
            Ok(Some(Task::read(&t.Xml()?.to_string(), t.Enabled()?.as_bool(), t.LastTaskResult().unwrap_or(0) as u32)))
        })
    }

    fn write(name: &str, exe: &Path) -> Res<()> {
        let text = xml(exe, &super::super::user_sid()?);
        folder(|f| unsafe {
            let no = VARIANT::default();
            f.RegisterTask(&BSTR::from(name), &BSTR::from(text), TASK_CREATE_OR_UPDATE.0, &no, &no, TASK_LOGON_INTERACTIVE_TOKEN, &no).map(|_| ())
        })?;
        // Верим не ответу, а тому, что записалось.
        match task(name)? {
            Some(t) if !t.outdated(exe) => Ok(()),
            _ => Err("Планировщик принял задачу, но не сохранил её".into()),
        }
    }

    fn delete(name: &str) -> Res<()> {
        folder(|f| match unsafe { f.DeleteTask(&BSTR::from(name), 0) } {
            Err(e) if e.code().0 == NOT_FOUND => Ok(()),
            r => r,
        })
    }

    fn exe() -> Res<PathBuf> {
        std::env::current_exe().map_err(|e| e.to_string())
    }

    pub fn autostart() -> Status {
        // Пока старая задача переписывается, её путь ещё прежний.
        while HEALING.load(Relaxed) {
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        match (exe(), task(NAME)) {
            (Ok(exe), Ok(t)) => status(t.as_ref(), &exe, super::super::exe_place(&exe), Record::load().as_ref()),
            (Err(e), _) | (_, Err(e)) => Status { on: false, bad: true, note: format!("{e}.") },
        }
    }

    pub fn set_autostart(on: bool) -> Res<()> {
        if !on {
            return delete(NAME);
        }
        let exe = exe()?;
        if let Some(p) = super::super::exe_place(&exe).filter(|p| p.forbids()) {
            return Err(p.text().into());
        }
        if !super::super::same_user() {
            return Err("В Windows вошёл один пользователь, а права администратора даны от другого. Включите автозапуск под учётной записью администратора".into());
        }
        write(NAME, &exe)
    }

    static HEALING: AtomicBool = AtomicBool::new(false);

    /// Папку перенесли или обновили программу: задача должна вести к той копии, которую запустили.
    /// Возвращает, что сказать человеку.
    pub fn heal() -> Option<(String, bool)> {
        HEALING.store(true, Relaxed);
        let r = (|| {
            let (exe, t) = (exe().ok()?, task(NAME).ok()??);
            if !t.outdated(&exe) || super::super::exe_place(&exe).is_some_and(Place::forbids) || !super::super::same_user() {
                return None;
            }
            match write(NAME, &exe) {
                Ok(()) if t.leads_to(&exe) => None,
                Ok(()) => Some(("Автозапуск теперь ведёт в новую папку программы".into(), false)),
                Err(e) => Some((format!("Автозапуск не исправлен. {e}"), true)),
            }
        })();
        HEALING.store(false, Relaxed);
        r
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        /// Настоящий Планировщик: принимает описание, хранит кириллицу и пробелы, удаляет. Нужны права администратора.
        #[test]
        fn real_scheduler_keeps_the_task() {
            const T: &str = "Tyaga-test";
            let exe = Path::new(r"C:\Программы & игры\Тяга\tyaga.exe");
            match write(T, exe) {
                Err(e) if e.contains("нет прав") => return,
                r => r.unwrap(),
            }
            let t = task(T);
            delete(T).unwrap();
            let t = t.unwrap().unwrap();
            assert!(t.enabled && t.command == exe.to_string_lossy() && !t.outdated(exe));
            assert_eq!(task(T).unwrap(), None);
            delete(T).unwrap();
        }
    }
}
#[cfg(windows)]
pub use com::*;

#[cfg(test)]
mod tests {
    use super::*;

    const EXE: &str = r"C:\Программы & игры\Тяга <1>\tyaga.exe";

    #[test]
    fn task_reads_back_what_was_written() {
        let x = xml(Path::new(EXE), "S-1-5-21-1");
        let t = Task::read(&x, true, 0);
        assert_eq!(t.command, EXE);
        assert!(!t.outdated(Path::new(&EXE.to_uppercase())), "регистр букв в пути Windows не различает");
        assert!(t.outdated(Path::new(r"D:\Тяга\tyaga.exe")));
        assert!(!Task { enabled: false, ..t }.outdated(Path::new(r"D:\Тяга\tyaga.exe")), "выключенную не трогаем");
    }

    #[test]
    fn defaults_that_would_kill_us_are_overridden() {
        let x = xml(Path::new(EXE), "S-1");
        for (name, v) in [
            ("DisallowStartIfOnBatteries", "false"),
            ("StopIfGoingOnBatteries", "false"),
            ("ExecutionTimeLimit", "PT0S"),
            ("Priority", "4"),
            ("RunLevel", "HighestAvailable"),
            ("LogonType", "InteractiveToken"),
            ("MultipleInstancesPolicy", "IgnoreNew"),
            ("Arguments", "--tray"),
        ] {
            assert_eq!(tag(&x, name).as_deref(), Some(v), "{name}");
        }
        assert!(!x.contains("<Delay>"));
    }

    #[test]
    fn old_task_is_rewritten() {
        let old = "<Task><Command>C:\\Tyaga\\tyaga.exe</Command></Task>";
        assert!(Task::read(old, true, 0).outdated(Path::new(r"C:\Tyaga\tyaga.exe")));
    }

    #[test]
    fn unreliable_places() {
        let temp = [PathBuf::from(r"C:\Users\я\AppData\Local\Temp")];
        let down = PathBuf::from(r"C:\Users\я\Downloads");
        let p = |s: &str, d| place(s, &temp, Some(&down), d);
        assert_eq!(p(r"C:\Users\Я\AppData\Local\Temp\7zO1\tyaga.exe", Drive::Fixed), Some(Place::Archive));
        assert_eq!(p(r"D:\x\tyaga-windows.zip\tyaga.exe", Drive::Fixed), Some(Place::Archive));
        assert_eq!(p(r"C:\Users\я\Downloads\tyaga\tyaga.exe", Drive::Fixed), Some(Place::Downloads));
        assert_eq!(p(r"C:\Users\я\Downloads2\tyaga.exe", Drive::Fixed), None);
        assert_eq!(p(r"C:\Program Files\Tyaga\tyaga.exe", Drive::Fixed), None);
        assert_eq!(p(r"\\nas\soft\tyaga.exe", Drive::Fixed), Some(Place::Network));
        assert_eq!(p(r"E:\tyaga.exe", Drive::Removable), Some(Place::Removable));
    }

    #[test]
    fn status_tells_the_truth() {
        let exe = Path::new(EXE);
        let t = Task::read(&xml(exe, "S-1"), true, 0x41301);
        let ok = Record { at: "2026-12-29 09:14:05".into(), secs: Some(8), error: None };
        let s = status(Some(&t), exe, None, Some(&ok));
        assert_eq!((s.on, s.bad, s.note.as_str()), (true, false, "Исправен. Последний раз сработал 29 декабря в 09:14, датчики ответили через 8 сек."));
        assert!(!status(None, exe, None, Some(&ok)).on);
        let off = status(Some(&Task { enabled: false, ..t.clone() }), exe, None, Some(&ok));
        assert!(!off.on && off.bad);
        let moved = status(Some(&t), Path::new(r"D:\tyaga.exe"), None, Some(&ok));
        assert!(!moved.on && moved.bad);
        assert!(status(Some(&Task { result: 0x8007_0002, ..t.clone() }), exe, None, Some(&ok)).bad);
        // Так Планировщик запоминает программу, которую закрыло выключение ПК.
        assert!(!status(Some(&Task { result: 0x4001_0004, ..t.clone() }), exe, None, Some(&ok)).bad);
        let failed = Record { secs: None, error: Some("Нет папки sensor.".into()), ..ok };
        assert!(status(Some(&t), exe, None, Some(&failed)).bad);
    }
}
