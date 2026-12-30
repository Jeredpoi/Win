//! Обновление самой «Тяги» из релизов на GitHub. Скачанное сверяется по SHA-256,
//! прежняя версия лежит рядом, пока новая не докажет, что запускается.
use crate::sys::{self, Res};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
const LATEST: &str = "https://api.github.com/repos/jeredpoi/win/releases/latest";
const FILES: &str = "https://github.com/jeredpoi/win/releases/download/";
pub const PAGE: &str = "https://github.com/jeredpoi/win/releases";
const ZIP: &str = "Tyaga-win64.zip";
const EXE: &str = "tyaga.exe";
const HELPER: &str = "sensor/tyaga-sensor.exe";

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    Latest,
    Loading(String),
    /// Скачана и проверена, осталось перезапуститься.
    Ready(String),
    /// Вышла новая, но её уже ставили, и она не прижилась. Сами второй раз не пробуем.
    Found(String),
    Failed(String),
}

static PHASE: Mutex<Phase> = Mutex::new(Phase::Idle);
/// Человек нажал «Проверить» или «Скачать».
static ASKED: AtomicBool = AtomicBool::new(false);
/// Пора перезапускаться. Делает это поток окна.
static GO: AtomicBool = AtomicBool::new(false);

pub fn phase() -> Phase {
    PHASE.lock().unwrap_or_else(|e| e.into_inner()).clone()
}
fn set(p: Phase) {
    *PHASE.lock().unwrap_or_else(|e| e.into_inner()) = p;
}
pub fn ask() {
    set(Phase::Checking);
    ASKED.store(true, Relaxed);
}
pub fn go() {
    GO.store(true, Relaxed);
}
pub fn time_to_go() -> bool {
    GO.swap(false, Relaxed)
}

fn number(s: &str) -> Option<[u32; 3]> {
    let mut it = s.trim().trim_start_matches('v').split('.').map(|x| x.parse().ok());
    let v = [it.next()??, it.next()??, it.next()??];
    it.next().is_none().then_some(v)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    pub version: String,
    url: String,
    sha256: String,
}

/// Архив из нашего репозитория. Имена на GitHub не различают регистр, и в ответе он бывает любым.
fn ours(url: &str) -> bool {
    url.get(..FILES.len()).is_some_and(|start| start.eq_ignore_ascii_case(FILES))
}

/// Ответ GitHub о последнем релизе. `None`, если он не новее нашей версии.
fn newer(json: &[u8], mine: &str) -> Res<Option<Release>> {
    let v: serde_json::Value = serde_json::from_slice(json).map_err(|_| "GitHub ответил непонятно")?;
    let tag = v["tag_name"].as_str().and_then(number).ok_or("в релизе нет номера версии")?;
    if Some(tag) <= number(mine) {
        return Ok(None);
    }
    let file = v["assets"].as_array().into_iter().flatten().find(|a| a["name"] == ZIP).ok_or("в релизе нет архива программы")?;
    let url = file["browser_download_url"].as_str().filter(|u| ours(u)).ok_or("архив лежит не там, где должен")?;
    let sum = file["digest"].as_str().and_then(|d| d.strip_prefix("sha256:")).filter(|d| d.len() == 64).ok_or("у архива нет контрольной суммы")?;
    let version = tag.map(|n| n.to_string()).join(".");
    Ok(Some(Release { version, url: url.into(), sha256: sum.to_lowercase() }))
}

fn sha256(data: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// Что известно о последней установке. Лежит рядом с программой.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Record {
    /// Какую версию ставили последней. Второй раз ту же сами не ставим: это был бы бесконечный круг.
    to: String,
    /// Сколько раз она начинала запускаться и дошла ли до конца.
    tries: u32,
    ok: bool,
}

/// Столько запусков подряд новая версия может оборвать, прежде чем вернём старую.
const TRIES: u32 = 3;

struct Place {
    /// Папка программы.
    home: PathBuf,
}

impl Place {
    /// `None`, если рядом нет помощника датчиков: это не собранная программа, а сборка из исходников.
    fn here() -> Option<Self> {
        let home = std::env::current_exe().ok()?.parent()?.to_path_buf();
        (home.join(HELPER).is_file() && home.join(EXE).is_file()).then_some(Self { home })
    }
    fn dir(&self) -> PathBuf {
        self.home.join("update")
    }
    fn fresh(&self) -> PathBuf {
        self.dir().join("new").join("Tyaga")
    }
    fn old(&self) -> PathBuf {
        self.dir().join("old")
    }
    fn record(&self) -> Record {
        std::fs::read(self.dir().join("state.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    fn write(&self, r: &Record) -> Res<()> {
        let data = serde_json::to_vec(r).map_err(|e| e.to_string())?;
        std::fs::create_dir_all(self.dir()).and_then(|_| crate::config::write_whole(&self.dir().join("state.json"), &data)).map_err(|e| e.to_string())
    }

    fn load(&self, r: &Release) -> Res<()> {
        let staging = self.dir().join("new");
        wipe(&staging).and_then(|_| std::fs::create_dir_all(&staging)).map_err(|e| format!("нет доступа к папке программы: {e}"))?;
        let zip = self.dir().join(ZIP);
        let got = sys::download(&r.url, &zip).and_then(|_| std::fs::read(&zip).map_err(|e| e.to_string())).and_then(|data| {
            if sha256(&data) != r.sha256 {
                return Err("архив скачался с ошибкой, контрольная сумма не сошлась".into());
            }
            sys::unzip(&zip, &staging)
        });
        let _ = std::fs::remove_file(&zip);
        got?;
        let whole = [EXE, HELPER].iter().all(|f| self.fresh().join(f).is_file());
        whole.then_some(()).ok_or("в архиве не хватает файлов".into())
    }

    /// Меняет файлы местами. Работающую программу Windows не даёт удалить, но даёт переименовать.
    fn swap(&self) -> Res<()> {
        let fail = |e: std::io::Error| format!("файлы программы не заменились: {e}");
        wipe(&self.old()).map_err(fail)?;
        let mut files = vec![];
        walk(&self.fresh(), Path::new(""), &mut files).map_err(fail)?;
        if ![EXE, HELPER].iter().all(|f| files.iter().any(|x| x == Path::new(f))) {
            return Err("скачанная версия неполная".into());
        }
        // Сама программа последней: пока она старая, прерванную замену легко повторить.
        files.sort_by_key(|f| f == Path::new(EXE));
        exchange(&files, &self.fresh(), &self.home, &self.old()).map_err(fail)
    }

    /// Возвращает прежнюю версию.
    fn undo(&self) -> Res<()> {
        let fail = |e: std::io::Error| format!("прежняя версия не вернулась: {e}");
        let mut files = vec![];
        walk(&self.old(), Path::new(""), &mut files).map_err(fail)?;
        if !files.iter().any(|f| f == Path::new(EXE)) {
            return Err("прежней версии рядом нет".into());
        }
        files.sort_by_key(|f| f == Path::new(EXE));
        let bad = self.dir().join("bad");
        wipe(&bad).map_err(fail)?;
        exchange(&files, &self.old(), &self.home, &bad).map_err(fail)
    }
}

fn wipe(dir: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(dir) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

fn walk(root: &Path, at: &Path, out: &mut Vec<PathBuf>) -> std::io::Result<()> {
    for e in std::fs::read_dir(root.join(at))? {
        let e = e?;
        let path = at.join(e.file_name());
        if e.file_type()?.is_dir() { walk(root, &path, out)? } else { out.push(path) }
    }
    Ok(())
}

/// Свежий файл на пару секунд может занять антивирус.
fn rename(a: &Path, b: &Path) -> std::io::Result<()> {
    if let Some(p) = b.parent() {
        std::fs::create_dir_all(p)?;
    }
    let mut r = std::fs::rename(a, b);
    for _ in 0..20 {
        if r.is_ok() || !a.exists() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
        r = std::fs::rename(a, b);
    }
    r
}

/// Файлы из `from` встают в `home`, а те, что там были, уходят в `aside`. При ошибке всё возвращается.
fn exchange(files: &[PathBuf], from: &Path, home: &Path, aside: &Path) -> std::io::Result<()> {
    let mut done: Vec<(&PathBuf, bool)> = vec![];
    for f in files {
        let had = home.join(f).exists();
        let r = if had { rename(&home.join(f), &aside.join(f)) } else { Ok(()) };
        let r = r.and_then(|_| {
            rename(&from.join(f), &home.join(f)).inspect_err(|_| {
                if had {
                    let _ = rename(&aside.join(f), &home.join(f));
                }
            })
        });
        if let Err(e) = r {
            for (f, had) in done.into_iter().rev() {
                let _ = rename(&home.join(f), &from.join(f));
                if had {
                    let _ = rename(&aside.join(f), &home.join(f));
                }
            }
            return Err(e);
        }
        done.push((f, had));
    }
    Ok(())
}

/// Проверить и скачать. Версию, которую уже ставили, повторяем только по просьбе человека. Возвращает, чем кончилось.
fn check(place: &Place, asked: bool) -> Res<Phase> {
    let Some(r) = newer(&sys::fetch(LATEST)?, VERSION)? else { return Ok(Phase::Latest) };
    if !asked && place.record().to == r.version {
        return Ok(Phase::Found(r.version));
    }
    set(Phase::Loading(r.version.clone()));
    place.load(&r)?;
    Ok(Phase::Ready(r.version))
}

/// Первым делом при запуске. `true`: новая версия не запускается, вернули прежнюю и открыли её.
pub fn starting() -> bool {
    let Some(p) = Place::here() else { return false };
    let r = p.record();
    let Some(next) = attempt(&r) else { return false };
    if next.tries <= TRIES {
        let _ = p.write(&next);
        return false;
    }
    let back = p.undo().is_ok();
    // Даже если вернуть не вышло, второй раз не пытаемся.
    let _ = p.write(&Record { ok: true, ..next });
    back
}

/// Запись о ещё одном запуске, если версия пока не доказала, что работает.
fn attempt(r: &Record) -> Option<Record> {
    (!r.ok && r.to == VERSION).then(|| Record { tries: r.tries + 1, ..r.clone() })
}

/// Новая версия работает: старая больше не нужна.
pub fn started() {
    let Some(p) = Place::here() else { return };
    let r = p.record();
    if !r.ok && r.to == VERSION {
        let _ = p.write(&Record { ok: true, ..r });
    }
    if p.record().ok {
        for d in ["old", "new", "bad"] {
            let _ = wipe(&p.dir().join(d));
        }
    }
}

/// Ставит скачанное. Вызывать, когда вентиляторы уже отданы BIOS. `false`: осталась прежняя версия.
pub fn install() -> bool {
    let (Some(p), Phase::Ready(v)) = (Place::here(), phase()) else { return false };
    p.write(&Record { to: v, tries: 0, ok: false }).and_then(|_| p.swap()).is_ok()
}

/// Сколько минут ПК должен быть без дела, чтобы перезапуститься самим.
const CALM: u32 = 5;

/// Фоновая работа: проверка вскоре после запуска и дважды в день. `calm` спрашиваем раз в секунду.
pub fn watch(auto: impl Fn() -> bool, calm: impl Fn() -> bool) {
    let Some(place) = Place::here() else { return };
    let (mut wait, mut quiet) = (90u32, 0u32);
    loop {
        std::thread::sleep(std::time::Duration::from_secs(1));
        wait = wait.saturating_sub(1);
        let asked = ASKED.swap(false, Relaxed);
        let ready = matches!(phase(), Phase::Ready(_));
        if asked || (wait == 0 && auto() && !ready) {
            set(Phase::Checking);
            let r = check(&place, asked);
            wait = if r.is_ok() { 12 * 3600 } else { 3600 };
            set(r.unwrap_or_else(Phase::Failed));
        }
        quiet = if ready && auto() && calm() { quiet + 1 } else { 0 };
        if quiet >= CALM * 60 {
            quiet = 0;
            go();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn answer(tag: &str, url: &str, digest: &str) -> Vec<u8> {
        format!(r#"{{"tag_name":"{tag}","assets":[{{"name":"x.txt"}},{{"name":"{ZIP}","browser_download_url":"{url}","digest":"{digest}"}}]}}"#).into_bytes()
    }

    #[test]
    fn only_newer_and_only_ours() {
        let sum = format!("sha256:{}", "aB".repeat(32));
        let url = format!("{FILES}v0.10.0/{ZIP}");
        let r = newer(&answer("v0.10.0", &url, &sum), "0.9.3").unwrap().unwrap();
        assert_eq!((r.version.as_str(), r.sha256.as_str()), ("0.10.0", "ab".repeat(32).as_str()));
        // Так адрес выглядит в настоящем ответе GitHub.
        let real = format!("https://github.com/Jeredpoi/Win/releases/download/v0.10.0/{ZIP}");
        assert_eq!(newer(&answer("v0.10.0", &real, &sum), "0.9.3").unwrap().unwrap().url, real);
        assert!(newer(&answer("v0.10.0", &real.replace("/Win/", "/Win2/"), &sum), "0.9.3").is_err());
        assert_eq!(newer(&answer("v0.9.3", &url, &sum), "0.9.3"), Ok(None));
        assert_eq!(newer(&answer("v0.9.2", &url, &sum), "0.9.3"), Ok(None));
        assert!(newer(&answer("v1.0.0", "https://example.com/a.zip", &sum), "0.9.3").is_err());
        assert!(newer(&answer("v1.0.0", &url, ""), "0.9.3").is_err(), "без суммы не ставим");
        assert!(newer(&answer("nightly", &url, &sum), "0.9.3").is_err());
        assert!(newer(b"<html>", "0.9.3").is_err());
        assert!(number(VERSION).is_some());
        assert_eq!(sha256(b"abc"), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    fn home(name: &str) -> Place {
        let home = std::env::temp_dir().join(format!("tyaga-update-{name}-{}", std::process::id()));
        let _ = wipe(&home);
        let p = Place { home };
        put(&p.home.join(EXE), "старая");
        put(&p.home.join(HELPER), "старый помощник");
        put(&p.home.join("моё.txt"), "чужой файл");
        p
    }
    fn put(f: &Path, s: &str) {
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, s).unwrap();
    }
    fn text(p: &Place, f: &str) -> String {
        std::fs::read_to_string(p.home.join(f)).unwrap_or_default()
    }

    #[test]
    fn swap_and_undo() {
        let p = home("swap");
        assert!(p.swap().is_err(), "скачанного нет");
        put(&p.fresh().join(EXE), "новая");
        assert!(p.swap().is_err(), "неполную не ставим");
        assert_eq!(text(&p, EXE), "старая");
        put(&p.fresh().join(HELPER), "новый помощник");
        put(&p.fresh().join("sensor/x.dll"), "новая библиотека");
        p.swap().unwrap();
        assert_eq!((text(&p, EXE), text(&p, HELPER), text(&p, "sensor/x.dll")), ("новая".into(), "новый помощник".into(), "новая библиотека".into()));
        assert_eq!(text(&p, "моё.txt"), "чужой файл");
        p.undo().unwrap();
        assert_eq!((text(&p, EXE), text(&p, HELPER)), ("старая".into(), "старый помощник".into()));
        assert!(p.undo().is_err());
        assert_eq!(text(&p, EXE), "старая");
        wipe(&p.home).unwrap();
    }

    #[test]
    fn broken_swap_leaves_the_old_version() {
        let p = home("broken");
        put(&p.fresh().join(HELPER), "новый помощник");
        // Второго файла нет: замена обрывается на середине.
        let files = [PathBuf::from(HELPER), PathBuf::from(EXE)];
        assert!(exchange(&files, &p.fresh(), &p.home, &p.old()).is_err());
        assert_eq!((text(&p, EXE), text(&p, HELPER)), ("старая".into(), "старый помощник".into()));
        wipe(&p.home).unwrap();
    }

    #[test]
    fn failing_version_gives_up() {
        let mut r = Record { to: VERSION.into(), ..Default::default() };
        for _ in 0..TRIES {
            r = attempt(&r).unwrap();
            assert!(r.tries <= TRIES);
        }
        assert!(attempt(&r).unwrap().tries > TRIES);
        assert_eq!(attempt(&Record { ok: true, ..r.clone() }), None);
        assert_eq!(attempt(&Record { to: "0.0.1".into(), ..r }), None, "работает уже другая версия");
    }

    /// Настоящая Windows: архив распаковывается, а работающая программа подменяется.
    #[cfg(windows)]
    #[test]
    fn windows_replaces_a_running_program() {
        let p = home("running");
        let sys32 = PathBuf::from(std::env::var_os("SystemRoot").unwrap()).join("System32");
        std::fs::copy(sys32.join("ping.exe"), p.home.join(EXE)).unwrap();
        let mut run = std::process::Command::new(p.home.join(EXE)).args(["-n", "20", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        put(&p.dir().join("src/Tyaga").join(EXE), "новая");
        put(&p.dir().join("src/Tyaga").join(HELPER), "новый помощник");
        let zip = p.dir().join(ZIP);
        let ok = std::process::Command::new(sys32.join("tar.exe")).arg("-a").arg("-cf").arg(&zip).arg("-C").arg(p.dir().join("src")).arg("Tyaga").status().unwrap();
        assert!(ok.success());
        std::fs::create_dir_all(p.dir().join("new")).unwrap();
        sys::unzip(&zip, &p.dir().join("new")).unwrap();
        let r = p.swap();
        let alive = run.try_wait().unwrap().is_none();
        let _ = run.kill();
        let _ = run.wait();
        r.unwrap();
        assert!(alive, "программа должна была работать во время замены");
        assert_eq!(text(&p, EXE), "новая");
        wipe(&p.home).unwrap();
    }
}
