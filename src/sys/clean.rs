//! Очистка и разбор занятого места.
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, SystemTime};

pub struct Category {
    pub name: &'static str,
    pub hint: &'static str,
    pub dirs: Vec<PathBuf>,
    /// Не трогаем файлы моложе: ими могут пользоваться прямо сейчас.
    pub min_age: Duration,
    /// Отмечено ли по умолчанию.
    pub safe: bool,
}

pub fn categories() -> Vec<Category> {
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let day = Duration::from_secs(24 * 3600);
    let mut out = vec![];
    let mut add = |name, hint, dirs: Vec<Option<PathBuf>>, min_age, safe| {
        let dirs = dirs.into_iter().flatten().filter(|d| d.is_absolute()).collect();
        out.push(Category { name, hint, dirs, min_age, safe });
    };
    let local = |p: &str| env("LOCALAPPDATA").map(|d| d.join(p));
    let win = |p: &str| env("SystemRoot").map(|d| d.join(p));
    let temp = if cfg!(windows) { local("Temp") } else { None };
    add("Временные файлы", "Старше суток, из папок Temp", vec![temp, win("Temp")], day, true);
    add("Загруженные обновления", "Уже установленные пакеты Windows Update", vec![win(r"SoftwareDistribution\Download")], day, true);
    add("Отчёты об ошибках", "Дампы упавших программ", vec![local("CrashDumps"), local(r"Microsoft\Windows\WER")], day, true);
    add(
        "Кэш браузеров",
        "Chrome и Edge. Пароли и вкладки останутся, сайты один раз загрузятся дольше",
        vec![
            local(r"Google\Chrome\User Data\Default\Cache\Cache_Data"),
            local(r"Microsoft\Edge\User Data\Default\Cache\Cache_Data"),
        ],
        Duration::ZERO,
        false,
    );
    add(
        "Кэш шейдеров",
        "Помогает при глюках графики. Игры соберут его заново, первые минуты возможны подёргивания",
        vec![local("D3DSCache"), local(r"NVIDIA\DXCache"), local(r"NVIDIA\GLCache"), local(r"AMD\DxCache")],
        Duration::ZERO,
        false,
    );
    out
}

/// Ссылки и точки соединения не открываем, иначе можно уйти за пределы папки.
fn walk(dir: &Path, stop: &AtomicBool, f: &mut dyn FnMut(&Path, &std::fs::Metadata)) {
    let Ok(list) = std::fs::read_dir(dir) else { return };
    for e in list.flatten() {
        if stop.load(Relaxed) {
            return;
        }
        let Ok(m) = std::fs::symlink_metadata(e.path()) else { continue };
        if m.file_type().is_symlink() {
            continue;
        }
        if m.is_dir() {
            walk(&e.path(), stop, f);
        }
        f(&e.path(), &m);
    }
}

fn old_enough(m: &std::fs::Metadata, min_age: Duration) -> bool {
    min_age.is_zero() || m.modified().ok().and_then(|t| SystemTime::now().duration_since(t).ok()).is_some_and(|a| a >= min_age)
}

pub fn measure(dirs: &[PathBuf], min_age: Duration) -> u64 {
    let mut sum = 0;
    for d in dirs {
        walk(d, &AtomicBool::new(false), &mut |_, m| {
            if m.is_file() && old_enough(m, min_age) {
                sum += m.len();
            }
        });
    }
    sum
}

/// Удаляет содержимое, но не сами папки. Возвращает освобождённое место; занятые файлы пропускает.
pub fn clean(dirs: &[PathBuf], min_age: Duration) -> u64 {
    let mut freed = 0;
    for d in dirs {
        walk(d, &AtomicBool::new(false), &mut |p, m| {
            if m.is_dir() {
                // Сработает только для пустой папки.
                if old_enough(m, min_age) {
                    let _ = std::fs::remove_dir(p);
                }
            } else if old_enough(m, min_age) && std::fs::remove_file(p).is_ok() {
                freed += m.len();
            }
        });
    }
    freed
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub path: PathBuf,
    pub name: String,
    pub bytes: u64,
    pub dir: bool,
}

/// Размеры всего, что лежит в папке, от большего к меньшему.
pub fn children(dir: &Path, stop: Arc<AtomicBool>) -> Vec<Entry> {
    let Ok(list) = std::fs::read_dir(dir) else { return vec![] };
    let mut out: Vec<Entry> = vec![];
    for e in list.flatten() {
        if stop.load(Relaxed) {
            break;
        }
        let Ok(m) = std::fs::symlink_metadata(e.path()) else { continue };
        if m.file_type().is_symlink() {
            continue;
        }
        let mut bytes = if m.is_file() { m.len() } else { 0 };
        if m.is_dir() {
            walk(&e.path(), &stop, &mut |_, m| {
                if m.is_file() {
                    bytes += m.len()
                }
            });
        }
        out.push(Entry { path: e.path(), name: e.file_name().to_string_lossy().into(), bytes, dir: m.is_dir() });
    }
    out.sort_by_key(|e| std::cmp::Reverse(e.bytes));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sandbox(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("tyaga-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("junk/sub")).unwrap();
        std::fs::create_dir_all(d.join("keep")).unwrap();
        std::fs::write(d.join("junk/a"), [0; 100]).unwrap();
        std::fs::write(d.join("junk/sub/b"), [0; 50]).unwrap();
        std::fs::write(d.join("keep/precious"), "x").unwrap();
        d
    }

    #[test]
    #[cfg(unix)]
    fn cleaning_never_follows_links() {
        let d = sandbox("links");
        std::os::unix::fs::symlink(d.join("keep"), d.join("junk/link")).unwrap();
        assert_eq!(clean(&[d.join("junk")], Duration::ZERO), 150);
        assert!(d.join("keep/precious").exists());
        assert!(d.join("junk").exists() && !d.join("junk/sub").exists());
        std::fs::remove_dir_all(d).unwrap();
    }

    #[test]
    fn fresh_files_stay() {
        let d = sandbox("fresh");
        let day = Duration::from_secs(86400);
        assert_eq!(measure(&[d.join("junk")], day), 0);
        assert_eq!(clean(&[d.join("junk")], day), 0);
        assert!(d.join("junk/sub/b").exists());
        assert_eq!(children(&d, Arc::default())[0].bytes, 150);
        std::fs::remove_dir_all(d).unwrap();
    }
}
