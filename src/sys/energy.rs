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
    pub const LIGHT: Eco = Eco { cpu_max: 100, boost: false, epp: 60, pcie: true, gpu: 85 };
    pub const STRONG: Eco = Eco { cpu_max: 70, boost: false, epp: 90, pcie: true, gpu: 70 };

    pub fn repaired(self) -> Self {
        Self { cpu_max: self.cpu_max.clamp(30, 100), epp: self.epp.min(100), gpu: self.gpu.clamp(40, 100), ..self }
    }

    /// Что записать в план. Экономия никогда не делает прожорливее, чем было у человека.
    fn knob(&self, k: Knob, was: u32) -> u32 {
        match k {
            Knob::CpuMax | Knob::CpuMax1 => self.cpu_max.min(was),
            Knob::Boost => if self.boost { was } else { 0 },
            Knob::Epp | Knob::Epp1 => self.epp.max(was),
            Knob::Pcie => if self.pcie { 2 } else { was },
        }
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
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
}
const KNOBS: [Knob; 6] = [Knob::CpuMax, Knob::CpuMax1, Knob::Boost, Knob::Epp, Knob::Epp1, Knob::Pcie];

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
}

impl Backup {
    fn is_empty(&self) -> bool {
        self.plans.is_empty() && self.gpus.is_empty()
    }
    fn load() -> Res<Self> {
        let path = Config::dir().join("power_backup.json");
        let Ok(text) = std::fs::read_to_string(&path) else { return Ok(Self::default()) };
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

/// Приводит систему к нужному виду: сначала план, потом экономия. `plan` задан, только если его пора сменить.
pub fn apply(hw: &mut dyn Power, plan: Option<&str>, eco: Option<&Eco>) -> Res<()> {
    let mut err = None;
    let mut b = hw.load().unwrap_or_else(|e| {
        err = Some(e);
        Backup::default()
    });
    let mut touched = false;
    if let Some(p) = plan
        && hw.scheme().as_deref() != Some(p)
    {
        // Старый план покидаем таким, каким он был до нас.
        touched |= restore_plans(hw, &mut b, Some(p), &mut err);
        first(&mut err, hw.activate(p).map_err(|e| format!("План питания: {e}")));
    }
    let Some(now) = hw.scheme() else { return Err(err.unwrap_or("Windows не сообщила текущий план питания".into())) };
    touched |= restore_plans(hw, &mut b, eco.map(|_| now.as_str()), &mut err);

    let limits_gpu = eco.is_some_and(|e| e.gpu < 100);
    let gpus = if limits_gpu || !b.gpus.is_empty() { hw.gpus() } else { vec![] };
    if let Some(eco) = eco {
        let before = b.clone();
        if !b.plans.contains_key(&now) {
            let values = KNOBS.iter().filter_map(|k| hw.read(&now, *k).map(|v| (*k, v))).collect();
            b.plans.insert(now.clone(), values);
        }
        if limits_gpu {
            for g in &gpus {
                b.gpus.entry(g.id.clone()).or_insert(g.limit);
            }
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
    }
    if touched {
        // Записанное начинает действовать только после повторного включения плана.
        first(&mut err, hw.activate(&now));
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
    // Лимит живёт до перезагрузки, так что вынутую карту восстанавливать незачем.
    left.retain(|id, _| gpus.iter().any(|g| g.id == *id));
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

impl Keeper {
    pub fn start(mut hw: impl Power + Send + 'static, say: impl Fn(String) + Send + 'static) -> Self {
        let (tx, rx) = channel::<Want>();
        let run = move || {
            let (mut last, mut on) = (Want::default(), None);
            loop {
                let mut got = match rx.recv_timeout(Duration::from_secs(5)) {
                    Ok(w) => Some(w),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                };
                got = rx.try_iter().last().or(got);
                let r = if let Some(w) = got {
                    // Тот же план второй раз не включаем: человек мог сменить его сам.
                    let plan = w.plan.clone().filter(|_| w.plan != last.plan);
                    last = w;
                    apply(&mut hw, plan.as_deref(), last.eco.as_ref())
                } else if last.eco.is_some() && hw.scheme() != on {
                    // План сменили в самой Windows: экономия переезжает следом.
                    apply(&mut hw, None, last.eco.as_ref())
                } else {
                    continue;
                };
                on = hw.scheme();
                if let Err(e) = r {
                    say(e);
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
    /// Даёт закончить начатое, но выход из программы надолго не держит.
    pub fn finish(self, limit: Duration) {
        drop(self.tx);
        let t = Instant::now();
        while !self.thread.is_finished() && t.elapsed() < limit {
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
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_SUCCESS, LocalFree};
    use windows_sys::Win32::System::Power::*;
    use windows_sys::Win32::System::Threading::*;
    use windows_sys::core::GUID;

    const CPU: GUID = GUID::from_u128(0x54533251_82be_4824_96c1_47b60b740d00);
    const CPU_MAX: GUID = GUID::from_u128(0xbc5038f7_23e0_4960_96da_33abaf5935ec);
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

    pub fn gpus() -> Vec<Gpu> {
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
            let bit = if undo.is_none() { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 };
            let st = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: bit, StateMask: bit };
            let size = size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32;
            let ok = SetProcessInformation(h, ProcessPowerThrottling, (&raw const st).cast(), size) != 0
                && SetPriorityClass(h, undo.unwrap_or(IDLE_PRIORITY_CLASS)) != 0;
            let res = ok.then_some(was).ok_or_else(last_error);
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

    #[derive(Clone, Default)]
    struct Fake {
        now: String,
        plans: BTreeMap<String, BTreeMap<Knob, u32>>,
        gpus: Vec<Gpu>,
        file: Backup,
        no_disk: bool,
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
        fn gpus(&mut self) -> Vec<Gpu> {
            self.gpus.clone()
        }
        fn set_gpu(&mut self, id: &str, w: f32) -> Res<()> {
            assert!(self.file.gpus.contains_key(id));
            self.gpus.iter_mut().find(|g| g.id == id).unwrap().limit = w;
            Ok(())
        }
        fn load(&mut self) -> Res<Backup> {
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
        assert_eq!(Eco::LIGHT.gpu_watts(&g, 220.0), 187.0);
        assert_eq!(Eco::STRONG.gpu_watts(&g, 220.0), 181.0);
        // Человек уже ограничил карту сильнее нас: не повышаем.
        assert_eq!(Eco::LIGHT.gpu_watts(&g, 182.0), 182.0);
        assert_eq!(Eco { gpu: 100, ..Eco::LIGHT }.gpu_watts(&g, 210.5), 210.5);
    }

    #[test]
    fn off_brings_back_exact_originals() {
        let mut f = fake();
        let clean = f.clone();
        apply(&mut f, None, Some(&Eco::LIGHT)).unwrap();
        assert_eq!(f.plans["a"][&Knob::Boost], 0);
        assert_eq!(f.gpus[0].limit, 187.0);
        let kept = f.file.clone();
        apply(&mut f, None, Some(&Eco::STRONG)).unwrap();
        assert_eq!(f.file, kept, "оригиналы не перезаписываются");
        assert_eq!(f.plans["a"][&Knob::CpuMax], 70);
        apply(&mut f, None, Some(&Eco { boost: true, pcie: false, gpu: 100, ..Eco::LIGHT })).unwrap();
        assert_eq!((f.plans["a"][&Knob::Boost], f.plans["a"][&Knob::Pcie], f.gpus[0].limit), (2, 1, 210.5));
        apply(&mut f, None, None).unwrap();
        assert_eq!((&f.plans, &f.gpus), (&clean.plans, &clean.gpus));
        assert!(f.file.is_empty());
    }

    #[test]
    fn plan_switch_restores_the_old_plan_first() {
        let mut f = fake();
        let clean = f.clone();
        apply(&mut f, None, Some(&Eco::STRONG)).unwrap();
        f.log.clear();
        apply(&mut f, Some("b"), Some(&Eco::STRONG)).unwrap();
        let on = f.log.iter().position(|l| l == "on b").unwrap();
        assert!(on > 0 && f.log[..on].iter().all(|l| l == "write a"));
        assert_eq!((&f.plans["a"], f.plans["b"][&Knob::CpuMax]), (&clean.plans["a"], 70));
        // То же, если план сменили в самой Windows.
        f.now = "a".into();
        apply(&mut f, None, Some(&Eco::STRONG)).unwrap();
        assert_eq!((&f.plans["b"], f.plans["a"][&Knob::CpuMax]), (&clean.plans["b"], 70));
        apply(&mut f, None, None).unwrap();
        assert_eq!((&f.plans, &f.gpus), (&clean.plans, &clean.gpus));
    }

    #[test]
    fn nothing_changes_without_backup_or_need() {
        let mut f = fake();
        let clean = f.clone();
        f.no_disk = true;
        assert!(apply(&mut f, None, Some(&Eco::LIGHT)).is_err());
        assert_eq!((&f.plans, &f.gpus), (&clean.plans, &clean.gpus));
        let mut f = fake();
        apply(&mut f, None, None).unwrap();
        assert!(f.log.is_empty());
    }

    #[test]
    fn locked_setting_and_deleted_plan_are_not_fatal() {
        let mut f = fake();
        f.locked = Some(Knob::Boost);
        assert!(apply(&mut f, None, Some(&Eco::LIGHT)).is_err());
        assert_eq!((f.plans["a"][&Knob::Epp], f.gpus[0].limit), (60, 187.0));
        apply(&mut f, None, None).unwrap();
        assert!(f.file.is_empty());
        apply(&mut f, Some("b"), None).unwrap();
        f.locked = None;
        apply(&mut f, None, Some(&Eco::LIGHT)).unwrap();
        f.plans.remove("b");
        f.now = "a".into();
        apply(&mut f, None, None).unwrap();
        assert!(f.file.is_empty());
        assert!(apply(&mut f, Some("нет"), Some(&Eco::LIGHT)).is_err());
        assert_eq!(f.plans["a"][&Knob::Boost], 0, "экономия работает и без нового плана");
    }

    #[test]
    fn backup_survives_json() {
        let mut f = fake();
        apply(&mut f, None, Some(&Eco::LIGHT)).unwrap();
        let back: Backup = serde_json::from_str(&serde_json::to_string(&f.file).unwrap()).unwrap();
        assert_eq!(back, f.file);
    }

    #[test]
    fn keeper_applies_the_last_wish_before_exit() {
        #[derive(Clone)]
        struct Shared(Arc<Mutex<Fake>>);
        impl Power for Shared {
            fn scheme(&mut self) -> Option<String> { self.0.lock().unwrap().scheme() }
            fn exists(&mut self, s: &str) -> bool { self.0.lock().unwrap().exists(s) }
            fn activate(&mut self, s: &str) -> Res<()> { self.0.lock().unwrap().activate(s) }
            fn read(&mut self, s: &str, k: Knob) -> Option<u32> { self.0.lock().unwrap().read(s, k) }
            fn write(&mut self, s: &str, k: Knob, v: u32) -> Res<()> { self.0.lock().unwrap().write(s, k, v) }
            fn gpus(&mut self) -> Vec<Gpu> { self.0.lock().unwrap().gpus() }
            fn set_gpu(&mut self, id: &str, w: f32) -> Res<()> { self.0.lock().unwrap().set_gpu(id, w) }
            fn load(&mut self) -> Res<Backup> { self.0.lock().unwrap().load() }
            fn save(&mut self, b: &Backup) -> Res<()> { self.0.lock().unwrap().save(b) }
        }
        let s = Shared(Arc::new(Mutex::new(fake())));
        let mut k = Keeper::start(s.clone(), |e| panic!("{e}"));
        k.want(Want { plan: Some("b".into()), eco: None });
        k.want(Want { plan: Some("b".into()), eco: Some(Eco::STRONG) });
        k.finish(Duration::from_secs(5));
        let f = s.0.lock().unwrap();
        assert_eq!((f.now.as_str(), f.plans["b"][&Knob::CpuMax]), ("b", 70));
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
