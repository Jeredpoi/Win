//! Экономия энергии: настройки плана питания, лимит видеокарты NVIDIA, режим эффективности для программ.
//! Главное правило: исходные значения сначала попадают в файл и только потом меняются.
use super::Res;
use crate::config::Config;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};
use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Eco {
    /// Потолок частоты процессора, проценты.
    pub cpu_max: u32,
    /// Турбочастоты. `true` значит «как было в плане».
    pub boost: bool,
    /// Склонность к экономии: 0 скорость, 100 экономия.
    pub epp: u32,
    pub pcie: bool,
    /// Лимит видеокарты в процентах от заводского.
    pub gpu: u32,
}

impl Eco {
    pub const LIGHT: Eco = Eco { cpu_max: 100, boost: false, epp: 60, pcie: true, gpu: 100 };
    pub const STRONG: Eco = Eco { cpu_max: 70, boost: false, epp: 90, pcie: true, gpu: 100 };

    pub fn repaired(self) -> Self {
        Self { cpu_max: self.cpu_max.clamp(30, 100), epp: self.epp.min(100), gpu: self.gpu.clamp(40, 100), ..self }
    }

    /// Что записать в план. Экономия никогда не делает прожорливее, чем было у человека.
    fn knob(&self, k: Knob, was: u32) -> u32 {
        match k {
            Knob::CpuMax | Knob::CpuMax1 => self.cpu_max.min(was),
            // «Высокая производительность» держит здесь 100% и не даёт процессору отдыхать.
            Knob::CpuMin | Knob::CpuMin1 => was.min(5),
            Knob::Boost => if self.boost { was } else { 0 },
            Knob::Epp | Knob::Epp1 => self.epp.max(was),
            Knob::Pcie => if self.pcie { 2 } else { was },
        }
    }

    /// Есть ли что менять в процессоре. Иначе режим питания Windows не трогаем.
    fn slows_cpu(&self) -> bool {
        self.cpu_max < 100 || !self.boost || self.epp > 0
    }

    /// Лимит в ваттах в пределах, которые разрешает карта.
    pub fn gpu_watts(&self, g: &Gpu, was: f32) -> f32 {
        if self.gpu >= 100 {
            return was;
        }
        (g.default * self.gpu as f32 / 100.0).round().max(g.min.ceil()).min(g.max).min(was)
    }
}

impl Default for Eco {
    fn default() -> Self {
        Self::LIGHT
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum EcoMode {
    #[default]
    Off,
    Light,
    Strong,
    Custom,
}

impl EcoMode {
    pub const ALL: [EcoMode; 4] = [EcoMode::Off, EcoMode::Light, EcoMode::Strong, EcoMode::Custom];
    pub fn name(self) -> &'static str {
        match self {
            EcoMode::Off => "Экономия выключена",
            EcoMode::Light => "Экономия лёгкая",
            EcoMode::Strong => "Экономия сильная",
            EcoMode::Custom => "Экономия своя",
        }
    }
    pub fn eco(self, custom: Eco) -> Option<Eco> {
        match self {
            EcoMode::Off => None,
            EcoMode::Light => Some(Eco::LIGHT),
            EcoMode::Strong => Some(Eco::STRONG),
            EcoMode::Custom => Some(custom),
        }
    }
}

/// Что включить. Экономия, записанная в пресете, постоянная; общая с `auto` отступает под нагрузкой.
/// Лимит видеокарты в этом случае не трогаем: без нагрузки он ничего не меняет, а под нагрузкой мешал бы.
pub fn wish(preset: Option<EcoMode>, common: EcoMode, custom: Eco, auto: bool, busy: bool) -> Option<Eco> {
    match preset {
        Some(m) => m.eco(custom),
        None if !auto => common.eco(custom),
        None if busy => None,
        None => common.eco(custom).map(|e| Eco { gpu: 100, ..e }),
    }
}

/// Решает, занят ли ПК. Нагрузка 1 значит «пора дать полную скорость».
/// Включаемся за секунды, успокаиваемся около минуты: иначе план дёргался бы на каждой заставке.
#[derive(Clone, Copy, Debug, Default)]
pub struct Auto {
    fast: f32,
    slow: f32,
    busy: bool,
}

impl Auto {
    /// Загрузка всего процессора, самого занятого ядра и видеокарты, проценты.
    pub fn step(&mut self, cpu: f32, core: f32, gpu: f32, dt: f32) -> bool {
        let x = (cpu / 40.0).max(core / 90.0).max(gpu / 50.0);
        let x = if x.is_finite() { x.clamp(0.0, 1.5) } else { 0.0 };
        self.fast += (x - self.fast) * (1.0 - (-dt / 3.0).exp());
        self.slow += (x - self.slow) * (1.0 - (-dt / 45.0).exp());
        if self.busy {
            self.busy = self.slow > 0.45 || self.fast > 0.6;
        } else if self.fast >= 1.0 {
            self.busy = true;
            self.slow = self.slow.max(self.fast);
        }
        self.busy
    }
    /// Нагрузки почти нет и давно не было: такие минуты честно сравнивать между собой.
    pub fn calm(&self) -> bool {
        !self.busy && self.fast < 0.35 && self.slow < 0.35
    }
}

/// Настройки плана питания, которые трогает экономия.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Knob {
    CpuMax,
    /// То же для производительных ядер гибридных процессоров Intel.
    CpuMax1,
    Boost,
    Epp,
    Epp1,
    Pcie,
    CpuMin,
    CpuMin1,
}
const KNOBS: [Knob; 8] =
    [Knob::CpuMax, Knob::CpuMax1, Knob::CpuMin, Knob::CpuMin1, Knob::Boost, Knob::Epp, Knob::Epp1, Knob::Pcie];

/// Режимы питания Windows 11, он же ползунок в «Параметрах». Их значения важнее значений плана.
const MODE_BALANCED: &str = "00000000-0000-0000-0000-000000000000";
const MODE_EFFICIENT: &str = "961cc777-2547-4f9d-8174-7d86181b8a7a";

/// Через сколько секунд простоя что-то засыпает. Ноль значит «никогда».
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timer {
    Display,
    Sleep,
    Disk,
}
impl Timer {
    pub const ALL: [Timer; 3] = [Timer::Display, Timer::Sleep, Timer::Disk];
}

#[derive(Clone, Debug, PartialEq)]
pub struct Gpu {
    pub id: String,
    pub name: String,
    pub limit: f32,
    pub default: f32,
    pub min: f32,
    pub max: f32,
}

const GPU_QUERY: &str = "--query-gpu=uuid,power.limit,power.default_limit,power.min_limit,power.max_limit,name";

/// Разбирает ответ nvidia-smi. Карты, которые не умеют менять лимит, отвечают [N/A]: их пропускаем.
pub fn parse_gpus(csv: &str) -> Vec<Gpu> {
    csv.lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.splitn(6, ',').map(str::trim).collect();
            let n = |i: usize| f.get(i)?.parse::<f32>().ok().filter(|v| v.is_finite() && *v > 0.0);
            let g = Gpu { id: f[0].into(), limit: n(1)?, default: n(2)?, min: n(3)?, max: n(4)?, name: f.get(5)?.to_string() };
            (g.id.starts_with("GPU-") && g.min <= g.max).then_some(g)
        })
        .collect()
}

/// Исходные значения до первого вмешательства: по планам питания и по видеокартам.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Backup {
    pub plans: BTreeMap<String, BTreeMap<Knob, u32>>,
    pub gpus: BTreeMap<String, f32>,
    /// План человека, который был включён до плана из пресета.
    pub home: Option<String>,
    /// План из пресета. Если включён уже не он, значит, человек сменил план сам.
    pub ours: Option<String>,
    /// Режим питания Windows 11.
    pub mode: Option<String>,
}

impl Backup {
    fn is_empty(&self) -> bool {
        *self == Self::default()
    }
    fn load() -> Res<Self> {
        let path = Config::dir().join("power_backup.json");
        let text = match std::fs::read_to_string(&path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            // Файл есть, но не читается: считать его пустым нельзя, иначе экономные значения запишутся как исходные.
            Err(e) if e.kind() != std::io::ErrorKind::InvalidData => return Err(format!("Не читается запись исходных настроек питания: {e}")),
            Err(_) => String::new(),
        };
        serde_json::from_str(&text).map_err(|_| {
            let _ = std::fs::rename(&path, path.with_extension("broken.json"));
            "Запись исходных настроек питания повреждена. Проверьте план питания в Windows".into()
        })
    }
    /// Сбрасываем на диск до переименования: после обрыва питания файл либо старый, либо новый целиком.
    fn save(&self) -> Res<()> {
        use std::io::Write;
        let dir = Config::dir();
        let path = dir.join("power_backup.json");
        let run = || {
            if self.is_empty() {
                return match std::fs::remove_file(&path) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                    _ => Ok(()),
                };
            }
            std::fs::create_dir_all(&dir)?;
            let tmp = dir.join("power_backup.tmp");
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(&serde_json::to_vec_pretty(self)?)?;
            f.sync_all()?;
            drop(f);
            std::fs::rename(tmp, &path)
        };
        run().map_err(|e| format!("Исходные настройки питания не записались: {e}"))
    }
}

/// Всё, что экономия делает с системой. В тестах вместо Windows подставная.
pub trait Power {
    fn scheme(&mut self) -> Option<String>;
    fn exists(&mut self, scheme: &str) -> bool;
    fn activate(&mut self, scheme: &str) -> Res<()>;
    /// `None`, если на этом ПК такой настройки нет.
    fn read(&mut self, scheme: &str, k: Knob) -> Option<u32>;
    fn write(&mut self, scheme: &str, k: Knob, v: u32) -> Res<()>;
    /// Режим питания Windows 11. `None`, если Windows о нём не знает.
    fn mode(&mut self) -> Option<String>;
    fn set_mode(&mut self, mode: &str) -> Res<()>;
    fn gpus(&mut self) -> Vec<Gpu>;
    fn set_gpu(&mut self, id: &str, watts: f32) -> Res<()>;
    fn load(&mut self) -> Res<Backup>;
    fn save(&mut self, b: &Backup) -> Res<()>;
}

/// Запоминает первую ошибку: одна неподдержанная настройка не мешает остальным.
fn first(err: &mut Option<String>, r: Res<()>) -> bool {
    match r {
        Ok(()) => true,
        Err(e) => {
            err.get_or_insert(e);
            false
        }
    }
}

/// Возвращает исходные значения всем планам, кроме `keep`. `true`, если что-то записали.
fn restore_plans(hw: &mut dyn Power, b: &mut Backup, keep: Option<&str>, err: &mut Option<String>) -> bool {
    let (mut touched, mut done) = (false, vec![]);
    for (scheme, values) in b.plans.iter().filter(|(s, _)| keep != Some(s.as_str())) {
        let mut ok = true;
        if hw.exists(scheme) {
            for (k, v) in values {
                if hw.read(scheme, *k) != Some(*v) {
                    ok &= first(err, hw.write(scheme, *k, *v));
                    touched = true;
                }
            }
        }
        if ok {
            done.push(scheme.clone());
        }
    }
    if !done.is_empty() {
        b.plans.retain(|s, _| !done.contains(s));
        first(err, hw.save(b));
    }
    touched
}

/// Что сделать с самим планом питания.
#[derive(Clone, Debug, PartialEq)]
pub enum Go {
    /// Включить план из пресета.
    To(String),
    /// Вернуть план, который был у человека.
    Home,
}

/// Меняет план и помнит, какой был у человека.
fn switch(hw: &mut dyn Power, b: &mut Backup, now: &str, go: Go, err: &mut Option<String>) -> Res<()> {
    let (to, home) = match go {
        Go::To(p) => {
            let home = b.home.clone().unwrap_or(now.into());
            (p, home)
        }
        Go::Home => match b.home.clone() {
            Some(h) => (h.clone(), h),
            None => return Ok(()),
        },
    };
    let back = to == home;
    if to != now {
        if !hw.exists(&to) {
            if back {
                // План человека удалили: возвращаться некуда, остаёмся на текущем.
                (b.home, b.ours) = (None, None);
                return hw.save(b);
            }
            err.get_or_insert("План питания из пресета удалён из Windows".into());
            return Ok(());
        }
        // Старый план покидаем таким, каким он был до нас.
        restore_plans(hw, b, Some(&to), err);
        if !back {
            let old = (b.home.replace(home), b.ours.replace(to.clone()));
            hw.save(b)?;
            if !first(err, hw.activate(&to).map_err(|e| format!("План питания: {e}"))) {
                (b.home, b.ours) = old;
                first(err, hw.save(b));
            }
            return Ok(());
        }
        if !first(err, hw.activate(&to).map_err(|e| format!("План питания: {e}"))) {
            return Ok(());
        }
    }
    if back && b.home.is_some() {
        (b.home, b.ours) = (None, None);
        first(err, hw.save(b));
    }
    Ok(())
}

/// Приводит систему к нужному виду: сначала план, потом экономия.
/// `go` забираем, как только план сменился: второй раз включать его нельзя, человек мог выбрать другой.
pub fn apply(hw: &mut dyn Power, go: &mut Option<Go>, eco: Option<&Eco>) -> Res<()> {
    // Не знаем исходных значений, значит, ничего не трогаем.
    let mut b = hw.load()?;
    let silent = || "Windows не сообщила текущий план питания".to_string();
    let mut now = hw.scheme().ok_or_else(silent)?;
    let mut err = None;
    if b.ours.as_ref().is_some_and(|p| *p != now) {
        // План сменили в самой Windows: теперь это и есть выбор человека.
        (b.home, b.ours) = (None, None);
        hw.save(&b)?;
    }
    if let Some(g) = go.clone() {
        switch(hw, &mut b, &now, g, &mut err)?;
        *go = None;
        now = hw.scheme().ok_or_else(silent)?;
    }
    let mut touched = restore_plans(hw, &mut b, eco.map(|_| now.as_str()), &mut err);

    let limits_gpu = eco.is_some_and(|e| e.gpu < 100);
    let gpus = if limits_gpu || !b.gpus.is_empty() { hw.gpus() } else { vec![] };
    let mode = hw.mode();
    let calm_mode = |m: &str| m == MODE_BALANCED || m == MODE_EFFICIENT;
    if let Some(eco) = eco {
        let before = b.clone();
        let kept = b.plans.entry(now.clone()).or_default();
        for k in KNOBS {
            // Запись могла остаться от старой версии, которая знала не все настройки.
            if !kept.contains_key(&k) && let Some(v) = hw.read(&now, k) {
                kept.insert(k, v);
            }
        }
        if limits_gpu {
            for g in &gpus {
                b.gpus.entry(g.id.clone()).or_insert(g.limit);
            }
        }
        // «Наилучшая производительность» перебила бы всё, что мы запишем в план.
        let mode = mode.as_ref().filter(|m| eco.slows_cpu() && !calm_mode(m));
        if let Some(m) = mode {
            b.mode = Some(m.clone());
        }
        if b != before {
            // Без записи исходных значений ничего не трогаем.
            hw.save(&b)?;
        }
        for (k, was) in &b.plans[&now] {
            let v = eco.knob(*k, *was);
            if hw.read(&now, *k) != Some(v) {
                first(&mut err, hw.write(&now, *k, v));
                touched = true;
            }
        }
        if mode.is_some() {
            first(&mut err, hw.set_mode(MODE_BALANCED));
        }
    }
    if touched {
        // Записанное начинает действовать только после повторного включения плана.
        first(&mut err, hw.activate(&now));
    }
    if !eco.is_some_and(Eco::slows_cpu)
        && let (Some(was), Some(m)) = (b.mode.clone(), mode)
    {
        // Другой режим человек выбрал уже сам, его и оставляем.
        if m != MODE_BALANCED || first(&mut err, hw.set_mode(&was)) {
            b.mode = None;
            first(&mut err, hw.save(&b));
        }
    }
    let mut left = b.gpus.clone();
    for g in &gpus {
        let Some(was) = b.gpus.get(&g.id) else { continue };
        let want = eco.map_or(*was, |e| e.gpu_watts(g, *was));
        let ok = (want - g.limit).abs() < 0.01 || first(&mut err, hw.set_gpu(&g.id, want));
        if ok && want == *was {
            left.remove(&g.id);
        }
    }
    if !gpus.is_empty() {
        // Карту вынули, восстанавливать нечего. А вот пустой ответ значит лишь, что драйвер сейчас занят.
        left.retain(|id, _| gpus.iter().any(|g| g.id == *id));
    }
    if left != b.gpus {
        b.gpus = left;
        first(&mut err, hw.save(&b));
    }
    err.map_or(Ok(()), Err)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Want {
    pub plan: Option<String>,
    pub eco: Option<Eco>,
}

/// Отдельный поток для питания: nvidia-smi думает до секунды, вентиляторы столько ждать не могут.
pub struct Keeper {
    tx: Sender<Want>,
    thread: std::thread::JoinHandle<()>,
    sent: Option<Want>,
}

const LOOK: Duration = Duration::from_secs(5);

impl Keeper {
    pub fn start(mut hw: impl Power + Send + 'static, say: impl Fn(String) + Send + 'static) -> Self {
        let (tx, rx) = channel::<Want>();
        let run = move || {
            let mut last: Option<Want> = None;
            let (mut on, mut go, mut told) = (None, None, None);
            // Когда попробовать ещё раз после неудачи и сколько раз уже пробовали.
            let (mut again, mut tries) = (None::<Instant>, 0);
            loop {
                let t = Instant::now();
                let mut got = match rx.recv_timeout(LOOK) {
                    Ok(w) => Some(w),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => {
                        // Без «Тяги» вернуть всё было бы некому.
                        if let Err(e) = apply(&mut hw, &mut Some(Go::Home), None) {
                            say(e);
                        }
                        return;
                    }
                };
                // После сна драйвер видеокарты мог забыть лимит.
                let slept = t.elapsed() > LOOK * 6;
                got = rx.try_iter().last().or(got);
                if let Some(w) = got {
                    // Тот же план второй раз не включаем: человек мог сменить его сам.
                    if last.as_ref().is_none_or(|l| l.plan != w.plan) {
                        go = Some(w.plan.clone().map_or(Go::Home, Go::To));
                    }
                    last = Some(w);
                    tries = 0;
                } else if last.is_none() || !(slept || again.is_some_and(|t| Instant::now() > t) || hw.scheme() != on) {
                    continue;
                }
                let r = apply(&mut hw, &mut go, last.as_ref().and_then(|w| w.eco.as_ref()));
                on = hw.scheme();
                again = None;
                if let Err(e) = r {
                    tries += 1;
                    if tries < 5 {
                        again = Some(Instant::now() + Duration::from_secs(30));
                    }
                    // Одну и ту же беду дважды не повторяем.
                    if told.as_ref() != Some(&e) {
                        say(e.clone());
                        told = Some(e);
                    }
                } else {
                    (told, tries) = (None, 0);
                }
            }
        };
        Self { tx, thread: std::thread::Builder::new().name("power".into()).spawn(run).unwrap(), sent: None }
    }
    pub fn want(&mut self, w: Want) {
        if self.sent.as_ref() != Some(&w) {
            let _ = self.tx.send(w.clone());
            self.sent = Some(w);
        }
    }
    /// Начинает возвращать план и лимит как было. Дождаться конца можно через `wait`.
    pub fn close(self) -> Closing {
        Closing(self.thread)
    }
}

pub struct Closing(std::thread::JoinHandle<()>);
impl Closing {
    /// Не успели: запись исходных значений цела, и всё вернётся при следующем запуске.
    pub fn wait(self, limit: Duration) {
        let t = Instant::now();
        while !self.0.is_finished() && t.elapsed() < limit {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

/// Программы в режиме эффективности. Ключ с временем запуска: номер процесса Windows отдаёт повторно.
#[derive(Default)]
pub struct Apps {
    /// Имя и прежний приоритет, `None` если Windows не пустила.
    done: HashMap<(u32, u64), (String, Option<u32>)>,
}

impl Apps {
    pub fn is_empty(&self) -> bool {
        self.done.is_empty()
    }
    /// `set(pid, None)` включает и отдаёт прежний приоритет, `set(pid, Some(приоритет))` возвращает как было.
    pub fn sync(&mut self, list: &[String], procs: &[(u32, u64, String)], set: impl Fn(u32, Option<u32>) -> Res<u32>) -> Res<()> {
        let listed = |n: &str| list.iter().any(|x| x.eq_ignore_ascii_case(n)) && !super::process_is_vital(n);
        self.done.retain(|(pid, at), (name, was)| {
            let alive = procs.iter().any(|p| (p.0, p.1) == (*pid, *at));
            if alive && !listed(name) && let Some(c) = was {
                let _ = set(*pid, Some(*c));
            }
            alive && listed(name)
        });
        let mut res = Ok(());
        for (pid, at, name) in procs.iter().filter(|p| listed(&p.2) && p.0 != std::process::id()) {
            if self.done.contains_key(&(*pid, *at)) {
                continue;
            }
            let was = match set(*pid, None) {
                Ok(c) => Some(c),
                Err(e) => {
                    // У браузера десятки процессов: жалуемся один раз.
                    if !self.done.values().any(|(n, w)| w.is_none() && n.eq_ignore_ascii_case(name)) {
                        res = Err(format!("{name}: режим эффективности не включился. {e}"));
                    }
                    None
                }
            };
            self.done.insert((*pid, *at), (name.clone(), was));
        }
        res
    }
    /// При выходе отпускаем всех: без «Тяги» вернуть их было бы некому.
    pub fn release(&mut self, set: impl Fn(u32, Option<u32>) -> Res<u32>) {
        for ((pid, _), (_, was)) in self.done.drain() {
            if let Some(c) = was {
                let _ = set(pid, Some(c));
            }
        }
    }
}

#[cfg(windows)]
pub use real::*;
#[cfg(windows)]
mod real {
    use super::super::win::{guid_text, last_error, plan_guids, run, system};
    use super::*;
    use std::ptr::null_mut;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, HWND, LPARAM, LRESULT, LocalFree, WPARAM};
    use windows_sys::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows_sys::Win32::System::Power::*;
    use windows_sys::Win32::System::Threading::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    use windows_sys::core::GUID;

    const CPU: GUID = GUID::from_u128(0x54533251_82be_4824_96c1_47b60b740d00);
    const CPU_MAX: GUID = GUID::from_u128(0xbc5038f7_23e0_4960_96da_33abaf5935ec);
    const CPU_MIN: GUID = GUID::from_u128(0x893dee8e_2bef_41e0_89c6_b55d0929964c);
    const CPU_MIN1: GUID = GUID::from_u128(0x893dee8e_2bef_41e0_89c6_b55d0929964d);
    const CPU_MAX1: GUID = GUID::from_u128(0xbc5038f7_23e0_4960_96da_33abaf5935ed);
    const BOOST: GUID = GUID::from_u128(0xbe337238_0d82_4146_a960_4f3749d470c7);
    const EPP: GUID = GUID::from_u128(0x36687f9e_e3a5_4dbf_b1dc_15eb381c6863);
    const EPP1: GUID = GUID::from_u128(0x36687f9e_e3a5_4dbf_b1dc_15eb381c6864);
    const PCIE: GUID = GUID::from_u128(0x501a4d13_42af_4429_9fd1_a8218c268e20);
    const ASPM: GUID = GUID::from_u128(0xee12f906_d277_404b_b6da_e5fa1a576df5);
    const VIDEO: GUID = GUID::from_u128(0x7516b95f_f776_4464_8c53_06167f40cc99);
    const VIDEO_OFF: GUID = GUID::from_u128(0x3c0bc021_c8a8_4e07_a973_6b14cbcb2b7e);
    const SLEEP: GUID = GUID::from_u128(0x238c9fa8_0aad_41ed_83f4_97be242c8f20);
    const SLEEP_AFTER: GUID = GUID::from_u128(0x29f6c1db_86da_48c5_9fdb_f2b67b1f44da);
    const DISK: GUID = GUID::from_u128(0x0012ee47_9041_4b5d_9b77_535fba8b1442);
    const DISK_OFF: GUID = GUID::from_u128(0x6738e2c4_e8a5_4a42_b16a_e040e769756e);

    fn knob(k: Knob) -> (GUID, GUID) {
        match k {
            Knob::CpuMax => (CPU, CPU_MAX),
            Knob::CpuMax1 => (CPU, CPU_MAX1),
            Knob::CpuMin => (CPU, CPU_MIN),
            Knob::CpuMin1 => (CPU, CPU_MIN1),
            Knob::Boost => (CPU, BOOST),
            Knob::Epp => (CPU, EPP),
            Knob::Epp1 => (CPU, EPP1),
            Knob::Pcie => (PCIE, ASPM),
        }
    }
    fn timer(t: Timer) -> (GUID, GUID) {
        match t {
            Timer::Display => (VIDEO, VIDEO_OFF),
            Timer::Sleep => (SLEEP, SLEEP_AFTER),
            Timer::Disk => (DISK, DISK_OFF),
        }
    }
    fn check(code: u32) -> Res<()> {
        if code == ERROR_SUCCESS { Ok(()) } else { Err(std::io::Error::from_raw_os_error(code as i32).to_string()) }
    }
    fn guid(s: &str) -> Option<GUID> {
        u128::from_str_radix(&s.replace('-', ""), 16).ok().map(GUID::from_u128)
    }
    fn active() -> Option<GUID> {
        unsafe {
            let mut p: *mut GUID = null_mut();
            if PowerGetActiveScheme(null_mut(), &mut p) != ERROR_SUCCESS || p.is_null() {
                return None;
            }
            let g = *p;
            LocalFree(p.cast());
            Some(g)
        }
    }
    fn read(scheme: &GUID, (group, id): (GUID, GUID)) -> Option<u32> {
        let mut v = 0;
        (unsafe { PowerReadACValueIndex(null_mut(), scheme, &group, &id, &mut v) } == ERROR_SUCCESS).then_some(v)
    }
    fn write(scheme: &GUID, (group, id): (GUID, GUID), v: u32) -> Res<()> {
        check(unsafe { PowerWriteACValueIndex(null_mut(), scheme, &group, &id, v) })
    }

    pub fn timers() -> [Option<u32>; 3] {
        let a = active();
        Timer::ALL.map(|t| read(a.as_ref()?, timer(t)))
    }
    pub fn set_timer(t: Timer, seconds: u32) -> Res<()> {
        let a = active().ok_or("Windows не сообщила текущий план питания")?;
        write(&a, timer(t), seconds)?;
        check(unsafe { PowerSetActiveScheme(null_mut(), &a) })
    }

    /// Функции режима питания есть только в Windows 11, поэтому ищем их при работе, а не при запуске.
    fn mode_fn(name: &[u8]) -> Option<unsafe extern "system" fn() -> isize> {
        let dll: Vec<u16> = "powrprof.dll\0".encode_utf16().collect();
        unsafe { GetProcAddress(GetModuleHandleW(dll.as_ptr()), name.as_ptr()) }
    }
    fn mode() -> Option<GUID> {
        let f = mode_fn(b"PowerGetUserConfiguredACPowerMode\0")?;
        let f: unsafe extern "system" fn(*mut GUID) -> u32 = unsafe { std::mem::transmute(f) };
        let mut g = GUID::from_u128(0);
        (unsafe { f(&mut g) } == ERROR_SUCCESS).then_some(g)
    }
    fn set_mode(g: &GUID) -> Res<()> {
        let f = mode_fn(b"PowerSetUserConfiguredACPowerMode\0").ok_or("Windows не умеет менять режим питания")?;
        let f: unsafe extern "system" fn(*const GUID) -> u32 = unsafe { std::mem::transmute(f) };
        check(unsafe { f(g) }).map_err(|e| format!("Режим питания Windows: {e}"))
    }

    static ENDING: AtomicBool = AtomicBool::new(false);
    static ON_END: Mutex<Option<Box<dyn FnOnce() + Send>>> = Mutex::new(None);

    unsafe extern "system" fn end_proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        if msg == WM_ENDSESSION && w != 0 {
            // Запускать программы уже поздно, а лимит видеокарты и сам не переживёт перезагрузку.
            ENDING.store(true, Relaxed);
            let f = ON_END.lock().ok().and_then(|mut f| f.take());
            if let Some(f) = f {
                f();
            }
            return 0;
        }
        unsafe { DefWindowProcW(h, msg, w, l) }
    }

    /// Сеанс кончается: запускать программы уже поздно.
    pub fn ending() {
        ENDING.store(true, Relaxed);
    }

    /// Windows выключается или человек выходит из системы. Окно программы об этом не узнаёт, поэтому держим своё, невидимое.
    pub fn on_session_end(f: impl FnOnce() + Send + 'static) {
        *ON_END.lock().unwrap() = Some(Box::new(f));
        let run = || unsafe {
            let name: Vec<u16> = "TyagaSessionEnd\0".encode_utf16().collect();
            let class = WNDCLASSW { lpfnWndProc: Some(end_proc), lpszClassName: name.as_ptr(), ..std::mem::zeroed() };
            RegisterClassW(&class);
            let h = CreateWindowExW(0, name.as_ptr(), name.as_ptr(), 0, 0, 0, 0, 0, null_mut(), null_mut(), null_mut(), null_mut());
            let mut m: MSG = std::mem::zeroed();
            while !h.is_null() && GetMessageW(&mut m, null_mut(), 0, 0) > 0 {
                DispatchMessageW(&m);
            }
        };
        let _ = std::thread::Builder::new().name("session".into()).spawn(run);
    }

    pub fn gpus() -> Vec<Gpu> {
        if ENDING.load(Relaxed) {
            return vec![];
        }
        let out = system("nvidia-smi.exe").args([GPU_QUERY, "--format=csv,noheader,nounits"]).output();
        out.map(|o| parse_gpus(&String::from_utf8_lossy(&o.stdout))).unwrap_or_default()
    }

    /// Режим эффективности из Диспетчера задач: экономные частоты и ядра плюс самый низкий приоритет.
    pub fn efficiency(pid: u32, undo: Option<u32>) -> Res<u32> {
        unsafe {
            let h = OpenProcess(PROCESS_SET_INFORMATION | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if h.is_null() {
                return Err(last_error());
            }
            // Самый низкий приоритет почти наверняка остался от нас самих, если «Тягу» закрыли аварийно.
            let was = match GetPriorityClass(h) {
                0 | IDLE_PRIORITY_CLASS => NORMAL_PRIORITY_CLASS,
                c => c,
            };
            // Нулевая маска возвращает решение самой Windows.
            let throttle = |bit: u32| {
                let st = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: bit, StateMask: bit };
                let size = size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32;
                SetProcessInformation(h, ProcessPowerThrottling, (&raw const st).cast(), size) != 0
            };
            let ok = throttle(if undo.is_none() { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 })
                && SetPriorityClass(h, undo.unwrap_or(IDLE_PRIORITY_CLASS)) != 0;
            let res = ok.then_some(was).ok_or_else(last_error);
            if !ok && undo.is_none() {
                // Включилось наполовину: вернуть потом было бы некому.
                throttle(0);
            }
            CloseHandle(h);
            res
        }
    }

    pub struct Real;
    impl Power for Real {
        fn scheme(&mut self) -> Option<String> {
            active().map(|g| guid_text(&g))
        }
        fn exists(&mut self, scheme: &str) -> bool {
            plan_guids().iter().any(|g| guid_text(g) == scheme)
        }
        fn activate(&mut self, scheme: &str) -> Res<()> {
            super::super::set_plan(scheme)
        }
        fn read(&mut self, scheme: &str, k: Knob) -> Option<u32> {
            read(&guid(scheme)?, knob(k))
        }
        fn write(&mut self, scheme: &str, k: Knob, v: u32) -> Res<()> {
            write(&guid(scheme).ok_or("Такого плана питания больше нет")?, knob(k), v)
        }
        fn mode(&mut self) -> Option<String> {
            mode().map(|g| guid_text(&g))
        }
        fn set_mode(&mut self, m: &str) -> Res<()> {
            set_mode(&guid(m).ok_or("Неизвестный режим питания")?)
        }
        fn gpus(&mut self) -> Vec<Gpu> {
            gpus()
        }
        fn set_gpu(&mut self, id: &str, watts: f32) -> Res<()> {
            run(system("nvidia-smi.exe").args(["-i", id, "-pl", &format!("{watts:.2}")]))
                .map_err(|_| "Видеокарта не приняла новый лимит мощности".into())
        }
        fn load(&mut self) -> Res<Backup> {
            Backup::load()
        }
        fn save(&mut self, b: &Backup) -> Res<()> {
            b.save()
        }
    }
}

#[cfg(not(windows))]
pub use demo::*;
#[cfg(not(windows))]
mod demo {
    use super::*;

    const DEMO: &str = "В демо-режиме система не меняется";

    pub fn timers() -> [Option<u32>; 3] {
        [Some(600), Some(1800), Some(1200)]
    }
    pub fn set_timer(_: Timer, _: u32) -> Res<()> {
        Err(DEMO.into())
    }
    pub fn gpus() -> Vec<Gpu> {
        parse_gpus("GPU-demo, 220.00, 220.00, 100.00, 245.00, NVIDIA GeForce RTX 4070 SUPER")
    }
    pub fn efficiency(_: u32, _: Option<u32>) -> Res<u32> {
        Err(DEMO.into())
    }
    pub fn on_session_end(_: impl FnOnce() + Send + 'static) {}

    pub struct Real;
    impl Power for Real {
        fn scheme(&mut self) -> Option<String> {
            None
        }
        fn exists(&mut self, _: &str) -> bool {
            false
        }
        fn activate(&mut self, _: &str) -> Res<()> {
            Err(DEMO.into())
        }
        fn read(&mut self, _: &str, _: Knob) -> Option<u32> {
            None
        }
        fn write(&mut self, _: &str, _: Knob, _: u32) -> Res<()> {
            Err(DEMO.into())
        }
        fn mode(&mut self) -> Option<String> {
            None
        }
        fn set_mode(&mut self, _: &str) -> Res<()> {
            Err(DEMO.into())
        }
        fn gpus(&mut self) -> Vec<Gpu> {
            vec![]
        }
        fn set_gpu(&mut self, _: &str, _: f32) -> Res<()> {
            Err(DEMO.into())
        }
        fn load(&mut self) -> Res<Backup> {
            Backup::load()
        }
        fn save(&mut self, b: &Backup) -> Res<()> {
            b.save()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::{Arc, Mutex};

    /// Своя экономия, где человек сам ограничил и карту.
    const LIGHT: Eco = Eco { gpu: 85, ..Eco::LIGHT };
    const STRONG: Eco = Eco { gpu: 70, ..Eco::STRONG };

    #[test]
    fn ready_modes_leave_the_card_alone() {
        let mut f = fake();
        for e in [Eco::LIGHT, Eco::STRONG] {
            stay(&mut f, Some(&e)).unwrap();
            assert_eq!((f.gpus[0].limit, f.file.gpus.len()), (210.5, 0));
        }
    }

    #[derive(Clone, Default)]
    struct Fake {
        now: String,
        plans: BTreeMap<String, BTreeMap<Knob, u32>>,
        gpus: Vec<Gpu>,
        file: Backup,
        no_disk: bool,
        /// Файл есть, но прочитать его не вышло.
        unreadable: bool,
        mode: Option<String>,
        /// Настройка, запись которой Windows не даёт.
        locked: Option<Knob>,
        log: Vec<String>,
    }

    fn fake() -> Fake {
        let v = |max, boost, epp, pcie| {
            BTreeMap::from([(Knob::CpuMax, max), (Knob::Boost, boost), (Knob::Epp, epp), (Knob::Pcie, pcie)])
        };
        Fake {
            now: "a".into(),
            plans: BTreeMap::from([("a".into(), v(100, 2, 33, 1)), ("b".into(), v(99, 1, 0, 0))]),
            gpus: parse_gpus("GPU-1, 210.50, 220.00, 100.00, 245.00, X"),
            ..Default::default()
        }
    }

    impl Power for Fake {
        fn scheme(&mut self) -> Option<String> {
            Some(self.now.clone())
        }
        fn exists(&mut self, s: &str) -> bool {
            self.plans.contains_key(s)
        }
        fn activate(&mut self, s: &str) -> Res<()> {
            self.log.push(format!("on {s}"));
            if !self.plans.contains_key(s) {
                return Err("нет плана".into());
            }
            self.now = s.into();
            Ok(())
        }
        fn read(&mut self, s: &str, k: Knob) -> Option<u32> {
            self.plans.get(s)?.get(&k).copied()
        }
        fn write(&mut self, s: &str, k: Knob, v: u32) -> Res<()> {
            assert!(self.file.plans.contains_key(s), "пишем без сохранённого оригинала");
            if self.locked == Some(k) {
                return Err("заперто".into());
            }
            self.log.push(format!("write {s}"));
            self.plans.get_mut(s).unwrap().insert(k, v);
            Ok(())
        }
        fn mode(&mut self) -> Option<String> {
            self.mode.clone()
        }
        fn set_mode(&mut self, m: &str) -> Res<()> {
            assert!(self.file.mode.is_some(), "меняем режим без записи");
            self.mode = Some(m.into());
            Ok(())
        }
        fn gpus(&mut self) -> Vec<Gpu> {
            self.gpus.clone()
        }
        fn set_gpu(&mut self, id: &str, w: f32) -> Res<()> {
            assert!(self.file.gpus.contains_key(id));
            self.gpus.iter_mut().find(|g| g.id == id).unwrap().limit = w;
            Ok(())
        }
        fn load(&mut self) -> Res<Backup> {
            if self.unreadable {
                return Err("занято".into());
            }
            Ok(self.file.clone())
        }
        fn save(&mut self, b: &Backup) -> Res<()> {
            if self.no_disk {
                return Err("диск".into());
            }
            self.file = b.clone();
            Ok(())
        }
    }

    /// Без смены плана.
    fn stay(f: &mut Fake, eco: Option<&Eco>) -> Res<()> {
        apply(f, &mut None, eco)
    }
    fn to(f: &mut Fake, plan: &str, eco: Option<&Eco>) -> Res<()> {
        apply(f, &mut Some(Go::To(plan.into())), eco)
    }
    fn home(f: &mut Fake) -> Res<()> {
        apply(f, &mut Some(Go::Home), None)
    }

    #[test]
    fn nvidia_answers_are_parsed() {
        let t = "GPU-1, 220.00, 220.00, 100.00, 245.00, NVIDIA GeForce RTX 4070 SUPER\r\nGPU-2, [N/A], [N/A], [N/A], [N/A], GeForce MX150\nGPU-3, 75.0, 75, 60, 80, Quadro, Special\n";
        let g = parse_gpus(t);
        assert_eq!(g.len(), 2);
        assert_eq!((g[0].limit, g[0].default, g[0].min, g[0].max), (220.0, 220.0, 100.0, 245.0));
        assert_eq!(g[1].name, "Quadro, Special");
        assert!(parse_gpus("").is_empty());
        assert!(parse_gpus("NVIDIA-SMI has failed because it couldn't communicate with the NVIDIA driver.").is_empty());
    }

    #[test]
    fn gpu_limit_stays_inside_card_range() {
        let g = Gpu { id: "GPU-1".into(), name: String::new(), limit: 220.0, default: 220.0, min: 180.5, max: 245.0 };
        assert_eq!(LIGHT.gpu_watts(&g, 220.0), 187.0);
        assert_eq!(STRONG.gpu_watts(&g, 220.0), 181.0);
        // Человек уже ограничил карту сильнее нас: не повышаем.
        assert_eq!(LIGHT.gpu_watts(&g, 182.0), 182.0);
        assert_eq!(Eco { gpu: 100, ..LIGHT }.gpu_watts(&g, 210.5), 210.5);
    }

    #[test]
    fn off_brings_back_exact_originals() {
        let mut f = fake();
        let clean = f.clone();
        stay(&mut f, Some(&LIGHT)).unwrap();
        assert_eq!(f.plans["a"][&Knob::Boost], 0);
        assert_eq!(f.gpus[0].limit, 187.0);
        let kept = f.file.clone();
        stay(&mut f, Some(&STRONG)).unwrap();
        assert_eq!(f.file, kept, "оригиналы не перезаписываются");
        assert_eq!(f.plans["a"][&Knob::CpuMax], 70);
        stay(&mut f, Some(&Eco { boost: true, pcie: false, gpu: 100, ..LIGHT })).unwrap();
        assert_eq!((f.plans["a"][&Knob::Boost], f.plans["a"][&Knob::Pcie], f.gpus[0].limit), (2, 1, 210.5));
        stay(&mut f, None).unwrap();
        assert_eq!((&f.plans, &f.gpus), (&clean.plans, &clean.gpus));
        assert!(f.file.is_empty());
    }

    #[test]
    fn plan_switch_restores_the_old_plan_first() {
        let mut f = fake();
        let clean = f.clone();
        stay(&mut f, Some(&Eco::STRONG)).unwrap();
        f.log.clear();
        to(&mut f, "b", Some(&Eco::STRONG)).unwrap();
        let on = f.log.iter().position(|l| l == "on b").unwrap();
        assert!(on > 0 && f.log[..on].iter().all(|l| l == "write a"));
        assert_eq!((&f.plans["a"], f.plans["b"][&Knob::CpuMax]), (&clean.plans["a"], 70));
        // То же, если план сменили в самой Windows.
        f.now = "a".into();
        stay(&mut f, Some(&Eco::STRONG)).unwrap();
        assert_eq!((&f.plans["b"], f.plans["a"][&Knob::CpuMax]), (&clean.plans["b"], 70));
        stay(&mut f, None).unwrap();
        assert_eq!((&f.plans, &f.gpus), (&clean.plans, &clean.gpus));
    }

    #[test]
    fn nothing_changes_without_backup_or_need() {
        let mut f = fake();
        let clean = f.clone();
        f.no_disk = true;
        assert!(stay(&mut f, Some(&Eco::LIGHT)).is_err());
        assert_eq!((&f.plans, &f.gpus), (&clean.plans, &clean.gpus));
        let mut f = fake();
        stay(&mut f, None).unwrap();
        assert!(f.log.is_empty());
    }

    #[test]
    fn locked_setting_and_deleted_plan_are_not_fatal() {
        let mut f = fake();
        f.locked = Some(Knob::Boost);
        assert!(stay(&mut f, Some(&LIGHT)).is_err());
        assert_eq!((f.plans["a"][&Knob::Epp], f.gpus[0].limit), (60, 187.0));
        stay(&mut f, None).unwrap();
        assert!(f.file.is_empty());
        to(&mut f, "b", None).unwrap();
        f.locked = None;
        stay(&mut f, Some(&LIGHT)).unwrap();
        f.plans.remove("b");
        f.now = "a".into();
        stay(&mut f, None).unwrap();
        assert!(f.file.is_empty());
        assert!(to(&mut f, "нет", Some(&LIGHT)).is_err());
        assert_eq!(f.plans["a"][&Knob::Boost], 0, "экономия работает и без нового плана");
    }

    #[test]
    fn preset_plan_returns_home_in_any_order() {
        // Два пресета подряд: дом остаётся первым.
        let mut f = fake();
        let clean = f.clone();
        f.plans.insert("c".into(), clean.plans["a"].clone());
        to(&mut f, "b", Some(&Eco::STRONG)).unwrap();
        to(&mut f, "c", Some(&Eco::STRONG)).unwrap();
        assert_eq!((f.now.as_str(), f.file.home.as_deref()), ("c", Some("a")));
        home(&mut f).unwrap();
        assert_eq!((f.now.as_str(), &f.plans["a"], &f.plans["b"], &f.gpus), ("a", &clean.plans["a"], &clean.plans["b"], &clean.gpus));
        assert!(f.file.is_empty());

        // Человек сам сменил план в Windows: возвращать его на старый нельзя.
        to(&mut f, "b", None).unwrap();
        f.now = "c".into();
        stay(&mut f, None).unwrap();
        home(&mut f).unwrap();
        assert_eq!((f.now.as_str(), f.file.is_empty()), ("c", true));

        // То же, но сменил он его, пока «Тяга» не работала.
        to(&mut f, "b", None).unwrap();
        f.now = "a".into();
        to(&mut f, "b", None).unwrap();
        assert_eq!(f.file.home.as_deref(), Some("a"));

        // Пресет с планом человека: мы уже дома.
        to(&mut f, "a", None).unwrap();
        assert!(f.file.is_empty());

        // План человека удалили, пока работал наш.
        to(&mut f, "b", Some(&Eco::LIGHT)).unwrap();
        f.plans.remove("a");
        home(&mut f).unwrap();
        assert_eq!((f.now.as_str(), &f.plans["b"], f.file.is_empty()), ("b", &clean.plans["b"], true));
    }

    #[test]
    fn crash_is_picked_up_by_the_next_start() {
        let mut f = fake();
        let clean = f.clone();
        to(&mut f, "b", Some(&Eco::STRONG)).unwrap();
        // Упали, запустились с теми же настройками, упали снова, запустились с выключенной экономией и пресетом без плана.
        let kept = f.file.clone();
        to(&mut f, "b", Some(&Eco::STRONG)).unwrap();
        assert_eq!(f.file, kept);
        home(&mut f).unwrap();
        assert_eq!((&f.now, &f.plans, &f.gpus), (&clean.now, &clean.plans, &clean.gpus));
        // Обрыв между записью файла и включением плана.
        f.file.home = Some("a".into());
        f.file.ours = Some("b".into());
        home(&mut f).unwrap();
        assert_eq!((f.now.as_str(), f.file.is_empty()), ("a", true));
    }

    #[test]
    fn unreadable_backup_blocks_changes_and_keeps_the_wish() {
        let mut f = fake();
        let clean = f.clone();
        f.unreadable = true;
        let mut go = Some(Go::To("b".into()));
        assert!(apply(&mut f, &mut go, Some(&Eco::LIGHT)).is_err());
        assert_eq!((&f.plans, &f.now, f.log.len()), (&clean.plans, &clean.now, 0));
        f.unreadable = false;
        apply(&mut f, &mut go, Some(&Eco::LIGHT)).unwrap();
        assert_eq!((f.now.as_str(), go), ("b", None));
    }

    #[test]
    fn silent_driver_does_not_lose_the_card_limit() {
        let mut f = fake();
        stay(&mut f, Some(&LIGHT)).unwrap();
        let card = std::mem::take(&mut f.gpus);
        stay(&mut f, None).unwrap();
        assert_eq!(f.file.gpus["GPU-1"], 210.5);
        f.gpus = card;
        stay(&mut f, None).unwrap();
        assert_eq!((f.gpus[0].limit, f.file.is_empty()), (210.5, true));
    }

    #[test]
    fn power_mode_does_not_override_eco() {
        const FAST: &str = "ded574b5-45a0-4f42-8737-46345c09c238";
        let mut f = Fake { mode: Some(FAST.into()), ..fake() };
        stay(&mut f, Some(&Eco::LIGHT)).unwrap();
        assert_eq!(f.mode.as_deref(), Some(MODE_BALANCED));
        stay(&mut f, None).unwrap();
        assert_eq!((f.mode.as_deref(), f.file.is_empty()), (Some(FAST), true));
        // Человек при включённой экономии выбрал другой режим: оставляем его выбор.
        stay(&mut f, Some(&Eco::LIGHT)).unwrap();
        f.mode = Some(MODE_EFFICIENT.into());
        stay(&mut f, None).unwrap();
        assert_eq!((f.mode.as_deref(), f.file.is_empty()), (Some(MODE_EFFICIENT), true));
        // Экономный режим экономнее нашего, его не трогаем.
        stay(&mut f, Some(&Eco::LIGHT)).unwrap();
        assert_eq!((f.mode.as_deref(), &f.file.mode), (Some(MODE_EFFICIENT), &None));
    }

    #[test]
    fn old_backup_learns_new_settings() {
        let mut f = fake();
        f.plans.get_mut("a").unwrap().insert(Knob::CpuMin, 100);
        let clean = f.clone();
        f.file = serde_json::from_str(r#"{"plans":{"a":{"CpuMax":100,"Boost":2}},"gpus":{}}"#).unwrap();
        f.plans.get_mut("a").unwrap().insert(Knob::CpuMax, 70);
        stay(&mut f, Some(&Eco::LIGHT)).unwrap();
        assert_eq!((f.file.plans["a"][&Knob::CpuMax], f.plans["a"][&Knob::CpuMin]), (100, 5));
        stay(&mut f, None).unwrap();
        assert_eq!(f.plans, clean.plans);
    }

    #[test]
    fn auto_waits_for_real_load_and_for_real_calm() {
        let mut a = Auto::default();
        let mut run = |cpu, gpu, secs: u32| (0..secs).map(|_| a.step(cpu, cpu, gpu, 1.0)).collect::<Vec<_>>();
        assert!(run(8.0, 10.0, 300).iter().all(|b| !b), "просмотр страниц");
        assert!(!run(100.0, 0.0, 1)[0], "секундный всплеск");
        run(5.0, 5.0, 30);
        let game = run(30.0, 97.0, 600);
        let start = game.iter().position(|b| *b).unwrap();
        assert!((1..6).contains(&start) && game[start..].iter().all(|b| *b));
        assert!(run(10.0, 5.0, 25).iter().all(|b| *b), "экран загрузки");
        assert!(run(30.0, 97.0, 60).iter().all(|b| *b));
        let after = run(5.0, 5.0, 200);
        let end = after.iter().position(|b| !b).unwrap();
        assert!((30..120).contains(&end) && after[end..].iter().all(|b| !b));
        // Нагрузка у самого порога не должна дёргать план туда-сюда.
        let edge: Vec<bool> = (0..600).flat_map(|i| run(if i % 2 == 0 { 55.0 } else { 20.0 }, 0.0, 3)).collect();
        assert!(edge.windows(2).filter(|w| w[0] != w[1]).count() <= 1);
        assert!(!Auto::default().step(f32::NAN, 0.0, 0.0, 1.0));
        let mut a = Auto::default();
        assert!((0..10).any(|_| a.step(9.0, 100.0, 3.0, 1.0)), "занято одно ядро");
    }

    #[test]
    fn wish_follows_preset_then_load() {
        let w = |p, auto, busy| wish(p, EcoMode::Strong, Eco::LIGHT, auto, busy);
        assert_eq!(w(None, false, true), Some(Eco::STRONG));
        assert_eq!(w(None, true, false), Some(Eco { gpu: 100, ..Eco::STRONG }));
        assert_eq!(w(None, true, true), None);
        assert_eq!(w(Some(EcoMode::Light), true, true), Some(Eco::LIGHT));
        assert_eq!(w(Some(EcoMode::Off), true, false), None);
    }

    #[test]
    fn backup_survives_json() {
        let mut f = fake();
        stay(&mut f, Some(&Eco::LIGHT)).unwrap();
        let back: Backup = serde_json::from_str(&serde_json::to_string(&f.file).unwrap()).unwrap();
        assert_eq!(back, f.file);
    }

    #[derive(Clone)]
    struct Shared(Arc<Mutex<Fake>>);
    impl Power for Shared {
        fn scheme(&mut self) -> Option<String> { self.0.lock().unwrap().scheme() }
        fn exists(&mut self, s: &str) -> bool { self.0.lock().unwrap().exists(s) }
        fn activate(&mut self, s: &str) -> Res<()> { self.0.lock().unwrap().activate(s) }
        fn read(&mut self, s: &str, k: Knob) -> Option<u32> { self.0.lock().unwrap().read(s, k) }
        fn write(&mut self, s: &str, k: Knob, v: u32) -> Res<()> { self.0.lock().unwrap().write(s, k, v) }
        fn mode(&mut self) -> Option<String> { self.0.lock().unwrap().mode() }
        fn set_mode(&mut self, m: &str) -> Res<()> { self.0.lock().unwrap().set_mode(m) }
        fn gpus(&mut self) -> Vec<Gpu> { self.0.lock().unwrap().gpus() }
        fn set_gpu(&mut self, id: &str, w: f32) -> Res<()> { self.0.lock().unwrap().set_gpu(id, w) }
        fn load(&mut self) -> Res<Backup> { self.0.lock().unwrap().load() }
        fn save(&mut self, b: &Backup) -> Res<()> { self.0.lock().unwrap().save(b) }
    }

    #[test]
    fn keeper_applies_the_last_wish_and_cleans_up_on_exit() {
        let s = Shared(Arc::new(Mutex::new(fake())));
        let mut k = Keeper::start(s.clone(), |e| panic!("{e}"));
        k.want(Want { plan: Some("b".into()), eco: None });
        k.want(Want { plan: Some("b".into()), eco: Some(Eco::STRONG) });
        let t = Instant::now();
        while s.0.lock().unwrap().plans["b"][&Knob::CpuMax] != 70 {
            assert!(t.elapsed() < Duration::from_secs(5), "последнее пожелание не применилось");
            std::thread::sleep(Duration::from_millis(5));
        }
        k.close().wait(Duration::from_secs(5));
        let (f, clean) = (s.0.lock().unwrap(), fake());
        assert_eq!((&f.now, &f.plans, &f.gpus), (&clean.now, &clean.plans, &clean.gpus));
        assert!(f.file.is_empty());
    }

    #[test]
    fn keeper_returns_home_when_preset_has_no_plan() {
        let s = Shared(Arc::new(Mutex::new(fake())));
        let mut k = Keeper::start(s.clone(), |e| panic!("{e}"));
        for (plan, now) in [(Some("b"), "b"), (None, "a")] {
            k.want(Want { plan: plan.map(Into::into), eco: None });
            let t = Instant::now();
            while s.0.lock().unwrap().now != now {
                assert!(t.elapsed() < Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn hidden_window_hears_the_shutdown() {
        use windows_sys::Win32::UI::WindowsAndMessaging::*;
        let heard = Arc::new(Mutex::new(0));
        let h = heard.clone();
        on_session_end(move || *h.lock().unwrap() += 1);
        let name: Vec<u16> = "TyagaSessionEnd\0".encode_utf16().collect();
        let t = Instant::now();
        let w = loop {
            let w = unsafe { FindWindowW(name.as_ptr(), std::ptr::null()) };
            if !w.is_null() {
                break w;
            }
            assert!(t.elapsed() < Duration::from_secs(5), "окно не появилось");
            std::thread::sleep(Duration::from_millis(20));
        };
        let send = |msg, w_: usize| unsafe { SendMessageW(w, msg, w_, 0) };
        assert_eq!(send(WM_QUERYENDSESSION, 0), 1, "выключению не мешаем");
        // Ноль значит, что выключение отменили.
        send(WM_ENDSESSION, 0);
        assert_eq!(*heard.lock().unwrap(), 0);
        send(WM_ENDSESSION, 1);
        send(WM_ENDSESSION, 1);
        assert_eq!(*heard.lock().unwrap(), 1);
    }

    /// Настоящая запись в план. Только на одноразовой машине сборки: на живом ПК тест ничего не меняет.
    #[cfg(windows)]
    #[test]
    fn real_plan_survives_a_round_trip() {
        if std::env::var_os("GITHUB_ACTIONS").is_none() {
            return;
        }
        let mut hw = Real;
        let plan = hw.scheme().expect("Windows не назвала план");
        let look = |hw: &mut Real| (hw.scheme(), KNOBS.map(|k| hw.read(&plan, k)), hw.mode());
        let was = look(&mut hw);
        println!("до: {was:?}");
        assert!(was.1[0].is_some());
        apply(&mut hw, &mut None, Some(&Eco::STRONG)).unwrap();
        let eco = look(&mut hw);
        println!("экономия: {eco:?}");
        assert_eq!(eco.1[0], Some(70.min(was.1[0].unwrap())));
        apply(&mut hw, &mut Some(Go::Home), None).unwrap();
        assert_eq!(look(&mut hw), was);
        assert!(Backup::load().unwrap().is_empty());
    }

    #[test]
    fn apps_are_slowed_once_and_released() {
        let calls = RefCell::new(vec![]);
        let set = |pid, undo| {
            calls.borrow_mut().push((pid, undo));
            if pid == 9 { Err("нет".to_string()) } else { Ok(32) }
        };
        let procs = [(1, 5, "Discord.exe".to_string()), (2, 5, "svchost.exe".into()), (3, 5, "game.exe".into()), (9, 5, "locked.exe".into())];
        let list = ["discord.exe".to_string(), "svchost.exe".into(), "locked.exe".into()];
        let mut a = Apps::default();
        assert!(a.sync(&list, &procs, set).is_err());
        assert!(a.sync(&list, &procs, set).is_ok());
        assert_eq!(calls.take(), [(1, None), (9, None)]);
        // Тот же номер у нового процесса: это уже другая программа.
        let next = [(1, 6, "Discord.exe".to_string())];
        a.sync(&list, &next, set).unwrap();
        a.sync(&[], &next, set).unwrap();
        assert_eq!(calls.take(), [(1, None), (1, Some(32))]);
        assert!(a.is_empty());
    }
}
