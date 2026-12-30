//! ПК на столе: кристалл, радиатор с массой, воздух в корпусе, видеокарта и вентиляторы с выбегом.
//! Числа подобраны под башенный кулер и карту с двумя вентиляторами. На нём меряем рыскание, перегрев и лишний шум.
use super::*;
use crate::config::Preset;

#[derive(Clone, Copy)]
pub struct Pc {
    pub room: f32,
    /// Во сколько раз хуже отводит тепло: пыль на радиаторе или маленький кулер.
    pub dust: f32,
    /// Дрожь датчика процессора в градусах.
    pub jitter: f32,
    /// Плата не подписала разъёмы: кулер процессора числится корпусным.
    pub unnamed: bool,
    pub can_stop: bool,
}
pub const PC: Pc = Pc { room: 24.0, dust: 1.0, jitter: 3.0, unnamed: false, can_stop: false };

#[derive(Debug, Default, Clone)]
pub struct Score {
    pub cpu_max: f32,
    pub cpu_avg: f32,
    pub gpu_max: f32,
    pub gpu_avg: f32,
    /// Средние и наибольшие проценты кулера, видеокарты и корпусного.
    pub avg: [f32; 3],
    pub top: [f32; 3],
    /// Сколько процентов в минуту вентилятор проходит туда и обратно: это и слышно как рыскание.
    pub travel: [f32; 3],
    /// Сколько раз за час разворачивался больше чем на 5%.
    pub turns: [u32; 3],
    pub panics: u32,
}

pub struct Desk {
    pc: Pc,
    smart: Smart,
    mode: Mode,
    limits: Limits,
    die: f32,
    sink: f32,
    gpu: f32,
    air: f32,
    rpm: [f32; 3],
    st: [FanState; 3],
    mem: [Learned; 3],
    seed: u32,
    burst: f32,
}

impl Desk {
    pub fn new(pc: Pc, preset: usize) -> Self {
        let p = &Preset::builtin()[preset];
        let limits = Limits { cpu: 88.0, gpu: 86.0 };
        Self {
            pc,
            smart: p.smart,
            mode: p.default_mode.clone(),
            limits,
            die: 40.0,
            sink: 36.0,
            gpu: 38.0,
            air: 28.0,
            rpm: [0.3; 3],
            st: Default::default(),
            mem: Default::default(),
            seed: 7,
            burst: 0.0,
        }
    }
    pub fn with_mode(mut self, m: Mode) -> Self {
        self.mode = m;
        self
    }
    fn rnd(&mut self) -> f32 {
        self.seed = self.seed.wrapping_mul(1664525).wrapping_add(1013904223);
        (self.seed >> 8) as f32 / (1 << 24) as f32 * 2.0 - 1.0
    }

    /// `load(t)` даёт ватты процессора и видеокарты.
    pub fn go(&mut self, secs: usize, load: impl Fn(usize) -> (f32, f32)) -> Score {
        let mut s = Score::default();
        let mut edge: [(f32, f32); 3] = [(-1.0, 0.0); 3];
        let mut prev = [f32::NAN; 3];
        for t in 0..secs {
            let (cw, gw) = load(t);
            // Карта греет корпус, корпусные выносят тепло наружу.
            let flow = 0.15 + 0.85 * (0.75 * self.rpm[2] + 0.25 * self.rpm[0]);
            let air = self.pc.room + (cw + gw) / (12.0 + 38.0 * flow);
            self.air += (air - self.air) / 40.0;
            let r = self.pc.dust * (0.10 + 0.075 / (0.15 + self.rpm[0]));
            self.sink += (self.air + cw * r - self.sink) / (450.0 * r);
            self.die += (self.sink + cw * 0.22 - self.die) / 1.6;
            let gpu = self.air + gw * (0.07 + 0.05 / (0.15 + self.rpm[1]));
            self.gpu += (gpu - self.gpu) / 45.0;
            // Фоновые задачи Windows дёргают датчик раз в несколько секунд.
            let kick = self.rnd();
            self.burst = if kick > 0.93 { self.pc.jitter * 2.5 } else { self.burst * 0.4 };
            let noise = self.rnd() * self.pc.jitter * 0.4;
            let inp = Inputs {
                cpu: Some((self.die + noise + self.burst).round()),
                gpu: Some(self.gpu.round()),
                cpu_load: (cw - 20.0).clamp(1.0, 100.0),
                gpu_load: (gw / 2.2).min(100.0),
                cpu_w: Some(cw + self.burst * 1.5 + noise),
                gpu_w: Some(gw),
                disk: None,
            };
            for i in 0..3 {
                let place = [if self.pc.unnamed { Place::Rear } else { Place::Cpu }, Place::Gpu, Place::Front][i];
                let fan = Fan { label: String::new(), own_name: false, place, min: 0.0, max_rpm: None, can_stop: self.pc.can_stop || i == 1, seen: true, avoid: None, trim: 0.0, blind: false, count: 1, spots: 0 };
                let ctx = Ctx { smart: &self.smart, fan: &fan, inp: &inp, frame: &Frame::default(), limits: self.limits, dt: 1.0, help: false, learn: true, taken: false };
                let was = self.st[i].panicking();
                let out = self.st[i].step(&self.mode, &mut self.mem[i], &ctx);
                s.panics += (!was && self.st[i].panicking()) as u32;
                // Карта под управлением драйвера: стоит до 50 градусов, потом крутит сама.
                let pct = out.unwrap_or(if self.gpu < 50.0 { 0.0 } else { 30.0 + (self.gpu - 50.0) * 1.6 });
                let want = if pct < 12.0 { 0.0 } else { pct / 100.0 };
                self.rpm[i] += (want - self.rpm[i]) / 1.8;
                s.avg[i] += pct / secs as f32;
                s.top[i] = s.top[i].max(pct);
                if !prev[i].is_nan() {
                    s.travel[i] += (pct - prev[i]).abs() * 60.0 / secs as f32;
                }
                prev[i] = pct;
                let (at, dir) = edge[i];
                if at < 0.0 {
                    edge[i] = (pct, 0.0);
                } else if (pct - at) * dir > 0.0 {
                    edge[i].0 = pct;
                } else if (pct - at).abs() > 5.0 {
                    s.turns[i] += (dir != 0.0) as u32;
                    edge[i] = (pct, (pct - at).signum());
                }
            }
            s.cpu_max = s.cpu_max.max(self.die);
            s.gpu_max = s.gpu_max.max(self.gpu);
            s.cpu_avg += self.die / secs as f32;
            s.gpu_avg += self.gpu / secs as f32;
        }
        s
    }
}

pub const IDLE: (f32, f32) = (28.0, 18.0);
pub const GAME: (f32, f32) = (68.0, 190.0);
pub const STRESS: (f32, f32) = (118.0, 20.0);
/// Игра, в которой нагрузка плавает: меню, загрузка, бой.
pub fn waves(t: usize) -> (f32, f32) {
    match t % 150 {
        0..60 => (74.0, 200.0),
        60..80 => (95.0, 90.0),
        80..110 => (50.0, 120.0),
        _ => (70.0, 210.0),
    }
}
/// Браузер: простой, раз в 20 секунд открывается страница.
pub fn browse(t: usize) -> (f32, f32) {
    if t % 20 < 3 { (75.0, 25.0) } else { IDLE }
}

/// Таблица для глаз: `cargo test table -- --ignored --nocapture`.
#[test]
#[ignore]
fn table() {
    let show = |n: &str, s: Score| {
        println!(
            "  {n:11} цп {:3.0}/{:3.0} карта {:3.0}/{:3.0} ср {:3.0} {:3.0} {:3.0} макс {:3.0} {:3.0} {:3.0} ход {:5.1} {:5.1} {:5.1} разв {:3} {:3} {:3} паник {}",
            s.cpu_avg, s.cpu_max, s.gpu_avg, s.gpu_max, s.avg[0], s.avg[1], s.avg[2], s.top[0], s.top[1], s.top[2], s.travel[0], s.travel[1], s.travel[2], s.turns[0], s.turns[1], s.turns[2], s.panics
        )
    };
    for (name, pc) in [
        ("обычный", PC),
        ("без подписей", Pc { unnamed: true, ..PC }),
        ("с остановкой", Pc { can_stop: true, ..PC }),
        ("жара 34", Pc { room: 34.0, ..PC }),
        ("пыль", Pc { dust: 1.7, ..PC }),
        ("слабый кулер", Pc { dust: 2.3, ..PC }),
    ] {
        for preset in 0..3 {
            println!("== {name}, пресет {preset}");
            let mut d = Desk::new(pc, preset);
            show("простой", d.go(1800, |_| IDLE));
            show("браузер", d.go(1800, browse));
            show("игра", d.go(3600, |_| GAME));
            show("волны", d.go(3600, waves));
            show("игра снова", d.go(1800, |_| GAME));
            show("стресс", d.go(1800, |_| STRESS));
            show("остывание", d.go(900, |_| IDLE));
            println!("  изучено {:?}", d.mem.iter().map(|m| m.known()).collect::<Vec<_>>());
        }
    }
    for (name, m) in [("ручной 25", Mode::Fixed(25.0)), ("кривая", Mode::Curve(Default::default()))] {
        println!("== {name}, пыль");
        let mut d = Desk::new(Pc { dust: 1.7, ..PC }, 1).with_mode(m);
        show("стресс", d.go(3600, |_| STRESS));
        show("волны", d.go(3600, waves));
    }
}

/// Датчик дрожит, а вентилятор нет: в ровной игре обороты почти не меняются.
#[test]
fn steady_game_sounds_steady() {
    for preset in 0..3 {
        let mut d = Desk::new(PC, preset);
        d.go(1800, |_| GAME);
        let s = d.go(3600, |_| GAME);
        assert!(s.travel.iter().all(|t| *t < 15.0), "пресет {preset}: {s:?}");
        let target = Preset::builtin()[preset].smart.target;
        assert!(s.cpu_max < target + 4.0 && s.gpu_max < target + 4.0, "пресет {preset}: {s:?}");
    }
}

#[test]
fn page_loads_do_not_rev_the_fans() {
    for preset in 0..3 {
        let mut d = Desk::new(PC, preset);
        d.go(300, |_| IDLE);
        let s = d.go(1800, browse);
        assert!(s.turns[0] == 0 && s.travel[0] < 2.0, "пресет {preset}: {s:?}");
    }
}

/// Жара, пыль и слабый кулер вместе с нагрузкой: полный ход там, где он нужен, и без метаний от минимума к максимуму.
#[test]
fn hard_conditions_stay_safe() {
    for pc in [Pc { room: 34.0, ..PC }, Pc { dust: 1.7, ..PC }, Pc { room: 34.0, dust: 1.4, unnamed: true, ..PC }] {
        for preset in 0..3 {
            let mut d = Desk::new(pc, preset);
            d.go(600, |_| IDLE);
            let s = d.go(1800, |_| STRESS);
            // Лучше полного хода не охладить ничем: сравниваем с ним.
            let best = Desk::new(pc, preset).with_mode(Mode::Fixed(100.0)).go(1800, |_| STRESS);
            assert!(s.cpu_max < best.cpu_max.max(88.0) + 2.0, "пресет {preset}: {s:?} против {best:?}");
            assert!(s.travel[0] < 25.0, "пресет {preset}: {s:?}");
            assert!(d.go(3600, waves).panics == 0, "пресет {preset}");
        }
    }
    let s = Desk::new(Pc { dust: 1.7, ..PC }, 1).with_mode(Mode::Fixed(25.0)).go(3600, waves);
    assert!(s.panics < 4 && s.cpu_max < 88.0, "{s:?}");
}

/// Цель не достать и на пределе: регулятор находит обороты тише, а теплее почти не становится.
#[test]
fn useless_speed_is_dropped() {
    let pc = Pc { room: 34.0, ..PC };
    let mut d = Desk::new(pc, 1);
    d.go(1800, |_| GAME);
    let s = d.go(1800, |_| GAME);
    let mut full = Desk::new(pc, 1).with_mode(Mode::Fixed(80.0));
    full.go(1800, |_| GAME);
    let f = full.go(1800, |_| GAME);
    assert!(s.avg[0] < 72.0 && s.cpu_avg < f.cpu_avg + 3.0 && s.travel[0] < 6.0, "{s:?} против {f:?}");
}

/// Бой, меню, загрузка: обороты стоят почти ровно, а средний шум не растёт.
#[test]
fn waves_in_a_game_do_not_pump_the_fans() {
    for (preset, loud) in [(0, 30.0), (1, 42.0), (2, 80.0)] {
        let mut d = Desk::new(PC, preset);
        d.go(1800, waves);
        let s = d.go(3600, waves);
        assert!(s.travel[0] < 6.0 && s.avg[0] < loud && s.panics == 0, "пресет {preset}: {s:?}");
        assert!(s.cpu_max < Preset::builtin()[preset].smart.target + 9.0, "пресет {preset}: {s:?}");
    }
}

/// После игры корпусный ещё минуты гонит тепло, потом затихает. Кулеру процессора это ни к чему.
#[test]
fn case_is_aired_after_a_game() {
    let mut d = Desk::new(PC, 1);
    d.go(1800, |_| GAME);
    let soon = d.go(120, |_| IDLE);
    let why = d.st[2].why;
    let later = {
        d.go(780, |_| IDLE);
        d.go(300, |_| IDLE)
    };
    assert!(soon.avg[2] > later.avg[2] + 6.0 && why == Why::Purge, "{soon:?} {why:?} {later:?}");
    assert!(soon.turns[2] <= 1 && later.travel[2] < 1.0, "{soon:?} {later:?}");
}

/// Накопитель перегрелся в простое: корпусный помогает, кулер процессора ни при чём.
#[test]
fn hot_drive_calls_case_fans() {
    let smart = Preset::builtin()[1].smart;
    let run = |place, disk| {
        let (mut st, mut mem) = (FanState::default(), Learned::default());
        let fan = Fan { label: String::new(), own_name: false, place, min: 0.0, max_rpm: None, can_stop: true, seen: true, avoid: None, trim: 0.0, blind: false, count: 1, spots: 0 };
        let inp = Inputs { cpu: Some(42.0), cpu_w: Some(25.0), disk: Some(disk), ..Default::default() };
        let mut out = None;
        for _ in 0..200 {
            out = st.step(&Mode::Smart, &mut mem, &Ctx { smart: &smart, fan: &fan, inp: &inp, frame: &Frame::default(), limits: Limits { cpu: 88.0, gpu: 86.0 }, dt: 1.0, help: false, learn: true, taken: false });
        }
        (out.unwrap(), st.why)
    };
    let (hot, why) = run(Place::Rear, 78.0);
    assert!(hot > 55.0 && why == Why::Disk, "{hot} {why:?}");
    assert_eq!((run(Place::Rear, 50.0).0, run(Place::Cpu, 78.0).0), (0.0, 0.0));
}
