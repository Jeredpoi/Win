//! Здоровье охлаждения. При тех же ваттах и тех же оборотах температура должна быть той же.
//! Если она неделя за неделей растёт, виноваты пыль или высохшая термопаста.
use crate::config::{Config, write_whole};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Chip {
    Cpu,
    Gpu,
}

/// Сумма градусов по времени и само время.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Mean {
    sum: f64,
    secs: f64,
}

/// Недели одного сочетания «ватты и обороты».
type Weeks = BTreeMap<i64, Mean>;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Health {
    /// Ключ «ступень ватт, ступень оборотов».
    #[serde(default)]
    cpu: BTreeMap<String, Weeks>,
    #[serde(default)]
    gpu: BTreeMap<String, Weeks>,
    #[serde(skip)]
    calm: [Calm; 2],
}

/// Сглаженные показания: копим только в ровной работе.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Calm {
    temp: f32,
    watts: f32,
    fan: f32,
    secs: f32,
}

const ENOUGH: f64 = 600.0;
/// Ровной работа считается через столько секунд: радиатор успел прогреться.
const SETTLE: f32 = 150.0;
const KEEP: usize = 10;

/// Насколько градусов стало теплее и за сколько недель.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Trend {
    pub delta: f32,
    pub weeks: i64,
}

/// С этой разницы пора чистить: меньше бывает от погоды в комнате.
pub const DIRTY: f32 = 7.0;

impl Health {
    pub fn load() -> Self {
        std::fs::read(Config::dir().join("health.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }
    pub fn save(&self) -> std::io::Result<()> {
        write_whole(&Config::dir().join("health.json"), &serde_json::to_vec(self)?)
    }

    fn of(&self, c: Chip) -> &BTreeMap<String, Weeks> {
        match c {
            Chip::Cpu => &self.cpu,
            Chip::Gpu => &self.gpu,
        }
    }

    /// Показание чипа. `fan` это проценты его собственного охлаждения.
    pub fn feed(&mut self, c: Chip, temp: f32, watts: f32, fan: f32, day: i64, dt: f32) {
        let floor = if c == Chip::Cpu { 45.0 } else { 80.0 };
        let m = &mut self.calm[c as usize];
        let same = m.secs > 0.0 && (watts - m.watts).abs() < m.watts * 0.2 && (fan - m.fan).abs() < 6.0 && (temp - m.temp).abs() < 7.0;
        if !same || watts < floor || dt <= 0.0 {
            *m = Calm { temp, watts, fan, secs: if watts < floor { 0.0 } else { 0.1 } };
            return;
        }
        let k = (dt / 20.0).min(1.0);
        m.temp += (temp - m.temp) * k;
        m.watts += (watts - m.watts) * k;
        m.fan += (fan - m.fan) * k;
        m.secs += dt;
        if m.secs < SETTLE {
            return;
        }
        let step = if c == Chip::Cpu { 15.0 } else { 30.0 };
        let key = format!("{},{}", (m.watts / step).round(), (m.fan / 10.0).round());
        let map = if c == Chip::Cpu { &mut self.cpu } else { &mut self.gpu };
        let weeks = map.entry(key).or_default();
        let w = weeks.entry(day.div_euclid(7)).or_default();
        w.sum += temp as f64 * dt as f64;
        w.secs += dt as f64;
        // Первую неделю храним всегда: с ней и сравниваем.
        while weeks.len() > KEEP {
            let second = *weeks.keys().nth(1).unwrap();
            weeks.remove(&second);
        }
    }

    /// Сравнивает первую неделю с последними. `None`, пока сравнивать нечего.
    pub fn trend(&self, c: Chip, day: i64) -> Option<Trend> {
        let now = day.div_euclid(7);
        let (mut sum, mut all, mut weeks) = (0.0, 0.0, 0);
        for w in self.of(c).values() {
            let good = || w.iter().filter(|(_, m)| m.secs >= ENOUGH);
            let (Some(a), Some(b)) = (good().next(), good().next_back()) else { continue };
            if b.0 - a.0 < 2 || now - b.0 > 2 {
                continue;
            }
            let weight = a.1.secs.min(b.1.secs);
            sum += (b.1.sum / b.1.secs - a.1.sum / a.1.secs) * weight;
            all += weight;
            weeks = weeks.max(b.0 - a.0);
        }
        (all > 0.0).then(|| Trend { delta: (sum / all) as f32, weeks })
    }

    /// Для демо: процессор чист, видеокарта запылилась.
    pub fn demo(day: i64) -> Self {
        let mut h = Self::default();
        let w = |t: f64| Mean { sum: t * 3600.0, secs: 3600.0 };
        let now = day.div_euclid(7);
        h.cpu.insert("4,4".into(), [(now - 9, w(61.0)), (now, w(62.0))].into());
        h.gpu.insert("6,5".into(), [(now - 9, w(63.0)), (now, w(67.0))].into());
        h
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn play(h: &mut Health, day: i64, temp: f32, watts: f32, fan: f32) {
        for _ in 0..1200 {
            h.feed(Chip::Gpu, temp, watts, fan, day, 1.0);
        }
    }

    #[test]
    fn dust_shows_only_at_equal_watts_and_speed() {
        let mut h = Health::default();
        play(&mut h, 700, 62.0, 180.0, 50.0);
        assert_eq!(h.trend(Chip::Gpu, 700), None);
        // Другая нагрузка и другие обороты с первой неделей не сравниваются.
        play(&mut h, 760, 75.0, 260.0, 50.0);
        play(&mut h, 760, 70.0, 180.0, 30.0);
        assert_eq!(h.trend(Chip::Gpu, 760), None);
        play(&mut h, 760, 71.0, 180.0, 50.0);
        let t = h.trend(Chip::Gpu, 760).unwrap();
        assert!((t.delta - 9.0).abs() < 0.1 && t.weeks == 8, "{t:?}");
        // Давние данные о сегодняшнем дне не говорят.
        assert_eq!(h.trend(Chip::Gpu, 900), None);
    }

    #[test]
    fn jumpy_load_is_ignored() {
        let mut h = Health::default();
        for t in 0..5000 {
            h.feed(Chip::Cpu, 60.0, if t / 60 % 2 == 0 { 60.0 } else { 110.0 }, 40.0, 700, 1.0);
        }
        assert!(h.cpu.is_empty());
        for week in 0..30 {
            play(&mut h, week * 7, 60.0, 180.0, 50.0);
        }
        let w = h.gpu.values().next().unwrap();
        assert!(w.len() == KEEP && w.contains_key(&0) && w.contains_key(&29));
    }
}
