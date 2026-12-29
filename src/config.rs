use crate::hw::Control;
use crate::sys::energy::{Eco, EcoMode};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Source {
    /// По месту: кулер слушает процессор, карта слушает себя, корпус слушает самое горячее.
    Auto,
    Cpu,
    Gpu,
    Hottest,
    Sensor(String),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Curve {
    pub source: Source,
    /// (градусы, проценты), по возрастанию градусов.
    pub points: Vec<(f32, f32)>,
}

impl Default for Curve {
    fn default() -> Self {
        Self { source: Source::Auto, points: vec![(35.0, 25.0), (50.0, 35.0), (65.0, 55.0), (75.0, 80.0), (85.0, 100.0)] }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Mode {
    Bios,
    Smart,
    Curve(Curve),
    Fixed(f32),
}

/// Характер умного режима. Общий для всех вентиляторов пресета.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Smart {
    pub target: f32,
    pub min: f32,
    pub max: f32,
    /// 0 лениво, 1 резко.
    pub response: f32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub id: String,
    pub name: String,
    pub default_mode: Mode,
    pub smart: Smart,
    #[serde(default)]
    pub fans: HashMap<String, Mode>,
    /// GUID плана питания Windows, который включается вместе с пресетом.
    #[serde(default)]
    pub power_plan: Option<String>,
    /// Режим экономии вместе с пресетом. `None` значит «как выбрано на странице «Энергия»».
    #[serde(default)]
    pub eco: Option<EcoMode>,
}

impl Preset {
    pub fn mode(&self, fan: &str) -> &Mode {
        self.fans.get(fan).unwrap_or(&self.default_mode)
    }

    pub fn builtin() -> Vec<Preset> {
        let p = |id: &str, name: &str, default_mode, target, min, max, response| Preset {
            id: id.into(),
            name: name.into(),
            default_mode,
            smart: Smart { target, min, max, response },
            fans: HashMap::new(),
            power_plan: None,
            eco: None,
        };
        vec![
            p("quiet", "Тихий", Mode::Smart, 74.0, 20.0, 55.0, 0.2),
            p("balance", "Баланс", Mode::Smart, 66.0, 25.0, 80.0, 0.5),
            p("game", "Игры", Mode::Smart, 60.0, 35.0, 100.0, 0.85),
            p("max", "Максимум", Mode::Fixed(100.0), 50.0, 60.0, 100.0, 1.0),
            p("bios", "Как в BIOS", Mode::Bios, 66.0, 25.0, 80.0, 0.5),
        ]
    }

    pub fn is_builtin(&self) -> bool {
        Self::builtin().iter().any(|b| b.id == self.id)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Place {
    Cpu,
    Pump,
    Gpu,
    Front,
    Top,
    Rear,
    Bottom,
}

impl Place {
    pub const ALL: [Place; 7] = [Place::Cpu, Place::Pump, Place::Gpu, Place::Front, Place::Top, Place::Rear, Place::Bottom];
    pub fn name(self) -> &'static str {
        match self {
            Place::Cpu => "Кулер процессора",
            Place::Pump => "Помпа СЖО",
            Place::Gpu => "Видеокарта",
            Place::Front => "Корпус, спереди",
            Place::Top => "Корпус, сверху",
            Place::Rear => "Корпус, сзади",
            Place::Bottom => "Корпус, снизу",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fan {
    pub label: String,
    pub place: Place,
    /// Наименьший процент, при котором вентилятор уверенно крутится.
    #[serde(default)]
    pub min: f32,
    #[serde(default)]
    pub max_rpm: Option<f32>,
    /// Разрешено ли полностью останавливать.
    #[serde(default)]
    pub can_stop: bool,
    /// Хоть раз видели обороты: так отличаем пустой разъём.
    #[serde(default)]
    pub seen: bool,
    /// Проценты, на которых корпус гудит: проскакиваем.
    #[serde(default)]
    pub avoid: Option<(f32, f32)>,
}

impl Fan {
    /// Ниже этого вентилятор не опускаем, пока он должен крутиться.
    pub fn low(&self) -> f32 {
        self.min.max(match self.place {
            Place::Pump => 60.0,
            // Драйвер NVIDIA меньше не принимает.
            Place::Gpu => 30.0,
            // 20% гарантируют изготовители вентиляторов с управлением PWM.
            _ => 20.0,
        })
    }
}

/// Температуры, при которых всё включается на полный ход.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Limits {
    pub cpu: f32,
    pub gpu: f32,
}

impl Limits {
    /// У каждого поколения свой потолок: Ryzen 7000 X3D сбрасывает частоты на 89°, обычный Ryzen 7000 по задумке живёт на 95°.
    pub fn for_cpu(name: &str) -> Self {
        let n = name.to_uppercase();
        let model = |c: char| n.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w.len() >= 4 && w.starts_with(c) && w[..4].bytes().all(|b| b.is_ascii_digit()));
        let cpu = if n.contains("INTEL") {
            96.0
        } else if n.contains("X3D") && !model('9') {
            86.0
        } else if model('5') {
            88.0
        } else if model('7') || model('8') || model('9') {
            if n.contains("X3D") { 93.0 } else { 97.0 }
        } else {
            92.0
        };
        Self { cpu, gpu: 86.0 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct AppRule {
    pub exe: String,
    pub preset: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Night {
    pub on: bool,
    /// Минуты от полуночи.
    pub from: u16,
    pub to: u16,
    pub preset: String,
}

impl Default for Night {
    fn default() -> Self {
        Self { on: false, from: 23 * 60, to: 8 * 60, preset: "quiet".into() }
    }
}

impl Night {
    pub fn covers(&self, minute: u16) -> bool {
        if self.from <= self.to {
            (self.from..self.to).contains(&minute)
        } else {
            minute >= self.from || minute < self.to
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Theme {
    System,
    Light,
    Dark,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub theme: Theme,
    pub animate: bool,
    pub close_to_tray: bool,
    /// Пусто: подбираем по модели процессора.
    pub limits: Option<Limits>,
    pub active: String,
    pub presets: Vec<Preset>,
    pub fans: HashMap<String, Fan>,
    pub app_rules: Vec<AppRule>,
    pub night: Night,
    /// Человек ответил, что кулера процессора среди вентиляторов нет.
    pub no_cpu_fan: bool,
    pub eco: EcoMode,
    pub eco_custom: Eco,
    /// Под нагрузкой экономия отступает. В старых настройках поля нет: там человек выбирал постоянную.
    #[serde(default)]
    pub eco_auto: bool,
    /// Программы, которые всегда работают в режиме эффективности.
    pub eco_apps: Vec<String>,
    /// Рублей за кВт·ч.
    pub tariff: f32,
    /// Замеры по ваттметру в розетке.
    pub outlet: Vec<crate::wall::Point>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            theme: Theme::System,
            animate: true,
            close_to_tray: true,
            limits: None,
            // Пока человек сам не выбрал пресет, железо не трогаем.
            active: "bios".into(),
            presets: Preset::builtin(),
            fans: HashMap::new(),
            app_rules: vec![],
            night: Night::default(),
            no_cpu_fan: false,
            eco: EcoMode::Off,
            eco_custom: Eco::default(),
            eco_auto: true,
            eco_apps: vec![],
            tariff: 6.0,
            outlet: vec![],
        }
    }
}

impl Config {
    pub fn preset(&self, id: &str) -> Option<&Preset> {
        self.presets.iter().find(|p| p.id == id)
    }

    /// Плата не подписала разъёмы, и кулер процессора затерялся среди корпусных. Возвращает кандидатов.
    pub fn cpu_fan_suspects(&self) -> Vec<String> {
        let known = self.fans.values().any(|f| matches!(f.place, Place::Cpu | Place::Pump));
        if self.no_cpu_fan || known {
            return vec![];
        }
        let mut v: Vec<String> = self.fans.iter().filter(|(_, f)| f.seen && f.place != Place::Gpu).map(|(id, _)| id.clone()).collect();
        v.sort();
        v
    }

    pub fn set_cpu_fan(&mut self, id: &str) {
        let name = self.free_label("Кулер процессора", Some(id));
        if let Some(f) = self.fans.get_mut(id) {
            if f.label.starts_with("Корпусный") {
                f.label = name;
            }
            f.place = Place::Cpu;
            f.can_stop = false;
        }
    }

    fn free_label(&self, want: &str, me: Option<&str>) -> String {
        let busy = |s: &str| self.fans.iter().any(|(id, f)| Some(id.as_str()) != me && f.label == s);
        if !busy(want) {
            return want.into();
        }
        let base = want.trim_end_matches(|c: char| c.is_ascii_digit()).trim_end();
        (2..).map(|n| format!("{base} {n}")).find(|s| !busy(s)).unwrap()
    }

    pub fn dir() -> PathBuf {
        let base = if cfg!(windows) { std::env::var_os("APPDATA") } else { std::env::var_os("HOME") };
        PathBuf::from(base.unwrap_or_default()).join(if cfg!(windows) { "Tyaga" } else { ".config/tyaga" })
    }

    /// Битый файл откладываем в сторону, чтобы не потерять чужие кривые молча.
    pub fn load() -> Self {
        let path = Self::dir().join("config.json");
        let Ok(text) = std::fs::read_to_string(&path) else { return Self::default() };
        match serde_json::from_str::<Config>(&text) {
            Ok(c) => c.repaired(),
            Err(_) => {
                let _ = std::fs::rename(&path, path.with_extension("broken.json"));
                Self::default()
            }
        }
    }

    pub fn repaired(mut self) -> Self {
        for b in Preset::builtin() {
            if self.preset(&b.id).is_none() {
                self.presets.push(b);
            }
        }
        for p in &mut self.presets {
            for m in p.fans.values_mut().chain([&mut p.default_mode]) {
                if let Mode::Curve(c) = m {
                    c.points.retain(|p| p.0.is_finite() && p.1.is_finite());
                    c.points.sort_by(|a, b| a.0.total_cmp(&b.0));
                    if c.points.len() < 2 {
                        *c = Curve::default();
                    }
                }
            }
            p.smart.min = p.smart.min.clamp(0.0, 95.0);
            p.smart.max = p.smart.max.clamp(p.smart.min + 5.0, 100.0);
        }
        if let Some(l) = &mut self.limits {
            *l = Limits { cpu: l.cpu.clamp(70.0, 100.0), gpu: l.gpu.clamp(70.0, 95.0) };
        }
        self.eco_custom = self.eco_custom.repaired();
        self.tariff = if self.tariff.is_finite() { self.tariff.clamp(0.0, 1000.0) } else { 6.0 };
        self.outlet.retain(|p| p.wall.is_finite() && p.chips.is_finite() && p.chips >= 0.0 && p.wall >= p.chips);
        // Одинаковые имена не различить в списке: нумеруем.
        let mut ids: Vec<String> = self.fans.keys().cloned().collect();
        ids.sort();
        for id in ids {
            let name = self.free_label(&self.fans[&id].label, Some(&id));
            self.fans.get_mut(&id).unwrap().label = name;
        }
        if self.preset(&self.active).is_none() {
            self.active = "bios".into();
        }
        self
    }

    pub fn save(&self) -> std::io::Result<()> {
        let dir = Self::dir();
        std::fs::create_dir_all(&dir)?;
        let tmp = dir.join("config.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(tmp, dir.join("config.json"))
    }

    /// Заводит карточку для нового вентилятора: понятное имя и вероятное место в корпусе.
    pub fn meet(&mut self, c: &Control) {
        if let Some(f) = self.fans.get_mut(&c.id) {
            f.seen |= c.rpm.unwrap_or(0.0) > 50.0;
            return;
        }
        let low = c.name.to_lowercase();
        let place = if c.is_gpu() {
            Place::Gpu
        } else if low.contains("pump") {
            Place::Pump
        } else if low.contains("cpu") {
            Place::Cpu
        } else {
            let n = |p| self.fans.values().filter(|f| f.place == p).count();
            if n(Place::Rear) == 0 {
                Place::Rear
            } else if n(Place::Front) < 3 {
                Place::Front
            } else {
                Place::Top
            }
        };
        let num: String = c.name.chars().filter(|c| c.is_ascii_digit()).collect();
        let base = match place {
            Place::Gpu => "Видеокарта",
            Place::Pump => "Помпа",
            Place::Cpu => "Кулер процессора",
            _ => "Корпусный",
        };
        let label = if num.is_empty() { base.to_string() } else { format!("{base} {num}") };
        let label = self.free_label(&label, None);
        self.fans.insert(
            c.id.clone(),
            Fan {
                label,
                place,
                min: if place == Place::Pump { 75.0 } else { 0.0 },
                max_rpm: None,
                can_stop: place == Place::Gpu,
                seen: c.rpm.unwrap_or(0.0) > 50.0 || place == Place::Gpu,
                avoid: None,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limits_follow_the_chip() {
        for (name, t) in [
            ("AMD Ryzen 7 7800X3D 8-Core Processor", 86.0),
            ("AMD Ryzen 7 9800X3D 8-Core Processor", 93.0),
            ("AMD Ryzen 9 7950X 16-Core Processor", 97.0),
            ("AMD Ryzen 5 5600X 6-Core Processor", 88.0),
            ("Intel(R) Core(TM) i7-14700K", 96.0),
            ("13th Gen Intel(R) Core(TM) i5-13400F", 96.0),
            ("", 92.0),
        ] {
            assert_eq!(Limits::for_cpu(name).cpu, t, "{name}");
        }
    }

    #[test]
    fn unnamed_cpu_fan_is_asked_about() {
        let c = |id: &str, name: &str, ty: &str| Control { id: id.into(), name: name.into(), hw_type: ty.into(), rpm: Some(900.0), ..Default::default() };
        let mut cfg = Config::default();
        for x in [c("a", "Fan #1", "SuperIO"), c("b", "Fan #3", "SuperIO"), c("g1", "GPU Fan", "GpuNvidia"), c("g2", "GPU Fan", "GpuNvidia")] {
            cfg.meet(&x);
        }
        assert_eq!(cfg.fans["g2"].label, "Видеокарта 2");
        assert_eq!(cfg.cpu_fan_suspects(), ["a", "b"]);
        cfg.set_cpu_fan("b");
        assert_eq!((cfg.fans["b"].place, cfg.fans["b"].label.as_str()), (Place::Cpu, "Кулер процессора"));
        assert!(cfg.cpu_fan_suspects().is_empty());
        let same = cfg.clone().repaired();
        assert_eq!(same.fans, cfg.fans);
        cfg.fans.get_mut("g2").unwrap().label = "Видеокарта".into();
        let fixed = cfg.repaired();
        assert_ne!(fixed.fans["g1"].label, fixed.fans["g2"].label);
    }

    #[test]
    fn night_wraps_midnight() {
        let n = Night::default();
        assert!(n.covers(23 * 60 + 30) && n.covers(60) && !n.covers(12 * 60) && !n.covers(8 * 60));
    }

    #[test]
    fn config_survives_roundtrip_and_garbage() {
        let mut c = Config::default();
        c.presets[1].fans.insert("a".into(), Mode::Curve(Curve { source: Source::Gpu, points: vec![(70.0, 90.0)] }));
        c.active = "нет такого".into();
        let back: Config = serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap();
        assert_eq!(back, c);
        let fixed = back.repaired();
        assert_eq!(fixed.active, "bios");
        assert!(matches!(fixed.presets[1].mode("a"), Mode::Curve(c) if c.points.len() >= 2));
    }

    #[test]
    fn old_config_without_new_fields_loads() {
        let c: Config = serde_json::from_str(r#"{"animate":false}"#).unwrap();
        assert!(!c.animate);
        assert_eq!(c.presets.len(), 5);
        assert_eq!((c.eco, c.eco_custom, c.tariff), (EcoMode::Off, Eco::LIGHT, 6.0));
        assert!(!c.eco_auto && Config::default().eco_auto);
        let p: Preset = serde_json::from_str(r#"{"id":"a","name":"a","default_mode":"Bios","smart":{"target":60,"min":20,"max":90,"response":0.5}}"#).unwrap();
        assert_eq!(p.eco, None);
    }
}
