use super::*;
use std::sync::{Arc, Mutex};
use crate::sys::energy::{self, Eco, EcoMode, Gpu, Timer};
use crate::usage::{Day, day_month};
use crate::wall::{self, Point, Progress};

#[derive(Default)]
pub struct State {
    gpus: Job<Vec<Gpu>>,
    timers: Job<[Option<u32>; 3]>,
    /// Когда читали таймеры. План питания меняют и без нас, поэтому перечитываем.
    read: Option<Instant>,
    new_app: String,
    /// Сглаженные ватты и загрузка: процессор, видеокарта.
    avg: Option<([f32; 2], [f32; 2])>,
    seen: u64,
    /// С какого показания начат замер по ваттметру.
    meter: Option<u64>,
    meter_text: String,
    /// Подсказка, кто ест больше всех. Меняем не чаще раза в 10 секунд, чтобы её успели прочитать.
    tip: Option<(String, Instant)>,
    /// Замер ватт видеокарты на разных частотах экрана: частота до замера и что намерили.
    hz: Option<(u32, Arc<Mutex<Vec<(u32, f32)>>>)>,
}

impl State {
    pub fn reload(&mut self) {
        self.read = None;
    }
}

const DAYS: i64 = 14;

/// Запятая вместо точки и неразрывный пробел перед единицей.
fn kwh(wh: f64) -> String {
    let k = wh / 1000.0;
    format!("{}\u{a0}кВт·ч", if k < 10.0 { format!("{k:.2}") } else { format!("{k:.1}") }.replace('.', ","))
}
fn rub(wh: f64, tariff: f32) -> String {
    let r = wh / 1000.0 * tariff as f64;
    format!("{}\u{a0}руб.", if r < 100.0 { format!("{r:.1}") } else { format!("{r:.0}") }.replace('.', ","))
}
fn date(day: i64) -> String {
    const M: [&str; 12] = ["янв", "фев", "мар", "апр", "мая", "июн", "июл", "авг", "сен", "окт", "ноя", "дек"];
    let (d, m) = day_month(day);
    format!("{d} {}", M[m as usize - 1])
}
fn after(s: u32) -> String {
    match s {
        0 => "Никогда".into(),
        s if s < 60 => format!("Через {s} сек"),
        s if s >= 3600 && s % 3600 == 0 => format!("Через {} ч", s / 3600),
        s if s > 3600 => format!("Через {} ч {} мин", s / 3600, s / 60 % 60),
        s => format!("Через {} мин", s / 60),
    }
}

/// Круглая верхняя граница шкалы, чтобы посередине тоже было круглое число.
fn nice(max: f64) -> f64 {
    let p = 10f64.powf(max.max(1e-3).log10().floor());
    [1.0, 2.0, 4.0, 6.0, 8.0, 10.0].into_iter().map(|k| k * p).find(|v| *v >= max * 0.999).unwrap_or(10.0 * p)
}

/// Столбики расхода по дням. Подписаны только сегодняшний и самый большой, остальное под курсором.
fn bars(ui: &mut Ui, days: &[(i64, Option<Day>)], tariff: f32) {
    let p = pal(ui);
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 212.0), Sense::hover());
    let plot = Rect::from_min_max(rect.min + vec2(40.0, 24.0), rect.max - vec2(0.0, 24.0));
    let g = ui.painter().clone();
    let wh = |d: &Option<Day>| d.map_or(0.0, |d| d.total());
    let top = days.iter().map(|d| wh(&d.1)).fold(0.0, f64::max);
    let peak = days.iter().rposition(|d| top > 0.0 && wh(&d.1) == top);
    let scale = nice(top / 1000.0) * 1000.0;
    let y = |v: f64| plot.bottom() - (v / scale) as f32 * plot.height();
    let w = plot.width() / days.len() as f32;
    let last = days.len() - 1;
    let mut lines = vec![];
    for k in [0.5, 1.0] {
        lines.push((y(scale * k), format!("{}", (scale * k / 10.0).round() / 100.0).replace('.', ",")));
    }
    for (yy, _) in &lines {
        g.hline(plot.x_range(), *yy, Stroke::new(1.0, p.line.gamma_multiply(0.6)));
    }
    lines.push((plot.bottom(), "0".into()));
    for (yy, s) in lines {
        g.text(pos2(plot.left() - 10.0, yy), Align2::RIGHT_CENTER, s, text(13.0), p.muted);
    }
    for (i, (day, d)) in days.iter().enumerate() {
        let slot = Rect::from_min_max(pos2(plot.left() + w * i as f32, plot.top() - 20.0), pos2(plot.left() + w * (i + 1) as f32, rect.bottom()));
        let r = ui.interact(slot, ui.scope_id().with(("day", *day)), Sense::hover());
        let x = slot.center().x;
        let over = ui.ctx().animate_bool(r.id, r.hovered());
        if over > 0.0 {
            g.rect_filled(slot.shrink2(vec2(1.0, 0.0)), 4.0, p.raised.gamma_multiply(over));
        }
        let name = if i == last { "сегодня".to_string() } else { date(*day) };
        let (font, color) = if i == last { (bold(13.0), p.ink) } else { (text(13.0), p.muted) };
        g.text(pos2(x, plot.bottom() + 6.0), Align2::CENTER_TOP, &name, font, color);
        if let Some(d) = d {
            // Даже крошечный расход виден, чтобы не путать его с днём без данных.
            let t = y(d.total()).min(plot.bottom() - 2.0);
            let half = ((w - 10.0) / 2.0).clamp(2.0, 17.0);
            let bar = Rect::from_min_max(pos2(x - half, t), pos2(x + half, plot.bottom()));
            let round = 4.0f32.min(bar.height()) as u8;
            let round = CornerRadius { nw: round, ne: round, sw: 0, se: 0 };
            // Сверху бледнее: оценка для остального ПК, снизу измеренные чипы.
            let chips = if i == last { p.signal } else { p.ink };
            g.rect_filled(bar, round, if d.rest_wh > 0.0 { p.muted.gamma_multiply(0.55) } else { chips });
            if d.rest_wh > 0.0 {
                g.rect_filled(Rect::from_min_max(pos2(bar.left(), y(d.wh)), bar.max), 0.0, chips);
            }
            if i == last || Some(i) == peak {
                g.text(pos2(x, t - 4.0), Align2::CENTER_BOTTOM, format!("{:.2}", d.total() / 1000.0).replace('.', ","), bold(14.0), p.ink);
            }
        }
        r.on_hover_ui_at_pointer(|ui| {
            ui.label(RichText::new(&name).font(bold(15.0)));
            match d {
                Some(d) => {
                    let avg = if d.secs > 0.0 { d.wh * 3600.0 / d.secs } else { 0.0 };
                    if d.rest_secs > 0.0 {
                        ui.label(format!("От розетки около {}, {}", kwh(d.total()), rub(d.total(), tariff)));
                        hint(ui, format!("Из них процессор и видеокарта {}", kwh(d.wh)));
                        if !d.whole() {
                            hint(ui, format!("Остальной ПК учтён только за {}", duration(d.rest_secs as u64)));
                        }
                    } else {
                        ui.label(format!("{}, {}", kwh(d.wh), rub(d.wh, tariff)));
                        hint(ui, "Только процессор и видеокарта");
                    }
                    hint(ui, format!("За {}, чипы в среднем {avg:.0} Вт", duration(d.secs as u64)));
                }
                None => drop(hint(ui, "Нет данных: «Тяга» не работала")),
            }
        });
    }
    g.hline(plot.x_range(), plot.bottom(), Stroke::new(1.0, p.muted));
}

fn describe(m: EcoMode, nvidia: bool, auto: bool) -> String {
    let gpu = |s: &'static str| if nvidia { s } else { "" };
    match (m, auto) {
        (EcoMode::Off, _) => "«Тяга» не вмешивается: работают ваши настройки Windows и обычная мощность видеокарты. Для начала попробуйте «Лёгкую».".into(),
        (EcoMode::Light, true) => "Пока нагрузки нет, процессор работает без турбочастот, а шина PCI Express засыпает. \
             В браузере, документах и видео разницы почти не видно. Игры идут как обычно."
            .into(),
        (EcoMode::Strong, true) => "Пока нагрузки нет, процессор не поднимается выше 70% обычной частоты. Меньше тепла и шума, \
             но программы и страницы открываются медленнее. Игры идут как обычно."
            .into(),
        (EcoMode::Light, false) => format!(
            "Процессор всегда работает без турбочастот{}, шина PCI Express засыпает в простое. \
             Игры и тяжёлые программы идут медленнее, сильнее всего те, что упираются в процессор.",
            gpu(", видеокарте достаётся 85% её обычной мощности")
        ),
        (EcoMode::Strong, false) => format!(
            "Процессор никогда не поднимается выше 70% обычной частоты{}. Хорошо для фильмов, текста и ночных загрузок. \
             Игры, монтаж и сборка программ заметно замедлятся.",
            gpu(", видеокарта ограничена 70% мощности")
        ),
        (EcoMode::Custom, _) => "Всё настраиваете сами. Чем ниже пределы, тем меньше расход, тепло и скорость.".into(),
    }
}

/// Кто сейчас ест больше всех и что с этим сделать. Только по показаниям датчиков.
fn advice(watts: [f32; 2], load: [f32; 2], top: Option<(&str, f32)>, screen_never: bool) -> String {
    let ([cpu_w, gpu_w], [cpu, gpu]) = (watts, load);
    if gpu < 12.0 && gpu_w >= 35.0 {
        return format!(
            "Видеокарта почти без дела, но берёт {gpu_w:.0} Вт. Так бывает при высокой частоте экрана или двух мониторах: \
             попробуйте частоту пониже на странице «Windows»."
        );
    }
    if cpu < 12.0 && gpu < 12.0 {
        return if screen_never {
            "Нагрузки почти нет. Экран сейчас сам не гаснет: включите это ниже, монитор часто берёт больше процессора.".into()
        } else {
            "Нагрузки почти нет, чипы берут немного.".into()
        };
    }
    if gpu_w > cpu_w {
        return "Больше всего сейчас берёт видеокарта: её занимает игра, видео или другая графика.".into();
    }
    match top.filter(|t| t.1 >= 5.0) {
        Some((name, pct)) => format!("Больше всего сейчас берёт процессор. Сильнее всех его занимает {name}: {pct:.0}%."),
        None => "Больше всего сейчас берёт процессор: его понемногу занимают разные программы.".into(),
    }
}

/// Какие частоты сравнить: нынешнюю, около 120, около 60 и самую высокую. Больше четырёх ждать долго.
fn hz_list(now: u32, all: &[u32]) -> Vec<u32> {
    let near = |x: u32| all.iter().copied().filter(|h| h.abs_diff(x) <= 5).min_by_key(|h| h.abs_diff(x));
    let mut v: Vec<u32> = [Some(now), all.iter().copied().max(), near(120), near(60)].into_iter().flatten().collect();
    v.sort();
    v.dedup();
    v
}

/// Самая высокая частота, которая заметно экономнее нынешней: терять плавность зря незачем.
fn hz_advice(now: u32, v: &[(u32, f32)]) -> Option<(u32, f32)> {
    let mine = v.iter().find(|x| x.0 == now)?.1;
    let least = v.iter().map(|x| x.1).fold(f32::MAX, f32::min);
    let best = v.iter().filter(|x| x.1 <= least + 3.0).max_by_key(|x| x.0)?;
    (mine - best.1 >= 5.0 && best.0 != now).then(|| (best.0, mine - best.1))
}

/// Сравнение спокойных минут. Цифры только измеренные.
fn compared(off: f64, on: f64) -> String {
    let saved = off - on;
    let tail = if saved >= 1.0 { format!("Меньше на {saved:.0}\u{a0}Вт.") } else { "Разницы почти нет.".into() };
    format!("Замеры без нагрузки на этом ПК: с экономией в среднем {on:.0}\u{a0}Вт, без неё {off:.0}\u{a0}Вт. {tail}")
}

impl App {
    pub(super) fn energy(&mut self, ui: &mut Ui) {
        pages::load(&mut self.energy.gpus, ui.ctx(), energy::gpus);
        let st = &mut self.energy;
        if st.read.is_none_or(|t| t.elapsed() > Duration::from_secs(5)) && !st.timers.busy() {
            st.read = Some(Instant::now());
            st.timers.start(ui.ctx(), energy::timers);
        }
        st.timers.poll();
        heading(ui, "Энергия");
        ui.add_space(6.0);
        self.energy_watch();
        self.energy_now(ui);
        self.energy_outlet(ui);
        self.energy_mode(ui);
        self.energy_history(ui);
        self.energy_hz(ui);
        self.rate_question(ui.ctx());
        self.energy_timers(ui);
        self.energy_apps(ui);
    }

    /// На высокой частоте экрана карта иногда не засыпает. Угадать нельзя, поэтому меряем.
    fn energy_hz(&mut self, ui: &mut Ui) {
        let busy = self.act.busy();
        let got = self.energy.hz.as_ref().map(|(was, v)| (*was, v.lock().unwrap().clone()));
        section(ui, "Частота экрана и видеокарта");
        let note = match &got {
            Some((_, v)) if busy => format!("Меряю, готово частот: {}. Не трогайте ПК, экран будет мигать", v.len()),
            _ => "Иногда из-за высокой частоты карта и без дела берёт лишние десятки ватт. Закройте игры и видео: «Тяга» переберёт частоты, измерит и вернёт вашу. Около минуты".into(),
        };
        setting(ui, "Измерить у себя", &note, |ui| {
            if ui.add_enabled(!busy, Button::new("Измерить")).clicked() {
                self.start_hz(ui.ctx());
            }
        });
        let Some((was, v)) = got.filter(|g| !busy && g.1.len() > 1) else { return };
        let p = pal(ui);
        for (hz, w) in &v {
            let mine = if *hz == was { ", сейчас" } else { "" };
            ui.label(RichText::new(format!("{hz} Гц{mine}: {w:.0} Вт")).font(if *hz == was { bold(16.0) } else { text(16.0) }).color(p.ink));
        }
        match hz_advice(was, &v) {
            Some((hz, less)) => {
                hint(ui, format!("На {hz} Гц карта без дела берёт на {less:.0} Вт меньше."));
                if ui.button(format!("Поставить {hz} Гц")).clicked() {
                    self.energy.hz = None;
                    self.try_rate(ui.ctx(), was, hz);
                }
            }
            None => drop(hint(ui, "Разницы почти нет, частоту менять незачем.")),
        }
    }

    fn start_hz(&mut self, ctx: &Context) {
        let (was, all) = sys::refresh_rates();
        let list = hz_list(was, &all);
        if list.len() < 2 {
            return self.say("У экрана только одна частота, сравнивать не с чем", false);
        }
        let out = Arc::new(Mutex::new(vec![]));
        self.energy.hz = Some((was, out.clone()));
        let (engine, demo, ctx2) = (self.engine.clone(), self.demo, ctx.clone());
        self.act(ctx, "Замер частот готов", move || {
            /// Что бы ни случилось, частота возвращается.
            struct Back(u32);
            impl Drop for Back {
                fn drop(&mut self) {
                    let _ = sys::set_refresh_rate(self.0, false);
                }
            }
            let _back = Back(was);
            for hz in list {
                sys::set_refresh_rate(hz, false)?;
                // Карте нужно время, чтобы уснуть на новой частоте.
                std::thread::sleep(Duration::from_secs(if demo { 1 } else { 12 }));
                let (mut sum, mut load, n) = (0.0, 0.0, 6);
                for _ in 0..n {
                    std::thread::sleep(Duration::from_millis(if demo { 50 } else { 1000 }));
                    let i = engine.lock().live.inputs;
                    sum += if demo { 14.0 + (hz as f32 - 60.0) * 0.2 } else { i.gpu_w.ok_or("Датчик не показывает мощность видеокарты")? } / n as f32;
                    load += i.gpu_load / n as f32;
                }
                if load > 25.0 && !demo {
                    return Err("Видеокарта занята, замер неверен. Закройте игры и видео и повторите".into());
                }
                out.lock().unwrap().push((hz, sum));
                ctx2.request_repaint();
            }
            Ok(())
        });
    }

    /// Сглаживает показания и раз в 10 секунд обновляет подсказку.
    fn energy_watch(&mut self) {
        let (st, live) = (&mut self.energy, &self.live);
        if st.seen == live.seq {
            return;
        }
        st.seen = live.seq;
        let i = &live.inputs;
        let (Some(cpu_w), Some(gpu_w)) = (i.cpu_w, i.gpu_w) else {
            (st.avg, st.tip) = (None, None);
            return;
        };
        let now = ([cpu_w, gpu_w], [i.cpu_load, i.gpu_load]);
        let mix = |a: [f32; 2], b: [f32; 2]| [a[0] + (b[0] - a[0]) * 0.1, a[1] + (b[1] - a[1]) * 0.1];
        let avg = st.avg.map_or(now, |a| (mix(a.0, now.0), mix(a.1, now.1)));
        st.avg = Some(avg);
        if st.tip.as_ref().is_some_and(|t| t.1.elapsed() < Duration::from_secs(10)) {
            return;
        }
        let mut by_name: std::collections::HashMap<&str, f32> = Default::default();
        for p in live.procs.iter().filter(|p| p.pid != 0) {
            *by_name.entry(&p.name).or_default() += p.cpu;
        }
        let top = by_name.into_iter().max_by(|a, b| a.1.total_cmp(&b.1));
        let never = st.timers.value.is_some_and(|t| t[0] == Some(0));
        st.tip = Some((advice(avg.0, avg.1, top, never), Instant::now()));
    }

    fn energy_now(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let now = self.live.usage.days.get(&self.live.today).copied().unwrap_or_default();
        let i = &self.live.inputs;
        let what = match (i.cpu_w, i.gpu_w) {
            (Some(_), None) => "только процессор, сейчас",
            (None, Some(_)) => "только видеокарта, сейчас",
            _ => "процессор и видеокарта сейчас",
        };
        let watts = self.live.history.back().and_then(|s| s.watts).filter(|_| self.live.link == crate::hw::Link::Ok);
        let wall = self.live.wall.filter(|_| watts.is_some());
        let what = if wall.is_some() { "от розетки около, оценка" } else { what };
        let day = match (now.rest_secs > 0.0, now.whole()) {
            (false, _) => "сегодня",
            (_, true) => "сегодня, оценка",
            // Замер сделали посреди дня: раньше считались только чипы.
            _ => "сегодня, оценка неполная",
        };

        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 74.0), Sense::hover());
        let g = ui.painter().clone();
        let mut x = rect.left();
        let fig = [
            (wall.or(watts).map_or("–".into(), |w| format!("{w:.0}")), "Вт", what, 62.0),
            (format!("{:.2}", now.total() / 1000.0).replace('.', ","), "кВт·ч", day, 40.0),
            (rub(now.total(), self.cfg.tariff).trim_end_matches("\u{a0}руб.").into(), "руб.", "за сегодня", 40.0),
        ];
        for (v, unit, what, size) in fig {
            let base = rect.top() + 48.0;
            // Цифры разного роста стоят на одной строке.
            let r = g.text(pos2(x, base + size * 0.23), Align2::LEFT_BOTTOM, v, num(size), p.ink);
            let u = g.text(pos2(r.right() + 6.0, base + 0.5), Align2::LEFT_BOTTOM, unit, text(17.0), p.muted);
            let w = g.text(pos2(x, rect.bottom()), Align2::LEFT_BOTTOM, what, text(15.0), p.muted);
            x = u.right().max(w.right()) + 44.0;
        }
        if let Some((tip, _)) = self.energy.tip.as_ref().filter(|_| watts.is_some()) {
            ui.add_space(2.0);
            ui.label(tip);
        }
        let part = |n: &str, w: Option<f32>| w.map(|w| format!("{n} {w:.0} Вт"));
        let parts: Vec<String> = [part("Процессор", i.cpu_w), part("видеокарта", i.gpu_w)].into_iter().flatten().collect();
        let split = match (watts, i.cpu_w, i.gpu_w) {
            (None, ..) => "Датчики мощности молчат, расход сейчас не считается.".into(),
            (_, None, _) => format!("{}. Мощность процессора не видна, в расход она не попадает.", parts.join(", ")),
            _ => format!("{}.", parts.join(", ")),
        };
        if let (Some(wall), Some(w)) = (wall, watts) {
            hint(ui, format!("{split} Всё остальное и потери блока питания около {:.0} Вт: это оценка по вашему ваттметру.", wall - w));
        } else {
            hint(ui, format!("{split} Это только эти чипы, а не весь ПК. Плата, память, диски, монитор и потери блока питания сюда не входят, поэтому от розетки идёт заметно больше."));
        }
    }

    /// Сверка с ваттметром в розетке.
    fn energy_outlet(&mut self, ui: &mut Ui) {
        section(ui, "Весь ПК от розетки");
        let (seq, i) = (self.live.seq, self.live.inputs);
        let points = self.cfg.outlet.clone();
        let line = wall::fit(&points);
        let sure = wall::spread(&points) >= wall::SPREAD;
        if i.cpu_w.is_none() {
            hint(ui, "Для сверки с ваттметром нужна мощность процессора, а датчик её пока не показывает.");
            self.energy.meter = None;
        } else if let Some(start) = self.energy.meter {
            let history = self.live.history.iter().map(|s| s.watts).collect();
            let mut stop = false;
            let mut problem = None;
            match wall::progress(&history, seq, start) {
                Progress::Prepare(s) => {
                    ui.label(format!("Приготовьтесь: через {s} сек начнётся замер. Если меряете под нагрузкой, вернитесь в игру."));
                }
                Progress::Average(s) => {
                    ui.label(format!("Смотрите на прибор и запомните число. Ещё {s} сек."));
                }
                Progress::Jumpy => problem = Some("Нагрузка сильно менялась, замер не годится. Повторите, когда она станет ровнее."),
                Progress::Lost => problem = Some("Показаний датчиков за эти секунды нет, замер не годится. Повторите."),
                Progress::Done(chips) => {
                    ui.label(format!("Готово: процессор и видеокарта брали {chips:.0} Вт. Сколько в это время показывал прибор?"));
                    ui.horizontal(|ui| {
                        let r = ui.add(TextEdit::singleline(&mut self.energy.meter_text).hint_text("340").desired_width(90.0).margin(Margin::symmetric(10, 7)));
                        ui.label("Вт");
                        let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
                        if primary(ui, "Записать").clicked() || enter {
                            let wall = self.energy.meter_text.trim().replace(',', ".").parse().unwrap_or(f32::NAN);
                            match wall::add(&mut self.cfg.outlet, Point { wall, chips, gpu: i.gpu_w.is_some() }) {
                                Ok(()) => {
                                    self.say("Замер записан", false);
                                    self.energy.meter_text.clear();
                                    stop = true;
                                }
                                Err(e) => self.say(e, true),
                            }
                        }
                        stop |= ui.button("Отмена").clicked();
                    });
                }
            }
            if let Some(why) = problem {
                self.say(why, true);
                stop = true;
            } else if !matches!(wall::progress(&history, seq, start), Progress::Done(_)) {
                stop |= ui.button("Отмена").clicked();
            }
            if stop {
                self.energy.meter = None;
            }
        } else {
            let heavy = points.first().is_some_and(|p| p.chips > 120.0);
            let note = match (points.len(), sure) {
                (0, _) => "Перепишите сюда число с прибора, и «Тяга» оценит расход всего ПК. Начните без нагрузки: закройте игры, подождите минуту",
                (_, false) if heavy => "Теперь сделайте второй замер без нагрузки: оценка станет точнее",
                (_, false) => "Теперь сделайте второй замер под нагрузкой, например в игре: оценка станет точнее",
                _ => "Нагрузка в замерах разная, этого достаточно. Подключили к прибору что-то ещё? Сбросьте замеры и начните заново",
            };
            setting(ui, if points.is_empty() { "Есть ваттметр в розетке?" } else { "Замеры по ваттметру" }, note, |ui| {
                if ui.button(if points.is_empty() { "Сделать замер" } else { "Ещё замер" }).clicked() {
                    self.energy.meter = Some(seq);
                }
            });
        }
        let Some(line) = line else { return };
        ui.add_space(4.0);
        if self.live.wall.is_none() {
            hint(ui, "Датчики сейчас видят не то, что при замере, поэтому оценки нет.");
        }
        let loss = if sure { format!(" На каждые 100 Вт чипов от розетки уходит около {:.0} Вт.", line.k * 100.0) } else { String::new() };
        hint(ui, format!("Постоянная добавка около {:.0} Вт: всё, что включено через прибор, кроме этих чипов.{loss}", line.base));
        let mut del = None;
        for (n, p) in points.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.label(format!("Прибор {:.0} Вт, процессор и видеокарта {:.0} Вт", p.wall, p.chips));
                if ui.small_button("Убрать").clicked() {
                    del = Some(n);
                }
            });
        }
        if let Some(n) = del {
            self.cfg.outlet.remove(n);
        }
        if points.len() > 1 && ui.button("Сбросить замеры").clicked() {
            self.cfg.outlet.clear();
        }
    }

    fn energy_history(&mut self, ui: &mut Ui) {
        let (usage, today) = (self.live.usage.clone(), self.live.today);
        let days: Vec<(i64, Option<Day>)> = (today - DAYS + 1..=today).map(|d| (d, usage.days.get(&d).copied())).collect();
        let rest = days.iter().filter_map(|d| d.1).any(|d| d.rest_secs > 0.0);
        section(ui, if rest { "Расход за 14 дней, кВт·ч" } else { "Процессор и видеокарта за 14 дней, кВт·ч" });
        if days.iter().all(|d| d.1.is_none()) {
            hint(ui, "Здесь появится расход по дням, как только датчики покажут мощность.");
        } else {
            bars(ui, &days, self.cfg.tariff);
            let sum: f64 = days.iter().filter_map(|d| d.1).map(|d| d.total()).sum();
            let how = if rest { " Бледная часть столбика это оценка для остального ПК. Дни до первого замера не пересчитаны." } else { "" };
            hint(ui, format!("Всего {} на {} Считается, пока «Тяга» запущена.{how}", kwh(sum), rub(sum, self.cfg.tariff)));
        }
        setting(ui, "Цена электричества", "Рублей за кВт·ч, посмотрите в квитанции", |ui| {
            let d = DragValue::new(&mut self.cfg.tariff)
                .range(0.0..=1000.0)
                .speed(0.05)
                .suffix(" руб.")
                .custom_formatter(|v, _| format!("{v:.2}").replace('.', ","))
                .custom_parser(|s| s.trim().trim_end_matches("руб.").trim().replace(',', ".").parse().ok());
            ui.add(d);
        });
    }

    fn energy_mode(&mut self, ui: &mut Ui) {
        section(ui, "Экономия");
        let gpus = self.energy.gpus.value.clone().unwrap_or_default();
        ui.add_space(2.0);
        segmented(ui, "eco", &mut self.cfg.eco,
            &[(EcoMode::Off, "Выключена"), (EcoMode::Light, "Лёгкая"), (EcoMode::Strong, "Сильная"), (EcoMode::Custom, "Своя")], 16.0);
        let auto = self.cfg.eco_auto;
        ui.label(describe(self.cfg.eco, !gpus.is_empty(), auto));
        let own = self.cfg.preset(&self.live.preset).and_then(|p| Some((p.name.clone(), p.eco?)));
        if let Some((name, m)) = &own {
            hint(ui, format!("Сейчас важнее пресет «{name}»: в нём записано «{}», и так при любой нагрузке.", m.name().to_lowercase()));
        }
        if self.cfg.eco != EcoMode::Off {
            let state = match (&own, auto, self.live.busy) {
                (Some(_), ..) => "",
                (_, true, true) => " Сейчас есть нагрузка, скорость полная.",
                (_, true, false) => " Сейчас нагрузки нет, экономия работает.",
                _ => " Сейчас экономия действует всегда, и в играх тоже.",
            };
            let note = format!("Экономия отступает за несколько секунд и возвращается примерно через минуту покоя.{state}");
            setting(ui, "Полная скорость под нагрузкой", &note, |ui| {
                toggle(ui, &mut self.cfg.eco_auto, "Полная скорость под нагрузкой");
            });
        }
        if self.cfg.eco == EcoMode::Custom {
            self.energy_custom(ui, &gpus);
        }
        let mode = own.map_or(self.cfg.eco, |o| o.1);
        if mode != EcoMode::Off {
            ui.add_space(4.0);
            hint(ui, match self.live.usage.compare(mode) {
                Some((off, on)) => compared(off, on),
                None => "Сравнение в ваттах появится здесь, когда наберётся по 10 минут без нагрузки с этой экономией и без неё.".into(),
            });
            hint(ui, "Прежние настройки записаны. Они вернутся, если выключить экономию или выйти из «Тяги», \
                а после сбоя или отключения света при следующем её запуске.");
        }
    }

    fn energy_custom(&mut self, ui: &mut Ui, gpus: &[Gpu]) {
        let auto = self.cfg.eco_auto;
        let e: &mut Eco = &mut self.cfg.eco_custom;
        let pct = |ui: &mut Ui, name: &str, v: &mut u32, lo: f32, note: String| {
            let mut f = *v as f32;
            ui.allocate_ui(vec2(420.0, 46.0), |ui| slide(ui, name, &mut f, lo..=100.0, "%"));
            *v = f as u32;
            hint(ui, note);
            ui.add_space(4.0);
        };
        pct(ui, "Предел частоты процессора", &mut e.cpu_max, 30.0, "Самая заметная настройка: ниже частота, ниже и напряжение, и нагрев. 100% это обычная частота без турбо.".into());
        pct(ui, "Склонность к экономии", &mut e.epp, 0.0, "Как неохотно процессор разгоняется под нагрузкой. 0% сразу на полную, 100% как можно позже.".into());
        if !gpus.is_empty() && auto {
            hint(ui, "Мощность видеокарты ограничивается, только если выключить полную скорость под нагрузкой.");
        } else if !gpus.is_empty() {
            let note = gpus.iter().map(|g| match e.gpu {
                100 => format!("{}: лимит не меняется, обычный {:.0} Вт.", g.name, g.default),
                _ => format!("{}: {:.0} Вт из {:.0}. Карта разрешает от {:.0} Вт.", g.name, e.gpu_watts(g, f32::MAX), g.default, g.min),
            });
            let note = note.collect::<Vec<_>>().join("\n") + "\nТак ограничивать можно только видеокарты NVIDIA.";
            pct(ui, "Мощность видеокарты", &mut e.gpu, 40.0, note);
        }
        setting(ui, "Турбочастоты", "Короткий разгон выше обычной частоты. Даёт скорость и больше всего тепла", |ui| {
            toggle(ui, &mut e.boost, "Турбочастоты");
        });
        setting(ui, "Сон шины PCI Express", "Связь с видеокартой и накопителями засыпает, когда по ней ничего не идёт", |ui| {
            toggle(ui, &mut e.pcie, "Сон шины PCI Express");
        });
    }

    fn energy_timers(&mut self, ui: &mut Ui) {
        let Some(now) = self.energy.timers.value else { return };
        if now.iter().all(Option::is_none) {
            return;
        }
        section(ui, "Когда вы отошли");
        hint(ui, "Для текущего плана питания, при работе от сети.");
        for (t, cur) in Timer::ALL.into_iter().zip(now) {
            let Some(cur) = cur else { continue };
            let (name, note) = match t {
                Timer::Display => ("Гасить экран", "Монитор часто берёт больше, чем процессор в простое"),
                Timer::Sleep => ("Уходить в сон", "Во сне ПК берёт всего пару ватт, программы остаются открытыми"),
                Timer::Disk => ("Останавливать жёсткие диски", "На SSD не влияет. Остановленный диск раскручивается несколько секунд"),
            };
            setting(ui, name, note, |ui| {
                let mut v = cur;
                ComboBox::from_id_salt(name).width(170.0).selected_text(after(cur)).show_ui(ui, |ui| {
                    for m in [1u32, 3, 5, 10, 15, 20, 30, 60, 120, 0] {
                        ui.selectable_value(&mut v, m * 60, after(m * 60));
                    }
                });
                if v != cur && self.demo {
                    self.say("В демо-режиме система не меняется", false);
                } else if v != cur {
                    let ok = if v == 0 { format!("{name}: никогда") } else { format!("{name}: {}", after(v).to_lowercase()) };
                    self.act(ui.ctx(), ok, move || energy::set_timer(t, v));
                }
            });
        }
    }

    fn energy_apps(&mut self, ui: &mut Ui) {
        section(ui, "Фоновые программы");
        hint(ui, "Эти программы Windows держит в режиме эффективности: на экономных ядрах и частотах, в последнюю очередь. \
            Подходит для мессенджеров, лаунчеров и синхронизации. Игры и звук сюда не добавляйте.");
        let mut del = None;
        for (i, a) in self.cfg.eco_apps.iter().enumerate() {
            let n = self.live.procs.iter().filter(|p| p.name.eq_ignore_ascii_case(a)).count();
            let note = if n > 0 { format!("Запущена, процессов: {n}") } else { "Не запущена".into() };
            setting(ui, a, &note, |ui| {
                if ui.button("Убрать").clicked() {
                    del = Some(i);
                }
            });
        }
        if let Some(i) = del {
            self.cfg.eco_apps.remove(i);
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let field = &mut self.energy.new_app;
            let r = ui.add(TextEdit::singleline(field).hint_text("Discord.exe").desired_width(220.0).margin(Margin::symmetric(10, 7)));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let mut add = ui.button("Добавить").clicked() || enter;
            ui.menu_button("Выбрать из запущенных", |ui| {
                let mut v: Vec<&str> = self.live.procs.iter().map(|p| p.name.as_str()).filter(|n| !sys::process_is_vital(n)).collect();
                v.sort_by_key(|s| s.to_lowercase());
                v.dedup();
                ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    for n in v {
                        if ui.button(n).clicked() {
                            *field = n.to_string();
                            add = true;
                            ui.close();
                        }
                    }
                });
            });
            let exe = field.trim().to_string();
            if !add || exe.is_empty() {
                return;
            }
            if sys::process_is_vital(&exe) {
                self.say(format!("{exe} нужен самой Windows, его не замедляем"), true);
            } else if self.cfg.eco_apps.iter().any(|a| a.eq_ignore_ascii_case(&exe)) {
                self.say(format!("{exe} уже в списке"), true);
            } else {
                self.cfg.eco_apps.push(exe);
                self.energy.new_app.clear();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advice_names_the_real_eater() {
        let top = Some(("chrome.exe", 22.0));
        assert!(advice([30.0, 48.0], [5.0, 3.0], None, false).contains("48 Вт"));
        assert!(advice([25.0, 15.0], [4.0, 2.0], None, true).contains("Экран"));
        assert!(!advice([25.0, 15.0], [4.0, 2.0], None, false).contains("Экран"));
        assert!(advice([60.0, 200.0], [30.0, 97.0], top, false).contains("видеокарта"));
        assert!(advice([90.0, 20.0], [40.0, 5.0], top, false).contains("chrome.exe: 22%"));
        assert!(compared(58.0, 49.0).ends_with("Меньше на 9\u{a0}Вт."));
        assert!(compared(50.0, 50.4).ends_with("Разницы почти нет."));
    }

    #[test]
    fn numbers_read_well() {
        assert_eq!(kwh(1840.0), "1,84\u{a0}кВт·ч");
        assert_eq!(rub(1840.0, 6.0), "11,0\u{a0}руб.");
        assert_eq!((nice(1.3), nice(0.05), nice(7.0)), (2.0, 0.06, 8.0));
        assert_eq!((after(0), after(600), after(3600), after(5400)), ("Никогда".into(), "Через 10 мин".into(), "Через 1 ч".into(), "Через 1 ч 30 мин".into()));
    }

    #[test]
    fn hz_picks_the_fastest_cheap_rate() {
        assert_eq!(hz_list(165, &[59, 60, 100, 119, 120, 144, 165]), [60, 120, 165]);
        assert_eq!(hz_advice(165, &[(60, 12.0), (120, 14.0), (165, 36.0)]), Some((120, 22.0)));
        assert_eq!(hz_advice(165, &[(60, 12.0), (165, 15.0)]), None);
        assert_eq!(hz_advice(60, &[(60, 12.0), (165, 11.0)]), None);
    }
}
