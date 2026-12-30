//! Имитация ПК: тепловая модель, на которой видно работу регулятора без железа.
use super::*;
use std::collections::HashMap;
use std::time::Instant;

struct Fan {
    id: &'static str,
    name: &'static str,
    gpu: bool,
    max_rpm: f32,
    pct: f32,
    rpm: f32,
}

pub struct Demo {
    fans: Vec<Fan>,
    forced: HashMap<String, f32>,
    pub cpu: f32,
    pub gpu: f32,
    pub cpu_load: f32,
    pub gpu_load: f32,
    t: f32,
    lap: Option<Laptop>,
    last: Option<Instant>,
}

impl Default for Demo {
    fn default() -> Self {
        let f = |id, name, gpu, max_rpm| Fan { id, name, gpu, max_rpm, pct: 40.0, rpm: 0.0 };
        Self {
            fans: vec![
                f("/demo/control/0", "CPU Fan", false, 1850.0),
                f("/demo/control/1", "System Fan #1", false, 1500.0),
                f("/demo/control/2", "System Fan #2", false, 1500.0),
                f("/demo/control/3", "System Fan #3", false, 1500.0),
                f("/demo/control/4", "System Fan #4", false, 1400.0),
                f("/demo/gpu/control/1", "GPU Fan 1", true, 3100.0),
                f("/demo/gpu/control/2", "GPU Fan 2", true, 3100.0),
            ],
            forced: HashMap::new(),
            cpu: 48.0,
            gpu: 44.0,
            cpu_load: 15.0,
            gpu_load: 10.0,
            t: 0.0,
            lap: None,
            last: None,
        }
    }
}

impl Demo {
    /// Игровой ноутбук: своих разъёмов нет, всем правит прошивка.
    pub fn laptop() -> Self {
        use crate::laptop::{LapFan, LapMode::*};
        let fan = |name: &str| LapFan { name: name.into(), rpm: 1900.0 };
        let lap = Laptop {
            maker: "LENOVO".into(),
            model: "Legion 5 15ACH6H".into(),
            fans: vec![fan("Процессор"), fan("Видеокарта")],
            modes: vec![Quiet, Balanced, Performance],
            mode: Some(Balanced),
            full: Some(false),
            ac: true,
            battery: Some(86.0),
        };
        Self { fans: vec![], lap: Some(lap), ..Default::default() }
    }

    fn step_laptop(&mut self, dt: f32) {
        use crate::laptop::LapMode::*;
        let Some(l) = &mut self.lap else { return };
        let (top, power) = match (l.full, l.mode) {
            (Some(true), _) => (5200.0, 1.1),
            (_, Some(Quiet)) => (2700.0, 0.7),
            (_, Some(Performance)) => (4600.0, 1.1),
            _ => (3700.0, 0.9),
        };
        let full = l.full == Some(true);
        for (f, t) in l.fans.iter_mut().zip([self.cpu, self.gpu]) {
            let want = if full { top } else { top * ((t - 42.0) / 40.0).clamp(0.0, 1.0) };
            f.rpm += (want - f.rpm) * (dt / 2.5).min(1.0);
        }
        let flow = l.fans.iter().map(|f| f.rpm / 5200.0).sum::<f32>() / 2.0;
        self.cpu += (38.0 + self.cpu_load * power * (0.95 - 0.5 * flow) - self.cpu) * (dt / 10.0).min(1.0);
        self.gpu += (38.0 + self.gpu_load * power * (0.72 - 0.4 * flow) - self.gpu) * (dt / 16.0).min(1.0);
    }

    pub fn step(&mut self, dt: f32) {
        self.t += dt;
        if self.lap.is_some() {
            return self.step_laptop(dt);
        }
        for f in &mut self.fans {
            let bios = if f.gpu { (self.gpu - 45.0) * 1.8 } else { 30.0 + (self.cpu - 45.0) * 1.3 };
            f.pct = self.forced.get(f.id).copied().unwrap_or(bios.clamp(0.0, 100.0));
            let target = if f.pct < 14.0 { 0.0 } else { f.max_rpm * (0.12 + 0.88 * f.pct / 100.0) };
            f.rpm += (target - f.rpm) * (dt / 1.5).min(1.0);
        }
        let flow = |gpu: bool| {
            let v: Vec<f32> = self.fans.iter().filter(|f| f.gpu == gpu).map(|f| f.rpm / f.max_rpm).collect();
            v.iter().sum::<f32>() / v.len() as f32
        };
        let (case, card) = (flow(false), flow(true));
        let cpu_eq = 30.0 + 6.0 + self.cpu_load * (1.05 - 0.62 * case);
        let gpu_eq = 30.0 + 6.0 + self.gpu_load * (0.85 - 0.42 * card - 0.08 * case);
        self.cpu += (cpu_eq - self.cpu) * (dt / 14.0).min(1.0);
        self.gpu += (gpu_eq - self.gpu) * (dt / 22.0).min(1.0);
    }

    fn vary_load(&mut self) {
        let t = self.t;
        let wave = |a: f32, b: f32| ((t / a).sin() * 0.5 + (t / b).sin() * 0.5 + 1.0) / 2.0;
        self.cpu_load = 18.0 + 52.0 * wave(41.0, 17.0) + 6.0 * (t * 1.7).sin();
        self.gpu_load = 12.0 + 80.0 * wave(67.0, 29.0) + 4.0 * (t * 1.1).sin();
    }

    pub fn frame(&self) -> Frame {
        let s = |id: &str, name: &str, hw: &str, ty: &str, kind: &str, v: f32| Sensor {
            id: id.into(),
            name: name.into(),
            hw: hw.into(),
            hw_type: ty.into(),
            kind: kind.into(),
            value: Some(v),
        };
        let (mut cpu, mut gpu, mb) = ("AMD Ryzen 7 7800X3D", "NVIDIA GeForce RTX 4070 SUPER", "Nuvoton NCT6799D");
        if self.lap.is_some() {
            (cpu, gpu) = ("AMD Ryzen 7 5800H", "NVIDIA GeForce RTX 3060 Laptop GPU");
        }
        let sensors = vec![
            s("/demo/cpu/t", "Core (Tctl/Tdie)", cpu, "Cpu", "Temperature", self.cpu),
            s("/demo/cpu/p", "Package", cpu, "Cpu", "Power", 28.0 + self.cpu_load * 0.7),
            s("/demo/cpu/c", "Core #1", cpu, "Cpu", "Clock", 4200.0 + self.cpu_load * 8.0),
            s("/demo/cpu/l", "CPU Total", cpu, "Cpu", "Load", self.cpu_load),
            s("/demo/gpu/t", "GPU Core", gpu, "GpuNvidia", "Temperature", self.gpu),
            s("/demo/gpu/h", "GPU Hot Spot", gpu, "GpuNvidia", "Temperature", self.gpu + 9.0),
            s("/demo/gpu/l", "GPU Core", gpu, "GpuNvidia", "Load", self.gpu_load),
            s("/demo/gpu/p", "GPU Package", gpu, "GpuNvidia", "Power", 16.0 + self.gpu_load * 2.0),
            s("/demo/gpu/c", "GPU Core", gpu, "GpuNvidia", "Clock", 600.0 + self.gpu_load * 20.0),
            s("/demo/mb/t1", "Motherboard", mb, "SuperIO", "Temperature", 34.0 + self.cpu * 0.08),
            s("/demo/mb/t2", "VRM", mb, "SuperIO", "Temperature", 32.0 + self.cpu * 0.3),
            s("/demo/mb/v", "+12V", mb, "SuperIO", "Voltage", 12.096),
            s("/demo/ssd/t", "Temperature", "Samsung SSD 990 PRO 2TB", "Storage", "Temperature", 43.0),
        ];
        let controls = self
            .fans
            .iter()
            .map(|f| Control {
                id: f.id.into(),
                name: f.name.into(),
                hw: if f.gpu { gpu } else { mb }.into(),
                hw_type: if f.gpu { "GpuNvidia" } else { "SuperIO" }.into(),
                value: Some(f.pct),
                rpm: Some(if f.rpm < 40.0 { 0.0 } else { f.rpm }),
            })
            .collect();
        Frame { driver: true, sensors, controls, error: None, lost: false, laptop: self.lap.clone() }
    }
}

impl Backend for Demo {
    fn poll(&mut self) -> Option<Frame> {
        let dt = self.last.map_or(1.0, |l| l.elapsed().as_secs_f32()).min(3.0);
        self.last = Some(Instant::now());
        self.step(dt);
        self.vary_load();
        Some(self.frame())
    }
    fn set(&mut self, id: &str, percent: Option<f32>) {
        match percent {
            Some(p) => self.forced.insert(id.into(), p),
            None => self.forced.remove(id),
        };
    }
    fn laptop(&mut self, w: Wish) {
        if let Some(l) = &mut self.lap {
            (l.mode, l.full) = (w.mode.or(Some(crate::laptop::LapMode::Balanced)), Some(w.full));
        }
    }
    fn link(&self) -> Link {
        Link::Ok
    }
}
