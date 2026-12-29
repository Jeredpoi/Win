//! Регулятор: превращает температуру в проценты. Без железа и часов, поэтому целиком под тестами.
//!
//! Умный режим складывается из четырёх частей:
//! 1. Память. Для каждого уровня нагрузки запоминается, каких оборотов хватает, чтобы держать цель.
//!    Нагрузка скакнула, и вентилятор сразу идёт к выученному значению, не дожидаясь нагрева.
//! 2. ПИ-регулятор доводит остаток и смотрит на шесть секунд вперёд по скорости нагрева.
//! 3. Терпение. Скачок на пару секунд от открытия вкладки не раскручивает вентилятор.
//! 4. Тишина. В долгом простое вентилятор, которому это разрешено, останавливается.
use crate::config::{Fan, Mode, Place, Smart, Source};
use crate::hw::Frame;
use serde::{Deserialize, Serialize};

pub fn curve_at(points: &[(f32, f32)], t: f32) -> f32 {
    let (Some(first), Some(last)) = (points.first(), points.last()) else { return 100.0 };
    if t <= first.0 {
        return first.1;
    }
    for w in points.windows(2) {
        let ((x0, y0), (x1, y1)) = (w[0], w[1]);
        if t <= x1 {
            return if x1 - x0 < 0.01 { y1 } else { y0 + (y1 - y0) * (t - x0) / (x1 - x0) };
        }
    }
    last.1
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Inputs {
    pub cpu: Option<f32>,
    pub gpu: Option<f32>,
    pub cpu_load: f32,
    pub gpu_load: f32,
    pub cpu_w: Option<f32>,
    pub gpu_w: Option<f32>,
}

impl Inputs {
    fn hottest(&self) -> Option<f32> {
        self.cpu.into_iter().chain(self.gpu).reduce(f32::max)
    }

    pub fn pick(&self, src: &Source, place: Place, frame: &Frame) -> Option<f32> {
        match src {
            Source::Cpu => self.cpu,
            Source::Gpu => self.gpu,
            Source::Hottest => self.hottest(),
            Source::Sensor(id) => frame.temp_by_id(id),
            Source::Auto => match place {
                Place::Cpu | Place::Pump => self.cpu,
                Place::Gpu => self.gpu,
                _ => self.hottest(),
            },
        }
    }

    /// Уровень нагрузки в ступенях памяти. Ватты точнее процентов: 100% в игре и в стресс-тесте греют по-разному.
    fn level(&self, place: Place) -> f32 {
        let cpu = self.cpu_w.map_or(self.cpu_load / 10.0, |w| w / 20.0);
        let gpu = self.gpu_w.map_or(self.gpu_load / 10.0, |w| w / 35.0);
        let v = match place {
            Place::Cpu | Place::Pump => cpu,
            Place::Gpu => gpu,
            _ => (cpu + gpu) / 2.0,
        };
        v.clamp(0.0, (CELLS - 1) as f32)
    }

    fn load(&self, place: Place) -> f32 {
        match place {
            Place::Cpu | Place::Pump => self.cpu_load,
            Place::Gpu => self.gpu_load,
            _ => self.cpu_load.max(self.gpu_load),
        }
    }
}

const CELLS: usize = 12;

/// Память одного вентилятора в одном пресете: сколько процентов нужно на каждой ступени нагрузки.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Learned {
    /// Настройки, при которых училась. Человек их поменял, значит учимся заново.
    key: (i32, i32, i32),
    cells: [Option<f32>; CELLS],
}

impl Learned {
    fn check(&mut self, s: &Smart) {
        let key = (s.target.round() as i32, s.min.round() as i32, s.max.round() as i32);
        if self.key != key {
            *self = Self { key, ..Self::default() };
        }
    }

    pub fn known(&self) -> usize {
        self.cells.iter().flatten().count()
    }

    fn at(&self, level: f32) -> Option<f32> {
        let known = || self.cells.iter().enumerate().filter_map(|(i, c)| c.map(|c| (i as f32, c)));
        let below = known().filter(|(i, _)| *i <= level).last();
        let above = known().find(|(i, _)| *i >= level);
        match (below, above) {
            (Some(a), Some(b)) if b.0 - a.0 > 0.01 => Some(a.1 + (b.1 - a.1) * (level - a.0) / (b.0 - a.0)),
            (Some(a), Some(_)) => Some(a.1),
            // Дальше чем на полторы ступени от изученного не гадаем.
            (Some(a), None) if level - a.0 <= 1.5 => Some(a.1),
            (None, Some(b)) if b.0 - level <= 1.5 => Some(b.1),
            _ => None,
        }
    }

    fn learn(&mut self, level: f32, out: f32) {
        let c = &mut self.cells[(level.round() as usize).min(CELLS - 1)];
        *c = Some(c.map_or(out, |old| old + (out - old) * 0.2));
    }
}

/// Почему скорость сейчас такая. Показываем человеку.
#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub enum Why {
    #[default]
    Bios,
    NoSensor,
    Manual,
    Curve,
    Panic,
    Spike,
    Ahead,
    Silent,
    Cooling,
    Floor,
    Ceiling,
    Holding,
}

impl Why {
    pub fn text(self) -> &'static str {
        match self {
            Why::Bios => "Управляет BIOS",
            Why::NoSensor => "Датчик молчит, управление у BIOS",
            Why::Manual => "Скорость задана вручную",
            Why::Curve => "Идёт по кривой",
            Why::Panic => "Перегрев, полный ход",
            Why::Spike => "Короткий скачок, пока не разгоняюсь",
            Why::Ahead => "Нагрузка выросла, разгоняюсь заранее",
            Why::Silent => "Простой, стою в тишине",
            Why::Cooling => "Остывает, плавно сбавляю",
            Why::Floor => "Прохладно, хватает минимума",
            Why::Ceiling => "Упёрся в верхний предел пресета",
            Why::Holding => "Держу температуру",
        }
    }
}

pub struct Ctx<'a> {
    pub smart: &'a Smart,
    pub fan: &'a Fan,
    pub inp: &'a Inputs,
    pub frame: &'a Frame,
    pub critical: f32,
    pub dt: f32,
}

#[derive(Clone, Debug, Default)]
pub struct FanState {
    /// Быстро и медленно сглаженная температура.
    temp: Option<f32>,
    soak: f32,
    slope: f32,
    level: Option<f32>,
    integral: f32,
    /// Сколько секунд длится скачок, простой и ровная работа.
    spike: f32,
    idle: f32,
    steady: f32,
    silent: bool,
    held: Option<f32>,
    out: Option<f32>,
    panic: bool,
    pub why: Why,
}

impl FanState {
    /// Процент для вентилятора или `None`, если им управляет BIOS.
    pub fn step(&mut self, mode: &Mode, mem: &mut Learned, c: &Ctx) -> Option<f32> {
        let src = match mode {
            Mode::Bios => {
                *self = Self::default();
                return None;
            }
            Mode::Curve(c) => c.source.clone(),
            _ => Source::Auto,
        };
        let reading = c.inp.pick(&src, c.fan.place, c.frame);

        // Перегрев важнее любых настроек. Отпускаем с запасом, чтобы не дёргаться на границе.
        let hot = c.inp.hottest().unwrap_or(0.0).max(reading.unwrap_or(0.0));
        self.panic = hot >= c.critical || (self.panic && hot > c.critical - 10.0);
        if self.panic {
            self.why = Why::Panic;
            self.silent = false;
            self.out = Some(100.0);
            return self.out;
        }

        if let Mode::Fixed(p) = mode {
            self.temp = None;
            self.why = Why::Manual;
            self.out = Some(floor(*p, c.fan));
            return self.emit(c.fan);
        }

        // Датчик пропал: вслепую не крутим, пусть решает BIOS.
        let Some(raw) = reading else {
            *self = Self { why: Why::NoSensor, ..Self::default() };
            return None;
        };

        let dt = c.dt;
        let first = self.temp.is_none();
        let prev = self.temp.unwrap_or(raw);
        let temp = prev + (raw - prev) * (dt / 2.5).min(1.0);
        self.temp = Some(temp);
        if first {
            self.soak = raw;
        }
        self.slope += ((temp - prev) / dt - self.slope) * (dt / 4.0).min(1.0);

        let (want, up, down) = match mode {
            Mode::Curve(curve) => {
                // Вверх идём сразу, вниз только когда остыло на 3 градуса.
                let held = self.held.map_or(temp, |h| if temp > h { temp } else { h.min(temp + 3.0) });
                self.held = Some(held);
                self.why = Why::Curve;
                (curve_at(&curve.points, held), 12.0, 4.0)
            }
            _ => {
                mem.check(c.smart);
                let want = self.smart(mem, raw, temp, c);
                let rush = if self.why == Why::Ahead { 1.6 } else { 1.0 };
                (want, (4.0 + 10.0 * c.smart.response) * rush, 1.0 + 2.0 * c.smart.response)
            }
        };

        let want = floor(want, c.fan);
        let out = match self.out {
            None => want,
            // Меньше двух процентов на слух не отличить, а щёлкать оборотами незачем.
            Some(o) if (want - o).abs() < 2.0 && want < 99.5 && want > 0.0 => o,
            Some(o) => o + (want - o).clamp(-down * dt, up * dt),
        };
        // На плавном ходу можно попасть в мёртвую зону между нулём и минимумом.
        self.out = Some(if out < c.fan.min { if want == 0.0 { 0.0 } else { c.fan.min } } else { out });
        self.emit(c.fan)
    }

    /// Последняя правка перед отправкой: обходим обороты, на которых корпус гудит.
    fn emit(&self, fan: &Fan) -> Option<f32> {
        let out = self.out?;
        // Видеокарта сама умеет останавливать вентиляторы, а программно ниже 30% часто не пускает.
        if out == 0.0 && fan.place == Place::Gpu {
            return None;
        }
        match fan.avoid {
            Some((lo, hi)) if out > lo && out < hi => Some(if fan.place != Place::Pump && out < (lo + hi) / 2.0 { lo.max(fan.min) } else { hi }),
            _ => Some(out),
        }
    }

    fn smart(&mut self, mem: &mut Learned, raw: f32, temp: f32, c: &Ctx) -> f32 {
        let (s, dt, place) = (c.smart, c.dt, c.fan.place);
        let lazy = 1.0 - s.response;
        let span = s.max - s.min;
        // Насосу и вентиляторам карты терпеть незачем: у них масса и так сглаживает скачки.
        let patience = if matches!(place, Place::Pump) { 0.0 } else { 1.5 + 8.0 * lazy };

        let now = c.inp.level(place);
        let level = self.level.map_or(now, |l| l + (now - l) * (dt / 3.0).min(1.0));
        self.level = Some(level);

        // Скачок: горячее, чем недавно, но ещё далеко до опасного.
        self.spike = if raw > self.soak + 4.0 { self.spike + dt } else { 0.0 };
        let spiking = self.spike > 0.0 && self.spike <= patience && raw < c.critical - 14.0;
        let t = if spiking { self.soak.min(temp) } else { temp };
        if !spiking {
            // Пока решаем, скачок ли это, точка отсчёта стоит на месте.
            self.soak += (raw - self.soak) * (dt / (4.0 + 10.0 * lazy)).min(1.0);
        }

        // Простой: холодно и не греется. Возвращаемся с запасом, чтобы не включаться раз в минуту.
        let calm = temp < s.target - 14.0 && self.slope < 0.1;
        self.idle = if calm { self.idle + dt } else { 0.0 };
        if self.silent && temp > s.target - 7.0 {
            self.silent = false;
        } else if c.fan.can_stop && self.idle > 25.0 {
            self.silent = true;
        }
        if self.silent {
            self.why = Why::Silent;
            self.integral = 0.0;
            return 0.0;
        }

        let guess = s.min + c.inp.load(place) / 100.0 * span * 0.3;
        let known = mem.at(level);
        let base = known.unwrap_or(guess);
        let ahead = if spiking { 0.0 } else { (self.slope * 6.0).clamp(0.0, 8.0) };
        let err = t + ahead - s.target;
        let kp = 1.5 + 2.0 * s.response;
        let ki = 0.03 + 0.05 * s.response;
        let raw_out = base + kp * err + self.integral;
        // Не копим ошибку, когда упёрлись в предел.
        if !spiking && (raw_out < s.max || err < 0.0) && (raw_out > s.min || err > 0.0) {
            self.integral = (self.integral + ki * err * dt).clamp(-span, span);
        }
        // За 8 градусов до критической потолок пресета плавно снимается.
        let relief = ((temp - (c.critical - 8.0)) / 8.0).clamp(0.0, 1.0);
        let out = (base + kp * err + self.integral).clamp(s.min, s.max + (100.0 - s.max) * relief);

        // Ровно держим цель или уверенно лежим на пределе: это и есть знание, запоминаем.
        let still = self.slope.abs() < 0.12 && (level - now).abs() < 0.4;
        let settled = (t - s.target).abs() < 2.0 || (out <= s.min + 0.5 && t < s.target) || (out >= s.max - 0.5 && t > s.target);
        self.steady = if still && settled { self.steady + dt } else { 0.0 };
        if self.steady > 12.0 && relief == 0.0 {
            mem.learn(level, out);
            // Память взяла часть работы на себя, интеграл отдаёт ровно столько же. Обороты не прыгают.
            let after = mem.at(level).unwrap_or(base);
            self.integral = (self.integral - (after - base)).clamp(-span, span);
            self.steady = 6.0;
        }

        let cur = self.out.unwrap_or(out);
        self.why = if spiking {
            Why::Spike
        } else if out >= s.max - 0.5 && t > s.target + 1.0 {
            Why::Ceiling
        } else if out > cur + 4.0 {
            Why::Ahead
        } else if out < cur - 4.0 {
            Why::Cooling
        } else if out <= s.min + 1.0 {
            Why::Floor
        } else {
            Why::Holding
        };
        out
    }

    pub fn panicking(&self) -> bool {
        self.panic
    }
}

fn floor(want: f32, fan: &Fan) -> f32 {
    let want = want.clamp(0.0, 100.0);
    if fan.place == Place::Pump {
        return want.max(60.0);
    }
    if want < 1.0 && fan.can_stop { 0.0 } else { want.max(fan.min) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Curve, Preset};
    use crate::hw::Backend;
    use crate::hw::demo::Demo;

    fn fan(place: Place) -> Fan {
        Fan { label: "x".into(), place, min: 20.0, max_rpm: None, can_stop: false, seen: true, avoid: None }
    }
    fn at(t: f32) -> Inputs {
        Inputs { cpu: Some(t), cpu_load: 50.0, ..Default::default() }
    }
    const S: Smart = Smart { target: 65.0, min: 25.0, max: 80.0, response: 0.5 };

    fn run(st: &mut FanState, m: &Mode, f: &Fan, inp: &Inputs) -> Option<f32> {
        st.step(m, &mut Learned::default(), &Ctx { smart: &S, fan: f, inp, frame: &Frame::default(), critical: 92.0, dt: 1.0 })
    }

    #[test]
    fn curve_interpolates_and_clamps() {
        let p = [(40.0, 20.0), (60.0, 60.0), (60.0, 80.0)];
        assert_eq!(curve_at(&p, 10.0), 20.0);
        assert_eq!(curve_at(&p, 50.0), 40.0);
        assert_eq!(curve_at(&p, 90.0), 80.0);
    }

    #[test]
    fn overheat_beats_every_mode_except_bios() {
        let zero = Curve { source: Source::Cpu, points: vec![(0.0, 0.0), (100.0, 0.0)] };
        for m in [Mode::Fixed(20.0), Mode::Smart, Mode::Curve(zero)] {
            let mut st = FanState::default();
            assert_eq!(run(&mut st, &m, &fan(Place::Cpu), &at(95.0)), Some(100.0));
            // Держим, пока не остынет с запасом.
            assert_eq!(run(&mut st, &m, &fan(Place::Cpu), &at(85.0)), Some(100.0));
            assert!(run(&mut st, &m, &fan(Place::Cpu), &at(60.0)).unwrap() < 100.0);
        }
        assert_eq!(run(&mut FanState::default(), &Mode::Bios, &fan(Place::Cpu), &at(95.0)), None);
    }

    #[test]
    fn lost_sensor_returns_fan_to_bios() {
        assert_eq!(run(&mut FanState::default(), &Mode::Smart, &fan(Place::Cpu), &Inputs::default()), None);
    }

    #[test]
    fn pump_never_slows_below_60() {
        let mut p = fan(Place::Pump);
        p.avoid = Some((50.0, 70.0));
        assert_eq!(run(&mut FanState::default(), &Mode::Fixed(10.0), &p, &at(40.0)), Some(70.0));
    }

    #[test]
    fn humming_band_is_skipped() {
        let mut f = fan(Place::Front);
        f.avoid = Some((40.0, 50.0));
        for (ask, got) in [(39.0, 39.0), (42.0, 40.0), (48.0, 50.0), (55.0, 55.0)] {
            assert_eq!(run(&mut FanState::default(), &Mode::Fixed(ask), &f, &at(40.0)), Some(got));
        }
    }

    #[test]
    fn curve_ignores_small_cooldown() {
        let (m, f) = (Mode::Curve(Curve::default()), fan(Place::Cpu));
        let mut st = FanState::default();
        let a = run(&mut st, &m, &f, &at(65.0));
        for _ in 0..20 {
            assert_eq!(run(&mut st, &m, &f, &at(62.5)), a);
        }
    }

    #[test]
    fn short_spike_is_ignored_but_real_heat_is_not() {
        let f = fan(Place::Cpu);
        let mut st = FanState::default();
        for _ in 0..60 {
            run(&mut st, &Mode::Smart, &f, &at(50.0));
        }
        let calm = run(&mut st, &Mode::Smart, &f, &at(50.0)).unwrap();
        for _ in 0..3 {
            let out = run(&mut st, &Mode::Smart, &f, &at(72.0)).unwrap();
            assert!((out - calm).abs() < 3.0, "сорвался на скачке: {calm} и {out}");
            assert_eq!(st.why, Why::Spike);
        }
        let mut out = 0.0;
        for _ in 0..25 {
            out = run(&mut st, &Mode::Smart, &f, &at(72.0)).unwrap();
        }
        assert!(out > calm + 15.0, "проспал нагрев: {out}");
    }

    #[test]
    fn stops_when_idle_and_wakes_without_flapping() {
        let mut f = fan(Place::Front);
        f.can_stop = true;
        let mut st = FanState::default();
        let mut out = None;
        for _ in 0..90 {
            out = run(&mut st, &Mode::Smart, &f, &at(42.0));
        }
        assert_eq!(out, Some(0.0));
        // Чуть потеплело: ещё рано.
        for _ in 0..20 {
            assert_eq!(run(&mut st, &Mode::Smart, &f, &at(54.0)), Some(0.0));
        }
        for _ in 0..10 {
            out = run(&mut st, &Mode::Smart, &f, &at(63.0));
        }
        assert!(out.unwrap() >= f.min);
        // Видеокарту останавливает она сама.
        f.place = Place::Gpu;
        let cold = Inputs { gpu: Some(40.0), ..Default::default() };
        let mut st = FanState::default();
        for _ in 0..90 {
            out = run(&mut st, &Mode::Smart, &f, &cold);
        }
        assert_eq!((out, st.why), (None, Why::Silent));
    }

    /// Полный ПК на тепловой модели с заданной по времени нагрузкой процессора.
    struct Rig {
        demo: Demo,
        st: Vec<FanState>,
        mem: Vec<Learned>,
        smart: Smart,
    }
    impl Rig {
        fn new(preset: usize) -> Self {
            Self { demo: Demo::default(), st: vec![Default::default(); 7], mem: vec![Default::default(); 7], smart: Preset::builtin()[preset].smart }
        }
        /// Температуры и проценты кулера по секундам.
        fn go(&mut self, load: f32, secs: usize) -> Vec<(f32, f32)> {
            self.demo.cpu_load = load;
            self.demo.gpu_load = 30.0;
            (0..secs)
                .map(|_| {
                    self.demo.step(1.0);
                    let fr = self.demo.frame();
                    let inp = Inputs {
                        cpu: fr.cpu_temp(),
                        gpu: fr.gpu_temp(),
                        cpu_load: load,
                        gpu_load: 30.0,
                        cpu_w: fr.cpu_power(),
                        gpu_w: fr.gpu_power(),
                    };
                    let mut cpu_out = 0.0;
                    for (i, c) in fr.controls.iter().enumerate() {
                        let f = fan(if c.is_gpu() { Place::Gpu } else { Place::Cpu });
                        let ctx = Ctx { smart: &self.smart, fan: &f, inp: &inp, frame: &fr, critical: 92.0, dt: 1.0 };
                        let o = self.st[i].step(&Mode::Smart, &mut self.mem[i], &ctx);
                        self.demo.set(&c.id, o);
                        if i == 0 {
                            cpu_out = o.unwrap();
                        }
                    }
                    (self.demo.cpu, cpu_out)
                })
                .collect()
        }
        fn settle(preset: usize, load: f32) -> (f32, f32, f32) {
            let v = Self::new(preset).go(load, 1200).split_off(900);
            let max = v.iter().map(|x| x.1).fold(f32::MIN, f32::max);
            let min = v.iter().map(|x| x.1).fold(f32::MAX, f32::min);
            (v.iter().map(|x| x.0).sum::<f32>() / v.len() as f32, max - min, max)
        }
    }

    #[test]
    fn smart_holds_target_without_hunting() {
        let (temp, swing, _) = Rig::settle(1, 50.0);
        assert!((temp - 66.0).abs() < 2.5, "держит {temp}");
        assert!(swing < 6.0, "гуляет на {swing}%");
    }

    #[test]
    fn quiet_is_quieter_and_game_is_colder() {
        let (quiet, game) = (Rig::settle(0, 55.0), Rig::settle(2, 55.0));
        assert!(quiet.2 < game.2 - 8.0, "{quiet:?} {game:?}");
        assert!(quiet.0 > game.0 + 4.0, "{quiet:?} {game:?}");
    }

    #[test]
    fn second_run_is_better_than_first() {
        let mut rig = Rig::new(1);
        let miss = |v: &[(f32, f32)]| v.iter().map(|x| (x.0 - 66.0).abs()).sum::<f32>() / v.len() as f32;
        rig.go(35.0, 400);
        let first = miss(&rig.go(62.0, 500)[60..]);
        rig.go(35.0, 400);
        let second = miss(&rig.go(62.0, 500)[60..]);
        assert!(rig.mem[0].known() >= 2, "ничего не выучил");
        assert!(second < first, "первый раз промах {first}, второй {second}");
    }

    #[test]
    fn memory_forgets_when_settings_change() {
        let mut m = Learned::default();
        m.check(&S);
        m.learn(3.0, 50.0);
        m.check(&S);
        assert_eq!((m.at(3.0), m.at(4.2), m.at(6.0)), (Some(50.0), Some(50.0), None));
        m.check(&Smart { target: 70.0, ..S });
        assert_eq!(m.known(), 0);
    }
}
