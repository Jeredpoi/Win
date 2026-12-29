//! Расход энергии по дням: ватты процессора и видеокарты, сложенные по времени.
use crate::config::Config;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const KEEP: usize = 60;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Day {
    pub wh: f64,
    /// Сколько секунд датчики отвечали.
    pub secs: f64,
}

/// Ключ это номер дня от 1 января 1970 года по местному времени.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Usage {
    #[serde(default)]
    pub days: BTreeMap<i64, Day>,
}

impl Usage {
    pub fn load() -> Self {
        std::fs::read(Config::dir().join("usage.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self) -> std::io::Result<()> {
        let dir = Config::dir();
        std::fs::create_dir_all(&dir)?;
        let tmp = dir.join("usage.tmp");
        std::fs::write(&tmp, serde_json::to_vec(self)?)?;
        std::fs::rename(tmp, dir.join("usage.json"))
    }

    pub fn add(&mut self, day: i64, watts: f32, dt: f32) {
        if !watts.is_finite() || watts < 0.0 {
            return;
        }
        let d = self.days.entry(day).or_default();
        d.wh += watts as f64 * dt as f64 / 3600.0;
        d.secs += dt as f64;
        while self.days.len() > KEEP {
            self.days.pop_first();
        }
    }

    /// Правдоподобные две недели для демо, с одним днём без ПК.
    pub fn demo(today: i64) -> Self {
        const HOURS: [f64; 14] = [5.5, 3.0, 7.5, 9.0, 0.0, 4.0, 6.0, 5.0, 2.5, 8.0, 10.5, 6.5, 4.5, 3.2];
        let day = |(i, h): (usize, &f64)| {
            let watts = 120.0 + (i * 37 % 90) as f64;
            (*h > 0.0).then(|| (today - 13 + i as i64, Day { wh: h * watts, secs: h * 3600.0 }))
        };
        Self { days: HOURS.iter().enumerate().filter_map(day).collect() }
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
    fn watts_become_watt_hours() {
        let mut u = Usage::default();
        for _ in 0..3600 {
            u.add(10, 200.0, 1.0);
        }
        u.add(10, f32::NAN, 1.0);
        assert!((u.days[&10].wh - 200.0).abs() < 1e-6 && u.days[&10].secs == 3600.0);
        for d in 11..100 {
            u.add(d, 1.0, 1.0);
        }
        assert_eq!((u.days.len(), u.days.contains_key(&10)), (KEEP, false));
        assert_eq!(serde_json::from_str::<Usage>(&serde_json::to_string(&u).unwrap()).unwrap(), u);
    }
}
