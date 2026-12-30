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

/// Вентилятор, который стоит в корпусе. Он там есть, даже если плата его не видит.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Seat {
    pub place: Place,
    /// Разъём платы, который его крутит. Пусто: не знаем или мимо платы.
    pub by: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Fan {
    pub label: String,
    /// Имя дал человек: сами его не меняем.
    #[serde(default)]
    pub own_name: bool,
    /// Самое ответственное из мест, которые крутит этот разъём: по нему выбирается, как им управлять.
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
    /// Сколько вентиляторов на канале карты. У разъёмов платы осталось от старых настроек, теперь они в `Config::seats`.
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
            // Оборотов не видно, и если он заглохнет, никто не заметит. Держим запас.
            _ if self.blind => 30.0,
            // 20% гарантируют изготовители вентиляторов с PWM, а заглохнет другой, увидим и поднимем.
            _ => 20.0,
        })
    }
}

impl Smart {
    /// Видеокарты рассчитаны на 70–75°, а их вентиляторы самые шумные. Цель процессора для них лишний рёв.
    pub fn gpu_target(&self) -> f32 {
        (72.0 + (self.target - 66.0) * 0.5).max(self.target.min(80.0))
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
    /// Всё, что стоит в корпусе, кроме вентиляторов видеокарты. Внутри места порядок сверху вниз и от задней стенки к передней.
    pub seats: Vec<Seat>,
    /// Разъёмы, с которых человек снял все вентиляторы: сами обратно не сажаем.
    pub loose: Vec<String>,
    /// Поиск показал, что кулер процессора питается мимо платы: беречь разъёмы ради него незачем.
    pub cooler_apart: bool,
    /// Сколько передних не видит плата. Осталось от старых настроек, теперь это места без разъёма.
    #[serde(skip_serializing)]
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
            seats: vec![],
            loose: vec![],
            cooler_apart: false,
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

    /// Кулер процессора крутит неизвестно кто, значит, это может быть любой разъём платы.
    pub fn maybe_cpu(&self, id: &str) -> bool {
        let known = self.fans.values().any(|f| matches!(f.place, Place::Cpu | Place::Pump));
        !known && !self.cooler_apart && self.fans.get(id).is_some_and(|f| f.place != Place::Gpu)
    }

    pub fn water(&self) -> bool {
        self.seats.iter().any(|s| s.place == Place::Pump)
    }
    pub fn seats_at(&self, place: Place) -> usize {
        self.seats.iter().filter(|s| s.place == place).count()
    }
    pub fn owns(&self, id: &str) -> bool {
        self.seats.iter().any(|s| s.by.as_deref() == Some(id))
    }

    /// Человек сказал, сколько вентиляторов стоит на этом месте.
    pub fn set_seats(&mut self, place: Place, n: usize) {
        while self.seats_at(place) > n {
            // Сначала убираем тех, кого никто не крутит.
            let at = |s: &Seat| s.place == place;
            let i = self.seats.iter().rposition(|s| at(s) && s.by.is_none()).or(self.seats.iter().rposition(at)).unwrap();
            let was = self.seats.remove(i).by;
            // Иначе разъём тут же вернёт вентилятор, которого в корпусе нет.
            if let Some(id) = was.filter(|id| !self.owns(id) && !self.loose.contains(id)) {
                self.loose.push(id);
            }
        }
        let mut here = self.seats.iter().filter(|s| s.place == place).map(|s| s.by.clone());
        // Все соседи на одном разъёме: новый, скорее всего, там же.
        let by = here.next().flatten().filter(|id| here.all(|x| x.as_ref() == Some(id)));
        while self.seats_at(place) < n {
            self.seats.push(Seat { place, by: by.clone() });
        }
        self.arrange();
    }

    pub fn set_water(&mut self, on: bool) {
        if on != self.water() {
            self.set_seats(Place::Pump, on as usize);
            if self.seats_at(Place::Cpu) == 0 {
                self.set_seats(Place::Cpu, 1);
            }
        }
    }

    /// Разъём, на котором плата видит обороты. Там точно стоит вентилятор.
    pub fn sighted(&self, id: &str) -> bool {
        self.fans.get(id).is_some_and(|f| f.seen && !f.blind)
    }

    /// Поиск нашёл, что кулер процессора крутит разъём `id`.
    pub fn cooler_found(&mut self, id: &str) {
        self.cooler_apart = false;
        if self.seats_at(Place::Cpu) == 0 {
            self.set_seats(Place::Cpu, 1);
        }
        for s in self.seats.iter_mut().filter(|s| s.place == Place::Cpu) {
            s.by = Some(id.into());
        }
        self.loose.retain(|x| x != id);
        if let Some(f) = self.fans.get_mut(id).filter(|f| !f.seen) {
            (f.seen, f.blind) = (true, true);
        }
        self.arrange();
    }

    /// Человек нажал на вентилятор, пока крутился разъём `id`: теперь это его вентилятор. Повторное нажатие отвязывает.
    /// Ложь: этого не может быть, обороты вентилятора уже видны на другом разъёме, а на этом их нет.
    pub fn claim_seat(&mut self, seat: usize, id: &str) -> bool {
        let Some(owner) = self.seats.get(seat).map(|s| s.by.clone()) else { return false };
        if !self.sighted(id) && owner.is_some_and(|o| o != id && self.sighted(&o)) {
            return false;
        }
        let s = &mut self.seats[seat];
        let mine = s.by.as_deref() == Some(id);
        let was = std::mem::replace(&mut s.by, (!mine).then(|| id.to_string()));
        for x in was.iter().map(String::as_str).chain([id]) {
            let owns = self.owns(x);
            self.loose.retain(|l| l != x);
            if !owns {
                self.loose.push(x.into());
            }
            // Оборотов плата не видит, но человек видел, что разъём крутит.
            if let Some(f) = self.fans.get_mut(x)
                && (!f.seen || f.blind)
            {
                (f.seen, f.blind) = (owns, owns);
            }
        }
        self.cooler_apart &= !self.seats.iter().any(|s| s.place == Place::Cpu && s.by.is_some());
        self.arrange();
        true
    }

    pub fn restore_seats(&mut self, seats: Vec<Seat>, loose: Vec<String>) {
        (self.seats, self.loose) = (seats, loose);
        let card: Vec<String> = self.fans.iter().filter(|(_, f)| f.place == Place::Gpu && f.spots != 0).map(|(id, _)| id.clone()).collect();
        self.name_card(&card);
        for (id, f) in &mut self.fans {
            // Разъём без датчика нашли во время сверки, а сверку отменили.
            if f.blind && !self.seats.iter().any(|s| s.by.as_ref() == Some(id)) {
                (f.seen, f.blind) = (false, false);
            }
        }
        self.arrange();
    }

    /// Вентилятор вынули из корпуса.
    pub fn gone(&mut self, id: &str) {
        self.seats.retain(|s| s.by.as_deref() != Some(id));
        if let Some(f) = self.fans.get_mut(id) {
            (f.seen, f.blind) = (false, false);
        }
        self.arrange();
    }

    /// Сажает разъём на место: на свободное, а если таких нет, ставит ещё одно.
    fn adopt(&mut self, id: &str, place: Place, n: usize) {
        for k in 0..n {
            if let Some(s) = self.seats.iter_mut().find(|s| s.place == place && s.by.is_none()) {
                s.by = Some(id.into());
            } else if k == 0 || self.seats_at(place) < 3 {
                self.seats.push(Seat { place, by: Some(id.into()) });
            }
        }
    }

    /// Роли и имена следуют за местами.
    fn arrange(&mut self) {
        let mut ids: Vec<String> = self.fans.iter().filter(|(_, f)| f.place != Place::Gpu).map(|(id, _)| id.clone()).collect();
        ids.sort();
        for id in &ids {
            let mine = |p: &Place| self.seats.iter().any(|s| s.place == *p && s.by.as_ref() == Some(id));
            let place = [Place::Pump, Place::Cpu, Place::Front, Place::Rear, Place::Top, Place::Bottom].into_iter().find(mine);
            let name = self.name_header(id);
            let f = self.fans.get_mut(id).unwrap();
            f.place = place.unwrap_or(if matches!(f.place, Place::Cpu | Place::Pump) { Place::Top } else { f.place });
            if !f.own_name {
                f.label = name;
            }
        }
        for id in &ids {
            // На разъёме CPU_FAN может сидеть и кулер, которого мы не нашли. Такой не останавливаем.
            if self.fans[id].place == Place::Cpu || (self.main_header(id) && self.maybe_cpu(id)) {
                self.fans.get_mut(id).unwrap().can_stop = false;
            }
        }
    }

    /// «Кулер процессора», «Передние», «Кулер и задний», «Передний 2».
    pub fn name_header(&self, id: &str) -> String {
        let mut words = vec![];
        for place in [Place::Pump, Place::Cpu, Place::Front, Place::Rear, Place::Top, Place::Bottom] {
            let here: Vec<&Seat> = self.seats.iter().filter(|s| s.place == place).collect();
            let mine: Vec<String> = (1..).zip(&here).filter(|(_, s)| s.by.as_deref() == Some(id)).map(|(i, _)| i.to_string()).collect();
            if mine.is_empty() {
                continue;
            }
            let word = match (place, mine.len() > 1) {
                (Place::Pump, _) => "Помпа",
                (Place::Cpu, _) if self.water() => "Радиатор",
                (Place::Cpu, _) => "Кулер процессора",
                (Place::Front, false) => "Передний",
                (Place::Front, true) => "Передние",
                (Place::Rear, false) => "Задний",
                (Place::Rear, true) => "Задние",
                (Place::Top, false) => "Верхний",
                (Place::Top, true) => "Верхние",
                (_, false) => "Нижний",
                (_, true) => "Нижние",
            };
            words.push(if mine.len() < here.len() { format!("{word} {}", mine.join(" и ")) } else { word.into() });
        }
        let n = words.len();
        if n == 0 {
            // Номер в адресе идёт с нуля, а на плате и в BIOS с единицы.
            return id.rsplit('/').next().and_then(|x| x.parse::<u32>().ok()).map_or("Разъём".into(), |k| format!("Разъём {}", k + 1));
        }
        for (i, w) in words.iter_mut().enumerate() {
            *w = w.replace("Кулер процессора", if n > 1 { "Кулер" } else { "Кулер процессора" });
            if i > 0 {
                *w = w.to_lowercase();
            }
        }
        let last = words.pop().unwrap();
        if words.is_empty() { last } else { format!("{} и {last}", words.join(", ")) }
    }

    /// Переставляет разъём целиком на другое место.
    #[cfg(test)]
    pub fn put(&mut self, id: &str, place: Place) {
        self.seats.retain(|s| s.by.as_deref() != Some(id));
        self.adopt(id, place, 1);
        self.arrange();
    }

    /// Второе дело разъёма. На одном проводе с кулером бывают корпусные, а на CPU_FAN может сидеть ненайденный кулер.
    pub fn second_role(&self, id: &str) -> Option<Place> {
        let f = self.fans.get(id)?;
        let case = |p: Place| !matches!(p, Place::Cpu | Place::Pump | Place::Gpu);
        match f.place {
            Place::Cpu => self.seats.iter().find(|s| s.by.as_deref() == Some(id) && case(s.place)).map(|s| s.place),
            p if case(p) && self.main_header(id) && self.maybe_cpu(id) => Some(Place::Cpu),
            _ => None,
        }
    }

    /// Держит настройки в порядке: заводит новые разъёмы, сажает их на вероятные места и чинит невозможное.
    /// Канал карты не крутит кулер, а разъём платы не крутит карту.
    pub fn settle(&mut self, controls: &[Control]) {
        // Сначала те, кто крутится: лучшие места достаются им, а не пустым разъёмам.
        let (live, idle): (Vec<_>, Vec<_>) = controls.iter().partition(|c| c.rpm.unwrap_or(0.0) > 50.0);
        live.into_iter().chain(idle).for_each(|c| self.meet(c));
        let card: Vec<String> = controls.iter().filter(|c| c.is_gpu() && self.fans.contains_key(&c.id)).map(|c| c.id.clone()).collect();
        let wrong: Vec<&Control> = controls.iter().filter(|c| self.fans.get(&c.id).is_some_and(|f| c.is_gpu() != (f.place == Place::Gpu))).collect();
        if !wrong.is_empty() {
            // Сколько вентиляторов человек насчитал на карте, помним, а кто где стоял, решаем заново.
            let total: usize = self.fans.values().filter(|f| f.seen && f.place == Place::Gpu).map(Fan::count).sum();
            for c in &wrong {
                let place = if c.is_gpu() { Place::Gpu } else if self.main_header(&c.id) { Place::Cpu } else { self.guess_case() };
                self.seats.retain(|s| s.by.as_ref() != Some(&c.id));
                let f = self.fans.get_mut(&c.id).unwrap();
                f.place = place;
                if !c.is_gpu() {
                    (f.count, f.spots, f.can_stop) = (0, 0, false);
                    // Плата Gigabyte: раз роли перепутаны, первому разъёму верим больше, чем старой записи.
                    if let Some(id) = controls.iter().map(|c| &c.id).find(|id| self.main_header(id))
                        && self.seats.is_empty()
                        && let Some(f) = self.fans.get_mut(id)
                    {
                        (f.place, f.count) = (Place::Cpu, 0);
                    }
                }
            }
            self.share_card(&card, total.max(card.len()));
        }
        // Раньше помнили только, сколько вентиляторов на канале, но не какие.
        if card.iter().any(|id| self.fans[id].count > 0 && self.fans[id].spots == 0) {
            let n = card.iter().map(|id| self.fans[id].count()).sum();
            self.share_card(&card, n);
        }
        if controls.is_empty() {
            return;
        }
        if self.seats.is_empty() {
            self.furnish();
        }
        for c in controls.iter().filter(|c| !c.is_gpu()) {
            let Some(f) = self.fans.get(&c.id).filter(|f| f.seen) else { continue };
            let (place, n) = (f.place, f.count());
            if self.owns(&c.id) {
                continue;
            }
            if !self.loose.contains(&c.id) {
                self.adopt(&c.id, place, n);
            } else if self.sighted(&c.id) && c.rpm.unwrap_or(0.0) > 50.0 {
                self.take_back(&c.id, place);
            }
        }
        self.arrange();
    }

    /// Вентилятор крутится, обороты видны, а место его отдано разъёму, на котором оборотов нет. Так не бывает: возвращаем.
    fn take_back(&mut self, id: &str, place: Place) {
        let wrong = |c: &Self, s: &Seat| s.by.as_ref().is_some_and(|b| c.fans.get(b).is_some_and(|f| f.blind));
        let Some(i) = self.seats.iter().position(|s| s.place == place && wrong(self, s)) else { return };
        let was = self.seats[i].by.replace(id.into());
        self.loose.retain(|x| x != id);
        if let Some(was) = was.filter(|w| !self.owns(w))
            && let Some(f) = self.fans.get_mut(&was)
        {
            (f.seen, f.blind) = (false, false);
        }
    }

    /// Обычный корпус: кулер, задний и два передних. Кто их крутит, выяснится потом.
    fn furnish(&mut self) {
        let seen = |p: Place| self.fans.values().any(|f| f.seen && f.place == p);
        let board = self.fans.values().any(|f| f.seen && f.place != Place::Gpu);
        let front = if seen(Place::Front) { 0 } else { self.front.unwrap_or(2).min(3) as usize };
        let list = [(Place::Pump, seen(Place::Pump) as usize), (Place::Cpu, 1), (Place::Front, front), (Place::Rear, !board as usize)];
        self.seats = list.into_iter().flat_map(|(place, n)| (0..n).map(move |_| Seat { place, by: None })).collect();
    }

    /// Первый разъём основного чипа ITE на всех известных платах подписан CPU_FAN. У второго чипа там корпусные.
    pub fn main_header(&self, id: &str) -> bool {
        let second = ["it8790e", "it8792e", "it87952e"].iter().any(|c| id.contains(c));
        id.starts_with("/lpc/it8") && !second && id.ends_with("/0/control/0")
    }

    /// Вероятное место корпусного. Сначала места, которые ещё никто не крутит, потом задний: он есть почти у всех.
    fn guess_case(&self) -> Place {
        let free = |p| self.seats.iter().any(|s| s.place == p && s.by.is_none());
        let n = |p| self.fans.values().filter(|f| f.place == p && f.seen).count();
        match () {
            _ if free(Place::Rear) => Place::Rear,
            _ if free(Place::Front) => Place::Front,
            _ if n(Place::Rear) == 0 => Place::Rear,
            _ if n(Place::Front) < 3 && self.front.unwrap_or(0) == 0 => Place::Front,
            _ => Place::Top,
        }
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

    /// Вентиляторов `n`, а каналов бывает меньше: раздаём поровну.
    fn share_fans(&mut self, ids: &[String], n: usize) {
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
            let Some(f) = self.fans.get_mut(id).filter(|f| !f.own_name) else { continue };
            let n: Vec<String> = f.spots().map(|i| (i + 1).to_string()).collect();
            f.label = if ids.len() < 2 { "Видеокарта".into() } else { format!("Видеокарта {}", n.join(" и ")) };
        }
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
        let old = self.seats.is_empty();
        for f in self.fans.values_mut() {
            f.spots &= 0b111;
            if old {
                f.own_name = !ours(&f.label);
            }
        }
        let known = |id: &String| self.fans.get(id).is_some_and(|f| f.place != Place::Gpu);
        for s in &mut self.seats {
            s.by = s.by.take().filter(known);
        }
        // Человек уже всё расставил в прошлых версиях: второй раз не спрашиваем.
        if self.skipped.iter().any(|x| x == "places") && !self.skipped.iter().any(|x| x == "seats") {
            self.skipped.push("seats".into());
        }
        self.seats.retain(|s| s.place != Place::Gpu);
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
            let blank = !f.seen && f.max_rpm.is_none() && !matches!(f.place, Place::Cpu | Place::Pump | Place::Gpu);
            let place = if blank { self.guess_case() } else { f.place };
            let f = self.fans.get_mut(&c.id).unwrap();
            (f.place, f.seen, f.blind) = (place, true, false);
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
        let num: String = c.name.chars().filter(char::is_ascii_digit).collect();
        let label = if place == Place::Gpu && !num.is_empty() { format!("Видеокарта {num}") } else { place.title().into() };
        self.fans.insert(
            c.id.clone(),
            Fan {
                label,
                own_name: false,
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

/// В старых настройках не записано, кто придумал имя. Имена «Тяги»: известное слово и, может быть, номера.
fn ours(label: &str) -> bool {
    let known = Place::BOARD.iter().chain([&Place::Gpu]).map(|p| p.title()).chain(["Корпусный"]);
    known.filter_map(|t| label.strip_prefix(t)).any(|rest| rest.chars().all(|c| c.is_ascii_digit() || c == ' ' || c == 'и'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctl(id: &str, name: &str, rpm: f32) -> Control {
        let ty = if id.starts_with("/gpu") { "GpuNvidia" } else { "SuperIO" };
        Control { id: id.into(), name: name.into(), hw_type: ty.into(), value: Some(30.0), rpm: Some(rpm), ..Default::default() }
    }
    fn look(c: &Config) -> Vec<(Place, &str)> {
        c.seats.iter().map(|s| (s.place, s.by.as_deref().unwrap_or("-"))).collect()
    }

    /// Плата Gigabyte без подписей, видны обороты двух разъёмов из трёх.
    const CPU: &str = "/lpc/it8689e/0/control/0";
    const NONE: &str = "/lpc/it8689e/0/control/1";
    const REAR: &str = "/lpc/it8689e/0/control/2";
    const G1: &str = "/gpu-nvidia/0/control/1";
    const G2: &str = "/gpu-nvidia/0/control/2";
    fn board() -> [Control; 5] {
        [ctl(CPU, "Fan #1", 1200.0), ctl(NONE, "Fan #2", 0.0), ctl(REAR, "Fan #3", 800.0), ctl(G1, "GPU Fan 1", 0.0), ctl(G2, "GPU Fan 2", 0.0)]
    }

    #[test]
    fn card_with_three_fans_is_noticed() {
        let card = |a, b| {
            let mut c = Config::default();
            let v = [ctl("/gpu/1", "GPU Fan 1", a), ctl("/gpu/2", "GPU Fan 2", b)];
            v.iter().for_each(|x| c.meet(x));
            c.guess_card(&v)
        };
        // Настоящие показания карты с тремя вентиляторами, потом пара одинаковых и стоящая карта.
        assert!(card(814.0, 1279.0) && !card(1190.0, 1215.0) && !card(0.0, 0.0));
    }

    #[test]
    fn card_fans_are_split_between_channels() {
        let mut c = Config::default();
        c.settle(&board());
        let ids = [G1.to_string(), G2.to_string()];
        c.share_card(&ids, 3);
        let look = |c: &Config| ids.each_ref().map(|i| (c.fans[i].spots, c.fans[i].label.clone()));
        let want = |a, x: &str, b, y: &str| [(a, x.to_string()), (b, y.to_string())];
        assert_eq!(look(&c), want(0b011, "Видеокарта 1 и 2", 0b100, "Видеокарта 3"));
        c.claim(&ids, G2, 0);
        assert_eq!(look(&c), want(0b010, "Видеокарта 2", 0b101, "Видеокарта 1 и 3"));
        // Единственный вентилятор канала так просто не снять, а забрать можно: тогда каналы меняются.
        c.claim(&ids, G1, 1);
        assert_eq!(c.fans[G1].spots, 0b010);
        c.claim(&ids, G2, 1);
        assert_eq!(look(&c), want(0b101, "Видеокарта 1 и 3", 0b010, "Видеокарта 2"));
        c.claim(&ids, G1, 0);
        assert_eq!((c.fans[G1].spots, c.fans[G2].spots), (0b100, 0b011));
    }

    #[test]
    fn new_board_gets_a_usual_case() {
        let mut c = Config::default();
        c.settle(&[]);
        assert!(c.seats.is_empty());
        c.settle(&board());
        assert_eq!(look(&c), [(Place::Cpu, CPU), (Place::Front, "-"), (Place::Front, "-"), (Place::Rear, REAR)]);
        assert_eq!([CPU, REAR, NONE].map(|i| c.fans[i].label.as_str()), ["Кулер процессора", "Задний", "Разъём 2"]);
        let was = c.clone();
        c.settle(&board());
        assert_eq!(c, was, "второй раз чинить нечего");
        // Разъём ожил: садится на свободное место.
        let mut b = board();
        b[1].rpm = Some(700.0);
        c.settle(&b);
        assert_eq!((c.fans[NONE].place, c.fans[NONE].label.as_str(), c.seats.len()), (Place::Front, "Передний 1", 4));
        // На втором чипе ITE первый разъём корпусный.
        let mut c = Config::default();
        c.settle(&[ctl("/lpc/it8792e/0/control/0", "Fan #1", 900.0)]);
        assert!(c.fans.values().all(|f| f.place == Place::Rear) && c.maybe_cpu("/lpc/it8792e/0/control/0"));
    }

    /// Вентилятор из корпуса не пропадает, что бы человек ни отметил.
    #[test]
    fn fans_never_vanish_from_the_case() {
        let mut c = Config::default();
        c.settle(&board());
        c.claim_seat(0, CPU);
        c.claim_seat(3, REAR);
        assert!(c.seats.iter().all(|s| s.by.is_none()));
        // Первый разъём крутит передние, третий задний, а кулер не откликнулся.
        c.claim_seat(1, CPU);
        c.claim_seat(2, CPU);
        c.claim_seat(3, REAR);
        c.settle(&board());
        assert_eq!(look(&c), [(Place::Cpu, "-"), (Place::Front, CPU), (Place::Front, CPU), (Place::Rear, REAR)]);
        assert_eq!((c.fans[CPU].place, c.fans[CPU].label.as_str()), (Place::Front, "Передние"));
        assert!(c.maybe_cpu(CPU) && c.maybe_cpu(REAR) && !c.maybe_cpu(G1));
        // Кулер на том же проводе: управляем как кулером.
        c.claim_seat(0, CPU);
        assert_eq!((c.fans[CPU].place, c.fans[CPU].label.as_str()), (Place::Cpu, "Кулер и передние"));
        assert!(!c.maybe_cpu(REAR));
        // Отвязанный разъём сам обратно не садится, и чужое место он не занимает.
        c.claim_seat(3, REAR);
        c.settle(&board());
        assert_eq!((c.seats.len(), c.seats[3].by.as_ref(), c.fans[REAR].label.as_str()), (4, None, "Разъём 3"));
        // Разъём без датчика крутит, человек видел.
        c.claim_seat(3, NONE);
        assert!(c.fans[NONE].seen && c.fans[NONE].blind);
        let was = (c.seats.clone(), c.loose.clone());
        c.claim_seat(3, NONE);
        assert!(!c.fans[NONE].seen);
        c.claim_seat(1, NONE);
        c.restore_seats(was.0, was.1);
        assert_eq!((c.fans[CPU].label.as_str(), c.fans[NONE].label.as_str()), ("Кулер и передние", "Задний"));
    }

    /// Случай с живого ПК: в сверке задний отдали пустому разъёму, и обороты пропали.
    #[test]
    fn empty_header_cannot_steal_a_visible_fan() {
        let mut c = Config::default();
        c.settle(&board());
        assert!(!c.claim_seat(3, NONE) && c.seats[3].by.as_deref() == Some(REAR));
        // Настройки, испорченные прошлой версией, чинятся сами.
        c.seats[3].by = Some(NONE.into());
        c.loose = vec![REAR.into()];
        (c.fans.get_mut(NONE).unwrap().seen, c.fans.get_mut(NONE).unwrap().blind) = (true, true);
        c.settle(&board());
        assert_eq!((c.seats[3].by.as_deref(), c.fans[REAR].label.as_str()), (Some(REAR), "Задний"));
        assert!(!c.fans[NONE].seen && !c.fans[REAR].blind);
        let was = c.clone();
        c.settle(&board());
        assert_eq!(c, was);
    }

    #[test]
    fn cooler_search_result_is_kept() {
        let mut c = Config::default();
        c.settle(&board());
        c.claim_seat(0, CPU);
        assert!(c.maybe_cpu(REAR));
        c.cooler_apart = true;
        c.settle(&board());
        assert!(!c.maybe_cpu(REAR));
        c.cooler_found(REAR);
        c.settle(&board());
        assert_eq!((c.fans[REAR].label.as_str(), c.seats[0].by.as_deref(), c.cooler_apart), ("Кулер и задний", Some(REAR), false));
        c.cooler_found(NONE);
        assert!(c.fans[NONE].blind && c.fans[REAR].label == "Задний");
        let c: Config = serde_json::from_str(r#"{"skipped":["places"]}"#).unwrap();
        assert!(c.repaired().skipped.contains(&"seats".to_string()));
    }

    #[test]
    fn case_follows_the_count() {
        let mut c = Config::default();
        c.settle(&board());
        c.claim_seat(1, NONE);
        c.set_seats(Place::Front, 1);
        // Убираем того, кого никто не крутит.
        assert_eq!(c.seats.iter().find(|s| s.place == Place::Front).unwrap().by.as_deref(), Some(NONE));
        c.set_seats(Place::Front, 3);
        assert_eq!((c.seats_at(Place::Front), c.fans[NONE].label.as_str()), (3, "Передние"));
        c.set_seats(Place::Rear, 0);
        c.settle(&board());
        assert!(!c.owns(REAR) && c.seats_at(Place::Rear) == 0, "убранный сам не возвращается");
        c.set_water(true);
        assert_eq!((c.water(), c.fans[CPU].label.as_str()), (true, "Радиатор"));
        c.set_water(false);
        assert!(!c.water());
        c.gone(NONE);
        assert_eq!((c.seats_at(Place::Front), c.fans[NONE].seen), (0, false));
        c.fans.get_mut(CPU).unwrap().own_name = true;
        c.fans.get_mut(CPU).unwrap().label = "Noctua".into();
        c.settle(&board());
        assert_eq!(c.fans[CPU].label, "Noctua");
    }

    /// Настройки прошлых версий: канал карты записан кулером, а задний вентилятор видеокартой.
    #[test]
    fn old_settings_are_put_right() {
        let old = |list: [(&str, &str, Place, u8); 5], front| {
            let mut c = Config::default();
            board().iter().for_each(|x| c.meet(x));
            for (id, label, place, count) in list {
                let f = c.fans.get_mut(id).unwrap();
                (f.label, f.place, f.count) = (label.into(), place, count);
            }
            c.front = front;
            let mut c = c.repaired();
            c.settle(&board());
            c
        };
        use Place::*;
        let c = old([(CPU, "Корпусный 1", Front, 2), (NONE, "Корпусный 2", Front, 0), (REAR, "Корпусный 3", Gpu, 2), (G1, "Видеокарта 1", Cpu, 0), (G2, "Видеокарта 2", Gpu, 1)], Some(2));
        assert_eq!([CPU, REAR, G1, G2].map(|i| c.fans[i].label.as_str()), ["Кулер процессора", "Задний", "Видеокарта 1 и 2", "Видеокарта 3"]);
        assert_eq!((c.seats_at(Cpu), c.seats_at(Front), c.seats_at(Rear)), (1, 2, 1));
        // Человек указал передние сам, и кулер со схемы пропал. Возвращаем его как вентилятор без разъёма.
        let c = old([(CPU, "Передний", Front, 2), (NONE, "Верхний", Top, 0), (REAR, "Мой задний", Rear, 1), (G1, "Видеокарта 1 и 2", Gpu, 2), (G2, "Видеокарта 3", Gpu, 1)], Some(2));
        assert_eq!(look(&c), [(Cpu, "-"), (Front, CPU), (Front, CPU), (Rear, REAR)]);
        assert_eq!([CPU, REAR].map(|i| c.fans[i].label.as_str()), ["Передние", "Мой задний"]);
        assert!(!c.fans[CPU].can_stop);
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
        let f = Fan { label: "12".into(), own_name: false, place: Place::Rear, min: 400.0, max_rpm: None, can_stop: false, seen: true, avoid: Some((60.0, 20.0)), trim: 0.0, blind: false, count: 1, spots: 0 };
        c.fans = [("a".to_string(), f.clone()), ("b".to_string(), f)].into();
        let c = c.repaired();
        assert_eq!(c.presets[0].smart, Smart { target: 90.0, min: 0.0, max: 100.0, response: 1.0, air: 1.0 });
        assert_eq!(*c.presets[0].mode("a"), Mode::Fixed(0.0));
        assert_eq!((c.fans["a"].min, c.fans["a"].avoid), (100.0, None));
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
