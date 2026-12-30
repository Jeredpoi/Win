use crate::hw::Control;
use crate::sys::energy::{Eco, EcoMode};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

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
    /// Насколько сильно корпусные продувают корпус по выделяемому теплу, даже если чипы не горячие. 0 никак, 1 сильно.
    #[serde(default = "half")]
    pub air: f32,
}

fn half() -> f32 {
    0.5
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
    /// Что включать на ноутбуке. `None` значит «по смыслу пресета».
    #[serde(default)]
    pub laptop: Option<crate::laptop::Wish>,
}

impl Preset {
    pub fn mode(&self, fan: &str) -> &Mode {
        self.fans.get(fan).unwrap_or(&self.default_mode)
    }

    pub fn builtin() -> Vec<Preset> {
        let p = |id: &str, name: &str, default_mode, target, min, max, response, air| Preset {
            id: id.into(),
            name: name.into(),
            default_mode,
            smart: Smart { target, min, max, response, air },
            fans: HashMap::new(),
            power_plan: None,
            eco: None,
            laptop: None,
        };
        vec![
            p("quiet", "Тихий", Mode::Smart, 74.0, 20.0, 55.0, 0.2, 0.5),
            p("balance", "Баланс", Mode::Smart, 66.0, 25.0, 80.0, 0.5, 0.6),
            p("game", "Игры", Mode::Smart, 60.0, 35.0, 100.0, 0.85, 0.7),
            p("max", "Максимум", Mode::Fixed(100.0), 50.0, 60.0, 100.0, 1.0, 1.0),
            p("bios", "Как в BIOS", Mode::Bios, 66.0, 25.0, 80.0, 0.5, 0.6),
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
    /// Куда может вести разъём платы. Вентиляторы видеокарты подключены к ней самой.
    pub const BOARD: [Place; 6] = [Place::Cpu, Place::Pump, Place::Front, Place::Top, Place::Rear, Place::Bottom];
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
    /// Как назвать вентилятор, который здесь стоит.
    fn title(self) -> &'static str {
        match self {
            Place::Cpu => "Кулер процессора",
            Place::Pump => "Помпа",
            Place::Gpu => "Видеокарта",
            Place::Front => "Передний",
            Place::Top => "Верхний",
            Place::Rear => "Задний",
            Place::Bottom => "Нижний",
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
    /// Насколько быстрее или тише остальных крутить его в умном режиме, в процентах.
    #[serde(default)]
    pub trim: f32,
    /// Вентилятор есть, но плата не видит его обороты: так бывает с разветвителем.
    #[serde(default)]
    pub blind: bool,
    /// Сколько вентиляторов на одном разъёме или канале карты. Ноль значит один.
    #[serde(default)]
    pub count: u8,
    /// Какие именно вентиляторы карты на этом канале: бит 0 у задней стенки, дальше к передней. Ноль: ещё не знаем.
    #[serde(default)]
    pub spots: u8,
}

impl Fan {
    pub fn count(&self) -> usize {
        if self.place == Place::Gpu && self.spots != 0 {
            return self.spots.count_ones() as usize;
        }
        self.count.clamp(1, 3) as usize
    }
    /// Номера вентиляторов карты на этом канале, считая от задней стенки с нуля.
    pub fn spots(&self) -> impl Iterator<Item = usize> + use<> {
        let bits = self.spots;
        (0..3).filter(move |i| bits >> i & 1 == 1)
    }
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

/// Пресет для любой игры, которую «Тяга» узнала сама.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct GameRule {
    pub on: bool,
    pub preset: String,
}

impl Default for GameRule {
    fn default() -> Self {
        Self { on: false, preset: "game".into() }
    }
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
    /// Предупреждать из трея о перегреве и вставшем вентиляторе.
    pub alerts: bool,
    /// Пусто: подбираем по модели процессора.
    pub limits: Option<Limits>,
    pub active: String,
    pub presets: Vec<Preset>,
    pub fans: HashMap<String, Fan>,
    pub app_rules: Vec<AppRule>,
    pub night: Night,
    pub game: GameRule,
    /// Человек ответил, что кулера процессора среди вентиляторов нет.
    pub no_cpu_fan: bool,
    /// Передние вентиляторы, которые питаются мимо платы: только рисуем.
    /// Пусто: человек не сказал, рисуем догадку.
    pub front: Option<u8>,
    /// Подсказки первого запуска, на которые человек ответил «не надо».
    pub skipped: Vec<String>,
    pub eco: EcoMode,
    pub eco_custom: Eco,
    /// Под нагрузкой экономия отступает. В старых настройках поля нет: там человек выбирал постоянную.
    #[serde(default)]
    pub eco_auto: bool,
    /// Программы, которые всегда работают в режиме эффективности.
    pub eco_apps: Vec<String>,
    /// Обновлять «Тягу» самой.
    pub auto_update: bool,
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
            alerts: true,
            limits: None,
            // Пока человек сам не выбрал пресет, железо не трогаем.
            active: "bios".into(),
            presets: Preset::builtin(),
            fans: HashMap::new(),
            app_rules: vec![],
            game: GameRule::default(),
            night: Night::default(),
            no_cpu_fan: false,
            front: None,
            skipped: vec![],
            eco: EcoMode::Off,
            eco_custom: Eco::default(),
            eco_auto: true,
            eco_apps: vec![],
            auto_update: true,
            tariff: 6.0,
            outlet: vec![],
        }
    }
}

/// Записать файл целиком или не трогать его: выключение посреди записи не оставит половину.
pub fn write_whole(path: &Path, data: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    let mut f = std::fs::File::create(&tmp)?;
    f.write_all(data)?;
    // Без этого Windows может переименовать файл раньше, чем допишет его на диск.
    f.sync_all()?;
    drop(f);
    std::fs::rename(tmp, path)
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
        self.no_cpu_fan = false;
        self.put(id, Place::Cpu);
        if let Some(f) = self.fans.get_mut(id) {
            (f.can_stop, f.count) = (false, 0);
        }
    }

    /// Ставит вентилятор на место. Имя, которое придумала «Тяга», меняется следом, своё остаётся.
    pub fn put(&mut self, id: &str, place: Place) {
        let Some(f) = self.fans.get_mut(id) else { return };
        // Человек снял вентилятор с кулера: второй раз сами туда не ставим.
        self.no_cpu_fan |= f.place == Place::Cpu && place != Place::Cpu;
        f.place = place;
        if ours(&f.label) && !f.label.starts_with(place.title()) {
            let name = self.free_label(place.title(), Some(id));
            self.fans.get_mut(id).unwrap().label = name;
        }
    }

    /// Исправляет то, чего не бывает: канал карты не крутит кулер, а разъём платы не крутит карту.
    /// И находит кулер процессора там, где его место на плате известно заранее.
    pub fn settle(&mut self, controls: &[Control]) {
        // Сначала те, кто крутится: лучшие места достаются им, а не пустым разъёмам.
        let (live, idle): (Vec<_>, Vec<_>) = controls.iter().partition(|c| c.rpm.unwrap_or(0.0) > 50.0);
        live.into_iter().chain(idle).for_each(|c| self.meet(c));
        let wrong: Vec<&Control> = controls.iter().filter(|c| self.fans.get(&c.id).is_some_and(|f| c.is_gpu() != (f.place == Place::Gpu))).collect();
        if !wrong.is_empty() {
            // Сколько вентиляторов человек насчитал на карте, помним, а кто где стоял, решаем заново.
            let total: usize = self.fans.values().filter(|f| f.seen && f.place == Place::Gpu).map(Fan::count).sum();
            for c in wrong.iter().filter(|c| c.is_gpu()) {
                self.put(&c.id, Place::Gpu);
            }
            self.no_cpu_fan = false;
            let card: Vec<String> = controls.iter().filter(|c| c.is_gpu() && self.fans.contains_key(&c.id)).map(|c| c.id.clone()).collect();
            for c in wrong.iter().filter(|c| !c.is_gpu()) {
                let place = if self.main_header(&c.id) { Place::Cpu } else { self.guess_case() };
                self.put(&c.id, place);
                let f = self.fans.get_mut(&c.id).unwrap();
                (f.count, f.spots, f.can_stop) = (0, 0, false);
            }
            self.share_card(&card, total.max(card.len()));
        }
        if let Some(id) = self.cpu_fan_suspects().into_iter().find(|id| self.main_header(id)) {
            self.set_cpu_fan(&id);
        }
        // Раньше помнили только, сколько вентиляторов на канале, но не какие.
        let card: Vec<String> = controls.iter().filter(|c| c.is_gpu() && self.fans.contains_key(&c.id)).map(|c| c.id.clone()).collect();
        if card.iter().any(|id| self.fans[id].count > 0 && self.fans[id].spots == 0) {
            let n = card.iter().map(|id| self.fans[id].count()).sum();
            self.share_card(&card, n);
        }
    }

    /// Первый разъём основного чипа ITE на всех известных платах подписан CPU_FAN. У второго чипа там корпусные.
    fn main_header(&self, id: &str) -> bool {
        let second = ["it8790e", "it8792e", "it87952e"].iter().any(|c| id.contains(c));
        id.starts_with("/lpc/it8") && !second && id.ends_with("/0/control/0")
    }

    /// Вероятное место корпусного. Пустые разъёмы не в счёт. Если человек сказал, что передних плата не видит, остаётся верх. Сначала задний, он есть почти у всех, потом передние.
    fn guess_case(&self) -> Place {
        let n = |p| self.fans.values().filter(|f| f.place == p && f.seen).count();
        if n(Place::Rear) == 0 {
            Place::Rear
        } else if n(Place::Front) < 3 && self.front.unwrap_or(0) == 0 {
            Place::Front
        } else {
            Place::Top
        }
    }

    /// Сколько передних рисовать, если плата их не видит. В корпусе с башней они почти всегда есть, чаще два больших.
    pub fn hidden_front(&self) -> usize {
        let seen = |p: fn(Place) -> bool| self.fans.values().any(|f| f.seen && p(f.place));
        if seen(|p| p == Place::Front) {
            return 0;
        }
        self.front.map_or(if seen(|p| matches!(p, Place::Cpu | Place::Rear)) { 2 } else { 0 }, |n| n.min(3) as usize)
    }

    /// Два канала карты на одних процентах идут с разной скоростью: на одном пара вентиляторов, на другом третий.
    /// У карт с двумя вентиляторами они одинаковые, и скорость почти совпадает.
    pub fn guess_card(&mut self, controls: &[Control]) -> bool {
        let card: Vec<&Control> = controls.iter().filter(|c| self.fans.get(&c.id).is_some_and(|f| f.seen && f.place == Place::Gpu && f.count == 0 && f.spots == 0)).collect();
        let [a, b] = card[..] else { return false };
        let pace = |c: &Control| Some(c.rpm.filter(|r| *r > 300.0)? / c.value.filter(|v| *v > 10.0)?);
        let (Some(x), Some(y)) = (pace(a), pace(b)) else { return false };
        x.max(y) / x.min(y) > 1.15
    }

    /// Вентиляторов `n`, а разъёмов бывает меньше: раздаём поровну.
    pub fn share_fans(&mut self, ids: &[String], n: usize) {
        for (i, id) in ids.iter().enumerate() {
            if let Some(f) = self.fans.get_mut(id) {
                f.count = (n / ids.len() + (i < n % ids.len()) as usize).max(1) as u8;
            }
        }
    }

    /// На карте `n` вентиляторов. По рассказам владельцев, первый канал чаще крутит ближние к задней стенке, второй дальний.
    pub fn share_card(&mut self, ids: &[String], n: usize) {
        if ids.is_empty() {
            return;
        }
        self.share_fans(ids, n);
        let mut at = 0;
        for id in ids {
            let Some(f) = self.fans.get_mut(id) else { continue };
            let k = f.count as usize;
            f.spots = (((1u16 << k) - 1) << at) as u8 & 0b111;
            at += k;
        }
        self.name_card(ids);
    }

    /// Вентилятор карты `spot` крутит канал `id`. Каждый вентилятор сидит ровно на одном канале, пустых каналов не бывает.
    pub fn claim(&mut self, ids: &[String], id: &str, spot: usize) {
        let bit = 1u8 << spot;
        let all = ids.iter().fold(0, |a, x| a | self.fans.get(x).map_or(0, |f| f.spots));
        let Some(mine) = self.fans.get(id).map(|f| f.spots) else { return };
        let other = if mine & bit == 0 {
            ids.iter().find(|x| self.fans[*x].spots & bit != 0)
        } else {
            ids.iter().find(|x| x.as_str() != id)
        };
        let Some(other) = other.cloned() else { return };
        let theirs = self.fans[&other].spots;
        let (a, b) = if mine & bit == 0 {
            // Забрали последний: каналы меняются местами.
            if theirs == bit { (bit, if ids.len() == 2 { all & !bit } else { mine }) } else { (mine | bit, theirs & !bit) }
        } else if mine == bit {
            return;
        } else {
            (mine & !bit, theirs | bit)
        };
        self.fans.get_mut(id).unwrap().spots = a;
        self.fans.get_mut(&other).unwrap().spots = b;
        self.name_card(ids);
    }

    /// В имени канала стоят номера его вентиляторов: «Видеокарта 1 и 2», «Видеокарта 3».
    fn name_card(&mut self, ids: &[String]) {
        for id in ids {
            let Some(f) = self.fans.get_mut(id).filter(|f| ours(&f.label)) else { continue };
            let n: Vec<String> = f.spots().map(|i| (i + 1).to_string()).collect();
            f.label = if ids.len() < 2 { "Видеокарта".into() } else { format!("Видеокарта {}", n.join(" и ")) };
        }
    }

    fn free_label(&self, want: &str, me: Option<&str>) -> String {
        let busy = |s: &str| self.fans.iter().any(|(id, f)| Some(id.as_str()) != me && f.label == s);
        if !busy(want) {
            return want.into();
        }
        let base = want.trim_end_matches(|c: char| c.is_ascii_digit()).trim_end();
        (2..).map(|n| format!("{base} {n}").trim_start().to_string()).find(|s| !busy(s)).unwrap()
    }

    pub fn dir() -> PathBuf {
        let base = if cfg!(windows) { std::env::var_os("APPDATA") } else { std::env::var_os("HOME") };
        PathBuf::from(base.unwrap_or_default()).join(if cfg!(windows) { "Tyaga" } else { ".config/tyaga" })
    }

    pub fn load() -> Self {
        Self::load_from(&Self::dir())
    }

    /// Битый файл откладываем в сторону, чтобы не потерять чужие кривые молча, и берём прошлую копию.
    fn load_from(dir: &Path) -> Self {
        let path = dir.join("config.json");
        // Файл мог на миг занять антивирус. Принять это за пустые настройки значит затереть настоящие.
        let mut read = std::fs::read(&path);
        for _ in 0..20 {
            match &read {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => std::thread::sleep(std::time::Duration::from_millis(100)),
                _ => break,
            }
            read = std::fs::read(&path);
        }
        if let Ok(b) = &read {
            if let Ok(c) = serde_json::from_slice::<Config>(b) {
                return c.repaired();
            }
            let _ = std::fs::rename(&path, path.with_extension("broken.json"));
        }
        let old = std::fs::read(dir.join("config.old.json")).ok().and_then(|b| serde_json::from_slice::<Config>(&b).ok());
        old.map(Config::repaired).unwrap_or_default()
    }

    pub fn repaired(mut self) -> Self {
        for b in Preset::builtin() {
            if self.preset(&b.id).is_none() {
                self.presets.push(b);
            }
        }
        for p in &mut self.presets {
            for m in p.fans.values_mut().chain([&mut p.default_mode]) {
                if let Mode::Fixed(v) = m {
                    *v = v.clamp(0.0, 100.0);
                }
                if let Mode::Curve(c) = m {
                    c.points.retain(|p| p.0.is_finite() && p.1.is_finite());
                    c.points.iter_mut().for_each(|p| *p = (p.0.clamp(0.0, 120.0), p.1.clamp(0.0, 100.0)));
                    c.points.sort_by(|a, b| a.0.total_cmp(&b.0));
                    if c.points.len() < 2 {
                        *c = Curve::default();
                    }
                }
            }
            p.smart.min = p.smart.min.clamp(0.0, 95.0);
            p.smart.max = p.smart.max.clamp(p.smart.min + 5.0, 100.0);
            p.smart.target = p.smart.target.clamp(40.0, 90.0);
            p.smart.response = p.smart.response.clamp(0.0, 1.0);
            p.smart.air = p.smart.air.clamp(0.0, 1.0);
        }
        for f in self.fans.values_mut() {
            f.min = f.min.clamp(0.0, 100.0);
            f.trim = f.trim.clamp(-20.0, 40.0);
            f.avoid = f.avoid.map(|(lo, hi)| (lo.clamp(0.0, 97.0), hi.clamp(0.0, 100.0))).filter(|(lo, hi)| lo < hi);
        }
        if let Some(l) = &mut self.limits {
            *l = Limits { cpu: l.cpu.clamp(70.0, 100.0), gpu: l.gpu.clamp(70.0, 95.0) };
        }
        self.eco_custom = self.eco_custom.repaired();
        self.tariff = if self.tariff.is_finite() { self.tariff.clamp(0.0, 1000.0) } else { 6.0 };
        self.outlet.retain(|p| p.wall.is_finite() && p.chips.is_finite() && p.chips >= 0.0 && p.wall >= p.chips);
        for f in self.fans.values_mut() {
            f.spots &= 0b111;
            if ours(&f.label) && f.label.starts_with("Корпусный") {
                f.label = f.place.title().into();
            }
        }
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
        self.save_to(&Self::dir())
    }

    fn save_to(&self, dir: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        let path = dir.join("config.json");
        // Прошлая копия на случай, если новую испортит диск. Битую поверх хорошей не кладём.
        if let Ok(old) = std::fs::read(&path)
            && serde_json::from_slice::<Config>(&old).is_ok()
        {
            let _ = write_whole(&dir.join("config.old.json"), &old);
        }
        write_whole(&path, &serde_json::to_vec_pretty(self)?)
    }

    /// Заводит карточку для нового вентилятора: понятное имя и вероятное место в корпусе.
    pub fn meet(&mut self, c: &Control) {
        if let Some(f) = self.fans.get(&c.id) {
            if c.rpm.unwrap_or(0.0) <= 50.0 {
                return;
            }
            // Разъём казался пустым, и место ему дали наугад. Теперь видно, кто уже стоит в корпусе.
            let blank = !f.seen && f.max_rpm.is_none() && ours(&f.label) && !matches!(f.place, Place::Cpu | Place::Pump | Place::Gpu);
            if blank {
                self.put(&c.id, self.guess_case());
            }
            let f = self.fans.get_mut(&c.id).unwrap();
            (f.seen, f.blind) = (true, false);
            return;
        }
        let low = c.name.to_lowercase();
        let place = if c.is_gpu() {
            Place::Gpu
        } else if low.contains("pump") {
            Place::Pump
        } else if low.contains("cpu") || self.main_header(&c.id) {
            Place::Cpu
        } else {
            self.guess_case()
        };
        let label = self.free_label(place.title(), None);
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
                trim: 0.0,
                blind: false,
                count: 0,
                spots: 0,
            },
        );
    }
}

/// Имя придумала «Тяга», а не человек: известное слово и, может быть, номера.
fn ours(label: &str) -> bool {
    let known = Place::BOARD.iter().chain([&Place::Gpu]).map(|p| p.title()).chain(["Корпусный"]);
    known.filter_map(|t| label.strip_prefix(t)).any(|rest| rest.chars().all(|c| c.is_ascii_digit() || c == ' ' || c == 'и'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_is_guessed() {
        let mut c = Config::default();
        let fan = |id: &str, ty: &str, pct, rpm| Control { id: id.into(), name: id.into(), hw_type: ty.into(), value: Some(pct), rpm: Some(rpm), ..Default::default() };
        assert_eq!(c.hidden_front(), 0);
        let card = |c: &mut Config, a, b| {
            let v = [fan("g1", "GpuNvidia", 30.0, a), fan("g2", "GpuNvidia", 30.0, b)];
            v.iter().for_each(|x| c.meet(x));
            c.guess_card(&v)
        };
        // Настоящие показания карты с тремя вентиляторами, потом пара одинаковых и стоящая карта.
        assert!(card(&mut c, 814.0, 1279.0) && !card(&mut c, 1190.0, 1215.0) && !card(&mut c, 0.0, 0.0));
        c.meet(&fan("Fan #1", "SuperIO", 40.0, 844.0));
        assert_eq!(c.hidden_front(), 2);
        c.front = Some(0);
        assert_eq!(c.hidden_front(), 0);
        c.front = Some(3);
        c.fans.get_mut("Fan #1").unwrap().place = Place::Front;
        assert_eq!(c.hidden_front(), 0);
    }

    #[test]
    fn card_fans_are_split_between_channels() {
        let mut c = Config::default();
        let ids = ["g1".to_string(), "g2".to_string()];
        for id in &ids {
            c.meet(&Control { id: id.clone(), name: "GPU Fan".into(), hw_type: "GpuNvidia".into(), ..Default::default() });
        }
        let mut split = |k: usize, n| {
            c.share_fans(&ids[..k], n);
            [c.fans["g1"].count, c.fans["g2"].count]
        };
        assert_eq!((split(2, 3), split(2, 2), split(2, 1)), ([2, 1], [1, 1], [1, 1]));
        assert_eq!(split(1, 3)[0], 3);

        c.share_card(&ids, 3);
        let look = |c: &Config| ids.each_ref().map(|i| (c.fans[i].spots, c.fans[i].label.clone()));
        let want = |a, x: &str, b, y: &str| [(a, x.to_string()), (b, y.to_string())];
        assert_eq!(look(&c), want(0b011, "Видеокарта 1 и 2", 0b100, "Видеокарта 3"));
        c.claim(&ids, "g2", 0);
        assert_eq!(look(&c), want(0b010, "Видеокарта 2", 0b101, "Видеокарта 1 и 3"));
        // Единственный вентилятор канала так просто не снять, а забрать можно: тогда каналы меняются.
        c.claim(&ids, "g1", 1);
        assert_eq!(c.fans["g1"].spots, 0b010);
        c.claim(&ids, "g2", 1);
        assert_eq!(look(&c), want(0b101, "Видеокарта 1 и 3", 0b010, "Видеокарта 2"));
        c.claim(&ids, "g1", 0);
        assert_eq!((c.fans["g1"].spots, c.fans["g2"].spots), (0b100, 0b011));
    }

    /// Плата Gigabyte без подписей: канал карты записан кулером, а задний вентилятор видеокартой.
    #[test]
    fn impossible_places_are_put_right() {
        let c = |id: &str, ty: &str, rpm| Control { id: id.into(), name: "Fan #1".into(), hw_type: ty.into(), rpm: Some(rpm), ..Default::default() };
        let (cpu, none, rear) = ("/lpc/it8689e/0/control/0", "/lpc/it8689e/0/control/1", "/lpc/it8689e/0/control/2");
        let (g1, g2) = ("/gpu-nvidia/0/control/1", "/gpu-nvidia/0/control/2");
        let all = [c(cpu, "SuperIO", 1200.0), c(none, "SuperIO", 0.0), c(rear, "SuperIO", 800.0), c(g1, "GpuNvidia", 0.0), c(g2, "GpuNvidia", 0.0)];
        let mut cfg = Config::default();
        cfg.settle(&all);
        // С чистого листа всё встаёт само.
        assert_eq!([cpu, rear, g1, g2].map(|i| cfg.fans[i].place), [Place::Cpu, Place::Rear, Place::Gpu, Place::Gpu]);
        let mut set = |id: &str, label: &str, place, count| {
            let f = cfg.fans.get_mut(id).unwrap();
            (f.label, f.place, f.count) = (label.into(), place, count);
        };
        set(cpu, "Корпусный 1", Place::Front, 2);
        set(none, "Корпусный 2", Place::Front, 0);
        set(rear, "Корпусный 3", Place::Gpu, 2);
        set(g1, "Видеокарта 1", Place::Cpu, 0);
        set(g2, "Видеокарта 2", Place::Gpu, 1);
        cfg.front = Some(2);
        let mut cfg = cfg.repaired();
        cfg.settle(&all);
        let look = |id: &str| (cfg.fans[id].place, cfg.fans[id].label.as_str(), cfg.fans[id].count());
        assert_eq!(look(cpu), (Place::Cpu, "Кулер процессора", 1));
        assert_eq!(look(rear), (Place::Rear, "Задний", 1));
        assert_eq!((look(g1), look(g2)), ((Place::Gpu, "Видеокарта 1 и 2", 2), (Place::Gpu, "Видеокарта 3", 1)));
        assert_eq!(cfg.hidden_front(), 2);
        // Второй раз чинить нечего, а выбор человека не отменяем.
        let was = cfg.fans.clone();
        cfg.settle(&all);
        assert_eq!(cfg.fans, was);
        cfg.put(cpu, Place::Top);
        cfg.settle(&all);
        assert_eq!((cfg.fans[cpu].place, cfg.fans[cpu].label.as_str()), (Place::Top, "Верхний"));
        cfg.fans.get_mut(rear).unwrap().label = "Noctua".into();
        cfg.put(rear, Place::Bottom);
        assert_eq!(cfg.fans[rear].label, "Noctua");
    }

    /// На втором чипе ITE первый разъём корпусный.
    #[test]
    fn second_chip_has_no_cpu_header() {
        let mut cfg = Config::default();
        let x = Control { id: "/lpc/it8792e/0/control/0".into(), name: "Fan #1".into(), hw_type: "SuperIO".into(), rpm: Some(900.0), ..Default::default() };
        cfg.meet(&x);
        cfg.settle(&[x]);
        assert!(cfg.fans.values().all(|f| f.place == Place::Rear) && cfg.cpu_fan_suspects().len() == 1);
    }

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
    fn broken_file_falls_back_to_the_previous_copy() {
        let dir = std::env::temp_dir().join(format!("tyaga-cfg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(Config::load_from(&dir), Config::default());
        let mut c = Config { tariff: 7.0, ..Config::default() };
        c.save_to(&dir).unwrap();
        c.tariff = 8.0;
        c.save_to(&dir).unwrap();
        assert_eq!(Config::load_from(&dir).tariff, 8.0);
        // Питание пропало: вместо настроек нули.
        std::fs::write(dir.join("config.json"), [0u8; 300]).unwrap();
        assert_eq!(Config::load_from(&dir).tariff, 7.0);
        assert!(dir.join("config.broken.json").exists());
        // Следующее сохранение не портит хорошую копию битой.
        std::fs::write(dir.join("config.json"), "{").unwrap();
        c.save_to(&dir).unwrap();
        assert_eq!(serde_json::from_slice::<Config>(&std::fs::read(dir.join("config.old.json")).unwrap()).unwrap().tariff, 7.0);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn crazy_numbers_are_tamed() {
        let mut c = Config::default();
        c.presets[0].smart = Smart { target: 900.0, min: -5.0, max: 700.0, response: 9.0, air: 7.0 };
        c.presets[0].fans.insert("a".into(), Mode::Fixed(-40.0));
        let f = Fan { label: "12".into(), place: Place::Rear, min: 400.0, max_rpm: None, can_stop: false, seen: true, avoid: Some((60.0, 20.0)), trim: 0.0, blind: false, count: 1, spots: 0 };
        c.fans = [("a".to_string(), f.clone()), ("b".to_string(), f)].into();
        let c = c.repaired();
        assert_eq!(c.presets[0].smart, Smart { target: 90.0, min: 0.0, max: 100.0, response: 1.0, air: 1.0 });
        assert_eq!(*c.presets[0].mode("a"), Mode::Fixed(0.0));
        assert_eq!((c.fans["a"].min, c.fans["a"].avoid), (100.0, None));
        assert_ne!(c.fans["a"].label, c.fans["b"].label);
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
