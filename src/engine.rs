//! Фоновый поток: опрос, регулятор, правила, запись настроек. Работает и когда окно спрятано.
use crate::config::{Limits, Config, Fan, Mode, Place};
use crate::control::{Ctx, FanState, Inputs, Learned, Why};
use crate::hw::{Backend, Frame, Link};
use crate::sys::{self, energy};
use crate::beat::{self, Beat};
use crate::laptop::{Chooser, LapWhy, Wish};
use crate::health::{Chip, Health, Trend};
use crate::seek::{self, Seek};
use crate::trial::{Effect, Next, Trial};
use crate::usage::{self, Usage};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant};
use sysinfo::{Disks, Networks, ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

pub const HISTORY: usize = 3600;

#[derive(Clone, Copy, Default)]
pub struct Sample {
    pub cpu: Option<f32>,
    pub gpu: Option<f32>,
    /// Средние обороты в процентах.
    pub fans: f32,
    pub watts: Option<f32>,
}

#[derive(Clone)]
pub struct Proc {
    pub pid: u32,
    pub started: u64,
    pub name: String,
    pub cpu: f32,
    pub mem: u64,
    pub disk: u64,
}

#[derive(Clone)]
pub struct Volume {
    pub mount: String,
    pub name: String,
    pub free: u64,
    pub total: u64,
}

#[derive(Clone)]
pub struct Nic {
    pub name: String,
    pub ip: String,
    pub down: u64,
    pub up: u64,
    pub total_down: u64,
    pub total_up: u64,
}

#[derive(Clone, Default)]
pub struct Info {
    pub cpu: String,
    pub os: String,
    pub cores: usize,
    pub threads: usize,
}

#[derive(Clone, Debug)]
pub struct Calibration {
    pub fan: String,
    pub progress: f32,
}

#[derive(Clone)]
pub struct Live {
    pub link: Link,
    pub frame: Frame,
    pub inputs: Inputs,
    pub history: VecDeque<Sample>,
    pub cores: Vec<f32>,
    pub mhz: u64,
    pub mem: (u64, u64),
    pub procs: Arc<Vec<Proc>>,
    pub volumes: Vec<Volume>,
    pub nics: Vec<Nic>,
    pub info: Info,
    /// Пресет, который работает сейчас, и причина, если его выбрало правило.
    pub preset: String,
    pub reason: Option<String>,
    pub critical: bool,
    /// Почему каждый вентилятор крутится именно так и сколько ступеней нагрузки он изучил.
    pub why: HashMap<String, (Why, usize)>,
    /// Должны крутиться, но стоят.
    pub stalled: Vec<String>,
    /// Когда добавлена последняя точка истории: график едет плавно между точками.
    pub sampled: Instant,
    /// Сколько замеров было всего.
    pub seq: u64,
    pub calibration: Option<Calibration>,
    /// Проверяем всех подряд: какой по счёту сейчас и сколько всего.
    pub calib_queue: Option<(usize, usize)>,
    /// Кого сейчас раскручиваем, чтобы человек узнал его на слух.
    pub spinning: Option<String>,
    /// Замер пользы корпусных: какой по счёту, сколько всего, сколько секунд осталось.
    pub trial: Option<(usize, usize, f32)>,
    /// Поиск кулера процессора: доля сделанного и сколько секунд осталось.
    pub seek: Option<(f32, f32)>,
    pub effects: Option<Vec<Effect>>,
    pub health: [Option<Trend>; 2],
    pub logging: bool,
    pub uptime: u64,
    /// Расход энергии по дням и номер сегодняшнего дня.
    pub usage: Arc<Usage>,
    pub today: i64,
    /// Оценка от розетки, если человек сверил датчики с ваттметром.
    pub wall: Option<f32>,
    /// ПК занят, и общая экономия отступила.
    pub busy: bool,
    /// Чего просим у прошивки ноутбука и почему.
    pub lap: (Wish, LapWhy),
    /// Самые высокие обороты вентиляторов ноутбука, что мы видели.
    pub lap_top: f32,
}

pub enum Cmd {
    Kill { pid: u32, started: u64 },
    Calibrate(String),
    /// Проверить все вентиляторы по очереди.
    CalibrateAll,
    CancelCalibration,
    /// На несколько секунд дать полный ход.
    Spin(String),
    /// Узнать, какой корпусный вентилятор помогает.
    Trial,
    CancelTrial,
    /// Найти по нагреву, какой разъём крутит кулер процессора.
    Seek,
    CancelSeek,
    ForgetEffects,
    /// ПК почистили: сравнивать температуры заново.
    Cleaned,
    RestartSensors,
    /// Снова включить на ноутбуке режим пресета.
    LaptopAgain,
    Log(bool),
    Stop(Sender<()>),
}

pub struct Shared {
    pub cfg: Config,
    pub live: Live,
    /// Последнее, что стоит сказать человеку: текст и признак ошибки.
    pub note: Option<(String, bool)>,
}

#[derive(Clone)]
pub struct Engine {
    shared: Arc<Mutex<Shared>>,
    tx: Sender<Cmd>,
    /// Список процессов нужен не всегда, а стоит он дорого.
    pub want_procs: Arc<AtomicBool>,
}

struct Calib {
    fan: String,
    step: usize,
    secs: f32,
    last: f32,
    rpm: Vec<(f32, f32)>,
    /// Температура процессора в начале и сколько секунд подряд слишком жарко.
    start: Option<f32>,
    hot: f32,
}

impl Calib {
    fn new(fan: String) -> Self {
        Self { fan, step: 0, secs: 0.0, last: -1.0, rpm: vec![], start: None, hot: 0.0 }
    }
}

/// Проверка всех вентиляторов подряд.
#[derive(Default)]
struct Queue {
    left: VecDeque<String>,
    total: usize,
    good: usize,
    /// Имя и причина.
    bad: Vec<(String, String)>,
}

/// Замершие датчики: библиотека при сбое драйвера молча отдаёт прошлые числа.
#[derive(Default)]
struct Frozen {
    seen: Vec<f32>,
    secs: f32,
}

impl Frozen {
    /// Напряжение, частота и ватты процессора дрожат всегда. Если замерло всё сразу, это не показания, а память о них.
    fn check(&mut self, f: &Frame, dt: f32) -> bool {
        let cpu = || f.sensors.iter().filter(|s| s.hw_type == "Cpu" && s.kind != "Load");
        let now: Vec<f32> = cpu().filter_map(|s| s.value).collect();
        let lively = now.len() >= 3 && cpu().any(|s| s.kind == "Clock" || s.kind == "Power");
        self.secs = if lively && now == self.seen { self.secs + dt } else { 0.0 };
        self.seen = now;
        self.secs > 30.0
    }
}

/// Ниже 15% не проверяем: меньше 20% мы вентиляторам и так не даём, а стоящий кулер только греет.
const CALIB_STEPS: [f32; 9] = [100.0, 80.0, 60.0, 50.0, 40.0, 30.0, 25.0, 20.0, 15.0];
/// Столько дают вентиляторы обычного игрового ноутбука на полном ходу.
const LAP_TOP: f32 = 5000.0;
/// Сколько секунд ждать оборотов, прежде чем считать вентилятор вставшим.
const STALL_AFTER: f32 = 10.0;
/// Сколько секунд ждать на каждой ступени: самое меньшее и самое большее.
const CALIB_WAIT: f32 = 4.0;
const CALIB_LIMIT: f32 = 12.0;

impl Live {
    pub fn new(preset: String) -> Self {
        Self {
            link: Link::Starting,
            frame: Frame::default(),
            inputs: Inputs::default(),
            history: VecDeque::new(),
            cores: vec![],
            mhz: 0,
            mem: (0, 1),
            procs: Arc::default(),
            volumes: vec![],
            nics: vec![],
            info: Info::default(),
            preset,
            reason: None,
            critical: false,
            why: HashMap::new(),
            stalled: vec![],
            sampled: Instant::now(),
            seq: 0,
            calibration: None,
            calib_queue: None,
            spinning: None,
            trial: None,
            seek: None,
            effects: None,
            health: [None; 2],
            logging: false,
            uptime: 0,
            usage: Arc::default(),
            today: 0,
            wall: None,
            busy: false,
            lap: Default::default(),
            lap_top: LAP_TOP,
        }
    }
}

impl Engine {
    pub fn start(backend: Box<dyn Backend>, cfg: Config, persist: bool) -> Self {
        let live = Live::new(cfg.active.clone());
        let shared = Arc::new(Mutex::new(Shared { cfg, live, note: None }));
        let (tx, rx) = channel();
        let e = Self { shared, tx, want_procs: Arc::default() };
        if persist {
            let me = e.clone();
            energy::on_session_end(move || me.stop());
        }
        let me = e.clone();
        std::thread::Builder::new().name("engine".into()).spawn(move || {
            let dead = me.clone();
            // Железо возвращает BIOS деструктор, а человеку надо сказать, что температуры на экране уже не живые.
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| Worker::new(me, backend, persist).run(rx))).is_err() {
                let mut g = dead.lock();
                g.live.link = Link::Failed("Внутренняя ошибка, вентиляторы отданы BIOS. Закройте «Тягу» и откройте снова.".into());
                (g.live.inputs.cpu, g.live.inputs.gpu) = (None, None);
            }
        }).unwrap();
        e
    }

    pub fn lock(&self) -> MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }
    /// Отдать вентиляторы BIOS, сохранить настройки, дождаться.
    pub fn stop(&self) {
        let (tx, rx) = channel();
        self.send(Cmd::Stop(tx));
        let _ = rx.recv_timeout(Duration::from_secs(10));
    }
}

struct Worker {
    e: Engine,
    hw: Box<dyn Backend>,
    persist: bool,
    sys: Option<System>,
    nets: Option<Networks>,
    disks: Option<Disks>,
    fans: HashMap<String, FanState>,
    /// Память умного режима, ключ «пресет|вентилятор».
    memory: HashMap<String, Learned>,
    memory_saved: HashMap<String, Learned>,
    running_preset: String,
    /// Секунды, которые вентилятор стоит вопреки команде.
    stall: HashMap<String, f32>,
    sent: HashMap<String, Option<f32>>,
    /// Секунды, которые плата показывает не ту скорость, что мы просили.
    ignored: HashMap<String, f32>,
    /// Кого толкнули и на скольких процентах он тогда стоял.
    nudged: HashMap<String, f32>,
    /// Секунды с прошлого повтора указаний.
    since_send: f32,
    /// Сколько ещё секунд условия необычные и учиться на них нельзя.
    odd: f32,
    frozen: Frozen,
    /// Время с прошлого шага регулятора.
    since_step: f32,
    spin: Option<(String, Instant)>,
    calib: Option<Calib>,
    queue: Option<Queue>,
    trial: Option<Trial>,
    seek: Option<Seek>,
    /// Сколько показаний подряд каналы карты идут с разной скоростью.
    uneven: u32,
    chooser: Chooser,
    games: crate::game::Watch,
    /// Игра, которую узнали сами.
    playing: Option<String>,
    lap_sent: Option<Wish>,
    beat: Beat,
    health: Health,
    last_frame: Option<Instant>,
    saved: Config,
    /// Питание меняет отдельный поток. В демо его нет.
    power: Option<energy::Keeper>,
    eco_apps: energy::Apps,
    usage: Usage,
    meter: usage::Meter,
    auto: energy::Auto,
    /// Для какой своей экономии собраны спокойные замеры.
    calm_of: energy::Eco,
    log: Option<std::fs::File>,
    tick: u64,
}

impl Worker {
    fn new(e: Engine, hw: Box<dyn Backend>, persist: bool) -> Self {
        let saved = e.lock().cfg.clone();
        let memory: HashMap<String, Learned> = std::fs::read(Config::dir().join("learned.json"))
            .ok()
            .filter(|_| persist)
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let me = e.clone();
        let power = persist.then(|| energy::Keeper::start(energy::Real, move |s| me.lock().note = Some((s, true))));
        let today = usage::day_of(&sys::stamp()).unwrap_or(0);
        Self {
            e,
            hw,
            persist,
            sys: System::new().ok(),
            nets: Networks::new_with_refreshed_list().ok(),
            disks: Disks::new_with_refreshed_list().ok(),
            fans: HashMap::new(),
            memory_saved: memory.clone(),
            memory,
            running_preset: String::new(),
            stall: HashMap::new(),
            sent: HashMap::new(),
            ignored: HashMap::new(),
            nudged: HashMap::new(),
            since_send: 0.0,
            odd: 0.0,
            frozen: Frozen::default(),
            since_step: 0.0,
            spin: None,
            calib: None,
            queue: None,
            trial: None,
            seek: None,
            uneven: 0,
            chooser: Chooser::default(),
            games: Default::default(),
            playing: None,
            lap_sent: None,
            beat: Beat::default(),
            health: if persist { Health::load() } else { Health::demo(today) },
            last_frame: None,
            calm_of: saved.eco_custom,
            saved,
            power,
            eco_apps: Default::default(),
            usage: if persist { Usage::load() } else { Usage::demo(today) },
            meter: Default::default(),
            auto: Default::default(),
            log: None,
            tick: 0,
        }
    }

    fn run(mut self, rx: Receiver<Cmd>) {
        self.info();
        let mut next = Instant::now();
        let mut last = Instant::now();
        loop {
            while let Ok(c) = rx.recv_timeout(next.saturating_duration_since(Instant::now())) {
                match c {
                    Cmd::Stop(done) => {
                        self.save();
                        self.save_memory();
                        self.save_usage();
                        // План питания возвращается, пока помощник датчиков прощается с платой.
                        let power = self.power.map(energy::Keeper::close);
                        self.eco_apps.release(energy::efficiency);
                        drop(self.hw);
                        if let Some(p) = power {
                            p.wait(Duration::from_secs(3));
                        }
                        let _ = done.send(());
                        return;
                    }
                    c => self.command(c),
                }
            }
            next = Instant::now() + Duration::from_secs(1);
            // После сна ПК проходит много времени; регулятору такой шаг скармливать нельзя.
            let slept = last.elapsed() > Duration::from_secs(20);
            if slept {
                // Плата забыла указания, а помощник об этом не знает: начинаем с ним заново.
                self.fans.clear();
                self.sent.clear();
                self.lap_sent = None;
                self.calib = None;
                self.queue = None;
                self.trial = None;
                self.seek = None;
                self.hw.restart();
            }
            let dt = last.elapsed().as_secs_f32().clamp(0.2, 3.0);
            last = Instant::now();
            self.system();
            self.hardware(dt);
            self.save();
            if self.tick % 120 == 119 {
                self.save_memory();
                self.save_usage();
            }
            self.tick += 1;
        }
    }

    fn note(&self, text: impl Into<String>, error: bool) {
        self.e.lock().note = Some((text.into(), error));
    }

    fn command(&mut self, c: Cmd) {
        match c {
            Cmd::Kill { pid, started } => {
                let Some(p) = self.sys.as_ref().and_then(|s| s.process(sysinfo::Pid::from_u32(pid))) else {
                    return self.note("Процесс уже закрылся", false);
                };
                let name = p.name().to_string_lossy().to_string();
                // Номер мог достаться другому процессу, пока человек думал.
                if p.start_time() != started || sys::process_is_vital(&name) {
                    return self.note(format!("{name} завершать нельзя"), true);
                }
                match sys::kill(pid) {
                    Ok(()) => self.note(format!("{name} завершён"), false),
                    Err(e) => self.note(format!("{name} не завершён: {e}"), true),
                }
            }
            Cmd::Calibrate(_) | Cmd::CalibrateAll | Cmd::Spin(_) | Cmd::Trial if self.seek.is_some() => self.note("Идёт поиск кулера, дождитесь конца или остановите его", false),
            Cmd::Calibrate(_) | Cmd::CalibrateAll | Cmd::Spin(_) if self.trial.is_some() => self.note("Идёт замер пользы вентиляторов, дождитесь конца или остановите его", false),
            Cmd::Calibrate(fan) => {
                if self.calib.is_some() {
                    return self.note("Проверка уже идёт, дождитесь конца", false);
                }
                // Помпу останавливать нельзя даже на секунды.
                if self.e.lock().cfg.fans.get(&fan).is_none_or(|f| f.place == Place::Pump) {
                    return self.note("Помпу не настраиваем: ей нельзя останавливаться", true);
                }
                self.spin = None;
                self.calib = Some(Calib::new(fan));
            }
            Cmd::CalibrateAll => self.calibrate_all(),
            Cmd::Seek => self.start_seek(),
            Cmd::CancelSeek => self.seek = None,
            Cmd::Trial => self.start_trial(),
            Cmd::CancelTrial => self.trial = None,
            Cmd::ForgetEffects => self.e.lock().live.effects = None,
            Cmd::Cleaned => {
                self.health = Health::default();
                self.save_usage();
            }
            Cmd::CancelCalibration => {
                self.queue = None;
                self.end_calib();
            }
            // Раскрутка испортила бы замер.
            Cmd::Spin(_) if self.calib.is_some() => self.note("Сейчас идёт проверка, раскрутить можно после неё", false),
            Cmd::Spin(fan) => self.spin = Some((fan, Instant::now() + Duration::from_secs(8))),
            Cmd::LaptopAgain => self.lap_sent = None,
            Cmd::RestartSensors => {
                self.sent.clear();
                self.lap_sent = None;
                self.hw.restart();
            }
            Cmd::Log(on) => self.set_log(on),
            Cmd::Stop(_) => unreachable!(),
        }
    }

    fn set_log(&mut self, on: bool) {
        use std::io::Write;
        self.log = None;
        if on {
            let dir = Config::dir().join("logs");
            let path = dir.join(format!("{}.csv", sys::stamp().replace(':', "-")));
            let made = std::fs::create_dir_all(&dir).and_then(|_| std::fs::File::create(&path));
            match made.and_then(|mut f| {
                // BOM, чтобы Excel прочитал кириллицу.
                writeln!(f, "\u{feff}Время;Процессор °C;Видеокарта °C;Процессор %;Видеокарта %;Вентиляторы %").map(|_| f)
            }) {
                Ok(f) => self.log = Some(f),
                Err(e) => self.note(format!("Журнал не создан: {e}"), true),
            }
        }
        self.e.lock().live.logging = self.log.is_some();
    }

    fn info(&mut self) {
        if let Some(s) = &mut self.sys {
            s.refresh_cpu_all();
            let info = Info {
                cpu: s.cpus().first().map(|c| c.brand().trim().to_string()).unwrap_or_default(),
                os: System::long_os_version().unwrap_or_default(),
                cores: System::physical_core_count().unwrap_or(0),
                threads: s.cpus().len(),
            };
            self.e.lock().live.info = info;
        }
    }

    fn system(&mut self) {
        let (rules, eco_apps) = {
            let g = self.e.lock();
            (!g.cfg.app_rules.is_empty() || !g.cfg.eco_apps.is_empty() || !self.eco_apps.is_empty(), g.cfg.eco_apps.clone())
        };
        let procs = self.e.want_procs.load(Relaxed);
        if let Some(s) = &mut self.sys {
            s.refresh_cpu_all();
            s.refresh_memory();
            if (procs || rules) && self.tick % 2 == 0 {
                let mut kind = ProcessRefreshKind::nothing();
                if procs {
                    kind = kind.with_cpu().with_memory().with_disk_usage();
                }
                s.refresh_processes_specifics(ProcessesToUpdate::All, true, kind.with_exe(UpdateKind::Never));
                if self.persist && !(eco_apps.is_empty() && self.eco_apps.is_empty()) {
                    let list = s.processes().values().map(|p| (p.pid().as_u32(), p.start_time(), p.name().to_string_lossy().into())).collect::<Vec<_>>();
                    if let Err(e) = self.eco_apps.sync(&eco_apps, &list, energy::efficiency) {
                        self.e.lock().note = Some((e, true));
                    }
                }
            }
        }
        if let Some(n) = &mut self.nets {
            n.refresh(true);
        }
        if self.tick % 15 == 0
            && let Some(d) = &mut self.disks
        {
            d.refresh(true);
        }

        let mut g = self.e.lock();
        let live = &mut g.live;
        live.uptime = System::uptime().unwrap_or(0);
        if let Some(s) = &self.sys {
            live.cores = s.cpus().iter().map(|c| c.usage()).collect();
            live.mhz = s.cpus().iter().map(|c| c.frequency()).max().unwrap_or(0);
            live.mem = (s.used_memory(), s.total_memory().max(1));
            if live.frame.cpu_load().is_none() {
                live.inputs.cpu_load = s.global_cpu_usage();
            }
            if procs {
                let n = s.cpus().len().max(1) as f32;
                let list = s.processes().values().filter(|p| p.thread_kind().is_none()).map(|p| Proc {
                    pid: p.pid().as_u32(),
                    started: p.start_time(),
                    name: p.name().to_string_lossy().into(),
                    cpu: p.cpu_usage() / n,
                    mem: p.memory(),
                    disk: (p.disk_usage().read_bytes + p.disk_usage().written_bytes) / 2,
                });
                live.procs = Arc::new(list.collect());
            }
        }
        if let Some(n) = &self.nets {
            live.nics = n
                .iter()
                .filter(|(name, d)| d.total_received() > 0 && !name.to_string_lossy().to_lowercase().contains("loopback") && *name != "lo")
                .map(|(name, d)| Nic {
                    name: name.to_string_lossy().into(),
                    ip: d.ip_networks().iter().map(|i| i.addr).find(|a| a.is_ipv4()).map(|a| a.to_string()).unwrap_or_default(),
                    down: d.received(),
                    up: d.transmitted(),
                    total_down: d.total_received(),
                    total_up: d.total_transmitted(),
                })
                .collect();
            live.nics.sort_by_key(|n| std::cmp::Reverse(n.total_down));
        }
        if let Some(d) = &self.disks {
            live.volumes = d
                .iter()
                .filter(|d| d.total_space() > 0)
                .map(|d| Volume {
                    mount: d.mount_point().display().to_string(),
                    name: d.name().to_string_lossy().into(),
                    free: d.available_space(),
                    total: d.total_space(),
                })
                .collect();
        }
    }

    /// Кто сейчас главный: запущенная программа, потом любая игра, потом ночь, потом выбор человека.
    fn choose_preset(&self, cfg: &Config) -> (String, Option<String>) {
        if let Some(s) = &self.sys {
            for r in &cfg.app_rules {
                if cfg.preset(&r.preset).is_some()
                    && !r.exe.is_empty()
                    && s.processes().values().any(|p| p.name().to_string_lossy().eq_ignore_ascii_case(&r.exe))
                {
                    return (r.preset.clone(), Some(format!("запущен {}", r.exe)));
                }
            }
        }
        if let Some(g) = &self.playing
            && cfg.preset(&cfg.game.preset).is_some()
        {
            return (cfg.game.preset.clone(), Some(format!("идёт игра {g}")));
        }
        let n = &cfg.night;
        if n.on && n.covers(sys::minute_of_day()) && cfg.preset(&n.preset).is_some() {
            return (n.preset.clone(), Some("ночное время".into()));
        }
        (cfg.active.clone(), None)
    }

    fn hardware(&mut self, dt: f32) {
        let fresh = self.hw.poll();
        let link = self.hw.link();
        let got = fresh.is_some();
        if got {
            self.last_frame = Some(Instant::now());
        }
        let stale = self.last_frame.is_none_or(|t| t.elapsed() > Duration::from_secs(8));

        let cfg = {
            let mut g = self.e.lock();
            g.live.link = link.clone();
            if let Some(f) = fresh {
                let frozen = self.frozen.check(&f, self.since_step + dt);
                g.cfg.settle(&f.controls);
                self.uneven = if g.cfg.guess_card(&f.controls) { self.uneven + 1 } else { 0 };
                if self.uneven >= 15 {
                    let ids: Vec<String> = f.controls.iter().filter(|c| c.is_gpu()).map(|c| c.id.clone()).collect();
                    g.cfg.share_card(&ids, 3);
                }
                g.live.inputs.cpu = f.cpu_temp().filter(|_| !frozen);
                g.live.inputs.gpu = f.gpu_temp();
                g.live.inputs.cpu_w = f.cpu_power();
                g.live.inputs.gpu_w = f.gpu_power();
                g.live.inputs.disk = f.disk_temp();
                if let Some(l) = f.cpu_load() {
                    g.live.inputs.cpu_load = l;
                }
                g.live.inputs.gpu_load = f.gpu_load().unwrap_or(0.0);
                g.live.frame = f;
            } else if stale {
                g.live.inputs.cpu = None;
                g.live.inputs.gpu = None;
                g.live.inputs.cpu_w = None;
                g.live.inputs.gpu_w = None;
                g.live.inputs.disk = None;
            }
            g.cfg.clone()
        };
        if link != Link::Ok {
            // Новый помощник начнёт с чистого листа: BIOS управляет всем.
            self.sent.clear();
            self.lap_sent = None;
        }

        if cfg.game.on {
            let load = self.e.lock().live.inputs.gpu_load;
            self.playing = self.games.step(sys::front_app(), load, sys::alive, dt).map(String::from);
        } else {
            self.playing = None;
        }
        let (id, reason) = self.choose_preset(&cfg);
        let Some(preset) = cfg.preset(&id) else { return };
        let (frame, inputs, core) = {
            let g = self.e.lock();
            (g.live.frame.clone(), g.live.inputs, g.live.cores.iter().copied().fold(0.0, f32::max))
        };
        // Пока датчики молчат, игру не разглядеть: не замедляем.
        let busy = self.auto.step(inputs.cpu_load, core, inputs.gpu_load, dt) || stale;
        if let Some(p) = &mut self.power {
            p.want(energy::Want { plan: preset.power_plan.clone(), eco: energy::wish(preset.eco, cfg.eco, cfg.eco_custom, cfg.eco_auto, busy) });
        }
        let eco_mode = preset.eco.unwrap_or(cfg.eco);
        if cfg.eco_custom != self.calm_of {
            // Своя экономия стала другой, прежние замеры к ней не относятся.
            self.usage.calm.remove(&energy::EcoMode::Custom);
            self.calm_of = cfg.eco_custom;
        }
        let limits = cfg.limits.unwrap_or_else(|| Limits::for_cpu(&self.e.lock().live.info.cpu));
        let bios_lost = self.hw.bios_lost();
        let dt = (self.since_step + dt).min(3.0);
        let calib = self.calibrate(&frame, &inputs, limits, got.then_some(dt), stale);
        self.since_step = if got || stale { 0.0 } else { dt };
        if self.running_preset != id {
            // У нового пресета своя цель и своя память, старые накопления только помешают.
            self.fans.values_mut().for_each(|s| *s = s.moved());
            self.running_preset = id.clone();
            self.beat.clear();
        }
        self.run_trial(&inputs, limits, got.then_some(dt), stale);
        self.run_seek(&inputs, limits, got.then_some(dt), stale);
        // Регулятору карта видна вместе с памятью и горячей точкой, на экране остаётся ядро.
        let guarded = Inputs { gpu: inputs.gpu.map(|t| frame.gpu_worry().map_or(t, |w| w.max(t))), ..inputs };
        let hidden = guarded.gpu.zip(inputs.gpu).is_some_and(|(w, t)| w > t + 1.0 && inputs.cpu.is_none_or(|c| w > c));
        self.spin.take_if(|s| Instant::now() > s.1);
        let mut critical = false;
        let mut why = HashMap::new();
        let mut stalled = vec![];
        let helping = self.stall.values().any(|s| *s > STALL_AFTER);
        // После раскрутки и проверки железо ещё полминуты остывает или греется не само по себе.
        self.odd = if helping || calib.is_some() || self.spin.is_some() || self.trial.is_some() || self.seek.is_some() { 40.0 } else { (self.odd - dt).max(0.0) };
        self.since_send += dt;
        // Раз в 10 секунд повторяем: после сна плата забывает указания.
        let again = (got || stale) && self.since_send >= 10.0;
        if again {
            self.since_send = 0.0;
        }
        if got || stale {
            for c in &frame.controls {
                let Some(fan) = cfg.fans.get(&c.id) else { continue };
                let mode = if stale { &Mode::Bios } else { preset.mode(&c.id) };
                let testing = calib.as_ref().is_some_and(|x| x.0 == c.id);
                let spinning = self.spin.as_ref().is_some_and(|s| s.0 == c.id);
                let forced = self.trial.as_ref().and_then(|t| t.want(&c.id)).or(self.seek.as_ref().and_then(|s| s.want(&c.id)));
                // Сдвиг против биения живёт рядом с прибавкой человека, но в настройки не попадает.
                let mut tuned = Fan { trim: fan.trim + self.beat.extra(&c.id), ..fan.clone() };
                if cfg.maybe_cpu(&c.id) {
                    // Кулер не нашли, а он может сидеть здесь.
                    (tuned.min, tuned.can_stop) = (tuned.min.max(35.0), false);
                }
                let ctx = Ctx {
                    smart: &preset.smart,
                    fan: &tuned,
                    inp: &guarded,
                    frame: &frame,
                    limits,
                    dt,
                    help: helping,
                    learn: self.odd == 0.0,
                    taken: testing || spinning || forced.is_some(),
                };
                // Разъём отвечает сразу за процессор и за корпус: слушаем того, кому нужнее.
                let second = cfg.second_role(&c.id).filter(|_| *mode == Mode::Smart).map(|place| {
                    let key = format!("{}|2", c.id);
                    let mem = self.memory.entry(format!("{id}|{key}")).or_default();
                    let st = self.fans.entry(key).or_default();
                    let other = Fan { place, ..tuned.clone() };
                    let more = st.step(mode, mem, &Ctx { fan: &other, ..ctx });
                    critical |= st.panicking();
                    (more, st.why)
                });
                let mem = self.memory.entry(format!("{id}|{}", c.id)).or_default();
                let st = self.fans.entry(c.id.clone()).or_default();
                let mut want = st.step(mode, mem, &ctx);
                critical |= st.panicking();
                let mut reason = st.why;
                if let Some((more, w)) = second
                    && want.is_some()
                    && more > want
                {
                    (want, reason) = (more, w);
                }
                if hidden && matches!(reason, Why::Chasing | Why::Ahead | Why::Ceiling | Why::Enough) && !matches!(fan.place, Place::Cpu | Place::Pump) {
                    reason = Why::Memory;
                }
                if bios_lost && want.is_none() && !c.is_gpu() {
                    want = Some(60f32.max(fan.low()));
                    reason = Why::NoBios;
                }
                let asked = self.sent.get(&c.id).copied().flatten();
                let off = asked.zip(c.value).is_some_and(|(a, v)| (a - v).abs() > 12.0);
                let t = self.ignored.entry(c.id.clone()).or_default();
                *t = if off { *t + dt } else { 0.0 };
                if *t > 12.0 {
                    reason = if c.is_gpu() { Why::Refused } else { Why::Fight };
                }
                why.insert(c.id.clone(), (reason, mem.known()));

                let should_spin = want.is_some_and(|w| w > 0.0) && fan.seen && !fan.blind && !c.is_gpu() && calib.is_none();
                let t = self.stall.entry(c.id.clone()).or_default();
                *t = if should_spin && c.rpm == Some(0.0) { *t + dt } else { 0.0 };
                if !should_spin {
                    self.nudged.remove(&c.id);
                } else if *t > STALL_AFTER {
                    let w = want.unwrap_or(0.0);
                    if w < 50.0 && !self.nudged.contains_key(&c.id) {
                        // Может, просто мало дали: толкаем и смотрим, поедет ли.
                        self.nudged.insert(c.id.clone(), w);
                        *t = 0.0;
                        st.kick(4.0);
                    } else {
                        stalled.push(c.id.clone());
                        // Раз в полминуты пробуем столкнуть полным напряжением.
                        if *t % 30.0 < 4.0 {
                            want = Some(100.0);
                        }
                    }
                } else if c.rpm.is_some_and(|r| r > 50.0)
                    && let Some(w) = self.nudged.remove(&c.id)
                {
                    // Поехал: значит, на прежних процентах он крутиться не может. Запоминаем настоящий минимум.
                    let min = (w + 6.0).round();
                    let mut g = self.e.lock();
                    if let Some(f) = g.cfg.fans.get_mut(&c.id) {
                        f.min = f.min.max(min);
                        let text = format!("«{}» не крутился на {w:.0}%, поднял ему минимум до {min:.0}%", f.label);
                        g.note = Some((text, false));
                    }
                }
                if spinning {
                    // Без датчика и на полном ходу разгона не заметить: сначала быстро, потом медленно.
                    let slow = (!fan.seen || fan.blind) && self.spin.as_ref().is_some_and(|s| s.1.saturating_duration_since(Instant::now()) < Duration::from_secs(4));
                    want = Some(if slow && !st.panicking() { fan.low() } else { 100.0 });
                }
                if let Some(p) = forced.filter(|_| !st.panicking()) {
                    want = Some(p.max(fan.low()));
                    if let Some(w) = why.get_mut(&c.id) {
                        w.0 = Why::Trial;
                    }
                }
                // Перегрев важнее проверки.
                if let Some((_, pct)) = calib.as_ref().filter(|_| testing && !st.panicking()) {
                    want = Some(*pct);
                }
                let prev = self.sent.get(&c.id).copied().unwrap_or(None);
                let changed = match (prev, want) {
                    (Some(a), Some(b)) => (a - b).abs() >= 0.5,
                    (a, b) => a.is_some() != b.is_some(),
                };
                if changed || (want.is_some() && again) {
                    self.hw.set(&c.id, want);
                    self.sent.insert(c.id.clone(), want);
                }
            }
        }

        let mut lap = None;
        let mut lap_top = 0f32;
        if let Some(l) = frame.laptop.as_ref().filter(|_| got) {
            let (w, why) = self.chooser.step(preset, l, &inputs, dt);
            // Повторяем только новое: режим, который человек сменил клавишами ноутбука, не перебиваем.
            if !l.modes.is_empty() && self.lap_sent != Some(w) && (w != Wish::default() || self.lap_sent.is_some()) {
                self.hw.laptop(w);
                self.lap_sent = Some(w);
            }
            lap = Some((w, why));
            lap_top = l.fans.iter().map(|f| f.rpm).fold(0.0, f32::max);
        }

        if got && self.odd == 0.0 {
            let spins: Vec<beat::Spin> = frame.controls.iter().filter_map(|c| {
                let f = cfg.fans.get(&c.id).filter(|f| f.seen && f.place != Place::Gpu)?;
                let free = !matches!(f.place, Place::Cpu | Place::Pump) && *preset.mode(&c.id) == Mode::Smart;
                Some(beat::Spin { id: &c.id, rpm: c.rpm?, free })
            }).collect();
            self.beat.step(&spins, dt);
        }
        let top = self.e.lock().live.lap_top.max(lap_top);
        let mut spinning: Vec<f32> = frame.controls.iter().filter(|c| cfg.fans.get(&c.id).is_some_and(|f| f.seen)).filter_map(|c| c.value).collect();
        if let Some(l) = &frame.laptop {
            spinning.extend(l.fans.iter().map(|f| f.rpm / top * 100.0));
        }
        let sample = Sample { cpu: inputs.cpu, gpu: inputs.gpu, fans: spinning.iter().sum::<f32>() / spinning.len().max(1) as f32,
            watts: inputs.cpu_w.zip(inputs.gpu_w).map(|(a, b)| a + b).or(inputs.cpu_w).or(inputs.gpu_w),
        };
        let today = usage::day_of(&sys::stamp()).unwrap_or(0);
        let wall = crate::wall::estimate(&cfg.outlet, inputs.cpu_w, inputs.gpu_w);
        if got && self.odd == 0.0 && self.persist {
            for (chip, place, t, w) in [(Chip::Cpu, Place::Cpu, inputs.cpu, inputs.cpu_w), (Chip::Gpu, Place::Gpu, inputs.gpu, inputs.gpu_w)] {
                let own: Vec<f32> = frame.controls.iter().filter(|c| cfg.fans.get(&c.id).is_some_and(|f| f.place == place && f.seen)).filter_map(|c| c.value).collect();
                if let (Some(t), Some(w), false) = (t, w, own.is_empty()) {
                    self.health.feed(chip, t, w, own.iter().sum::<f32>() / own.len() as f32, today, dt);
                }
            }
        }
        // Считаем только свежие показания и настоящее время между ними.
        if got && let Some(w) = sample.watts {
            let secs = self.meter.step(Instant::now());
            self.usage.add(today, w, wall, secs);
            if self.persist && inputs.cpu_w.is_some() && self.auto.calm() {
                self.usage.add_calm(eco_mode, w, secs);
            }
        }
        if let Some(f) = &mut self.log {
            use std::io::Write;
            let t = |v: Option<f32>| v.map(|v| format!("{v:.1}").replace('.', ",")).unwrap_or_default();
            let line = [sys::stamp(), t(sample.cpu), t(sample.gpu), t(Some(inputs.cpu_load)), t(Some(inputs.gpu_load)), t(Some(sample.fans))];
            let _ = writeln!(f, "{}", line.join(";"));
        }
        let mut g = self.e.lock();
        let live = &mut g.live;
        live.preset = id;
        live.reason = reason;
        live.critical = critical;
        if got || stale {
            live.why = why;
            live.stalled = stalled;
        }
        live.sampled = Instant::now();
        live.seq += 1;
        live.usage = Arc::new(self.usage.clone());
        live.today = today;
        live.busy = busy;
        live.lap_top = top;
        if let Some(l) = lap {
            live.lap = l;
        }
        live.wall = wall;
        live.trial = self.trial.as_ref().map(Trial::progress);
        live.seek = self.seek.as_ref().map(Seek::progress);
        live.health = [self.health.trend(Chip::Cpu, today), self.health.trend(Chip::Gpu, today)];
        live.spinning = self.spin.as_ref().map(|s| s.0.clone());
        live.calib_queue = self.queue.as_ref().map(|q| (q.total - q.left.len(), q.total));
        live.calibration = self.calib.as_ref().map(|c| Calibration { fan: c.fan.clone(), progress: c.step as f32 / CALIB_STEPS.len() as f32 });
        live.history.push_back(sample);
        while live.history.len() > HISTORY {
            live.history.pop_front();
        }
    }

    fn start_trial(&mut self) {
        if self.calib.is_some() || self.trial.is_some() {
            return self.note("Сейчас идёт другая проверка, дождитесь конца", false);
        }
        let made = {
            let mut g = self.e.lock();
            g.live.effects = None;
            let list: Vec<_> = g.live.frame.controls.iter().filter_map(|c| {
                let f = g.cfg.fans.get(&c.id).filter(|f| f.seen)?;
                // На разъёме CPU_FAN может сидеть и ненайденный кулер: замедлять его ради замера нельзя.
                let place = if g.cfg.main_header(&c.id) && g.cfg.maybe_cpu(&c.id) { Place::Cpu } else { f.place };
                Some((c.id.clone(), place, c.value.unwrap_or(50.0)))
            }).collect();
            Trial::new(&list, &g.live.inputs)
        };
        match made {
            Ok(t) => {
                self.spin = None;
                self.trial = Some(t);
            }
            Err(e) => self.note(format!("Замер не начат: {e}"), true),
        }
    }

    fn start_seek(&mut self) {
        if self.calib.is_some() || self.trial.is_some() || self.seek.is_some() {
            return self.note("Сейчас идёт другая проверка, дождитесь конца", false);
        }
        let made = {
            let g = self.e.lock();
            let limits = g.cfg.limits.unwrap_or_else(|| Limits::for_cpu(&g.live.info.cpu));
            let board = g.live.frame.controls.iter().filter(|c| !c.is_gpu() && g.cfg.fans.get(&c.id).is_some_and(|f| f.place != Place::Pump));
            let (live, blind): (Vec<_>, Vec<_>) = board.map(|c| c.id.clone()).partition(|id| g.cfg.sighted(id));
            Seek::new(live, blind, &g.live.inputs, limits, self.persist)
        };
        match made {
            Ok(s) => {
                self.spin = None;
                self.seek = Some(s);
            }
            Err(e) => self.note(format!("Поиск не начат: {e}"), true),
        }
    }

    fn run_seek(&mut self, inp: &Inputs, l: Limits, dt: Option<f32>, stale: bool) {
        let Some(s) = &mut self.seek else { return };
        let next = match dt {
            _ if stale => seek::Next::Fail("датчики замолчали"),
            Some(dt) => s.step(inp, l, dt),
            None => return,
        };
        let (text, bad) = match next {
            seek::Next::Go => return,
            seek::Next::Fail(e) => (format!("Поиск остановлен: {e}"), true),
            seek::Next::Found(id) => {
                let mut g = self.e.lock();
                g.cfg.cooler_found(&id);
                (format!("Кулер процессора нашёлся. Разъём теперь называется «{}»", g.cfg.fans.get(&id).map_or("", |f| &f.label)), false)
            }
            seek::Next::Nobody => {
                self.e.lock().cfg.cooler_apart = true;
                ("Ни один разъём платы не влияет на температуру процессора: кулер питается мимо них и крутится сам".into(), false)
            }
        };
        self.seek = None;
        self.note(text, bad);
    }

    fn run_trial(&mut self, inp: &Inputs, l: Limits, dt: Option<f32>, stale: bool) {
        let Some(t) = &mut self.trial else { return };
        let next = match dt {
            _ if stale => Next::Fail("датчики замолчали"),
            Some(dt) => t.step(inp, l, dt),
            None => return,
        };
        match next {
            Next::Go => {}
            Next::Fail(e) => {
                self.trial = None;
                self.note(format!("Замер остановлен: {e}"), true);
            }
            Next::Done(v) => {
                self.trial = None;
                self.e.lock().live.effects = Some(v);
            }
        }
    }

    /// Ставит в очередь всех, кого можно проверять. Кулер процессора последним: к этому времени остальные уже настроены.
    fn calibrate_all(&mut self) {
        if self.queue.is_some() {
            return;
        }
        let mut list: Vec<(u8, String)> = {
            let g = self.e.lock();
            let rank = |p| match p {
                Place::Gpu => 1,
                Place::Cpu => 2,
                _ => 0,
            };
            let fans = g.live.frame.controls.iter().filter_map(|c| g.cfg.fans.get(&c.id).map(|f| (c, f)));
            fans.filter(|(_, f)| f.seen && !f.blind && f.place != Place::Pump).map(|(c, f)| (rank(f.place), c.id.clone())).collect()
        };
        list.sort_by_key(|x| x.0);
        if list.is_empty() {
            return self.note("Проверять некого: не видно ни одного вентилятора с оборотами", true);
        }
        self.end_calib();
        self.spin = None;
        self.queue = Some(Queue { total: list.len(), left: list.into_iter().map(|x| x.1).collect(), ..Queue::default() });
        self.next_calib();
    }

    fn next_calib(&mut self) {
        let Some(q) = &mut self.queue else { return };
        if let Some(fan) = q.left.pop_front() {
            self.calib = Some(Calib::new(fan));
            return;
        }
        let Queue { total, good, bad, .. } = self.queue.take().unwrap();
        let text = if bad.is_empty() {
            format!("Готово, проверены все вентиляторы: {good}")
        } else {
            let why: Vec<String> = bad.iter().map(|(n, w)| format!("«{n}»: {w}")).collect();
            format!("Проверено {good} из {total}. Не вышло: {}", why.join("; "))
        };
        self.note(text, !bad.is_empty());
    }

    /// Проверяемый вентилятор мог остановиться: возвращаем его регулятору с толчком.
    fn end_calib(&mut self) {
        if let Some(c) = self.calib.take() {
            self.fans.entry(c.fan).or_default().kick(3.0);
        }
    }

    /// Итог по одному вентилятору: в очереди копим, иначе говорим сразу.
    fn done_calib(&mut self, name: String, result: Result<String, &str>) {
        self.end_calib();
        match (&mut self.queue, result) {
            (Some(q), Ok(_)) => q.good += 1,
            (Some(q), Err(e)) => q.bad.push((name, e.into())),
            (None, Ok(text)) => return self.note(text, false),
            (None, Err(e)) => return self.note(format!("«{name}» проверить не вышло: {e}"), true),
        }
        self.next_calib();
    }

    /// Условия опасные: бросаем всё, вентиляторы возвращаются к обычной работе.
    fn halt_calib(&mut self, why: &str) {
        self.end_calib();
        let tail = self.queue.take().map(|q| format!(" Успел проверить {} из {}.", q.good, q.total)).unwrap_or_default();
        self.note(format!("Проверка остановлена: {why}.{tail}"), true);
    }

    /// Сбрасывает обороты ступенями и запоминает, где вентилятор ещё крутится.
    fn calibrate(&mut self, frame: &Frame, inp: &Inputs, l: Limits, dt: Option<f32>, stale: bool) -> Option<(String, f32)> {
        let id = self.calib.as_ref()?.fan.clone();
        let (fan, near_cpu) = {
            let g = self.e.lock();
            let f = g.cfg.fans.get(&id).cloned();
            // Плата не подписала разъёмы: кулером процессора может оказаться любой.
            let maybe = f.as_ref().is_some_and(|f| f.place == Place::Cpu) || g.cfg.maybe_cpu(&id);
            (f, maybe)
        };
        let gpu = fan.as_ref().is_some_and(|f| f.place == Place::Gpu);
        if stale || inp.cpu.is_none() || (gpu && inp.gpu.is_none()) {
            self.halt_calib("не видно температуру");
            return None;
        }
        let name = fan.as_ref().map_or_else(|| id.clone(), |f| f.label.clone());
        let ctl = frame.controls.iter().find(|x| x.id == id);
        let (Some(fan), Some(ctl)) = (fan, ctl) else {
            self.done_calib(name, Err("он пропал"));
            return None;
        };
        if fan.place == Place::Pump {
            self.done_calib(name, Err("это помпа, ей нельзя останавливаться"));
            return None;
        }
        // Драйвер карты меньше 30% не принимает, спрашивать ниже бесполезно.
        let steps = CALIB_STEPS.iter().filter(|s| !gpu || **s >= 30.0).count();
        let c = self.calib.as_mut()?;
        // Нет свежих показаний: ждём.
        let Some(dt) = dt else { return Some((id, CALIB_STEPS[c.step])) };
        let start = *c.start.get_or_insert(inp.cpu.unwrap_or(0.0));
        let spare = if near_cpu { 20.0 } else { 12.0 };
        let over = |edge: f32| inp.cpu.is_some_and(|t| t > l.cpu - edge) || inp.gpu.is_some_and(|t| t > l.gpu - edge.min(12.0));
        let rising = near_cpu && inp.cpu.is_some_and(|t| t > start.max(45.0) + 18.0);
        // Одиночный всплеск датчика терпим, а у самого предела не ждём.
        c.hot = if over(spare) || rising { c.hot + 1.0 } else { 0.0 };
        if c.hot >= 3.0 || over(6.0) {
            self.halt_calib("железо слишком горячее, закройте тяжёлые программы и повторите");
            return None;
        }
        // Большой вентилятор долго выбегает: ждём, пока обороты перестанут меняться.
        let rpm = ctl.rpm.unwrap_or(0.0);
        let calm = (rpm - c.last).abs() <= 15.0 + rpm * 0.02;
        c.last = rpm;
        // Стоявшему вентилятору карты на раскачку нужно время, сразу его не хороним.
        let ready = calm && (c.step > 0 || rpm > 100.0);
        c.secs += dt;
        if c.secs >= CALIB_LIMIT || (ready && c.secs >= CALIB_WAIT) {
            c.rpm.push((CALIB_STEPS[c.step], rpm));
            c.step += 1;
            c.secs = 0.0;
        }
        // Встал: ниже спрашивать незачем.
        let stood = c.rpm.last().is_some_and(|x| x.1 <= 100.0);
        if c.step < steps && !stood {
            return Some((id, CALIB_STEPS[c.step]));
        }
        let rpm = std::mem::take(&mut c.rpm);
        let (top, end) = (rpm[0].1, rpm[rpm.len() - 1].1);
        if top <= 100.0 {
            self.done_calib(name, Err(if gpu { "драйвер не даёт им управлять" } else { "оборотов не видно, проверьте провод" }));
            return None;
        }
        if end > top * 0.9 {
            let why = if gpu { "драйвер не даёт им управлять" } else { "обороты не меняются, посмотрите в BIOS режим разъёма: PWM или DC" };
            self.done_calib(name, Err(why));
            return None;
        }
        // Наименьшая ступень, на которой вентилятор ещё крутился, плюс запас на пуск.
        let low = rpm.iter().take_while(|x| x.1 > 100.0).last().map_or(100.0, |x| x.0);
        let min = if gpu { low } else { (low + 4.0).clamp(20.0, 100.0) };
        if let Some(f) = self.e.lock().cfg.fans.get_mut(&id) {
            f.min = min;
            f.max_rpm = Some(top);
            f.seen = true;
        }
        self.done_calib(name.clone(), Ok(format!("{name}: крутится от {min:.0}%, на полном ходу {top:.0} об/мин")));
        None
    }

    fn save_memory(&mut self) {
        if self.persist && self.memory != self.memory_saved {
            if serde_json::to_vec(&self.memory).is_ok_and(|b| crate::config::write_whole(&Config::dir().join("learned.json"), &b).is_ok()) {
                self.memory_saved = self.memory.clone();
            }
        }
    }

    fn save_usage(&self) {
        if self.persist {
            let _ = self.usage.save();
            let _ = self.health.save();
        }
    }

    fn save(&mut self) {
        let cfg = self.e.lock().cfg.clone();
        if self.persist && cfg != self.saved {
            match cfg.save() {
                Ok(()) => self.saved = cfg,
                Err(e) if self.tick % 30 == 0 => self.note(format!("Настройки не сохранились: {e}"), true),
                Err(_) => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hw::{Control, Sensor};

    /// Железо, которым управляет тест: вентиляторы слушаются сразу.
    struct Rig {
        fans: Vec<(&'static str, f32, f32)>,
        set: HashMap<String, Option<f32>>,
        cpu: Option<f32>,
        gpu: f32,
        log: Vec<String>,
        restarts: usize,
        lost: bool,
    }
    #[derive(Clone)]
    struct Hw(Arc<Mutex<Rig>>);

    impl Backend for Hw {
        fn poll(&mut self) -> Option<Frame> {
            let r = self.0.lock().unwrap();
            let t = |name: &str, ty: &str, v| Sensor { name: name.into(), hw: ty.into(), hw_type: ty.into(), kind: "Temperature".into(), value: v, ..Default::default() };
            let controls = r
                .fans
                .iter()
                .map(|(id, stop, max)| {
                    let gpu = id.starts_with("gpu");
                    let pct = r.set.get(*id).copied().flatten().map(|p| if gpu { p.max(30.0) } else { p });
                    let pct = pct.unwrap_or(if gpu { 0.0 } else { 45.0 });
                    let ty = if gpu { "GpuNvidia" } else { "SuperIO" };
                    let rpm = if pct < *stop { 0.0 } else if *stop < 0.0 { *max } else { max * pct / 100.0 };
                    Control { id: id.to_string(), name: "Fan #1".into(), hw: ty.into(), hw_type: ty.into(), value: Some(pct), rpm: Some(rpm) }
                })
                .collect();
            Some(Frame { driver: true, sensors: vec![t("CPU Package", "Cpu", r.cpu), t("GPU Core", "GpuNvidia", Some(r.gpu))], controls, ..Default::default() })
        }
        fn set(&mut self, id: &str, percent: Option<f32>) {
            let mut r = self.0.lock().unwrap();
            r.log.push(format!("{id} {percent:?}"));
            r.set.insert(id.into(), percent);
        }
        fn link(&self) -> Link {
            Link::Ok
        }
        fn bios_lost(&self) -> bool {
            self.0.lock().unwrap().lost
        }
        fn restart(&mut self) {
            self.0.lock().unwrap().restarts += 1;
        }
    }

    /// Движок без часов: каждый шаг теста это секунда.
    fn bench(fans: &[(&'static str, f32, f32)], preset: &str) -> (Worker, Hw) {
        let rig = Rig { fans: fans.to_vec(), set: HashMap::new(), cpu: Some(45.0), gpu: 38.0, log: vec![], restarts: 0, lost: false };
        let hw = Hw(Arc::new(Mutex::new(rig)));
        let live = Engine::start(Box::new(hw.clone()), Config::default(), false).lock().live.clone();
        let (tx, _) = channel();
        let cfg = Config { active: preset.into(), limits: Some(Limits { cpu: 90.0, gpu: 86.0 }), ..Config::default() };
        let e = Engine { shared: Arc::new(Mutex::new(Shared { cfg, live, note: None })), tx, want_procs: Arc::default() };
        let mut w = Worker::new(e, Box::new(hw.clone()), false);
        w.sys = None;
        w.hardware(1.0);
        hw.0.lock().unwrap().set.clear();
        hw.0.lock().unwrap().log.clear();
        w.sent.clear();
        (w, hw)
    }
    fn go(w: &mut Worker, n: usize) {
        for _ in 0..n {
            w.hardware(1.0);
            w.tick += 1;
        }
    }
    fn now(hw: &Hw, id: &str) -> Option<f32> {
        hw.0.lock().unwrap().set.get(id).copied().flatten()
    }
    fn note(w: &Worker) -> String {
        w.e.lock().note.take().map(|n| n.0).unwrap_or_default()
    }
    /// Гоняем до конца проверки и записываем, кого и в каком порядке проверяли.
    fn finish(w: &mut Worker) -> Vec<(usize, usize, String)> {
        let mut seen = vec![];
        for _ in 0..500 {
            go(w, 1);
            let live = w.e.lock().live.clone();
            let Some(c) = live.calibration else { return seen };
            let (at, all) = live.calib_queue.unwrap_or((0, 0));
            if seen.last().is_none_or(|x: &(usize, usize, String)| x.2 != c.fan) {
                seen.push((at, all, c.fan));
            }
        }
        panic!("проверка не кончается");
    }

    const BOX: [(&str, f32, f32); 6] = [("a", 18.0, 1500.0), ("cpu", 10.0, 1800.0), ("empty", 200.0, 0.0), ("gpu1", 0.0, 3000.0), ("pump", 0.0, 2800.0), ("z", 27.0, 1200.0)];
    fn places(w: &Worker) {
        let mut g = w.e.lock();
        for (id, p) in [("cpu", Place::Cpu), ("pump", Place::Pump), ("a", Place::Front), ("z", Place::Rear)] {
            g.cfg.put(id, p);
        }
    }

    #[test]
    fn spin_returns_the_fan_to_bios() {
        let (mut w, hw) = bench(&[("a", 10.0, 1500.0), ("b", 10.0, 1500.0)], "bios");
        go(&mut w, 2);
        assert!(hw.0.lock().unwrap().log.is_empty(), "до выбора пресета железо не трогаем");
        w.command(Cmd::Spin("a".into()));
        go(&mut w, 3);
        assert_eq!((now(&hw, "a"), now(&hw, "b")), (Some(100.0), None));
        w.spin.as_mut().unwrap().1 = Instant::now() - Duration::from_millis(1);
        go(&mut w, 1);
        assert_eq!(now(&hw, "a"), None);
        assert_eq!(hw.0.lock().unwrap().log.last().unwrap(), "a None");
    }

    #[test]
    fn spin_and_check_do_not_mix_and_teach_nothing() {
        let (mut w, hw) = bench(&BOX, "balance");
        places(&w);
        w.command(Cmd::Spin("a".into()));
        go(&mut w, 5);
        assert_eq!(now(&hw, "a"), Some(100.0));
        assert!(w.odd > 0.0);
        w.command(Cmd::Calibrate("a".into()));
        assert!(w.spin.is_none());
        w.command(Cmd::Spin("z".into()));
        assert!(w.spin.is_none() && note(&w).contains("идёт проверка"));
        finish(&mut w);
        assert!(w.memory.values().all(|m| m.known() == 0));
        go(&mut w, 100);
        assert!(w.memory.values().any(|m| m.known() > 0));
    }

    #[test]
    fn check_finds_the_minimum_and_pushes_the_fan_back() {
        let (mut w, hw) = bench(&BOX, "balance");
        places(&w);
        w.command(Cmd::Calibrate("z".into()));
        finish(&mut w);
        let z = w.e.lock().cfg.fans["z"].clone();
        assert_eq!((z.min, z.max_rpm), (34.0, Some(1200.0)));
        assert!(note(&w).contains("крутится от 34%"));
        // Проверка его остановила: сначала толчок, потом обычные обороты.
        assert_eq!(now(&hw, "z"), Some(60.0));
        go(&mut w, 5);
        assert_eq!(now(&hw, "z"), Some(34.0));
        assert!(!hw.0.lock().unwrap().log.iter().any(|l| l.contains("Some(0.0)")));
    }

    #[test]
    fn check_all_goes_one_by_one_with_cpu_last() {
        let (mut w, hw) = bench(&BOX, "bios");
        places(&w);
        w.command(Cmd::CalibrateAll);
        let order = finish(&mut w);
        let want = [(1, 4, "a"), (2, 4, "z"), (3, 4, "gpu1"), (4, 4, "cpu")].map(|(a, b, c)| (a, b, c.to_string()));
        assert_eq!(order, want);
        assert_eq!(note(&w), "Готово, проверены все вентиляторы: 4");
        go(&mut w, 4);
        let g = w.e.lock();
        assert_eq!(["a", "z", "gpu1", "cpu"].map(|f| g.cfg.fans[f].min), [24.0, 34.0, 30.0, 20.0]);
        assert!(g.cfg.fans["pump"].max_rpm.is_none() && g.cfg.fans["empty"].max_rpm.is_none());
        assert!(g.live.calib_queue.is_none());
        assert!(hw.0.lock().unwrap().set.values().all(|v| v.is_none()), "после проверки снова BIOS");
        assert!(!hw.0.lock().unwrap().log.iter().any(|l| l.starts_with("pump") || l.starts_with("empty")));
    }

    #[test]
    fn one_failure_does_not_stop_the_queue() {
        let (mut w, hw) = bench(&[("a", 18.0, 1500.0), ("deaf", -1.0, 900.0), ("gone", 18.0, 900.0), ("b", 18.0, 900.0)], "balance");
        w.command(Cmd::CalibrateAll);
        hw.0.lock().unwrap().fans[2].2 = 0.0;
        assert_eq!(finish(&mut w).len(), 4);
        let n = note(&w);
        assert!(n.starts_with("Проверено 2 из 4. Не вышло:") && n.contains("PWM или DC") && n.contains("оборотов не видно"), "{n}");
    }

    #[test]
    fn heat_blindness_and_cancel_stop_the_whole_queue() {
        for case in 0..3 {
            let (mut w, hw) = bench(&BOX, "bios");
            places(&w);
            w.command(Cmd::CalibrateAll);
            go(&mut w, 40);
            assert_eq!(w.e.lock().live.calib_queue, Some((2, 4)));
            match case {
                0 => hw.0.lock().unwrap().cpu = Some(85.0),
                1 => hw.0.lock().unwrap().cpu = None,
                _ => w.command(Cmd::CancelCalibration),
            }
            go(&mut w, 2);
            let g = w.e.lock();
            assert!(g.live.calibration.is_none() && g.live.calib_queue.is_none(), "{case}");
            drop(g);
            assert_eq!(note(&w).contains("Успел проверить 1 из 4"), case < 2);
            go(&mut w, 2);
            assert!(hw.0.lock().unwrap().set.values().all(|v| v.is_none()), "{case}");
        }
    }

    #[test]
    fn unnamed_board_is_checked_as_if_any_fan_cools_the_cpu() {
        let (mut w, hw) = bench(&[("a", 10.0, 1500.0), ("b", 10.0, 1500.0)], "balance");
        w.command(Cmd::Calibrate("a".into()));
        // 72 градуса при пределе 90: корпусному можно, а возможному кулеру нет.
        hw.0.lock().unwrap().cpu = Some(72.0);
        go(&mut w, 5);
        assert!(w.calib.is_none() && note(&w).contains("слишком горячее"));
        w.e.lock().cfg.put("b", Place::Cpu);
        w.command(Cmd::Calibrate("a".into()));
        go(&mut w, 5);
        assert!(w.calib.is_some());
    }

    #[test]
    fn lost_bios_keeps_board_fans_safe() {
        let (mut w, hw) = bench(&BOX, "bios");
        hw.0.lock().unwrap().lost = true;
        go(&mut w, 1);
        assert_eq!((now(&hw, "a"), now(&hw, "gpu1")), (Some(60.0), None));
        assert_eq!(w.e.lock().live.why["a"].0, Why::NoBios);
    }

    #[test]
    fn unplugged_fan_does_not_raise_its_minimum() {
        let (mut w, hw) = bench(&[("a", 10.0, 1500.0), ("b", 10.0, 1500.0)], "balance");
        go(&mut w, 2);
        w.e.lock().cfg.put("a", Place::Cpu);
        hw.0.lock().unwrap().fans[0].1 = 200.0;
        go(&mut w, 60);
        assert_eq!(w.e.lock().cfg.fans["a"].min, 0.0);
        assert_eq!(w.e.lock().live.stalled, ["a"]);
        // А этот просто не тянет на малых оборотах: после толчка крутится, минимум подняли.
        hw.0.lock().unwrap().fans[1].1 = 29.0;
        go(&mut w, 60);
        assert!(w.e.lock().cfg.fans["b"].min >= 31.0);
        assert_eq!(w.e.lock().live.stalled, ["a"]);
    }

    /// Человек нажал «Его больше нет»: ни предупреждения, ни помощи соседей. Вернул, и вентилятор появился сам.
    #[test]
    fn removed_fan_is_forgotten_until_it_spins_again() {
        let (mut w, hw) = bench(&[("a", 10.0, 1500.0), ("b", 10.0, 1500.0)], "balance");
        go(&mut w, 2);
        hw.0.lock().unwrap().fans[0].1 = 200.0;
        go(&mut w, 60);
        assert_eq!(w.e.lock().live.stalled, ["a"]);
        w.e.lock().cfg.fans.get_mut("a").unwrap().seen = false;
        go(&mut w, 60);
        assert!(w.e.lock().live.stalled.is_empty());
        assert!(w.stall.values().all(|s| *s == 0.0) && !w.e.lock().cfg.fans["a"].seen);
        hw.0.lock().unwrap().fans[0].1 = 10.0;
        go(&mut w, 5);
        assert!(w.e.lock().cfg.fans["a"].seen);
    }

    #[test]
    fn dead_driver_is_noticed_by_frozen_numbers() {
        let s = |kind: &str, v| Sensor { hw_type: "Cpu".into(), kind: kind.into(), value: Some(v), ..Default::default() };
        let mut f = Frame { sensors: vec![s("Temperature", 41.0), s("Clock", 4400.0), s("Power", 31.2)], ..Default::default() };
        let mut z = Frozen::default();
        assert!((0..30).all(|_| !z.check(&f, 1.0)));
        f.sensors[2].value = Some(31.3);
        assert!((0..30).all(|_| !z.check(&f, 1.0)));
        assert!((0..5).any(|_| z.check(&f, 1.0)));
        // Без ватт и частот судить не по чему.
        f.sensors.truncate(1);
        assert!((0..90).all(|_| !z.check(&f, 1.0)));
    }

    #[test]
    fn trial_holds_fans_and_gives_them_back() {
        let (mut w, hw) = bench(&[("cpu", 10.0, 1500.0), ("a", 10.0, 1400.0), ("b", 10.0, 1200.0)], "balance");
        go(&mut w, 3);
        w.e.lock().cfg.put("cpu", Place::Cpu);
        go(&mut w, 2);
        w.command(Cmd::Trial);
        assert!(note(&w).contains("Замер не начат"));
        let list: Vec<_> = [("cpu", Place::Cpu), ("a", Place::Front), ("b", Place::Rear)].map(|(i, p)| (i.to_string(), p, 50.0)).into();
        let hot = Inputs { cpu: Some(60.0), cpu_w: Some(140.0), ..Default::default() };
        w.trial = Some(Trial::new(&list, &hot).unwrap());
        go(&mut w, 5);
        assert_eq!([now(&hw, "cpu"), now(&hw, "a"), now(&hw, "b")], [Some(55.0), Some(35.0), Some(35.0)]);
        // Проверку поверх замера не начать.
        w.command(Cmd::CalibrateAll);
        assert!(w.queue.is_none() && note(&w).contains("Идёт замер"));
        hw.0.lock().unwrap().cpu = Some(88.0);
        go(&mut w, 2);
        assert!(w.trial.is_none() && note(&w).contains("горячо"));
        go(&mut w, 5);
        assert!(now(&hw, "a").is_some_and(|p| p > 60.0), "{:?}", now(&hw, "a"));
    }

    #[test]
    fn equal_fans_do_not_hum_together() {
        let (mut w, hw) = bench(&[("cpu", 10.0, 1900.0), ("a", 10.0, 1400.0), ("b", 10.0, 1400.0)], "balance");
        hw.0.lock().unwrap().cpu = Some(60.0);
        go(&mut w, 3);
        w.e.lock().cfg.put("cpu", Place::Cpu);
        go(&mut w, 150);
        let (a, b) = (now(&hw, "a").unwrap(), now(&hw, "b").unwrap());
        assert!((a - b).abs() * 14.0 > 45.0, "{a} {b}");
        // В настройки сдвиг не попадает, а новый пресет начинает с нуля.
        assert_eq!(w.e.lock().cfg.fans["b"].trim, 0.0);
    }

    #[test]
    fn cooler_is_found_by_heat() {
        let (mut w, hw) = bench(&[("a", 10.0, 1500.0), ("b", 10.0, 1500.0), ("empty", 200.0, 0.0)], "bios");
        go(&mut w, 2);
        w.command(Cmd::Seek);
        w.command(Cmd::Trial);
        assert!(note(&w).contains("поиск кулера"));
        // Процессор теплеет, только когда замедлен второй разъём.
        let mut slowed = false;
        for _ in 0..900 {
            let slow = now(&hw, "b") == Some(20.0);
            slowed |= now(&hw, "empty") == Some(20.0) && now(&hw, "a") == Some(100.0);
            hw.0.lock().unwrap().cpu = Some(if slow { 62.0 } else { 55.0 });
            go(&mut w, 1);
        }
        assert!(slowed && w.seek.is_none() && note(&w).contains("Кулер процессора нашёлся"));
        assert_eq!(w.e.lock().cfg.fans["b"].place, Place::Cpu);
        assert!(["a", "b", "empty"].iter().all(|id| now(&hw, id).is_none()), "после поиска всё вернулось BIOS");
        w.command(Cmd::Seek);
        go(&mut w, 1);
        w.command(Cmd::CancelSeek);
        go(&mut w, 1);
        assert!(w.seek.is_none() && now(&hw, "b").is_none());
    }

    #[test]
    fn lost_cooler_keeps_every_header_awake() {
        let id = "/lpc/it8689e/0/control/0";
        let run = |lost: bool| {
            let (mut w, hw) = bench(&[(id, 10.0, 1500.0), ("b", 10.0, 1500.0)], "balance");
            hw.0.lock().unwrap().cpu = Some(78.0);
            go(&mut w, 3);
            {
                let mut g = w.e.lock();
                g.cfg.put(id, Place::Front);
                g.cfg.set_seats(Place::Cpu, 1);
                g.cfg.fans.values_mut().for_each(|f| (f.min, f.max_rpm, f.can_stop) = (10.0, Some(1500.0), true));
                if !lost {
                    let cooler = g.cfg.seats.iter().position(|s| s.place == Place::Cpu).unwrap();
                    g.cfg.claim_seat(cooler, id);
                }
            }
            go(&mut w, 60);
            let hot = now(&hw, id).unwrap();
            hw.0.lock().unwrap().cpu = Some(30.0);
            go(&mut w, 400);
            (hot, now(&hw, id).unwrap(), now(&hw, "b").unwrap())
        };
        let (hot, main, other) = run(true);
        assert!(hot > 45.0 && main >= 35.0 && other >= 35.0, "{hot} {main} {other}");
        // Кулер нашёлся на одном проводе с передним: остальные снова могут быть тише.
        let (hot, main, other) = run(false);
        assert!(hot > 45.0 && main >= 20.0 && other < 35.0, "{hot} {main} {other}");
    }

    #[test]
    fn unseen_header_is_shown_fast_then_slow() {
        let (mut w, hw) = bench(&[("cpu", 10.0, 1500.0), ("hub", 10.0, 0.0)], "balance");
        go(&mut w, 3);
        w.e.lock().cfg.put("cpu", Place::Cpu);
        w.command(Cmd::Spin("hub".into()));
        go(&mut w, 1);
        assert_eq!(now(&hw, "hub"), Some(100.0));
        w.spin = Some(("hub".into(), Instant::now() + Duration::from_secs(3)));
        go(&mut w, 1);
        assert_eq!(now(&hw, "hub"), Some(20.0));
        w.spin = None;
        // Человек узнал его: ноль оборотов у такого не поломка.
        {
            let mut g = w.e.lock();
            let f = g.cfg.fans.get_mut("hub").unwrap();
            (f.seen, f.blind) = (true, true);
        }
        go(&mut w, 60);
        assert!(w.e.lock().live.stalled.is_empty() && now(&hw, "hub").is_some_and(|p| p < 100.0));
        w.command(Cmd::CalibrateAll);
        assert_eq!(w.queue.as_ref().map(|q| q.total), Some(1));
    }
}
