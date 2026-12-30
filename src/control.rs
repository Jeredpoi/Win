//! Регулятор: превращает температуру в проценты. Без железа и часов, поэтому целиком под тестами.
//!
//! Умный режим складывается из четырёх частей:
//! 1. Память. Для каждого уровня нагрузки запоминается, каких оборотов хватает, чтобы держать цель.
//!    Нагрузка скакнула, и вентилятор сразу идёт к выученному значению, не дожидаясь нагрева.
//! 2. ПИ-регулятор доводит остаток и смотрит на шесть секунд вперёд по скорости нагрева.
//! 3. Терпение. Скачок на пару секунд от открытия вкладки не раскручивает вентилятор.
//! 4. Тишина. В долгом простое вентилятор, которому это разрешено, останавливается.
use crate::config::{Limits, Fan, Mode, Place, Smart, Source};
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
    /// Самый горячий накопитель.
    pub disk: Option<f32>,
}

impl Inputs {
    fn hottest(&self) -> Option<f32> {
        self.cpu.into_iter().chain(self.gpu).reduce(f32::max)
    }

    /// Видно ли то, что этот вентилятор обязан беречь. Корпусному мало одной холодной видеокарты.
    fn sees(&self, place: Place) -> bool {
        if place == Place::Gpu { self.gpu.is_some() } else { self.cpu.is_some() }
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

    /// Сколько градусов осталось до опасного у того, что охлаждает этот вентилятор.
    fn headroom(&self, place: Place, l: Limits) -> f32 {
        let cpu = self.cpu.map_or(f32::MAX, |t| l.cpu - t);
        let gpu = self.gpu.map_or(f32::MAX, |t| l.gpu - t);
        match place {
            Place::Cpu | Place::Pump => cpu,
            Place::Gpu => gpu,
            _ => cpu.min(gpu),
        }
    }

    /// Сколько тепла попадает в корпус. Без датчика мощности прикидываем по загрузке.
    fn heat(&self) -> f32 {
        self.cpu_w.unwrap_or(self.cpu_load * 0.9) + self.gpu_w.unwrap_or(self.gpu_load * 2.0)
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
    /// Чем вентилятор был, когда учился: кулеру процессора опыт корпусного не годится.
    #[serde(default)]
    place: Option<Place>,
    cells: [Option<f32>; CELLS],
}

impl Learned {
    fn check(&mut self, s: &Smart, place: Place) {
        let target = if place == Place::Gpu { s.gpu_target() } else { s.target };
        let key = (target.round() as i32, s.min.round() as i32, s.max.round() as i32);
        if self.key != key || self.place != Some(place) {
            *self = Self { key, place: Some(place), ..Self::default() };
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
    /// BIOS уже не вернуть до перезагрузки.
    NoBios,
    Fight,
    Refused,
    Manual,
    Curve,
    Panic,
    /// До перегрева рукой подать: добавляем к тому, что выбрал человек.
    Near,
    Spike,
    Ahead,
    Chasing,
    Silent,
    Cooling,
    Floor,
    /// Чипам хватает, но тёплый воздух из корпуса надо выгнать.
    Air,
    /// Нагрузка кончилась, а корпус ещё горячий.
    Purge,
    Ceiling,
    /// Быстрее крутить можно, но холоднее почти не станет.
    Enough,
    /// Ядро карты в порядке, а память или горячая точка нет.
    Memory,
    /// Корпусные обдувают горячий накопитель.
    Disk,
    Holding,
    /// Идёт замер пользы корпусных.
    Trial,
}

impl Why {
    pub fn text(self) -> &'static str {
        match self {
            Why::Bios => "Управляет BIOS",
            Why::NoSensor => "Датчик молчит, управление у BIOS",
            Why::NoBios => "BIOS вернётся после перезагрузки ПК, пока держу 60%",
            Why::Fight => "Скорость меняет кто-то ещё. Закройте FanControl, Armoury Crate, MSI Center и похожие программы",
            Why::Refused => "Карта не слушается: похоже, драйвер не даёт ею управлять",
            Why::Trial => "Держу скорость для замера",
            Why::Manual => "Скорость задана вручную",
            Why::Curve => "Идёт по вашему графику",
            Why::Panic => "Перегрев, полный ход",
            Why::Near => "Почти перегрев, добавляю к вашей настройке",
            Why::Spike => "Короткий скачок, скорость не меняю",
            Why::Ahead => "Нагрузка выросла, разгоняюсь заранее",
            Why::Chasing => "Греется, ускоряюсь",
            Why::Silent => "Стоит, потому что прохладно",
            Why::Cooling => "Остывает, плавно сбавляю",
            Why::Floor => "Прохладно, работает тихо",
            Why::Air => "Чипам прохладно, выдуваю тепло из корпуса",
            Why::Purge => "Нагрузка кончилась, выдуваю тепло из корпуса",
            Why::Ceiling => "Быстрее не разрешает пресет",
            Why::Enough => "Быстрее почти не поможет, поэтому тише",
            Why::Memory => "Греется память видеокарты, прибавляю",
            Why::Disk => "Греется накопитель, продуваю корпус",
            Why::Holding => "Температура в норме",
        }
    }
}

pub struct Ctx<'a> {
    pub smart: &'a Smart,
    pub fan: &'a Fan,
    pub inp: &'a Inputs,
    pub frame: &'a Frame,
    pub limits: Limits,
    pub dt: f32,
    /// Сосед встал: держим холоднее, чтобы закрыть его работу.
    pub help: bool,
    /// Условия обычные, увиденному можно верить. Во время проверки, раскрутки и помощи соседу не учимся.
    pub learn: bool,
    /// Вентилятором сейчас крутит проверка или раскрутка, а не регулятор.
    pub taken: bool,
}

/// Разница, которую на слух не заметить: ради неё обороты не трогаем.
const BAND: f32 = 3.0;

#[derive(Clone, Debug, Default)]
pub struct FanState {
    place: Option<Place>,
    /// Последние пять показаний: одиночный выброс датчика до регулятора не доходит.
    raw: Vec<f32>,
    /// Быстро и медленно сглаженная температура.
    temp: Option<f32>,
    soak: f32,
    slope: f32,
    level: Option<f32>,
    /// Сглаженное тепло: воздух в корпусе греется минутами, а не секундами.
    heat: Option<f32>,
    integral: f32,
    /// Чего регулятор хотел в последние секунды.
    recent: Vec<f32>,
    /// Насколько дольше обычного не сбавлять. Растёт, если обороты ходят туда и обратно, как в игре с боями и меню.
    hold: f32,
    /// Крайняя точка последнего хода, его направление и сколько секунд назад сбавляли.
    edge: (f32, f32),
    fell: f32,
    /// Сколько секунд длится скачок, простой и ровная работа.
    spike: f32,
    idle: f32,
    steady: f32,
    silent: bool,
    held: Option<f32>,
    out: Option<f32>,
    /// Сколько секунд горячее предела и сколько секунд молчит датчик.
    over: f32,
    missing: f32,
    /// Сглаженный запас до предела и добавка, которую он требует.
    room: Option<f32>,
    guard: f32,
    /// Остаток толчка: с места вентилятору нужно больше, чем на ходу.
    kick: f32,
    last: Option<f32>,
    /// На сколько опущен потолок, раз выше толку нет, и с чего начинали: температура и ступень нагрузки.
    cut: f32,
    top: Option<(f32, f32)>,
    top_secs: f32,
    panic: bool,
    pub why: Why,
}

impl FanState {
    /// Процент для вентилятора или `None`, если им управляет BIOS.
    pub fn step(&mut self, mode: &Mode, mem: &mut Learned, c: &Ctx) -> Option<f32> {
        if self.place.replace(c.fan.place).is_some_and(|p| p != c.fan.place) {
            // Вентилятор переставили: температура и нагрузка теперь другие, старый счёт не годится.
            *self = Self { place: self.place, out: self.out, ..self.moved() };
        }
        let want = self.decide(mode, mem, c);
        if self.last == Some(0.0) && want.is_some_and(|w| w > 0.0) {
            self.kick(2.0);
        }
        self.last = want;
        if self.kick > 0.0 && c.fan.place != Place::Gpu {
            self.kick -= c.dt;
            return want.map(|w| w.max(60.0));
        }
        want
    }

    pub fn kick(&mut self, secs: f32) {
        self.kick = secs;
    }

    /// Начать счёт заново с другими настройками, но помнить, стоял ли вентилятор и не было ли перегрева.
    pub fn moved(&self) -> Self {
        Self { place: self.place, last: self.last, kick: self.kick, over: self.over, panic: self.panic, why: self.why, ..Self::default() }
    }

    fn decide(&mut self, mode: &Mode, mem: &mut Learned, c: &Ctx) -> Option<f32> {
        let place = c.fan.place;
        let src = match mode {
            Mode::Bios => {
                *self = Self { place: self.place, ..Self::default() };
                return None;
            }
            Mode::Curve(c) => c.source.clone(),
            _ => Source::Auto,
        };
        let reading = c.inp.pick(&src, place, c.frame).filter(|_| c.inp.sees(place));

        // Датчик моргнул: пять секунд держим прежнюю скорость, а не бросаем всё.
        self.missing = if reading.is_none() { self.missing + c.dt } else { 0.0 };
        if reading.is_none() && self.missing < 5.0 && self.out.is_some() {
            return self.emit(c.fan);
        }

        // Перегрев важнее любых настроек. Отпускаем с запасом, чтобы не дёргаться на границе.
        // Карта отвечает за себя: от её рёва горячему процессору не легче.
        let room = c.inp.headroom(if place == Place::Gpu { place } else { Place::Front }, c.limits).min(100.0);
        // Одиночный выброс не повод: три секунды выше предела или две намного выше.
        self.over = if room <= 0.0 { self.over + c.dt * if room <= -4.0 { 1.5 } else { 1.0 } } else { 0.0 };
        self.panic = self.over >= 3.0 || (self.panic && room < 10.0);
        if self.panic {
            self.why = Why::Panic;
            self.silent = false;
            self.recent.clear();
            self.raw.clear();
            self.room = None;
            (self.temp, self.held) = (None, None);
            self.guard = 100.0;
            self.out = Some(100.0);
            return self.out;
        }
        let soft = self.room.map_or(room, |r| r + (room - r) * (c.dt / 4.0).min(1.0));
        self.room = Some(soft);
        let guard = ((8.0 - soft) / 8.0).clamp(0.0, 1.0) * 100.0;
        self.guard = guard.max(self.guard - c.dt);

        // Датчик пропал: вслепую на малых оборотах не крутим, пусть решает BIOS.
        let blind = |s: &Self| Self { place: s.place, why: Why::NoSensor, missing: s.missing, ..Self::default() };
        if let Mode::Fixed(p) = mode {
            if reading.is_none() && *p < 60.0 {
                *self = blind(self);
                return None;
            }
            *self = Self { out: None, missing: self.missing, room: self.room, guard: self.guard, ..self.moved() };
            let mine = floor(*p, c.fan);
            self.why = if self.guard > mine { Why::Near } else { Why::Manual };
            self.out = Some(if self.guard > mine { self.guard.max(c.fan.low()) } else { mine });
            return self.emit(c.fan);
        }
        let Some(raw) = reading else {
            *self = blind(self);
            return None;
        };

        let dt = c.dt;
        let first = self.temp.is_none();
        if self.raw.len() >= 5 {
            self.raw.remove(0);
        }
        self.raw.push(raw);
        let mut mid = self.raw.clone();
        mid.sort_by(f32::total_cmp);
        let mid = mid[mid.len() / 2];
        let prev = self.temp.unwrap_or(raw);
        let temp = prev + (mid - prev) * (dt / 2.5).min(1.0);
        self.temp = Some(temp);
        if first {
            self.soak = raw;
        }
        self.slope += ((temp - prev) / dt - self.slope) * (dt / 4.0).min(1.0);

        let mut band = 2.0;
        let (want, up, down) = match mode {
            Mode::Curve(curve) => {
                // Вверх идём сразу, вниз только когда остыло на 3 градуса.
                let held = self.held.map_or(temp, |h| if temp > h { temp } else { h.min(temp + 3.0) });
                self.held = Some(held);
                let want = curve_at(&curve.points, held);
                self.why = if self.guard > want { Why::Near } else { Why::Curve };
                if self.guard > want {
                    band = 0.0;
                }
                (want.max(self.guard), 12.0, 4.0)
            }
            _ => {
                mem.check(c.smart, place);
                let want = self.smart(mem, raw, temp, c);
                // Просьбу «тише» перед перегревом не слушаем.
                let safe = self.room.map_or(1.0, |r| ((r - 8.0) / 8.0).clamp(0.0, 1.0));
                let trim = if c.fan.trim < 0.0 { c.fan.trim * safe } else { c.fan.trim };
                let want = if self.silent { want } else { (want + trim).clamp(1.0, 100.0) };
                band = BAND;
                let rush = if self.why == Why::Ahead { 1.6 } else { 1.0 };
                (self.calm(want, c), (4.0 + 10.0 * c.smart.response) * rush, 1.0 + 2.0 * c.smart.response)
            }
        };

        let want = floor(want, c.fan);
        let out = match self.out {
            None => want,
            Some(o) if (want - o).abs() < band && want < 99.5 && want > 0.0 && want > c.smart.min.max(c.fan.low()) => o,
            Some(o) => o + (want - o).clamp(-down * dt, up * dt),
        };
        // На плавном ходу можно попасть в мёртвую зону между нулём и минимумом.
        self.out = Some(if out < c.fan.low() { if want == 0.0 { 0.0 } else { c.fan.low() } } else { out });
        self.emit(c.fan)
    }

    /// Ухо слышит не обороты, а их перемены. Прибавляем, если это нужно третью секунду подряд,
    /// сбавляем до самого большого из того, что требовалось недавно.
    fn calm(&mut self, want: f32, c: &Ctx) -> f32 {
        self.rhythm(c.dt);
        let base = 8.0 + 24.0 * (1.0 - c.smart.response);
        let ticks = |secs: f32| (secs / c.dt).ceil().max(3.0) as usize;
        self.recent.push(want);
        let extra = self.recent.len().saturating_sub(ticks(base + self.hold));
        self.recent.drain(..extra);
        let Some(o) = self.out else { return want };
        if self.silent {
            return want;
        }
        let near = self.recent.iter().rev().take(ticks(base)).copied().fold(want, f32::max);
        // Нагрузка ходит волнами: стоим чуть выше средней потребности, а пики съедает масса радиатора.
        let long = self.recent.iter().sum::<f32>() / self.recent.len() as f32;
        let peak = self.recent.iter().copied().fold(want, f32::max);
        let wave = long + (peak - long) * 0.35;
        let waving = (self.hold / 60.0).min(1.0) * self.room.map_or(0.0, |r| ((r - 8.0) / 6.0).clamp(0.0, 1.0));
        if want > o {
            let sure = self.recent.iter().rev().take(3).copied().fold(f32::MAX, f32::min);
            let up = if want > o + 12.0 || self.room.is_some_and(|r| r < 8.0) { want } else { sure.max(o) };
            let soft = up.min(wave.max(o));
            return up + (soft - up) * waving;
        }
        (near + (wave - near) * waving).max(want).min(o)
    }

    /// Сбавил и через пару минут снова прибавил: значит, поторопился. В следующий раз ждём дольше.
    fn rhythm(&mut self, dt: f32) {
        const TURN: f32 = 5.0;
        self.fell += dt;
        self.hold -= self.hold * dt / 900.0;
        let Some(o) = self.out else { return };
        let (at, dir) = self.edge;
        if at == 0.0 || (o - at) * dir > 0.0 {
            self.edge.0 = o;
        } else if (o - at).abs() > TURN {
            let up = o > at;
            if up && dir < 0.0 && self.fell < 240.0 {
                self.hold = (self.hold * 1.3 + 25.0).min(150.0);
            }
            if !up {
                self.fell = 0.0;
            }
            self.edge = (o, if up { 1.0 } else { -1.0 });
        }
    }

    /// Последняя правка перед отправкой: обходим обороты, на которых корпус гудит.
    fn emit(&self, fan: &Fan) -> Option<f32> {
        let out = self.out?;
        // Видеокарта сама умеет останавливать вентиляторы, а программно ниже 30% часто не пускает.
        if out == 0.0 && fan.place == Place::Gpu {
            return None;
        }
        match fan.avoid {
            Some((lo, hi)) if out > lo && out < hi => {
                // Ниже полосы можно не всем: помпе и тому, кто там не крутится, только выше.
                if fan.place == Place::Pump || lo < fan.low() {
                    return Some(hi);
                }
                // С какой стороны были, там и остаёмся, пока не уйдём далеко за середину.
                let turn = match self.last {
                    Some(l) if l >= hi => 0.25,
                    Some(l) if l > 0.0 && l <= lo => 0.75,
                    _ => 0.5,
                };
                Some(if out < lo + (hi - lo) * turn { lo } else { hi })
            }
            _ => Some(out),
        }
    }

    fn smart(&mut self, mem: &mut Learned, raw: f32, temp: f32, c: &Ctx) -> f32 {
        let (s, dt, place) = (c.smart, c.dt, c.fan.place);
        let target = if place == Place::Gpu { s.gpu_target() } else { s.target } - if c.help { 4.0 } else { 0.0 };
        let lazy = 1.0 - s.response;
        let span = s.max - s.min;
        let headroom = c.inp.headroom(place, c.limits).min(self.room.unwrap_or(f32::MAX));
        // Насосу и вентиляторам карты терпеть незачем: у них масса и так сглаживает скачки.
        let patience = if matches!(place, Place::Pump) { 0.0 } else { 1.5 + 8.0 * lazy };

        let now = c.inp.level(place);
        let level = self.level.map_or(now, |l| l + (now - l) * (dt / 5.0).min(1.0));
        self.level = Some(level);

        // Скачок: горячее, чем недавно, но ещё далеко до опасного.
        self.spike = if raw > self.soak + 4.0 { self.spike + dt } else { 0.0 };
        let spiking = self.spike > 0.0 && self.spike <= patience && headroom > 14.0;
        let t = if spiking { self.soak.min(temp) } else { temp };
        if !spiking {
            // Пока решаем, скачок ли это, точка отсчёта стоит на месте.
            self.soak += (raw - self.soak) * (dt / (4.0 + 10.0 * lazy)).min(1.0);
        }

        // Простой: холодно и не греется. Возвращаемся с запасом, чтобы не включаться раз в минуту.
        // Видеокарты изготовители останавливают около 50 градусов, корпусным хватает запаса до цели.
        let watts = c.inp.gpu_w.unwrap_or(0.0);
        let case = !matches!(place, Place::Cpu | Place::Pump | Place::Gpu);
        // Греется корпус быстрее, чем остывает: металл, стекло и плата отдают тепло ещё минуты после игры.
        let watt = c.inp.heat();
        let heat = self.heat.map_or(watt, |h| h + (watt - h) * (dt / if watt > h { 30.0 } else { 150.0 }).min(1.0));
        self.heat = Some(heat);
        let airing = case && s.air > 0.0;
        // Накопители NVMe сбрасывают скорость градусах на 80, а своего вентилятора у них нет.
        let disk = if case { c.inp.disk.map_or(0.0, |t| ((t - 64.0) / 14.0).clamp(0.0, 1.0)) } else { 0.0 };
        let (calm, wake) = match place {
            Place::Gpu => (temp < 50.0 && watts < 50.0, temp > 55.0 || watts > 100.0),
            _ => (temp < target - 14.0 && self.slope < 0.1 && !(airing && heat > 80.0) && disk == 0.0, temp > target - 7.0 || disk > 0.2 || (airing && heat > 110.0)),
        };
        self.idle = if calm { self.idle + dt } else { 0.0 };
        if self.silent && (wake || !c.fan.can_stop) {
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
        let ahead = if spiking { 0.0 } else { ((self.slope - 0.15) * 6.0).clamp(0.0, 8.0) };
        let err = t + ahead - target;
        // Регулятор не должен копить то, чего вентилятор ещё не сделал.
        let lag = self.out.map_or(0.0, |o| o - c.fan.trim - (base + self.integral).clamp(s.min, s.max));
        let kp = 1.5 + 2.0 * s.response;
        let ki = 0.03 + 0.05 * s.response;
        let raw_out = base + kp * err + self.integral;
        // Нагрузка сменилась или до опасного недалеко: найденный тихий потолок больше не годится.
        if headroom < 10.0 || c.taken || self.top.is_some_and(|t| (t.1 - level).abs() > 0.8) {
            (self.cut, self.top, self.top_secs) = (0.0, None, 0.0);
        }
        let roof = s.max - self.cut;
        // Не копим ошибку, когда упёрлись в предел.
        if !spiking && !c.taken && lag * err >= -BAND * err.abs() && (raw_out < roof || err < 0.0) && (raw_out > s.min || err > 0.0) {
            self.integral = (self.integral + ki * err * dt).clamp(-span, span);
        }
        // За 5 градусов до предела потолок пресета плавно снимается.
        let relief = ((5.0 - headroom) / 5.0).clamp(0.0, 1.0);
        let out = (base + kp * err + self.integral).clamp(s.min, roof + (100.0 - roof) * relief);
        if out >= roof - 0.5 && t > target + 1.0 && !spiking && c.learn && headroom >= 10.0 {
            self.seek(level, span, 0.6 + 1.2 * lazy, dt);
        }

        // Чем больше тепла в корпусе, тем сильнее продув, даже если до цели далеко. На 250 Вт он полный.
        let air = if airing { s.min + span * s.air * ((heat - 40.0) / 210.0).clamp(0.0, 1.0) } else { 0.0 };
        let cool = s.min + span * 0.7 * disk;
        let for_disk = disk > 0.0 && cool > air;
        let air = if disk > 0.0 { air.max(cool) } else { air };
        let blowing = air > out;

        // Ровно держим цель или уверенно лежим на пределе: это и есть знание, запоминаем.
        let still = self.slope.abs() < 0.12 && (level - now).abs() < 0.4;
        let settled = (t - target).abs() < 2.0 || (out <= s.min + 0.5 && t < target) || (out >= s.max - 0.5 && t > target);
        self.steady = if still && settled && !blowing && c.learn && !c.taken { self.steady + dt } else { 0.0 };
        if self.steady > 12.0 && relief == 0.0 {
            mem.learn(level, out);
            // Память взяла часть работы на себя, интеграл отдаёт ровно столько же. Обороты не прыгают.
            let after = mem.at(level).unwrap_or(base);
            self.integral = (self.integral - (after - base)).clamp(-span, span);
            self.steady = 6.0;
        }

        let out = out.max(air);
        let cur = self.out.map_or(out, |o| o - c.fan.trim);
        self.why = if blowing && t < target + 3.0 {
            if for_disk { Why::Disk } else if heat > watt * 1.5 + 30.0 { Why::Purge } else { Why::Air }
        } else if spiking {
            Why::Spike
        } else if self.cut > 0.0 && out >= roof - 0.5 && t > target + 1.0 {
            Why::Enough
        } else if out >= s.max - 0.5 && t > target + 1.0 {
            Why::Ceiling
        } else if out > cur + 4.0 {
            Why::Ahead
        } else if t > target + 3.0 {
            Why::Chasing
        } else if out < cur - 4.0 {
            Why::Cooling
        } else if out <= s.min + 1.0 {
            Why::Floor
        } else {
            Why::Holding
        };
        out
    }

    /// Цель не достать и на пределе. Раз в минуту сбавляем на ступень и смотрим, стало ли теплее.
    /// Верхние проценты оборотов дают больше всего шума и меньше всего прохлады.
    fn seek(&mut self, level: f32, span: f32, allow: f32, dt: f32) {
        self.top_secs += dt;
        if self.top_secs < 60.0 || self.slope.abs() > 0.05 {
            return;
        }
        self.top_secs = 0.0;
        let base = self.top.get_or_insert((self.soak, level)).0;
        let rise = self.soak - base;
        if rise > allow {
            self.cut = (self.cut - 4.0).max(0.0);
        } else if rise < allow - 0.5 && self.cut + 4.0 <= span * 0.5 {
            self.cut += 4.0;
        }
    }

    pub fn panicking(&self) -> bool {
        self.panic
    }
}

fn floor(want: f32, fan: &Fan) -> f32 {
    let want = want.clamp(0.0, 100.0);
    if want < 1.0 && fan.can_stop && fan.place != Place::Pump { 0.0 } else { want.max(fan.low()) }
}

#[cfg(test)]
mod sim;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Curve, Preset};
    use crate::hw::Backend;
    use crate::hw::demo::Demo;

    fn fan(place: Place) -> Fan {
        Fan { label: "x".into(), own_name: false, place, min: 20.0, max_rpm: None, can_stop: false, seen: true, avoid: None, trim: 0.0, blind: false, count: 1, spots: 0 }
    }
    fn at(t: f32) -> Inputs {
        Inputs { cpu: Some(t), cpu_load: 50.0, ..Default::default() }
    }
    const L: Limits = Limits { cpu: 92.0, gpu: 86.0 };
    const S: Smart = Smart { target: 65.0, min: 25.0, max: 80.0, response: 0.5, air: 0.0 };

    fn run(st: &mut FanState, m: &Mode, f: &Fan, inp: &Inputs) -> Option<f32> {
        st.step(m, &mut Learned::default(), &Ctx { smart: &S, fan: f, inp, frame: &Frame::default(), limits: L, dt: 1.0, help: false, learn: true, taken: false })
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
            // Секундный всплеск не повод, три секунды подряд уже перегрев.
            run(&mut st, &m, &fan(Place::Cpu), &at(93.0));
            assert!(!st.panicking());
            run(&mut st, &m, &fan(Place::Cpu), &at(93.0));
            assert_eq!(run(&mut st, &m, &fan(Place::Cpu), &at(93.0)), Some(100.0));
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
    fn blinking_sensor_keeps_speed() {
        let (f, mut st) = (fan(Place::Cpu), FanState::default());
        for _ in 0..3 {
            run(&mut st, &Mode::Smart, &f, &at(97.0));
        }
        for _ in 0..4 {
            assert_eq!(run(&mut st, &Mode::Smart, &f, &Inputs::default()), Some(100.0));
        }
        assert_eq!(run(&mut st, &Mode::Smart, &f, &Inputs::default()), None);
        assert_eq!(run(&mut st, &Mode::Smart, &f, &Inputs::default()), None);
    }

    #[test]
    fn unknown_fan_is_not_stopped_by_accident() {
        let mut f = fan(Place::Cpu);
        f.min = 0.0;
        assert_eq!(run(&mut FanState::default(), &Mode::Fixed(0.0), &f, &at(40.0)), Some(20.0));
    }

    #[test]
    fn standing_fan_gets_a_push() {
        let mut f = fan(Place::Front);
        f.can_stop = true;
        let mut st = FanState::default();
        assert_eq!(run(&mut st, &Mode::Fixed(0.0), &f, &at(40.0)), Some(0.0));
        let v: Vec<_> = (0..4).map(|_| run(&mut st, &Mode::Fixed(25.0), &f, &at(40.0)).unwrap()).collect();
        assert_eq!(v, [60.0, 60.0, 25.0, 25.0]);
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

    /// Гул начинается ниже наименьших оборотов вентилятора: отступать вниз некуда, иначе он так и гудел бы.
    #[test]
    fn hum_at_the_very_bottom_is_passed_upwards() {
        let mut f = fan(Place::Rear);
        f.min = 24.0;
        f.avoid = Some((21.0, 30.0));
        assert_eq!(run(&mut FanState::default(), &Mode::Fixed(24.0), &f, &at(40.0)), Some(30.0));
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

    #[test]
    fn case_fan_does_not_trust_a_cold_card_alone() {
        // Датчик процессора пропал, карта холодная: сами не крутим, пусть решает BIOS.
        let only_gpu = Inputs { gpu: Some(35.0), ..Default::default() };
        for m in [Mode::Smart, Mode::Fixed(25.0), Mode::Curve(Curve::default())] {
            let mut st = FanState::default();
            run(&mut st, &m, &fan(Place::Front), &at(50.0));
            let v: Vec<_> = (0..6).map(|_| run(&mut st, &m, &fan(Place::Front), &only_gpu)).collect();
            assert!(v[0].is_some() && v[5].is_none(), "{m:?} {v:?}");
        }
        // А полный ход без датчиков безопасен.
        assert_eq!(run(&mut FanState::default(), &Mode::Fixed(100.0), &fan(Place::Front), &only_gpu), Some(100.0));
    }

    #[test]
    fn hot_cpu_does_not_rev_the_card() {
        let hot = Inputs { cpu: Some(99.0), gpu: Some(40.0), ..Default::default() };
        let (mut card, mut case) = (FanState::default(), FanState::default());
        for _ in 0..4 {
            run(&mut card, &Mode::Fixed(35.0), &fan(Place::Gpu), &hot);
            run(&mut case, &Mode::Fixed(35.0), &fan(Place::Rear), &hot);
        }
        assert_eq!((card.last, case.last), (Some(35.0), Some(100.0)));
    }

    #[test]
    fn manual_speed_gets_help_before_overheating() {
        let mut st = FanState::default();
        for _ in 0..30 {
            run(&mut st, &Mode::Fixed(25.0), &fan(Place::Cpu), &at(88.0));
        }
        assert!(st.last.unwrap() > 45.0 && !st.panicking(), "{:?}", st.last);
        assert_eq!(st.why, Why::Near);
        for _ in 0..60 {
            run(&mut st, &Mode::Fixed(25.0), &fan(Place::Cpu), &at(60.0));
        }
        assert_eq!((st.last, st.why), (Some(25.0), Why::Manual));
    }

    #[test]
    fn single_glitch_does_not_panic() {
        let mut st = FanState::default();
        run(&mut st, &Mode::Smart, &fan(Place::Cpu), &at(60.0));
        run(&mut st, &Mode::Smart, &fan(Place::Cpu), &at(99.0));
        assert!(!st.panicking());
        run(&mut st, &Mode::Smart, &fan(Place::Cpu), &at(99.0));
        assert!(st.panicking());
    }

    #[test]
    fn stopped_fan_gets_a_push_after_preset_change() {
        let mut f = fan(Place::Front);
        f.can_stop = true;
        let mut st = FanState::default();
        assert_eq!(run(&mut st, &Mode::Fixed(0.0), &f, &at(40.0)), Some(0.0));
        st = st.moved();
        assert_eq!(run(&mut st, &Mode::Smart, &f, &at(60.0)), Some(60.0));
    }

    #[test]
    fn fan_moved_to_cpu_forgets_case_experience() {
        let (mut f, mut st, mut mem) = (fan(Place::Rear), FanState::default(), Learned::default());
        let mut go = |f: &Fan, inp: &Inputs, n: usize| {
            let c = Ctx { smart: &S, fan: f, inp, frame: &Frame::default(), limits: L, dt: 1.0, help: false, learn: true, taken: false };
            (0..n).map(|_| st.step(&Mode::Smart, &mut mem, &c).unwrap()).last().map(|o| (o, mem.known())).unwrap()
        };
        // Карта горячая, процессор холодный: корпусному это повод крутить, кулеру нет.
        let inp = Inputs { cpu: Some(42.0), gpu: Some(66.0), cpu_load: 5.0, gpu_load: 90.0, ..Default::default() };
        let (case, known) = go(&f, &inp, 300);
        assert!(case > 35.0 && known > 0, "{case} {known}");
        f.place = Place::Cpu;
        assert_eq!(go(&f, &inp, 1).1, 0);
        assert_eq!(go(&f, &inp, 60).0, S.min);
    }

    #[test]
    fn revoked_stop_wakes_the_fan() {
        let mut f = fan(Place::Front);
        f.can_stop = true;
        let mut st = FanState::default();
        for _ in 0..90 {
            run(&mut st, &Mode::Smart, &f, &at(42.0));
        }
        assert_eq!(st.last, Some(0.0));
        f.can_stop = false;
        for _ in 0..10 {
            run(&mut st, &Mode::Smart, &f, &at(42.0));
        }
        assert_eq!((st.last, st.why), (Some(S.min), Why::Floor));
    }

    #[test]
    fn humming_band_has_no_flutter() {
        let mut f = fan(Place::Front);
        f.avoid = Some((40.0, 50.0));
        let mut st = FanState::default();
        run(&mut st, &Mode::Fixed(39.0), &f, &at(40.0));
        for ask in [44.0, 46.0, 44.0, 46.0] {
            assert_eq!(run(&mut st, &Mode::Fixed(ask), &f, &at(40.0)), Some(40.0));
        }
        assert_eq!(run(&mut st, &Mode::Fixed(49.0), &f, &at(40.0)), Some(50.0));
        // Минимум внутри полосы: ниже нельзя, на нём самом гудит.
        f.min = 45.0;
        assert_eq!(run(&mut FanState::default(), &Mode::Fixed(20.0), &f, &at(40.0)), Some(50.0));
    }

    #[test]
    fn no_lessons_from_odd_conditions() {
        let (mut st, mut mem) = (FanState::default(), Learned::default());
        for i in 0..400 {
            let c = Ctx { smart: &S, fan: &fan(Place::Cpu), inp: &at(65.0), frame: &Frame::default(), limits: L, dt: 1.0, help: i < 100, learn: i >= 200, taken: i < 200 };
            st.step(&Mode::Smart, &mut mem, &c);
            assert!(i >= 200 || mem.known() == 0);
        }
        assert!(mem.known() > 0);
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
                        disk: None,
                    };
                    let mut cpu_out = 0.0;
                    for (i, c) in fr.controls.iter().enumerate() {
                        let f = fan(if c.is_gpu() { Place::Gpu } else { Place::Cpu });
                        let ctx = Ctx { smart: &self.smart, fan: &f, inp: &inp, frame: &fr, limits: L, dt: 1.0, help: false, learn: true, taken: false };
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
    fn case_fans_blow_by_heat_not_only_by_target() {
        // Как на живом ПК: «Тихий», чипы по 65 при цели 74, а в корпусе жарко.
        let run = |air: f32, trim: f32, place: Place, watts: f32| {
            let s = Smart { target: 74.0, min: 20.0, max: 55.0, response: 0.2, air };
            let f = Fan { trim, ..fan(place) };
            let inp = Inputs { cpu_w: Some(watts / 3.0), gpu_w: Some(watts / 1.5), gpu: Some(65.0), ..at(65.0) };
            let (mut st, mut mem) = (FanState::default(), Learned::default());
            let mut out = 0.0;
            for _ in 0..400 {
                out = st.step(&Mode::Smart, &mut mem, &Ctx { smart: &s, fan: &f, inp: &inp, frame: &Frame::default(), limits: Limits { cpu: 90.0, gpu: 86.0 }, dt: 1.0, help: false, learn: true, taken: false }).unwrap();
            }
            (out, st.why)
        };
        let (off, _) = run(0.0, 0.0, Place::Front, 240.0);
        let (on, why) = run(1.0, 0.0, Place::Front, 240.0);
        assert!(off < 24.0 && on > 45.0 && on <= 55.0, "{off} {on}");
        assert_eq!(why, Why::Air);
        assert!(run(1.0, 0.0, Place::Front, 50.0).0 < 26.0);
        // Кулер процессора продувом не занимается.
        assert!(run(1.0, 0.0, Place::Cpu, 240.0).0 < 24.0);
        // Своя добавка сдвигает только этот вентилятор и остаётся в пределах.
        assert!((run(0.0, 15.0, Place::Rear, 50.0).0 - off - 15.0).abs() < 4.0);
        assert!(run(0.0, -20.0, Place::Rear, 50.0).0 >= 20.0);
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
        m.check(&S, Place::Cpu);
        m.learn(3.0, 50.0);
        m.check(&S, Place::Cpu);
        assert_eq!((m.at(3.0), m.at(4.2), m.at(6.0)), (Some(50.0), Some(50.0), None));
        m.check(&Smart { target: 70.0, ..S }, Place::Cpu);
        assert_eq!(m.known(), 0);
    }
}
