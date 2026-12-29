//! Железо: датчики и каналы управления вентиляторами.
pub mod demo;
#[cfg(windows)]
pub mod sidecar;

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

    /// Самая горячая из видеокарт: встройка почти всегда холоднее дискретной.
    pub fn gpu_temp(&self) -> Option<f32> {
        self.temps()
            .filter(|(s, _)| s.hw_type.starts_with("Gpu") && s.name == "GPU Core")
            .map(|(_, v)| v)
            .reduce(f32::max)
    }

    pub fn cpu_load(&self) -> Option<f32> {
        self.sensors.iter().find(|s| s.hw_type == "Cpu" && s.kind == "Load" && s.name == "CPU Total").and_then(|s| s.value)
    }

    pub fn gpu_load(&self) -> Option<f32> {
        self.sensors
            .iter()
            .filter(|s| s.hw_type.starts_with("Gpu") && s.kind == "Load" && s.name == "GPU Core")
            .filter_map(|s| s.value)
            .reduce(f32::max)
    }

    fn power(&self, hw: &str) -> Option<f32> {
        self.sensors
            .iter()
            .filter(|s| s.hw_type.starts_with(hw) && s.kind == "Power" && (s.name.contains("Package") || s.name.contains("Board")))
            .filter_map(|s| s.value.filter(|v| *v > 0.5 && *v < 1500.0))
            .reduce(f32::max)
    }
    pub fn cpu_power(&self) -> Option<f32> {
        self.power("Cpu")
    }
    pub fn gpu_power(&self) -> Option<f32> {
        self.power("Gpu")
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
    fn link(&self) -> Link;
    /// Перезапустить связь, например после установки драйвера.
    fn restart(&mut self) {}
}
