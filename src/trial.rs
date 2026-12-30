//! Какой корпусный вентилятор правда помогает. Под ровной нагрузкой разгоняем их по одному и смотрим на температуру.
//! Кулер процессора и вентиляторы карты в это время держат одну скорость, иначе они скрыли бы разницу.
use crate::config::{Limits, Place};
use crate::control::Inputs;
use std::collections::HashMap;

/// Сколько длится одна ступень и её конец, по которому считаем среднее.
pub const PHASE: f32 = 120.0;
const TAIL: f32 = 40.0;
const LOW: f32 = 35.0;
const HIGH: f32 = 85.0;
/// Меньше тепла, и разницы не увидеть.
pub const HEAT: f32 = 80.0;

/// На сколько градусов изменились чипы, когда вентилятор разогнали. Меньше нуля значит прохладнее.
#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    pub fan: String,
    pub cpu: Option<f32>,
    pub gpu: Option<f32>,
}

impl Effect {
    pub fn best(&self) -> f32 {
        self.cpu.into_iter().chain(self.gpu).fold(0.0, f32::min)
    }
    /// Какую прибавку заслужил вентилятор.
    pub fn trim(&self) -> f32 {
        match self.best() {
            b if b <= -2.0 => 15.0,
            b if b <= -0.8 => 0.0,
            _ => -10.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Mean {
    temp: f32,
    watts: f32,
}

#[derive(Default)]
struct Sum {
    cpu: Mean,
    gpu: Mean,
    n: f32,
}

pub struct Trial {
    fans: Vec<String>,
    /// Скорость кулера процессора и карты на всё время замера.
    hold: HashMap<String, f32>,
    step: usize,
    secs: f32,
    sum: Sum,
    done: Vec<(Mean, Mean)>,
}

pub enum Next {
    Go,
    Fail(&'static str),
    Done(Vec<Effect>),
}

fn heat(i: &Inputs) -> f32 {
    i.cpu_w.unwrap_or(0.0) + i.gpu_w.unwrap_or(0.0)
}

impl Trial {
    /// `fans`: номер, место и нынешняя скорость каждого подключённого вентилятора.
    pub fn new(fans: &[(String, Place, f32)], inp: &Inputs) -> Result<Self, &'static str> {
        let case: Vec<String> = fans.iter().filter(|f| !matches!(f.1, Place::Cpu | Place::Pump | Place::Gpu)).map(|f| f.0.clone()).collect();
        if case.is_empty() {
            return Err("не видно ни одного корпусного вентилятора");
        }
        if inp.cpu_w.is_none() && inp.gpu_w.is_none() {
            return Err("датчики не показывают мощность");
        }
        if heat(inp) < HEAT {
            return Err("ПК почти не греется. Включите игру или рендер и повторите");
        }
        let hold = fans.iter().filter(|f| matches!(f.1, Place::Cpu | Place::Gpu)).map(|f| (f.0.clone(), (f.2 + 5.0).clamp(45.0, 100.0))).collect();
        Ok(Self { fans: case, hold, step: 0, secs: 0.0, sum: Sum::default(), done: vec![] })
    }

    /// Спокойная ступень до и после каждого разгона.
    fn steps(&self) -> usize {
        self.fans.len() * 2 + 1
    }

    /// Какой по счёту вентилятор, сколько всего и сколько секунд осталось.
    pub fn progress(&self) -> (usize, usize, f32) {
        ((self.step / 2 + 1).min(self.fans.len()), self.fans.len(), (self.steps() - self.step) as f32 * PHASE - self.secs)
    }

    /// Скорость, которую вентилятор держит сейчас. Помпой не управляем.
    pub fn want(&self, id: &str) -> Option<f32> {
        if let Some(h) = self.hold.get(id) {
            return Some(*h);
        }
        let i = self.fans.iter().position(|f| f == id)?;
        Some(if self.step % 2 == 1 && self.step / 2 == i { HIGH } else { LOW })
    }

    pub fn step(&mut self, inp: &Inputs, l: Limits, dt: f32) -> Next {
        if inp.cpu.is_none() {
            return Next::Fail("не видно температуру");
        }
        if inp.cpu.is_some_and(|t| t > l.cpu - 7.0) || inp.gpu.is_some_and(|t| t > l.gpu - 5.0) {
            return Next::Fail("стало слишком горячо, вентиляторы вернулись к обычной работе");
        }
        self.secs += dt;
        if self.secs > PHASE - TAIL {
            let s = &mut self.sum;
            s.cpu.temp += inp.cpu.unwrap_or(0.0) * dt;
            s.cpu.watts += inp.cpu_w.unwrap_or(0.0) * dt;
            s.gpu.temp += inp.gpu.unwrap_or(0.0) * dt;
            s.gpu.watts += inp.gpu_w.unwrap_or(0.0) * dt;
            s.n += dt;
        }
        if self.secs < PHASE {
            return Next::Go;
        }
        let s = std::mem::take(&mut self.sum);
        let avg = |m: Mean| Mean { temp: m.temp / s.n, watts: m.watts / s.n };
        self.done.push((avg(s.cpu), avg(s.gpu)));
        self.secs = 0.0;
        self.step += 1;
        let all = |d: &(Mean, Mean)| d.0.watts + d.1.watts;
        let first = all(&self.done[0]);
        let now = all(&self.done[self.done.len() - 1]);
        if now < HEAT * 0.8 || (now - first).abs() > first * 0.3 {
            return Next::Fail("нагрузка сильно менялась, сравнивать нечестно. Стойте в игре на одном месте или запустите тест");
        }
        if self.step < self.steps() {
            return Next::Go;
        }
        let chip = |pick: fn(&(Mean, Mean)) -> Mean, i: usize, least: f32| {
            let base = pick(&self.done[0]).watts;
            if base < least {
                return None;
            }
            // Нагрузка чуть гуляет: приводим к одинаковым ваттам. Комнату берём за 25 градусов.
            let at = |k: usize| {
                let m = pick(&self.done[k]);
                25.0 + (m.temp - 25.0) * base / m.watts.max(1.0)
            };
            Some(at(i * 2 + 1) - (at(i * 2) + at(i * 2 + 2)) / 2.0)
        };
        Next::Done(self.fans.iter().enumerate().map(|(i, f)| Effect { fan: f.clone(), cpu: chip(|d| d.0, i, 30.0), gpu: chip(|d| d.1, i, 50.0) }).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const L: Limits = Limits { cpu: 90.0, gpu: 86.0 };

    fn list() -> Vec<(String, Place, f32)> {
        [("cpu", Place::Cpu, 40.0), ("front", Place::Front, 30.0), ("rear", Place::Rear, 30.0), ("pump", Place::Pump, 80.0)].map(|(a, b, c)| (a.to_string(), b, c)).into()
    }
    /// Передний заметно помогает карте, задний почти нет. `drift` добавляет ватт с каждой секундой.
    fn run(drift: f32, start: f32) -> Result<Vec<Effect>, &'static str> {
        let mut inp = Inputs { cpu: Some(65.0), gpu: Some(70.0), cpu_w: Some(60.0), gpu_w: Some(start), ..Default::default() };
        let mut t = Trial::new(&list(), &inp)?;
        let mut gpu = 70.0;
        for s in 0..2000 {
            let w = start + drift * s as f32;
            let (f, r) = (t.want("front").unwrap(), t.want("rear").unwrap());
            assert_eq!((t.want("cpu"), t.want("pump")), (Some(45.0), None));
            let eq = 25.0 + 0.25 * w - (f - 35.0) * 0.1 - (r - 35.0) * 0.006;
            gpu += (eq - gpu) / 25.0;
            (inp.gpu, inp.gpu_w) = (Some(gpu), Some(w));
            match t.step(&inp, L, 1.0) {
                Next::Go => {}
                Next::Fail(e) => return Err(e),
                Next::Done(v) => return Ok(v),
            }
        }
        panic!("не закончил");
    }

    #[test]
    fn finds_the_fan_that_helps() {
        for drift in [0.0, 0.03] {
            let v = run(drift, 180.0).unwrap();
            assert!((v[0].gpu.unwrap() + 5.0).abs() < 0.6, "{v:?}");
            assert!(v[1].gpu.unwrap().abs() < 0.7, "{v:?}");
            assert_eq!((v[0].trim(), v[1].trim()), (15.0, -10.0));
        }
    }

    #[test]
    fn refuses_unfair_conditions() {
        assert!(run(0.0, 5.0).unwrap_err().contains("не греется"));
        assert!(run(0.4, 150.0).is_err());
        assert!(run(0.0, 260.0).unwrap_err().contains("горячо"));
        assert!(Trial::new(&list()[..1], &Inputs { cpu_w: Some(200.0), ..Default::default() }).is_err());
    }
}
