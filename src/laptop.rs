//! Ноутбук: скорость считает прошивка, мы выбираем её режим и обдув на максимум.
use crate::config::{Mode, Preset};
use crate::control::Inputs;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LapMode {
    Quiet,
    Balanced,
    Performance,
    /// Настроен человеком в программе производителя. Сами такой не включаем.
    Custom,
}

impl LapMode {
    pub fn name(self) -> &'static str {
        match self {
            LapMode::Quiet => "Тихий",
            LapMode::Balanced => "Средний",
            LapMode::Performance => "Быстрый",
            LapMode::Custom => "Свой",
        }
    }
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn code(self) -> &'static str {
        match self {
            LapMode::Quiet => "quiet",
            LapMode::Balanced => "balanced",
            LapMode::Performance => "performance",
            LapMode::Custom => "custom",
        }
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct LapFan {
    pub name: String,
    pub rpm: f32,
}

/// Что рассказал о себе ноутбук.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Laptop {
    pub maker: String,
    pub model: String,
    pub fans: Vec<LapFan>,
    /// Какие режимы прошивка умеет. Пусто, если управлять ею нельзя.
    pub modes: Vec<LapMode>,
    pub mode: Option<LapMode>,
    /// Включён ли обдув на максимум. Пусто, если прошивка его не умеет.
    pub full: Option<bool>,
    pub ac: bool,
    pub battery: Option<f32>,
}

/// Чего хотим от прошивки. Пустой режим возвращает тот, что был до нас.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Wish {
    pub mode: Option<LapMode>,
    pub full: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum LapWhy {
    #[default]
    Asked,
    /// От батареи быстрый режим только сажает заряд.
    Battery,
    /// В тихом стало слишком жарко.
    Hot,
    Firmware,
}

impl LapWhy {
    pub fn text(self) -> &'static str {
        match self {
            LapWhy::Asked => "Скорость вентиляторов считает прошивка ноутбука по этому режиму",
            LapWhy::Battery => "Работает от батареи, поэтому держу средний. Подключите зарядку, и быстрый вернётся сам",
            LapWhy::Hot => "В тихом стало слишком жарко, на время включил средний",
            LapWhy::Firmware => "Режим выбирает сам ноутбук, «Тяга» только показывает",
        }
    }
}

/// Что пресет значит для ноутбука, пока человек не выбрал сам.
pub fn stock(p: &Preset) -> Wish {
    let w = |m, full| Wish { mode: Some(m), full };
    match &p.default_mode {
        Mode::Bios => Wish::default(),
        Mode::Fixed(v) if *v >= 90.0 => w(LapMode::Performance, true),
        _ if p.smart.target >= 71.0 => w(LapMode::Quiet, false),
        _ if p.smart.target >= 63.0 => w(LapMode::Balanced, false),
        _ => w(LapMode::Performance, false),
    }
}

/// Горячее этого тихий режим не держим, а возвращаем его, когда остынет и постоит.
const TOO_HOT: f32 = 93.0;
const COOLED: f32 = 76.0;

#[derive(Default)]
pub struct Chooser {
    /// Секунды жары, секунды прохлады.
    hot: f32,
    cool: f32,
    saving: bool,
}

impl Chooser {
    pub fn step(&mut self, p: &Preset, l: &Laptop, inp: &Inputs, dt: f32) -> (Wish, LapWhy) {
        let mut w = p.laptop.unwrap_or_else(|| stock(p));
        let t = inp.cpu.unwrap_or(0.0).max(inp.gpu.map_or(0.0, |g| g + 8.0));
        self.hot = if t >= TOO_HOT { self.hot + dt } else { 0.0 };
        self.cool = if t < COOLED { self.cool + dt } else { 0.0 };
        if self.hot > 20.0 {
            self.saving = true;
        } else if self.cool > 120.0 {
            self.saving = false;
        }
        w.full &= l.full.is_some();
        let Some(mode) = w.mode else { return (Wish::default(), LapWhy::Firmware) };
        let mut why = LapWhy::Asked;
        if !l.ac && (mode == LapMode::Performance || w.full) {
            w = Wish { mode: Some(LapMode::Balanced), full: false };
            why = LapWhy::Battery;
        } else if mode == LapMode::Quiet && self.saving {
            w.mode = Some(LapMode::Balanced);
            why = LapWhy::Hot;
        }
        if !w.mode.is_some_and(|m| l.modes.contains(&m)) {
            w.mode = Some(LapMode::Balanced);
        }
        (w, why)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lap(ac: bool) -> Laptop {
        use LapMode::*;
        Laptop { modes: vec![Quiet, Balanced, Performance], full: Some(false), ac, ..Default::default() }
    }
    fn preset(id: &str) -> Preset {
        Preset::builtin().into_iter().find(|p| p.id == id).unwrap()
    }

    #[test]
    fn presets_become_firmware_modes() {
        let go = |id: &str, ac| Chooser::default().step(&preset(id), &lap(ac), &Inputs::default(), 1.0).0;
        let w = |m, full| Wish { mode: Some(m), full };
        assert_eq!(go("quiet", true), w(LapMode::Quiet, false));
        assert_eq!(go("balance", true), w(LapMode::Balanced, false));
        assert_eq!(go("game", true), w(LapMode::Performance, false));
        assert_eq!(go("max", true), w(LapMode::Performance, true));
        assert_eq!(go("bios", true), Wish::default());
        // От батареи не разгоняемся, тихий остаётся тихим.
        assert_eq!(go("max", false), w(LapMode::Balanced, false));
        assert_eq!(go("quiet", false), w(LapMode::Quiet, false));
        // Прошивка без тихого режима и без обдува на максимум.
        let poor = Laptop { modes: vec![LapMode::Balanced, LapMode::Performance], full: None, ac: true, ..Default::default() };
        assert_eq!(Chooser::default().step(&preset("quiet"), &poor, &Inputs::default(), 1.0).0, w(LapMode::Balanced, false));
        assert_eq!(Chooser::default().step(&preset("max"), &poor, &Inputs::default(), 1.0).0, w(LapMode::Performance, false));
    }

    #[test]
    fn quiet_gives_way_to_heat_and_returns() {
        let mut c = Chooser::default();
        let mut run = |t, secs: u32| {
            let i = Inputs { cpu: Some(t), ..Default::default() };
            (0..secs).map(|_| c.step(&preset("quiet"), &lap(true), &i, 1.0)).last().unwrap()
        };
        // Короткий всплеск не считается.
        assert_eq!(run(97.0, 10).1, LapWhy::Asked);
        assert_eq!(run(80.0, 5).1, LapWhy::Asked);
        assert_eq!(run(97.0, 25), (Wish { mode: Some(LapMode::Balanced), full: false }, LapWhy::Hot));
        assert_eq!(run(70.0, 100).1, LapWhy::Hot);
        assert_eq!(run(70.0, 30).1, LapWhy::Asked);
    }

    #[test]
    fn helper_line_is_understood() {
        let s = r#"{"driver":true,"sensors":[],"controls":[],"laptop":{"maker":"LENOVO","model":"Legion 5","fans":[{"name":"Процессор","rpm":2400}],"modes":["quiet","balanced","performance"],"mode":"custom","full":null,"ac":true,"battery":78}}"#;
        let f: crate::hw::Frame = serde_json::from_str(s).unwrap();
        let l = f.laptop.unwrap();
        assert_eq!((l.mode, l.full, l.battery, l.fans[0].rpm), (Some(LapMode::Custom), None, Some(78.0), 2400.0));
    }
}
