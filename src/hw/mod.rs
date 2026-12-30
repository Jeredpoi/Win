//! Железо: датчики и каналы управления вентиляторами.
pub mod demo;
#[cfg(windows)]
pub mod sidecar;

use crate::laptop::{Laptop, Wish};
use serde::Deserialize;

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Sensor {
    pub id: String,
    pub name: String,
    pub hw: String,
    pub hw_type: String,
    pub kind: String,
    pub value: Option<f32>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Control {
    pub id: String,
    pub name: String,
    pub hw: String,
    pub hw_type: String,
    pub value: Option<f32>,
    pub rpm: Option<f32>,
}

impl Control {
    pub fn is_gpu(&self) -> bool {
        self.hw_type.starts_with("Gpu")
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Frame {
    pub driver: bool,
    pub sensors: Vec<Sensor>,
    pub controls: Vec<Control>,
    pub error: Option<String>,
    /// Прошлый помощник упал, не вернув вентиляторы платы: BIOS получит их только после перезагрузки.
    pub lost: bool,
    /// Есть только на ноутбуке.
    pub laptop: Option<Laptop>,
}

impl Frame {
    /// Температура процессора: сначала датчики, которым верят сами производители.
    pub fn cpu_temp(&self) -> Option<f32> {
        const BEST: [&str; 4] = ["Core (Tctl/Tdie)", "CPU Package", "Core (Tdie)", "Core Max"];
        let cpu = || self.temps().filter(|(s, _)| s.hw_type == "Cpu");
        BEST.iter()
            .find_map(|n| cpu().find(|(s, _)| s.name == *n))
            .map(|(_, v)| v)
            .or_else(|| cpu().filter(|(s, _)| !s.name.contains("Distance")).map(|(_, v)| v).reduce(f32::max))
    }

    /// Наша ли это видеокарта. Встройка греется от процессора и раскрутила бы вентиляторы холодной карты,
    /// поэтому смотрим на карты со своими вентиляторами, а если таких нет, на все, кроме Intel.
    fn main_gpu(&self, hw: &str, ty: &str) -> bool {
        if !ty.starts_with("Gpu") {
            return false;
        }
        let mut own = self.controls.iter().filter(|c| c.is_gpu()).peekable();
        if own.peek().is_some() {
            return own.any(|c| c.hw == hw);
        }
        ty != "GpuIntel" || !self.sensors.iter().any(|s| s.hw_type.starts_with("Gpu") && s.hw_type != "GpuIntel")
    }

    pub fn gpu_temp(&self) -> Option<f32> {
        self.temps()
            .filter(|(s, _)| self.main_gpu(&s.hw, &s.hw_type) && s.name == "GPU Core")
            .map(|(_, v)| v)
            .reduce(f32::max)
    }

    /// Температура карты с учётом горячей точки и памяти, приведённая к шкале ядра.
    /// Ядро бывает холодным, когда память уже у предела: обычные программы этого не видят.
    pub fn gpu_worry(&self) -> Option<f32> {
        let core = self.gpu_temp()?;
        let hot = self.temps().filter(|(s, _)| self.main_gpu(&s.hw, &s.hw_type)).filter_map(|(s, v)| {
            let edge = if s.name.contains("Hot Spot") {
                104.0
            } else if s.name.contains("Memory") {
                108.0
            } else {
                return None;
            };
            Some(86.0 - (edge - v) * 1.35)
        });
        Some(hot.fold(core, f32::max))
    }

    /// Самый горячий накопитель. Паспортные пределы, которые диск сообщает рядом, не считаем.
    pub fn disk_temp(&self) -> Option<f32> {
        let limit = |s: &Sensor| ["Warning", "Critical", "Limit"].iter().any(|w| s.name.contains(w));
        self.temps().filter(|(s, _)| s.hw_type == "Storage" && !limit(s)).map(|(_, v)| v).filter(|v| *v < 100.0).reduce(f32::max)
    }

    pub fn cpu_load(&self) -> Option<f32> {
        self.sensors.iter().find(|s| s.hw_type == "Cpu" && s.kind == "Load" && s.name == "CPU Total").and_then(|s| s.value)
    }

    pub fn gpu_load(&self) -> Option<f32> {
        self.sensors
            .iter()
            .filter(|s| self.main_gpu(&s.hw, &s.hw_type) && s.kind == "Load" && s.name == "GPU Core")
            .filter_map(|s| s.value)
            .reduce(f32::max)
    }

    fn power(&self, hw: impl Fn(&Sensor) -> bool) -> Option<f32> {
        self.sensors
            .iter()
            // Вся микросхема или вся карта. «Total» так называет Intel Arc.
            .filter(|s| hw(s) && s.kind == "Power" && ["Package", "Board", "Total"].iter().any(|n| s.name.contains(n)))
            .filter_map(|s| s.value.filter(|v| *v > 0.5 && *v < 1500.0))
            .reduce(f32::max)
    }
    pub fn cpu_power(&self) -> Option<f32> {
        self.power(|s| s.hw_type == "Cpu")
    }
    pub fn gpu_power(&self) -> Option<f32> {
        // Встройка AMD сидит в самом процессоре, и его «Package» её уже посчитал.
        let inside = |s: &Sensor| s.hw_type == "GpuAmd" && s.hw.ends_with("Graphics") && !s.hw.contains("RX");
        self.power(|s| self.main_gpu(&s.hw, &s.hw_type) && !inside(s))
    }

    pub fn temp_by_id(&self, id: &str) -> Option<f32> {
        self.temps().find(|(s, _)| s.id == id).map(|(_, v)| v)
    }

    /// Отключённые датчики показывают 0, 127 или -55; такие значения выбрасываем.
    pub fn temps(&self) -> impl Iterator<Item = (&Sensor, f32)> {
        self.sensors
            .iter()
            .filter(|s| s.kind == "Temperature")
            .filter_map(|s| s.value.filter(|v| *v > 1.0 && *v < 125.0).map(|v| (s, v)))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Link {
    Starting,
    Ok,
    Failed(String),
}

pub trait Backend: Send {
    /// Свежие показания, если они появились с прошлого вызова.
    fn poll(&mut self) -> Option<Frame>;
    /// `None` возвращает вентилятор под управление BIOS.
    fn set(&mut self, id: &str, percent: Option<f32>);
    /// Режим прошивки ноутбука.
    fn laptop(&mut self, _: Wish) {}
    fn link(&self) -> Link;
    /// Вернуть управление BIOS уже не выйдет: помощник упал и не успел запомнить исходное состояние.
    fn bios_lost(&self) -> bool {
        false
    }
    /// Перезапустить связь, например после установки драйвера.
    fn restart(&mut self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn power_is_whole_chip_and_counted_once() {
        let s = |hw: &str, ty: &str, name: &str, v| Sensor { name: name.into(), hw: hw.into(), hw_type: ty.into(), kind: "Power".into(), value: Some(v), ..Default::default() };
        let mut f = Frame {
            sensors: vec![
                s("i7", "Cpu", "CPU Package", 65.0), s("i7", "Cpu", "CPU Cores", 50.0), s("i7", "Cpu", "CPU Platform", 90.0),
                s("Arc", "GpuIntel", "GPU Package", 120.0), s("Arc", "GpuIntel", "GPU Total", 170.0),
            ],
            ..Default::default()
        };
        assert_eq!((f.cpu_power(), f.gpu_power()), (Some(65.0), Some(170.0)));
        f.sensors = vec![s("Ryzen", "Cpu", "Package", 40.0), s("Ryzen", "Cpu", "Core #1 (SMU)", 9.0), s("AMD Radeon(TM) Graphics", "GpuAmd", "GPU Package", 38.0)];
        assert_eq!((f.cpu_power(), f.gpu_power()), (Some(40.0), None));
        f.sensors.push(s("AMD Radeon RX 7800 XT", "GpuAmd", "GPU Core", 90.0));
        f.sensors.push(s("AMD Radeon RX 7800 XT", "GpuAmd", "GPU Package", 150.0));
        assert_eq!(f.gpu_power(), Some(150.0));
    }

    #[test]
    fn integrated_gpu_does_not_drive_the_card() {
        let t = |hw: &str, ty: &str, v| Sensor { name: "GPU Core".into(), hw: hw.into(), hw_type: ty.into(), kind: "Temperature".into(), value: Some(v), ..Default::default() };
        let mut f = Frame { sensors: vec![t("UHD 770", "GpuIntel", 88.0), t("RTX 4070", "GpuNvidia", 41.0)], ..Default::default() };
        assert_eq!(f.gpu_temp(), Some(41.0));
        f.controls = vec![Control { hw: "RTX 4070".into(), hw_type: "GpuNvidia".into(), ..Default::default() }];
        f.sensors[0].hw_type = "GpuAmd".into();
        assert_eq!(f.gpu_temp(), Some(41.0));
        f.sensors.truncate(1);
        f.sensors[0].hw_type = "GpuIntel".into();
        f.controls.clear();
        assert_eq!(f.gpu_temp(), Some(88.0));
    }
}

#[cfg(test)]
mod heat {
    use super::*;

    #[test]
    fn card_memory_and_drive_are_noticed() {
        let t = |ty: &str, name: &str, v| Sensor { name: name.into(), hw: ty.into(), hw_type: ty.into(), kind: "Temperature".into(), value: Some(v), ..Default::default() };
        let f = |hot, mem| Frame { sensors: vec![t("GpuNvidia", "GPU Core", 62.0), t("GpuNvidia", "GPU Hot Spot", hot), t("GpuNvidia", "GPU Memory Junction", mem)], ..Default::default() };
        // Обычная разница с ядром ничего не меняет, у предела памяти карта считается горячей.
        assert_eq!(f(76.0, 80.0).gpu_worry(), Some(62.0));
        assert!(f(76.0, 104.0).gpu_worry().unwrap() > 79.0 && f(100.0, 70.0).gpu_worry().unwrap() > 79.0);
        let d = Frame { sensors: vec![t("Storage", "Temperature", 51.0), t("Storage", "Warning Temperature", 82.0), t("Storage", "Critical Temperature", 85.0)], ..Default::default() };
        assert_eq!(d.disk_temp(), Some(51.0));
    }
}
