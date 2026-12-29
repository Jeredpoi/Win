use super::*;
use crate::sys::energy::{self, Eco, EcoMode, Gpu, Timer};
use crate::usage::{Day, day_month};

#[derive(Default)]
pub struct State {
    gpus: Job<Vec<Gpu>>,
    timers: Job<[Option<u32>; 3]>,
    /// Когда читали таймеры. План питания меняют и без нас, поэтому перечитываем.
    read: Option<Instant>,
    new_app: String,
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
    let wh = |d: &Option<Day>| d.map_or(0.0, |d| d.wh);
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
            let t = y(d.wh).min(plot.bottom() - 2.0);
            let half = ((w - 10.0) / 2.0).clamp(2.0, 17.0);
            let bar = Rect::from_min_max(pos2(x - half, t), pos2(x + half, plot.bottom()));
            let round = 4.0f32.min(bar.height()) as u8;
            g.rect_filled(bar, CornerRadius { nw: round, ne: round, sw: 0, se: 0 }, if i == last { p.signal } else { p.ink });
            if i == last || Some(i) == peak {
                g.text(pos2(x, t - 4.0), Align2::CENTER_BOTTOM, format!("{:.2}", d.wh / 1000.0).replace('.', ","), bold(14.0), p.ink);
            }
        }
        r.on_hover_ui_at_pointer(|ui| {
            ui.label(RichText::new(&name).font(bold(15.0)));
            match d {
                Some(d) => {
                    ui.label(format!("{}, {}", kwh(d.wh), rub(d.wh, tariff)));
                    let avg = if d.secs > 0.0 { d.wh * 3600.0 / d.secs } else { 0.0 };
                    hint(ui, format!("За {}, в среднем {avg:.0} Вт", duration(d.secs as u64)));
                }
                None => drop(hint(ui, "Нет данных: «Тяга» не работала")),
            }
        });
    }
    g.hline(plot.x_range(), plot.bottom(), Stroke::new(1.0, p.muted));
}

fn describe(m: EcoMode, nvidia: bool) -> String {
    let gpu = |s: &'static str| if nvidia { s } else { "" };
    match m {
        EcoMode::Off => "«Тяга» не вмешивается: работают ваши настройки Windows и обычная мощность видеокарты.".into(),
        EcoMode::Light => format!(
            "Процессор работает без турбочастот{}, шина PCI Express засыпает в простое. В браузере и документах разницы не видно. \
             Игры и тяжёлые программы идут медленнее, сильнее всего те, что упираются в процессор.",
            gpu(", видеокарте достаётся 85% её обычной мощности")
        ),
        EcoMode::Strong => format!(
            "Процессор не поднимается выше 70% частоты{}. Хорошо для фильмов, текста и ночных загрузок. \
             Игры, монтаж и сборка программ заметно замедлятся.",
            gpu(", видеокарта ограничена 70% мощности")
        ),
        EcoMode::Custom => "Всё настраиваете сами. Чем ниже пределы, тем меньше расход, тепло и скорость.".into(),
    }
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
        self.energy_now(ui);
        self.energy_mode(ui);
        self.energy_history(ui);
        self.energy_timers(ui);
        self.energy_apps(ui);
    }

    fn energy_now(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let now = self.live.usage.days.get(&self.live.today).copied().unwrap_or_default();
        let watts = self.live.history.back().and_then(|s| s.watts).filter(|_| self.live.link == crate::hw::Link::Ok);

        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 74.0), Sense::hover());
        let g = ui.painter().clone();
        let mut x = rect.left();
        let fig = [
            (watts.map_or("–".into(), |w| format!("{w:.0}")), "Вт", "процессор и видеокарта сейчас", 62.0),
            (format!("{:.2}", now.wh / 1000.0).replace('.', ","), "кВт·ч", "сегодня", 40.0),
            (rub(now.wh, self.cfg.tariff).trim_end_matches("\u{a0}руб.").into(), "руб.", "за сегодня", 40.0),
        ];
        for (v, unit, what, size) in fig {
            let base = rect.top() + 48.0;
            // Цифры разного роста стоят на одной строке.
            let r = g.text(pos2(x, base + size * 0.23), Align2::LEFT_BOTTOM, v, num(size), p.ink);
            let u = g.text(pos2(r.right() + 6.0, base + 0.5), Align2::LEFT_BOTTOM, unit, text(17.0), p.muted);
            let w = g.text(pos2(x, rect.bottom()), Align2::LEFT_BOTTOM, what, text(15.0), p.muted);
            x = u.right().max(w.right()) + 44.0;
        }
        let i = &self.live.inputs;
        let part = |n: &str, w: Option<f32>| w.map(|w| format!("{n} {w:.0} Вт"));
        let parts: Vec<String> = [part("Процессор", i.cpu_w), part("видеокарта", i.gpu_w)].into_iter().flatten().collect();
        let split = if watts.is_none() { "Датчики мощности молчат.".into() } else { format!("{}.", parts.join(", ")) };
        hint(ui, format!("{split} Это показания датчиков самих чипов. Монитор, диски, вентиляторы и потери блока питания сюда не входят, поэтому розетка отдаёт больше."));

    }

    fn energy_history(&mut self, ui: &mut Ui) {
        let (usage, today) = (self.live.usage.clone(), self.live.today);
        let days: Vec<(i64, Option<Day>)> = (today - DAYS + 1..=today).map(|d| (d, usage.days.get(&d).copied())).collect();
        section(ui, "Последние 14 дней, кВт·ч");
        if days.iter().all(|d| d.1.is_none()) {
            hint(ui, "Здесь появится расход по дням, как только датчики покажут мощность.");
        } else {
            bars(ui, &days, self.cfg.tariff);
            let sum: f64 = days.iter().filter_map(|d| d.1).map(|d| d.wh).sum();
            hint(ui, format!("Всего {} на {} Считается, пока «Тяга» запущена.", kwh(sum), rub(sum, self.cfg.tariff)));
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
        ui.label(describe(self.cfg.eco, !gpus.is_empty()));
        if let Some(pr) = self.cfg.preset(&self.live.preset)
            && let Some(m) = pr.eco
            && m != self.cfg.eco
        {
            hint(ui, format!("Сейчас важнее пресет «{}»: у него записано «{}».", pr.name, m.name().to_lowercase()));
        }
        if self.cfg.eco == EcoMode::Custom {
            self.energy_custom(ui, &gpus);
        }
        if self.cfg.eco != EcoMode::Off {
            ui.add_space(2.0);
            hint(ui, "Перед первым изменением «Тяга» записала, как было. Выключите экономию, и всё вернётся. \
                Если просто закрыть «Тягу», план питания останется экономным.");
        }
    }

    fn energy_custom(&mut self, ui: &mut Ui, gpus: &[Gpu]) {
        let e: &mut Eco = &mut self.cfg.eco_custom;
        let pct = |ui: &mut Ui, name: &str, v: &mut u32, lo: f32, note: String| {
            let mut f = *v as f32;
            ui.allocate_ui(vec2(420.0, 46.0), |ui| slide(ui, name, &mut f, lo..=100.0, "%"));
            *v = f as u32;
            hint(ui, note);
            ui.add_space(4.0);
        };
        pct(ui, "Предел частоты процессора", &mut e.cpu_max, 30.0, "Самая заметная настройка: ниже частота, ниже и напряжение, и нагрев.".into());
        pct(ui, "Склонность к экономии", &mut e.epp, 0.0, "Как неохотно процессор разгоняется под нагрузкой. 0% сразу на полную, 100% как можно позже.".into());
        if !gpus.is_empty() {
            let note = gpus.iter().map(|g| match e.gpu {
                100 => format!("{}: лимит не меняется, сейчас {:.0} Вт.", g.name, g.limit),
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
    fn numbers_read_well() {
        assert_eq!(kwh(1840.0), "1,84\u{a0}кВт·ч");
        assert_eq!(rub(1840.0, 6.0), "11,0\u{a0}руб.");
        assert_eq!((nice(1.3), nice(0.05), nice(7.0)), (2.0, 0.06, 8.0));
        assert_eq!((after(0), after(600), after(3600), after(5400)), ("Никогда".into(), "Через 10 мин".into(), "Через 1 ч".into(), "Через 1 ч 30 мин".into()));
    }
}
