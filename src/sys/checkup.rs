//! Осмотр ПК: что настроено не в полную силу или начинает ломаться.
//! Собираем факты у Windows, а выводы делаем здесь. Чего не узнали, о том молчим.
use serde::Deserialize;

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Stick {
    pub slot: String,
    pub bank: String,
    pub part: String,
    pub bytes: u64,
    pub rated: u32,
    pub now: u32,
    /// 26 это DDR4, 34 это DDR5.
    pub kind: u32,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Disk {
    pub name: String,
    pub health: String,
    pub ssd: bool,
    pub wear: u32,
    pub errors: u64,
    pub hours: u32,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Device {
    pub name: String,
    pub code: u32,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Event {
    pub id: u32,
    pub count: u32,
    pub last: String,
}

/// Линии PCIe видеокарты: сейчас, сколько умеет вместе с платой, загрузка.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lanes {
    pub now: u32,
    pub max: u32,
    pub load: f32,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct Facts {
    pub cpu: String,
    pub microcode: u32,
    pub memory: Vec<Stick>,
    pub disks: Vec<Disk>,
    pub devices: Vec<Device>,
    /// Журнал Windows читается: пустой список событий значит, что их не было.
    pub log: bool,
    pub whea: Vec<Event>,
    pub power: Vec<Event>,
    pub blue: Vec<Event>,
    pub video: Vec<Event>,
    pub drive: Vec<Event>,
    #[serde(skip)]
    pub lanes: Option<Lanes>,
}

/// Что программа знает и без опроса.
pub struct Around<'a> {
    pub laptop: bool,
    /// Частота экрана сейчас и доступные.
    pub hz: Option<(u32, Vec<u32>)>,
    /// Диск, свободно, всего.
    pub volumes: Vec<(&'a str, u64, u64)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Ломается или скоро сломается.
    Bad,
    /// Железо работает не в полную силу.
    Better,
    Fine,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Rate(u32, u32),
    Disks,
    Open(&'static str, &'static str),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub level: Level,
    pub title: String,
    pub text: String,
    pub act: Option<Act>,
}

pub fn parse(json: &str) -> Result<Facts, String> {
    let at = json.find('{').ok_or("Windows не ответила на опрос")?;
    serde_json::from_str(&json[at..]).map_err(|e| format!("Ответ Windows не разобрать: {e}"))
}

pub fn parse_lanes(csv: &str) -> Option<Lanes> {
    let v: Vec<f32> = csv.lines().next()?.split(',').map(|s| s.trim().parse().ok()).collect::<Option<_>>()?;
    (v.len() == 3).then(|| Lanes { now: v[0] as u32, max: v[1] as u32, load: v[2] })
}

/// На что планку продавали. Без XMP плата часто знает только базовую скорость, а полная есть в артикуле.
fn rated(s: &Stick) -> u32 {
    let known: &[u32] = match s.kind {
        26 => &[2400, 2666, 2933, 3000, 3200, 3333, 3466, 3600, 3733, 3800, 3866, 4000, 4133, 4266, 4400],
        34 => &[4800, 5200, 5600, 6000, 6200, 6400, 6600, 6800, 7000, 7200, 7600, 7800, 8000, 8200, 8400],
        _ => return s.rated,
    };
    let part = s.part.to_uppercase();
    // Kingston Fury пишет сокращённо: KF560 это DDR5-6000.
    let fury = part.strip_prefix("KF").filter(|r| r.starts_with(if s.kind == 34 { '5' } else { '4' })).and_then(|r| r.get(1..3)).and_then(|d| d.parse::<u32>().ok()).map(|d| d * 100);
    let digits = part.split(|c: char| !c.is_ascii_digit()).filter_map(|run| run.get(..4)).filter_map(|d| d.parse().ok());
    fury.into_iter().chain(digits).filter(|v| known.contains(v)).fold(s.rated, u32::max)
}

/// Скорость сейчас. Одни платы пишут мегатранзакции, другие настоящую частоту, она вдвое меньше.
fn speed(s: &Stick, rated: u32) -> u32 {
    if (s.now * 2).abs_diff(rated) * 30 < rated { s.now * 2 } else { s.now }
}

/// Буква канала: «P0 CHANNEL A», «ChannelA-DIMM0», «DIMM_A2».
fn channel(s: &Stick) -> Option<char> {
    let find = |t: &str| {
        let t = t.to_uppercase();
        ["CHANNEL", "DIMM"].iter().find_map(|w| {
            let c = t.split(w).nth(1)?.trim_start_matches([' ', '_', '-']).chars().next()?;
            ('A'..='H').contains(&c).then_some(c)
        })
    };
    find(&s.bank).or_else(|| find(&s.slot))
}

/// Чипы, у которых старый микрокод завышал напряжение и портил кристалл. Мобильные не задеты.
fn raptor(cpu: &str) -> bool {
    let up = cpu.to_uppercase();
    let Some(m) = up.split([' ', '-']).find(|w| w.len() >= 5 && (w.starts_with("13") || w.starts_with("14")) && w[..5].chars().all(|c| c.is_ascii_digit())) else { return false };
    if !up.contains("INTEL") || !matches!(&m[5..], "" | "F" | "K" | "KF" | "KS") {
        return false;
    }
    up.contains("I9-") || up.contains("I7-") || (up.contains("I5-") && matches!(&m[..5], "13600" | "14600") && m[5..].starts_with('K'))
}

fn times(n: u32) -> String {
    let word = match (n % 10, n % 100) {
        (2..=4, h) if !(12..=14).contains(&h) => "раза",
        _ => "раз",
    };
    format!("{n} {word}")
}

fn total(v: &[Event]) -> Option<(u32, &str)> {
    v.last().map(|e| (v.iter().map(|e| e.count).sum(), e.last.as_str()))
}

pub fn examine(f: &Facts, a: &Around) -> Vec<Finding> {
    let mut out = vec![];
    let mut add = |level, title: String, text: String, act| out.push(Finding { level, title, text, act });
    let log = Act::Open("Журнал Windows", "eventvwr.msc");

    memory(f, a, &mut add);

    if let Some((now, all)) = &a.hz
        && let Some(top) = all.iter().max()
        && *now > 1
    {
        if *now as f32 <= *top as f32 * 0.85 {
            add(Level::Better, format!("Экран работает на {now} Гц, а умеет {top}"), "Движение станет плавнее. На ноутбуке большая частота быстрее сажает батарею".into(), Some(Act::Rate(*now, *top)));
        } else {
            add(Level::Fine, "Экран".into(), format!("{now} Гц"), None);
        }
    }

    if let Some(l) = f.lanes
        && l.max > 0
    {
        // В простое карта сама урезает линии, поэтому половину считаем бедой только под нагрузкой.
        if l.now * 2 <= l.max && l.load >= 20.0 {
            add(Level::Better, format!("Видеокарта подключена по x{} вместо x{}", l.now, l.max), "Проверьте, что она в верхнем слоте и вставлена до щелчка. Иногда линии забирает накопитель M.2, об этом пишут в инструкции к плате".into(), None);
        } else if l.now == l.max {
            add(Level::Fine, "Разъём видеокарты".into(), format!("PCIe x{}", l.now), None);
        }
    }

    for d in &f.disks {
        let (bad, tired) = (!d.health.is_empty() && !matches!(d.health.as_str(), "Healthy" | "Unknown"), d.ssd && (90..=255).contains(&d.wear));
        if bad || d.errors > 0 || tired {
            let why = if bad {
                "Windows считает накопитель неисправным".into()
            } else if d.errors > 0 {
                format!("Не прочиталось с диска: {}", times(d.errors.min(u32::MAX as u64) as u32))
            } else {
                format!("Ресурс записи израсходован на {}%", d.wear)
            };
            add(Level::Bad, format!("Накопитель {} пора менять", d.name), format!("{why}. Скопируйте с него всё важное"), None);
        } else if d.health == "Healthy" {
            let mut s = vec!["исправен".to_string()];
            if d.ssd && d.wear > 0 {
                s.push(format!("износ {}%", d.wear));
            }
            if d.hours > 0 {
                s.push(format!("отработал {} ч", d.hours));
            }
            add(Level::Fine, d.name.clone(), s.join(", "), None);
        }
    }
    if let Some((n, last)) = total(&f.drive).filter(|(n, _)| *n >= 3) {
        add(Level::Bad, "Диск отвечает с ошибками".into(), format!("За 30 дней {}, последний {last}. Сохраните важное и проверьте кабель диска", times(n)), Some(log.clone()));
    }
    for (name, free, size) in &a.volumes {
        if *size > 30 << 30 && *free < 15 << 30 && (*free as f64) < *size as f64 * 0.1 {
            add(Level::Better, format!("На диске {name} почти нет места"), format!("Свободно {} ГБ. Windows и SSD с забитым диском работают медленнее", free >> 30), Some(Act::Disks));
        }
    }

    crashes(f, &log, &mut add);

    // 22 отключил человек, 24 и 45 сейчас просто не подключены.
    let broken: Vec<&Device> = f.devices.iter().filter(|d| !matches!(d.code, 0 | 22 | 24 | 45)).collect();
    if !broken.is_empty() {
        let mut names: Vec<&str> = broken.iter().map(|d| if d.name.is_empty() { "неизвестное устройство" } else { d.name.as_str() }).collect();
        names.dedup();
        let more = names.len().saturating_sub(3);
        let tail = if more > 0 { format!(" и ещё {more}") } else { String::new() };
        add(Level::Better, "Устройства без драйвера или с ошибкой".into(), format!("{}{tail}. Драйвер ищите на сайте платы или ноутбука", names[..names.len().min(3)].join(", ")), Some(Act::Open("Диспетчер устройств", "devmgmt.msc")));
    }

    if raptor(&f.cpu) && f.microcode > 0 {
        if f.microcode < 0x12B {
            add(Level::Bad, "Процессору нужен новый BIOS".into(), format!("Микрокод {:#X} завышает напряжение и со временем портит Core 13 и 14 поколения. Обновите BIOS с сайта платы: нужен 0x12B или новее", f.microcode), None);
        } else {
            add(Level::Fine, "Микрокод процессора".into(), format!("{:#X}, защита от износа есть", f.microcode), None);
        }
    }
    out.sort_by_key(|f| f.level);
    out
}

fn memory(f: &Facts, a: &Around, add: &mut impl FnMut(Level, String, String, Option<Act>)) {
    let m: Vec<&Stick> = f.memory.iter().filter(|s| s.bytes > 0).collect();
    let Some(first) = m.first() else { return };
    let before = m.iter().filter(|s| s.now > 0).map(|s| (speed(s, rated(s)), rated(s))).min();
    let slow = before.filter(|(now, top)| *now as f32 <= *top as f32 * 0.94);
    // У ноутбука скорость памяти не выбрать.
    if let Some((now, top)) = slow.filter(|_| !a.laptop) {
        let name = if first.kind == 34 { "XMP или EXPO" } else { "XMP или DOCP" };
        let four = if m.len() > 2 { ". С четырьмя планками полная скорость держится не всегда" } else { "" };
        add(Level::Better, format!("Память работает на {now} МТ/с, а куплена на {top}"), format!("Включите в BIOS профиль {name}. Если ПК начнёт зависать, выключите обратно{four}"), None);
    }
    let ch: Option<Vec<char>> = m.iter().map(|s| channel(s)).collect();
    let single = m.len() == 1 || ch.as_ref().is_some_and(|c| c.iter().all(|x| *x == c[0]));
    if single {
        let text = match (m.len(), a.laptop) {
            (1, false) => "Вторая такая же планка удвоит скорость обмена с памятью: в играх это прибавляет кадров, сильнее всего в просадках",
            (1, true) => "Если в ноутбуке есть второй слот, такая же планка в нём прибавит кадров в играх",
            _ => "Обе планки стоят в одном канале. Переставьте одну через слот, обычно нужны второй и четвёртый от процессора",
        };
        add(Level::Better, "Память работает в один канал".into(), text.into(), None);
    }
    if !single && (slow.is_none() || a.laptop) {
        let gb: u64 = m.iter().map(|s| s.bytes).sum::<u64>() >> 30;
        let at = before.map_or(String::new(), |b| format!(", {} МТ/с", b.0));
        add(Level::Fine, "Память".into(), format!("{gb} ГБ{at}"), None);
    }
}

fn crashes(f: &Facts, log: &Act, add: &mut impl FnMut(Level, String, String, Option<Act>)) {
    let mut quiet = f.log;
    // 17 это исправленные ошибки шины PCIe, их бывают сотни, и вреда от них обычно нет.
    let whea: Vec<Event> = f.whea.iter().filter(|e| e.id != 17).cloned().collect();
    if let Some((n, last)) = total(&whea) {
        quiet = false;
        add(Level::Bad, "Процессор или память ошибаются".into(), format!("Windows записала аппаратный сбой {} за 30 дней, последний {last}. Уберите разгон и андервольт, потом проверьте память", times(n)), Some(Act::Open("Проверить память", "mdsched.exe")));
    }
    if let Some((n, last)) = total(&f.blue) {
        quiet = false;
        add(Level::Bad, "Были синие экраны".into(), format!("За 30 дней {}, последний {last}", times(n)), Some(log.clone()));
    }
    // Одно внезапное выключение это скорее всего человек или свет.
    let blue = total(&f.blue).map_or(0, |b| b.0);
    if let Some((n, last)) = total(&f.power).filter(|(n, _)| *n >= blue + 2) {
        quiet = false;
        add(Level::Bad, "ПК внезапно выключался".into(), format!("За 30 дней {}, последний {last}. Если кнопку вы не держали и свет не пропадал, проверьте блок питания и нагрев", times(n)), Some(log.clone()));
    }
    if let Some((n, last)) = total(&f.video) {
        quiet = false;
        add(Level::Bad, "Драйвер видеокарты падал".into(), format!("За 30 дней {}, последний {last}. Уберите разгон карты и переустановите драйвер", times(n)), Some(log.clone()));
    }
    if quiet {
        add(Level::Fine, "Сбои".into(), "за 30 дней не было".into(), None);
    }
}

pub const SCRIPT: &str = include_str!("checkup.ps1");

/// Пример для демо и проверок.
#[cfg(any(test, not(windows)))]
pub fn sample() -> Facts {
    let mut f = parse(
        r#"{"cpu":"13th Gen Intel(R) Core(TM) i7-13700K","microcode":303,"log":true,
        "memory":[{"slot":"Controller0-ChannelA-DIMM1","bank":"BANK 0","part":"CMK32GX5M2B6000C36","bytes":17179869184,"rated":4800,"now":4800,"kind":34},
                  {"slot":"Controller1-ChannelB-DIMM1","bank":"BANK 0","part":"CMK32GX5M2B6000C36","bytes":17179869184,"rated":4800,"now":4800,"kind":34}],
        "disks":[{"name":"Samsung SSD 990 PRO 2TB","health":"Healthy","ssd":true,"wear":3,"errors":0,"hours":4120},
                 {"name":"WDC WD10EZEX","health":"Warning","ssd":false,"wear":0,"errors":0,"hours":38211}],
        "devices":[{"name":"PCI-контроллер SMBus","code":28}],
        "whea":[{"id":17,"count":40,"last":"20.12 10:00"}],"power":[{"id":41,"count":1,"last":"12.12 21:40"}],"blue":[],"video":[],"drive":[]}"#,
    )
    .unwrap();
    f.lanes = Some(Lanes { now: 16, max: 16, load: 60.0 });
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    fn around() -> Around<'static> {
        Around { laptop: false, hz: Some((60, vec![60, 144])), volumes: vec![("C:", 9 << 30, 500 << 30)] }
    }
    fn has(v: &[Finding], level: Level, part: &str) -> bool {
        v.iter().any(|f| f.level == level && f.title.contains(part))
    }

    #[test]
    fn sample_shows_what_matters() {
        let v = examine(&sample(), &around());
        for (l, t) in [(Level::Better, "4800 МТ/с, а куплена на 6000"), (Level::Better, "60 Гц, а умеет 144"), (Level::Bad, "WDC"), (Level::Better, "C: почти нет места"), (Level::Better, "без драйвера"), (Level::Fine, "Сбои"), (Level::Fine, "Микрокод")] {
            assert!(has(&v, l, t), "{t}: {v:#?}");
        }
        assert!(v.windows(2).all(|w| w[0].level <= w[1].level));
        // Ничего не узнали: ни жалоб, ни похвал.
        assert!(examine(&Facts::default(), &Around { laptop: false, hz: None, volumes: vec![] }).is_empty());
    }

    #[test]
    fn memory_speed_is_read_from_the_part_number() {
        let s = |part: &str, kind, rated_, now| Stick { part: part.into(), kind, rated: rated_, now, ..Default::default() };
        for (part, kind, want) in [("F5-6000J3038F16GX2-FX5", 34, 6000), ("KF560C36BBEK2-32", 34, 6000), ("KF436C18BBK2/16", 26, 3600), ("F4-3200C16-8GVK", 26, 3200), ("CT16G4DFD8266", 26, 2133), ("M378A1K43CB2-CTD", 26, 2133), ("PSD416G320081", 26, 3200)] {
            assert_eq!(rated(&s(part, kind, 2133, 2133)), want, "{part}");
        }
        // Плата назвала настоящую частоту: 1600 МГц это и есть 3200.
        assert_eq!(speed(&s("", 26, 3200, 1600), 3200), 3200);
        assert_eq!(speed(&s("", 26, 3600, 2133), 3600), 2133);
    }

    #[test]
    fn channels_are_told_apart() {
        let s = |bank: &str, slot: &str| Stick { bank: bank.into(), slot: slot.into(), bytes: 8 << 30, ..Default::default() };
        assert_eq!(channel(&s("P0 CHANNEL A", "DIMM 1")), Some('A'));
        assert_eq!(channel(&s("BANK 1", "ChannelB-DIMM0")), Some('B'));
        assert_eq!(channel(&s("", "DIMM_B2")), Some('B'));
        assert_eq!(channel(&s("BANK 0", "DIMM 0")), None);
        let run = |m: Vec<Stick>| has(&examine(&Facts { memory: m, ..Default::default() }, &around()), Level::Better, "в один канал");
        assert!(run(vec![s("P0 CHANNEL A", "DIMM 0"), s("P0 CHANNEL A", "DIMM 1")]));
        assert!(run(vec![s("", "x")]));
        assert!(!run(vec![s("P0 CHANNEL A", "DIMM 1"), s("P0 CHANNEL B", "DIMM 1")]));
        assert!(!run(vec![s("BANK 0", "DIMM 0"), s("BANK 1", "DIMM 1")]));
    }

    #[test]
    fn only_affected_chips_are_warned() {
        for (cpu, want) in [("13th Gen Intel(R) Core(TM) i7-13700K", true), ("Intel(R) Core(TM) i9-14900KF", true), ("Intel(R) Core(TM) i7-14700", true), ("13th Gen Intel(R) Core(TM) i5-13400F", false), ("13th Gen Intel(R) Core(TM) i5-13600K", true), ("13th Gen Intel(R) Core(TM) i9-13980HX", false), ("12th Gen Intel(R) Core(TM) i7-12700K", false), ("AMD Ryzen 7 7800X3D", false)] {
            assert_eq!(raptor(cpu), want, "{cpu}");
        }
        let old = Facts { cpu: "Intel(R) Core(TM) i9-14900K".into(), microcode: 0x129, ..Default::default() };
        assert!(has(&examine(&old, &around()), Level::Bad, "новый BIOS"));
    }

    #[test]
    fn harmless_events_do_not_scare() {
        let e = |id, count| vec![Event { id, count, last: "01.12 10:00".into() }];
        let f = Facts { log: true, whea: e(17, 300), power: e(41, 1), ..Default::default() };
        assert!(!examine(&f, &around()).iter().any(|f| f.level == Level::Bad));
        let f = Facts { log: true, whea: e(19, 2), power: e(41, 3), ..Default::default() };
        let v = examine(&f, &around());
        assert!(has(&v, Level::Bad, "ошибаются") && has(&v, Level::Bad, "внезапно") && !has(&v, Level::Fine, "Сбои"));
        assert_eq!((times(1), times(3), times(12), times(22)), ("1 раз".into(), "3 раза".into(), "12 раз".into(), "22 раза".into()));
    }

    #[test]
    fn idle_card_is_not_blamed_for_saving_lanes() {
        assert_eq!(parse_lanes("8, 16, 3\n"), Some(Lanes { now: 8, max: 16, load: 3.0 }));
        assert_eq!(parse_lanes("[N/A], 16, 3"), None);
        let v = |load| examine(&Facts { lanes: Some(Lanes { now: 4, max: 16, load }), ..Default::default() }, &around());
        assert!(!has(&v(3.0), Level::Better, "x4") && has(&v(70.0), Level::Better, "x4"));
    }

    /// Настоящий опрос: скрипт работает на этой Windows и отвечает тем, что мы умеем читать.
    #[cfg(windows)]
    #[test]
    fn windows_answers() {
        let f = crate::sys::checkup().unwrap();
        assert!(!f.cpu.is_empty() && f.log, "{f:?}");
    }
}
