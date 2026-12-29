//! О чём предупредить, пока окно спрятано. Только то, ради чего стоит встать: перегрев, вставший вентилятор, пропавшие датчики.
use crate::config::Config;
use crate::engine::Live;
use crate::hw::Link;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Hot,
    Stalled,
    Sensors,
}

/// Сколько беда должна длиться и как долго потом о ней молчать.
fn pace(k: Kind) -> (Duration, Duration) {
    let (hold, quiet) = match k {
        Kind::Hot => (10, 900),
        Kind::Stalled => (20, 3600),
        Kind::Sensors => (90, 3600),
    };
    (Duration::from_secs(hold), Duration::from_secs(quiet))
}

#[derive(Default)]
pub struct Alerts {
    since: Vec<(Kind, Instant)>,
    told: Vec<(Kind, Instant)>,
}

fn troubles(cfg: &Config, live: &Live) -> Vec<(Kind, &'static str, String)> {
    let mut out = vec![];
    if let Link::Failed(_) = live.link {
        out.push((Kind::Sensors, "Датчики не отвечают", "Вентиляторами управляет BIOS. Откройте «Тягу», там видно причину".into()));
        return out;
    }
    let top = live.inputs.cpu.into_iter().chain(live.inputs.gpu).fold(0.0, f32::max);
    let fans = live.frame.laptop.as_ref().map(|l| &l.fans);
    if live.critical {
        out.push((Kind::Hot, "Перегрев", format!("Сейчас {top:.0}°, вентиляторы на полном ходу. Проверьте, крутится ли кулер и не забит ли он пылью")));
    } else if top >= 90.0 && fans.is_some_and(|f| !f.is_empty() && f.iter().all(|f| f.rpm < 1.0)) {
        // Горячий ноутбук сам по себе обычное дело, а вот стоящие при этом вентиляторы нет.
        out.push((Kind::Hot, "Ноутбук горячий, а вентиляторы стоят", format!("Сейчас {top:.0}°. Сохраните работу и дайте ему остыть")));
    }
    if let Some(id) = live.stalled.first() {
        let name = cfg.fans.get(id).map(|f| f.label.as_str()).filter(|l| !l.is_empty()).unwrap_or("Вентилятор");
        out.push((Kind::Stalled, "Вентилятор не крутится", format!("«{name}» должен работать, но стоит. Не мешает ли ему провод?")));
    }
    out
}

impl Alerts {
    /// Заголовок и текст, если пора предупредить.
    pub fn step(&mut self, cfg: &Config, live: &Live, now: Instant) -> Option<(&'static str, String)> {
        let list = if cfg.alerts { troubles(cfg, live) } else { vec![] };
        self.since.retain(|(k, _)| list.iter().any(|t| t.0 == *k));
        for (kind, title, text) in list {
            if !self.since.iter().any(|s| s.0 == kind) {
                self.since.push((kind, now));
            }
            let (hold, quiet) = pace(kind);
            let long = self.since.iter().any(|s| s.0 == kind && now - s.1 >= hold);
            if long && !self.told.iter().any(|t| t.0 == kind && now - t.1 < quiet) {
                self.told.retain(|t| t.0 != kind);
                self.told.push((kind, now));
                return Some((title, text));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_once_and_only_about_lasting_trouble() {
        let (mut a, mut cfg, mut live, t0) = (Alerts::default(), Config::default(), Live::new(String::new()), Instant::now());
        let at = |s: u64| t0 + Duration::from_secs(s);
        live.critical = true;
        assert!(a.step(&cfg, &live, at(0)).is_none());
        live.critical = false;
        assert!(a.step(&cfg, &live, at(9)).is_none());
        live.critical = true;
        assert!(a.step(&cfg, &live, at(12)).is_none(), "отсчёт начался заново");
        assert_eq!(a.step(&cfg, &live, at(23)).unwrap().0, "Перегрев");
        assert!(a.step(&cfg, &live, at(600)).is_none());
        assert!(a.step(&cfg, &live, at(1000)).is_some());
        live.stalled = vec!["a".into()];
        assert!(a.step(&cfg, &live, at(1001)).is_none());
        assert_eq!(a.step(&cfg, &live, at(1030)).unwrap().0, "Вентилятор не крутится");
        cfg.alerts = false;
        assert!(a.step(&cfg, &live, at(9000)).is_none());
    }
}
