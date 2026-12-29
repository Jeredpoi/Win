//! Фоновый поток: опрос, регулятор, правила, запись настроек. Работает и когда окно спрятано.
use crate::config::{Limits, Config, Mode, Place};
use crate::control::{Ctx, FanState, Inputs, Learned, Why};
use crate::hw::{Backend, Frame, Link};
use crate::sys::{self, energy};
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
    /// Кого сейчас раскручиваем, чтобы человек узнал его на слух.
    pub spinning: Option<String>,
    pub logging: bool,
    pub uptime: u64,
    /// Расход энергии по дням и номер сегодняшнего дня.
    pub usage: Arc<Usage>,
    pub today: i64,
    /// Оценка от розетки, если человек сверил датчики с ваттметром.
    pub wall: Option<f32>,
    /// ПК занят, и общая экономия отступила.
    pub busy: bool,
}

pub enum Cmd {
    Kill { pid: u32, started: u64 },
    Calibrate(String),
    CancelCalibration,
    /// На несколько секунд дать полный ход.
    Spin(String),
    RestartSensors,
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
    since: Instant,
    last: f32,
    rpm: Vec<(f32, f32)>,
}
const CALIB_STEPS: [f32; 10] = [100.0, 80.0, 60.0, 50.0, 40.0, 30.0, 25.0, 20.0, 10.0, 0.0];
/// Сколько секунд ждать оборотов, прежде чем считать вентилятор вставшим.
const STALL_AFTER: f32 = 10.0;
const CALIB_WAIT: Duration = Duration::from_secs(4);

impl Engine {
    pub fn start(backend: Box<dyn Backend>, cfg: Config, persist: bool) -> Self {
        let live = Live {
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
            preset: cfg.active.clone(),
            reason: None,
            critical: false,
            why: HashMap::new(),
            stalled: vec![],
            sampled: Instant::now(),
            seq: 0,
            calibration: None,
            spinning: None,
            logging: false,
            uptime: 0,
            usage: Arc::default(),
            today: 0,
            wall: None,
            busy: false,
        };
        let shared = Arc::new(Mutex::new(Shared { cfg, live, note: None }));
        let (tx, rx) = channel();
        let e = Self { shared, tx, want_procs: Arc::default() };
        if persist {
            let me = e.clone();
            energy::on_session_end(move || me.stop());
        }
        let me = e.clone();
        std::thread::Builder::new().name("engine".into()).spawn(move || Worker::new(me, backend, persist).run(rx)).unwrap();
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
        let _ = rx.recv_timeout(Duration::from_secs(7));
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
    /// Время с прошлого шага регулятора.
    since_step: f32,
    spin: Option<(String, Instant)>,
    calib: Option<Calib>,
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
            since_step: 0.0,
            spin: None,
            calib: None,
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
                self.calib = None;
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
                let ok = p.kill();
                self.note(if ok { format!("{name} завершён") } else { format!("Windows не дала завершить {name}") }, !ok);
            }
            Cmd::Calibrate(fan) => {
                // Помпу останавливать нельзя даже на секунды.
                if self.e.lock().cfg.fans.get(&fan).is_none_or(|f| f.place == Place::Pump) {
                    return self.note("Помпу не настраиваем: ей нельзя останавливаться", true);
                }
                self.calib = Some(Calib { fan, step: 0, since: Instant::now(), last: -1.0, rpm: vec![] });
            }
            Cmd::CancelCalibration => self.calib = None,
            Cmd::Spin(fan) => self.spin = Some((fan, Instant::now() + Duration::from_secs(7))),
            Cmd::RestartSensors => {
                self.sent.clear();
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

    /// Кто сейчас главный: запущенная программа, потом ночь, потом выбор человека.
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
                for c in &f.controls {
                    g.cfg.meet(c);
                }
                g.live.inputs.cpu = f.cpu_temp();
                g.live.inputs.gpu = f.gpu_temp();
                g.live.inputs.cpu_w = f.cpu_power();
                g.live.inputs.gpu_w = f.gpu_power();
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
            }
            g.cfg.clone()
        };
        if link != Link::Ok {
            // Новый помощник начнёт с чистого листа: BIOS управляет всем.
            self.sent.clear();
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
        let calib = self.calibrate(&frame, &inputs, limits, stale);
        let bios_lost = self.hw.bios_lost();
        let dt = (self.since_step + dt).min(3.0);
        self.since_step = if got || stale { 0.0 } else { dt };
        if self.running_preset != id {
            // У нового пресета своя цель и своя память, старые накопления только помешают.
            self.fans.clear();
            self.running_preset = id.clone();
        }
        self.spin.take_if(|s| Instant::now() > s.1);
        let mut critical = false;
        let mut why = HashMap::new();
        let mut stalled = vec![];
        let mut smart = preset.smart;
        let mut scratch = Learned::default();
        let helping = self.stall.values().any(|s| *s > STALL_AFTER);
        if helping {
            // Один вентилятор встал: остальные забирают его работу.
            smart.target -= 4.0;
        }
        if got || stale {
            for c in &frame.controls {
                let Some(fan) = cfg.fans.get(&c.id) else { continue };
                let st = self.fans.entry(c.id.clone()).or_default();
                let mode = if stale { &Mode::Bios } else { preset.mode(&c.id) };
                // Пока помогаем вставшему соседу, условия ненормальные: такому не учимся.
                let mem = if helping { &mut scratch } else { self.memory.entry(format!("{id}|{}", c.id)).or_default() };
                let mut want = st.step(mode, mem, &Ctx { smart: &smart, fan, inp: &inputs, frame: &frame, limits, dt });
                critical |= st.panicking();
                let mut reason = st.why;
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

                let should_spin = want.is_some_and(|w| w > 0.0) && fan.seen && !c.is_gpu() && calib.is_none();
                let t = self.stall.entry(c.id.clone()).or_default();
                *t = if should_spin && c.rpm == Some(0.0) { *t + dt } else { 0.0 };
                if *t > STALL_AFTER
                    && let Some(w) = want.filter(|w| *w < 50.0)
                {
                    // Просто мало дали: запоминаем настоящий минимум и толкаем.
                    *t = 0.0;
                    st.kick(4.0);
                    let min = (w + 6.0).round();
                    let mut g = self.e.lock();
                    if let Some(f) = g.cfg.fans.get_mut(&c.id) {
                        f.min = min;
                        let text = format!("«{}» не крутился на {w:.0}%, поднял ему минимум до {min:.0}%", f.label);
                        g.note = Some((text, false));
                    }
                } else if *t > STALL_AFTER {
                    stalled.push(c.id.clone());
                    // Раз в полминуты пробуем столкнуть полным напряжением.
                    if *t % 30.0 < 4.0 {
                        want = Some(100.0);
                    }
                }
                if self.spin.as_ref().is_some_and(|s| s.0 == c.id) {
                    want = Some(100.0);
                }
                if let Some((id, pct)) = &calib
                    && *id == c.id
                {
                    want = Some(*pct);
                }
                let prev = self.sent.get(&c.id).copied().unwrap_or(None);
                let changed = match (prev, want) {
                    (Some(a), Some(b)) => (a - b).abs() >= 0.5,
                    (a, b) => a.is_some() != b.is_some(),
                };
                // Раз в 10 секунд повторяем: после сна плата забывает указания.
                if changed || (want.is_some() && self.tick % 10 == 0) {
                    self.hw.set(&c.id, want);
                    self.sent.insert(c.id.clone(), want);
                }
            }
        }

        let spinning: Vec<f32> = frame.controls.iter().filter(|c| cfg.fans.get(&c.id).is_some_and(|f| f.seen)).filter_map(|c| c.value).collect();
        let sample = Sample { cpu: inputs.cpu, gpu: inputs.gpu, fans: spinning.iter().sum::<f32>() / spinning.len().max(1) as f32,
            watts: inputs.cpu_w.zip(inputs.gpu_w).map(|(a, b)| a + b).or(inputs.cpu_w).or(inputs.gpu_w),
        };
        let today = usage::day_of(&sys::stamp()).unwrap_or(0);
        let wall = crate::wall::estimate(&cfg.outlet, inputs.cpu_w, inputs.gpu_w);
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
        live.wall = wall;
        live.spinning = self.spin.as_ref().map(|s| s.0.clone());
        live.calibration = self.calib.as_ref().map(|c| Calibration { fan: c.fan.clone(), progress: c.step as f32 / CALIB_STEPS.len() as f32 });
        live.history.push_back(sample);
        while live.history.len() > HISTORY {
            live.history.pop_front();
        }
    }

    /// Сбрасывает обороты ступенями и запоминает, где вентилятор ещё крутится.
    fn calibrate(&mut self, frame: &Frame, inp: &Inputs, l: Limits, stale: bool) -> Option<(String, f32)> {
        let c = self.calib.as_mut()?;
        let hot = inp.cpu.is_some_and(|t| t > l.cpu - 12.0) || inp.gpu.is_some_and(|t| t > l.gpu - 12.0);
        let blind = stale || inp.cpu.is_none();
        let ctl = frame.controls.iter().find(|x| x.id == c.fan);
        if hot || blind || ctl.is_none() {
            self.calib = None;
            self.note(if blind { "Проверка прервана: не видно температуру процессора" } else if hot { "Проверка прервана: железо слишком горячее" } else { "Вентилятор пропал, проверка прервана" }, true);
            return None;
        }
        // Большой вентилятор долго выбегает: ждём, пока обороты перестанут меняться.
        let rpm = ctl.and_then(|x| x.rpm).unwrap_or(0.0);
        let calm = (rpm - c.last).abs() <= 15.0 + rpm * 0.02;
        c.last = rpm;
        if c.since.elapsed() >= CALIB_WAIT && (calm || c.since.elapsed() >= CALIB_WAIT * 3) {
            c.rpm.push((CALIB_STEPS[c.step], rpm));
            c.step += 1;
            c.since = Instant::now();
        }
        if c.step < CALIB_STEPS.len() {
            return Some((c.fan.clone(), CALIB_STEPS[c.step]));
        }
        let done = self.calib.take()?;
        let top = done.rpm[0].1;
        if top < 100.0 {
            self.note("Обороты не читаются: проверьте, подключён ли вентилятор", true);
            return None;
        }
        // Наименьшая ступень, выше которой вентилятор ни разу не остановился, плюс запас на пуск.
        let low = done.rpm.iter().take_while(|(_, r)| *r > 100.0).last().map_or(100.0, |x| x.0);
        let min = if low == 0.0 { 0.0 } else { (low + 4.0).min(100.0) };
        let mut g = self.e.lock();
        if let Some(f) = g.cfg.fans.get_mut(&done.fan) {
            f.min = min;
            f.max_rpm = Some(top);
            f.seen = true;
            let text = format!("{}: крутится от {:.0}%, на полном ходу {:.0} об/мин", f.label, min, top);
            g.note = Some((text, false));
        }
        None
    }

    fn save_memory(&mut self) {
        if self.persist && self.memory != self.memory_saved {
            let path = Config::dir().join("learned.json");
            if serde_json::to_vec(&self.memory).is_ok_and(|b| std::fs::write(path, b).is_ok()) {
                self.memory_saved = self.memory.clone();
            }
        }
    }

    fn save_usage(&self) {
        if self.persist {
            let _ = self.usage.save();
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
