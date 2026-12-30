//! Ищет разъём, который крутит кулер процессора. Греем процессор, замедляем разъёмы по одному и смотрим,
//! от какого он теплеет. Человеку для этого смотреть в корпус не нужно.
use crate::config::Limits;
use crate::control::Inputs;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};

/// Прогрев, медленная ступень и возврат. У башни большая масса, за полминуты разницы не видно.
const WARM: f32 = 75.0;
const SLOW: f32 = 75.0;
const BACK: f32 = 45.0;
const TAIL: f32 = 12.0;
const LOW: f32 = 20.0;
/// На столько градусов должен потеплеть процессор без своего кулера. Корпусные дают меньше.
const RISE: f32 = 1.7;

/// Ровная нагрузка. Кончается вместе с поиском, чем бы он ни кончился.
struct Burn(Arc<AtomicUsize>);

impl Burn {
    fn new() -> Self {
        // Половины потоков хватает для тепла, и ПК остаётся отзывчивым.
        let n = (std::thread::available_parallelism().map_or(4, |n| n.get()) / 2).max(2);
        let left = Arc::new(AtomicUsize::new(n));
        for i in 0..n {
            let left = left.clone();
            std::thread::spawn(move || {
                #[cfg(windows)]
                unsafe {
                    use windows_sys::Win32::System::Threading::*;
                    SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_LOWEST);
                }
                let mut x = [1.000001f64; 8];
                while i < left.load(Relaxed) {
                    for _ in 0..200_000 {
                        x.iter_mut().for_each(|v| *v = v.mul_add(1.0000001, 0.0000001));
                    }
                    if std::hint::black_box(x)[0] > 1e100 {
                        x = [1.000001; 8];
                    }
                }
            });
        }
        Self(left)
    }
    fn ease(&self) {
        let _ = self.0.try_update(Relaxed, Relaxed, |n| (n > 1).then(|| n - 1));
    }
}
impl Drop for Burn {
    fn drop(&mut self) {
        self.0.store(0, Relaxed);
    }
}

pub struct Seek {
    /// Кого замедляем на каждой ступени. Разъёмы без датчика сначала все разом: обычно они пустые.
    groups: Vec<Vec<String>>,
    step: usize,
    secs: f32,
    /// Градусы, ватты и секунды конца ступени.
    sum: [f32; 3],
    done: Vec<(f32, f32)>,
    eased: f32,
    burn: Option<Burn>,
}

pub enum Next {
    Go,
    Fail(&'static str),
    Found(String),
    Nobody,
}

impl Seek {
    /// `live`: разъёмы платы с оборотами, `blind`: без них.
    pub fn new(live: Vec<String>, blind: Vec<String>, inp: &Inputs, l: Limits, burn: bool) -> Result<Self, &'static str> {
        let Some(t) = inp.cpu else { return Err("не видно температуру процессора") };
        if t > l.cpu - 15.0 {
            return Err("процессор сейчас слишком горячий, дайте ему остыть");
        }
        let mut groups: Vec<Vec<String>> = live.into_iter().map(|id| vec![id]).collect();
        if !blind.is_empty() {
            groups.push(blind);
        }
        if groups.is_empty() {
            return Err("не видно разъёмов платы");
        }
        Ok(Self { groups, step: 0, secs: 0.0, sum: [0.0; 3], done: vec![], eased: 0.0, burn: burn.then(Burn::new) })
    }

    fn span(step: usize) -> f32 {
        match step {
            0 => WARM,
            s if s % 2 == 1 => SLOW,
            _ => BACK,
        }
    }

    /// Доля сделанного и сколько секунд осталось.
    pub fn progress(&self) -> (f32, f32) {
        let all: f32 = (0..=self.groups.len() * 2).map(Self::span).sum();
        let past = (0..self.step).map(Self::span).sum::<f32>() + self.secs;
        ((past / all).min(1.0), (all - past).max(0.0))
    }

    /// Скорость разъёма сейчас. Чужих не трогаем.
    pub fn want(&self, id: &str) -> Option<f32> {
        let mine = |g: &Vec<String>| g.iter().any(|x| x == id);
        self.groups.iter().any(mine).then(|| if self.step % 2 == 1 && mine(&self.groups[self.step / 2]) { LOW } else { 100.0 })
    }

    /// На сколько потеплело, пока эта группа стояла на малых. Ватты приводим к одинаковым.
    fn rise(&self, i: usize) -> f32 {
        let base = self.done[0].1;
        let at = |k: usize| {
            let (t, w) = self.done[k];
            if base > 5.0 && w > 5.0 { 25.0 + (t - 25.0) * base / w } else { t }
        };
        at(i * 2 + 1) - (at(i * 2) + at(i * 2 + 2)) / 2.0
    }

    pub fn step(&mut self, inp: &Inputs, l: Limits, dt: f32) -> Next {
        let Some(t) = inp.cpu else { return Next::Fail("пропала температура процессора") };
        self.secs += dt;
        let slow = self.step % 2 == 1;
        if self.step == 0 && t > l.cpu - 20.0 {
            // Кулер скромный: греем слабее, запас нужен на медленной ступени.
            self.eased += dt;
            if self.eased > 3.0 {
                self.eased = 0.0;
                self.burn.iter().for_each(Burn::ease);
            }
        }
        let mut early = false;
        if t > l.cpu - 7.0 {
            // Так быстро процессор греется только без своего кулера. Дальше не ждём.
            if !slow || t < self.done[self.step - 1].0 + 3.0 {
                return Next::Fail("процессор слишком нагрелся");
            }
            early = true;
            self.sum = [0.0; 3];
        }
        let span = Self::span(self.step);
        if early || self.secs > span - TAIL {
            let dt = dt.max(0.01);
            self.sum[0] += t * dt;
            self.sum[1] += inp.cpu_w.unwrap_or(0.0) * dt;
            self.sum[2] += dt;
        }
        if self.secs < span && !early {
            return Next::Go;
        }
        let [t, w, n] = std::mem::take(&mut self.sum);
        self.done.push((t / n, w / n));
        self.secs = 0.0;
        self.step += 1;
        let (lo, hi) = self.done.iter().fold((f32::MAX, 0f32), |(a, b), d| (a.min(d.1), b.max(d.1)));
        if hi > 20.0 && hi - lo > hi * 0.35 {
            return Next::Fail("нагрузка сильно менялась. Закройте игры и тяжёлые программы и повторите");
        }
        if self.step <= self.groups.len() * 2 {
            return Next::Go;
        }
        // Среди разъёмов без датчика кто-то есть: проверяем их уже по одному.
        let last = self.groups.len() - 1;
        if self.groups[last].len() > 1 && self.rise(last) >= RISE {
            let more: Vec<Vec<String>> = self.groups[last].iter().map(|id| vec![id.clone()]).collect();
            self.groups.extend(more);
            return Next::Go;
        }
        let mut list: Vec<(f32, &String)> = (0..self.groups.len()).filter(|i| self.groups[*i].len() == 1).map(|i| (self.rise(i), &self.groups[i][0])).collect();
        list.sort_by(|a, b| b.0.total_cmp(&a.0));
        match list[..] {
            [(best, id), ..] if best >= RISE && list.get(1).is_none_or(|x| best > x.0 * 2.0) => Next::Found(id.clone()),
            [(best, _), ..] if best >= RISE * 0.7 => Next::Fail("разница слишком мала, чтобы утверждать. Повторите, когда ПК ничем не занят"),
            _ => Next::Nobody,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const L: Limits = Limits { cpu: 90.0, gpu: 86.0 };

    /// Башня с массой, как в `control::sim`. Кулер крутит `cooler`, корпусный `case`.
    fn run(cooler: &str, watts: f32, dust: f32) -> (Next, f32, f32) {
        let ids = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let mut inp = Inputs { cpu: Some(45.0), cpu_w: Some(watts), ..Default::default() };
        let mut s = Seek::new(ids(&["a", "case"]), ids(&["x", "y", "z"]), &inp, L, false).unwrap();
        let (mut sink, mut air, mut top, mut secs, mut seed) = (36.0f32, 27.0f32, 0f32, 0.0, 7u32);
        loop {
            let on = |id: &str| s.want(id).unwrap_or(60.0) / 100.0;
            assert_eq!(s.want("gpu"), None);
            air += (24.0 + (watts + 20.0) / (12.0 + 38.0 * (0.15 + 0.85 * on("case"))) - air) / 40.0;
            let r = dust * (0.10 + 0.075 / (0.15 + on(cooler)));
            sink += (air + watts * r - sink) / (450.0 * r);
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let t = sink + watts * 0.22 + (seed >> 24) as f32 / 85.0 - 1.5;
            top = top.max(t);
            inp.cpu = Some(t.round());
            secs += 1.0;
            match s.step(&inp, L, 1.0) {
                Next::Go => assert!(secs < 1500.0),
                x => return (x, top, secs),
            }
        }
    }

    #[test]
    fn cooler_is_found_wherever_it_is_plugged() {
        for (watts, dust) in [(65.0, 1.0), (90.0, 1.0), (90.0, 1.4)] {
            for id in ["a", "case", "x", "z"] {
                let (r, top, secs) = run(id, watts, dust);
                assert!(matches!(&r, Next::Found(x) if x == id), "{id} {watts} {dust}");
                assert!(top < 88.0 && secs < 900.0, "{top} {secs}");
            }
            // Кулер запитан мимо платы: врать нельзя.
            assert!(matches!(run("мимо", watts, dust).0, Next::Nobody), "{watts} {dust}");
        }
    }

    #[test]
    fn heat_and_changing_load_stop_it() {
        let inp = |t, w| Inputs { cpu: Some(t), cpu_w: Some(w), ..Default::default() };
        let new = |t| Seek::new(vec!["a".into()], vec![], &inp(t, 60.0), L, false);
        assert!(new(80.0).is_err());
        let mut s = new(50.0).unwrap();
        assert!(matches!(s.step(&inp(86.0, 60.0), L, 1.0), Next::Fail(_)));
        let mut s = new(50.0).unwrap();
        let end = (0..400).map(|i| s.step(&inp(60.0, if i < 80 { 60.0 } else { 20.0 }), L, 1.0)).find(|x| !matches!(x, Next::Go));
        assert!(matches!(end, Some(Next::Fail(_))));
    }

    #[test]
    fn load_ends_with_the_search() {
        let s = Seek::new(vec!["a".into()], vec![], &Inputs { cpu: Some(40.0), ..Default::default() }, L, true).unwrap();
        let left = s.burn.as_ref().unwrap().0.clone();
        assert!(left.load(Relaxed) >= 2);
        drop(s);
        assert_eq!(left.load(Relaxed), 0);
        let t = std::time::Instant::now();
        while Arc::strong_count(&left) > 1 {
            assert!(t.elapsed().as_secs() < 5, "потоки не закончились");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }
}
