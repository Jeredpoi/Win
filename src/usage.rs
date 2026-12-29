//! Расход энергии по дням: ватты процессора и видеокарты, сложенные по времени.
use crate::config::Config;
use crate::sys::energy::EcoMode;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::time::Instant;

const KEEP: usize = 60;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Day {
    pub wh: f64,
    /// Сколько секунд датчики отвечали.
    pub secs: f64,
    /// Оценка по ваттметру: сколько сверх чипов взял остальной ПК и за сколько секунд она посчитана.
    #[serde(default)]
    pub rest_wh: f64,
    #[serde(default)]
    pub rest_secs: f64,
}

impl Day {
    pub fn total(&self) -> f64 {
        self.wh + self.rest_wh
    }
    /// Оценка от розетки есть почти за всё время дня.
    pub fn whole(&self) -> bool {
        self.rest_secs >= self.secs * 0.95
    }
}

/// Ключ это номер дня от 1 января 1970 года по местному времени.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    #[serde(default)]
    pub days: BTreeMap<i64, Day>,
    /// Замеры почти без нагрузки, отдельно по режимам экономии: только их честно сравнивать.
    #[serde(default)]
    pub calm: BTreeMap<EcoMode, Day>,
}

/// Дольше этого показаний не было: ПК спал или датчики молчали. Такое время не досчитываем.
const GAP: f32 = 10.0;
/// Старые спокойные замеры постепенно забываются: железо и программы меняются.
const CALM_KEEP: f64 = 20.0 * 3600.0;
const CALM_ENOUGH: f64 = 600.0;

/// Время между соседними показаниями мощности.
#[derive(Default)]
pub struct Meter(Option<Instant>);

impl Meter {
    /// Сколько секунд относится к новому показанию. Ноль, если это первое после перерыва.
    pub fn step(&mut self, now: Instant) -> f32 {
        let dt = self.0.replace(now).map_or(0.0, |t| now.saturating_duration_since(t).as_secs_f32());
        if dt <= GAP { dt } else { 0.0 }
    }
}

impl Usage {
    pub fn load() -> Self {
        let path = Config::dir().join("usage.json");
        let Ok(b) = std::fs::read(&path) else { return Self::default() };
        serde_json::from_slice(&b).unwrap_or_else(|_| {
            let _ = std::fs::rename(&path, path.with_extension("broken.json"));
            Self::default()
        })
    }

    pub fn save(&self) -> std::io::Result<()> {
        let dir = Config::dir();
        std::fs::create_dir_all(&dir)?;
        let tmp = dir.join("usage.tmp");
        let mut f = std::fs::File::create(&tmp)?;
        std::io::Write::write_all(&mut f, &serde_json::to_vec(self)?)?;
        // Иначе после обрыва питания вместо истории может остаться пустой файл.
        f.sync_all()?;
        drop(f);
        std::fs::rename(tmp, dir.join("usage.json"))
    }

    /// `wall` это оценка от розетки, если есть замеры ваттметра.
    pub fn add(&mut self, day: i64, watts: f32, wall: Option<f32>, dt: f32) {
        if !watts.is_finite() || watts < 0.0 || dt <= 0.0 {
            return;
        }
        let d = self.days.entry(day).or_default();
        d.wh += watts as f64 * dt as f64 / 3600.0;
        d.secs += dt as f64;
        if let Some(w) = wall.filter(|w| w.is_finite()) {
            d.rest_wh += (w - watts).max(0.0) as f64 * dt as f64 / 3600.0;
            d.rest_secs += dt as f64;
        }
        while self.days.len() > KEEP {
            self.days.pop_first();
        }
    }

    /// Показание без нагрузки в этом режиме экономии.
    pub fn add_calm(&mut self, mode: EcoMode, watts: f32, dt: f32) {
        if !watts.is_finite() || watts < 0.0 || dt <= 0.0 {
            return;
        }
        let d = self.calm.entry(mode).or_default();
        d.wh += watts as f64 * dt as f64 / 3600.0;
        d.secs += dt as f64;
        if d.secs > CALM_KEEP {
            (d.wh, d.secs) = (d.wh / 2.0, d.secs / 2.0);
        }
    }

    /// Средние ватты без нагрузки: без экономии и с ней. `None`, пока замеров мало.
    pub fn compare(&self, mode: EcoMode) -> Option<(f64, f64)> {
        let avg = |m| self.calm.get(&m).filter(|d| d.secs >= CALM_ENOUGH).map(|d| d.wh * 3600.0 / d.secs);
        avg(EcoMode::Off).zip(avg(mode))
    }

    /// Правдоподобные две недели для демо, с одним днём без ПК.
    pub fn demo(today: i64) -> Self {
        const HOURS: [f64; 14] = [5.5, 3.0, 7.5, 9.0, 0.0, 4.0, 6.0, 5.0, 2.5, 8.0, 10.5, 6.5, 4.5, 3.2];
        let day = |(i, h): (usize, &f64)| {
            let watts = 120.0 + (i * 37 % 90) as f64;
            (*h > 0.0).then(|| (today - 13 + i as i64, Day { wh: h * watts, secs: h * 3600.0, ..Default::default() }))
        };
        let calm = |m, watts: f64| (m, Day { wh: watts, secs: 3600.0, ..Default::default() });
        Self {
            days: HOURS.iter().enumerate().filter_map(day).collect(),
            calm: [calm(EcoMode::Off, 58.0), calm(EcoMode::Light, 49.0)].into(),
        }
    }
}

/// Номер дня из метки времени: «2026-03-01 12:00:00» или секунды с 1970 года.
pub fn day_of(stamp: &str) -> Option<i64> {
    if let Ok(s) = stamp.parse::<i64>() {
        return Some(s / 86400);
    }
    let mut p = stamp.split(' ').next()?.splitn(3, '-').map(|x| x.parse::<i64>().ok());
    let (y, m, d) = (p.next()??, p.next()??, p.next()??);
    // Год считаем с марта: тогда високосный день последний.
    let (y, m) = if m > 2 { (y, m - 3) } else { (y - 1, m + 9) };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    Some(era * 146097 + yoe * 365 + yoe / 4 - yoe / 100 + (153 * m + 2) / 5 + d - 1 - 719468)
}

/// День и месяц по номеру дня.
pub fn day_month(day: i64) -> (i64, i64) {
    let doe = (day + 719468).rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let m = (5 * doy + 2) / 153;
    (doy - (153 * m + 2) / 5 + 1, if m < 10 { m + 3 } else { m - 9 })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_go_both_ways() {
        assert_eq!(day_of("1970-01-01 00:00:00"), Some(0));
        assert_eq!(day_of("2000-03-01 10:00:00"), Some(11017));
        assert_eq!(day_of("86400"), Some(1));
        assert_eq!(day_of("мусор"), None);
        for (s, dm) in [("2024-02-29", (29, 2)), ("2026-12-31", (31, 12)), ("2027-01-01", (1, 1)), ("2100-03-01", (1, 3))] {
            assert_eq!(day_month(day_of(s).unwrap()), dm);
        }
    }

    #[test]
    fn meter_counts_each_second_once_and_skips_gaps() {
        use std::time::Duration;
        let t = Instant::now();
        let mut m = Meter::default();
        let mut u = Usage::default();
        // Датчики отвечают то каждую секунду, то через две, потом ПК спит час.
        for s in [0, 1, 3, 4, 6, 3606, 3607] {
            u.add(1, 100.0, None, m.step(t + Duration::from_secs(s)));
        }
        assert!((u.days[&1].secs - 7.0).abs() < 1e-6);
        assert!((u.days[&1].wh - 700.0 / 3600.0).abs() < 1e-6);
    }

    #[test]
    fn outlet_estimate_never_rewrites_the_past() {
        let mut u = Usage::default();
        u.add(1, 100.0, None, 3600.0);
        u.add(1, 100.0, Some(320.0), 3600.0);
        u.add(2, 100.0, Some(90.0), 3600.0);
        assert!((u.days[&1].wh - 200.0).abs() < 1e-3 && (u.days[&1].total() - 420.0).abs() < 1e-3);
        assert!(!u.days[&1].whole() && u.days[&2].whole());
        assert_eq!(u.days[&2].total(), u.days[&2].wh);
    }

    #[test]
    fn comparison_needs_enough_calm_time() {
        let mut u = Usage::default();
        for _ in 0..600 {
            u.add_calm(EcoMode::Off, 60.0, 1.0);
        }
        u.add_calm(EcoMode::Light, 50.0, 599.0);
        assert_eq!(u.compare(EcoMode::Light), None);
        u.add_calm(EcoMode::Light, 50.0, 1.0);
        let (off, on) = u.compare(EcoMode::Light).unwrap();
        assert!((off - 60.0).abs() < 1e-3 && (on - 50.0).abs() < 1e-3);
        for _ in 0..200_000 {
            u.add_calm(EcoMode::Off, 80.0, 1.0);
        }
        assert!(u.calm[&EcoMode::Off].secs <= CALM_KEEP && u.compare(EcoMode::Light).unwrap().0 > 79.0);
        let old: Usage = serde_json::from_str(r#"{"days":{"5":{"wh":1.0,"secs":2.0}}}"#).unwrap();
        assert_eq!((old.days.len(), old.calm.len()), (1, 0));
        assert_eq!(serde_json::from_str::<Usage>(&serde_json::to_string(&u).unwrap()).unwrap(), u);
    }

    #[test]
    fn watts_become_watt_hours() {
        let mut u = Usage::default();
        for _ in 0..3600 {
            u.add(10, 200.0, None, 1.0);
        }
        u.add(10, f32::NAN, None, 1.0);
        assert!((u.days[&10].wh - 200.0).abs() < 1e-6 && u.days[&10].secs == 3600.0);
        for d in 11..100 {
            u.add(d, 1.0, None, 1.0);
        }
        assert_eq!((u.days.len(), u.days.contains_key(&10)), (KEEP, false));
        assert_eq!(serde_json::from_str::<Usage>(&serde_json::to_string(&u).unwrap()).unwrap(), u);
    }
}
