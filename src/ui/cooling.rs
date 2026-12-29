use super::*;
use crate::config::{Curve, Mode, Place, Preset, Source};
use crate::engine::Calibration;
use crate::sys::energy::EcoMode;

#[derive(Default)]
pub struct State {
    case: case::CaseView,
    selected: Option<String>,
    rename: Option<String>,
    span: Option<usize>,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Smart,
    Curve,
    Fixed,
    Bios,
}

impl App {
    pub(super) fn cooling_page(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        self.preset_bar(ui);
        if self.cooling.selected.as_ref().is_none_or(|s| !self.cfg.fans.contains_key(s)) {
            let first = |cpu: bool| {
                self.live.frame.controls.iter().find(|c| self.cfg.fans.get(&c.id).is_some_and(|f| f.seen && (!cpu || f.place == Place::Cpu)))
            };
            self.cooling.selected = first(true).or(first(false)).map(|c| c.id.clone());
        }
        Panel::right("fan").exact_size(352.0).resizable(false).show_separator_line(false)
            .frame(Frame::new().fill(p.raised).inner_margin(Margin { left: 20, right: 14, top: 18, bottom: 10 }))
            .show(ui, |ui| {
                ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    ui.set_max_width(312.0);
                    self.inspector(ui);
                });
            });
        let all = ui.available_rect_before_wrap();
        let strip = 200.0;
        let (scheme, hist) = all.split_top_bottom_at_y(all.bottom() - strip);
        self.cooling.case.show(ui, scheme.shrink2(vec2(18.0, 8.0)), &self.live, &self.cfg, &mut self.cooling.selected, self.cfg.animate && on_screen());
        let preset = self.cfg.preset(&self.live.preset);
        let target = preset.filter(|p| p.default_mode == Mode::Smart || p.fans.values().any(|m| *m == Mode::Smart)).map(|p| p.smart.target);
        charts::history(ui, hist.shrink2(vec2(20.0, 8.0)), &self.live, self.cooling.span.get_or_insert(300), target);
    }

    fn preset_bar(&mut self, ui: &mut Ui) {
        Frame::new().inner_margin(Margin { left: 20, right: 16, top: 14, bottom: 6 }).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let list: Vec<(usize, String)> = self.cfg.presets.iter().map(|p| p.name.clone()).enumerate().collect();
                let opts: Vec<(usize, &str)> = list.iter().map(|(i, s)| (*i, s.as_str())).collect();
                let mut cur = self.cfg.presets.iter().position(|p| p.id == self.cfg.active).unwrap_or(0);
                if segmented(ui, "presets", &mut cur, &opts, 17.0) {
                    self.cfg.active = self.cfg.presets[cur].id.clone();
                    self.cooling.rename = None;
                }
                if ui.button("Создать свой").on_hover_text("Копия выбранного пресета, которую можно менять как угодно").clicked() {
                    let mut n = self.cfg.presets[cur].clone();
                    let count = self.cfg.presets.iter().filter(|p| !p.is_builtin()).count();
                    n.id = format!("user-{}", (1..).find(|i| self.cfg.preset(&format!("user-{i}")).is_none()).unwrap());
                    n.name = format!("Свой {}", count + 1);
                    self.cooling.rename = Some(n.name.clone());
                    self.cfg.active = n.id.clone();
                    self.cfg.presets.push(n);
                }
            });
            if let Some(why) = &self.live.reason {
                let name = self.cfg.preset(&self.live.preset).map(|p| p.name.as_str()).unwrap_or_default();
                hint(ui, format!("Сейчас работает «{name}»: {why}. Потом вернётся ваш выбор."));
            }
        });
    }

    /// Настройки показываем и меняем у того пресета, который работает.
    fn shown_preset(&self) -> usize {
        self.cfg.presets.iter().position(|p| p.id == self.cfg.active).unwrap_or(0)
    }

    /// Плата не сказала, где кулер процессора: помогаем найти его на слух.
    fn find_cpu_fan(&mut self, ui: &mut Ui) {
        let list = self.cfg.cpu_fan_suspects();
        if list.is_empty() {
            return;
        }
        let p = pal(ui);
        Frame::new().fill(p.panel).corner_radius(6.0).inner_margin(12.0).show(ui, |ui| {
            ui.label(RichText::new("Где кулер процессора?").font(bold(17.0)));
            hint(ui, "Плата не подписала разъёмы. Раскрутите вентиляторы по очереди и посмотрите, какой стоит на башне.");
            let w = 288.0;
            for id in list {
                ui.allocate_ui_with_layout(vec2(w, 32.0), Layout::left_to_right(Align::Center), |ui| {
                    let on = self.live.spinning.as_deref() == Some(&id);
                    let (r, _) = ui.allocate_exact_size(vec2(w - 190.0, 32.0), Sense::hover());
                    cell(ui, r, &self.cfg.fans[&id].label, text(15.0), p.ink, Align::Min);
                    if ui.add_enabled(!on, Button::new(if on { "Крутится" } else { "Раскрутить" })).clicked() {
                        self.cooling.selected = Some(id.clone());
                        self.engine.send(Cmd::Spin(id.clone()));
                    }
                    if ui.button("Это он").clicked() {
                        self.cfg.set_cpu_fan(&id);
                        self.cooling.selected = Some(id.clone());
                    }
                });
            }
            if ui.button("Среди них его нет").clicked() {
                self.cfg.no_cpu_fan = true;
            }
        });
        ui.add_space(10.0);
    }

    fn inspector(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let pi = self.shown_preset();
        self.find_cpu_fan(ui);
        let Some(id) = self.cooling.selected.clone() else {
            hint(ui, "Когда найдутся вентиляторы, здесь появятся их настройки.");
            self.preset_tools(ui, pi);
            return;
        };
        let Some(ctl) = self.live.frame.controls.iter().find(|c| c.id == id).cloned() else {
            hint(ui, "Этот вентилятор сейчас не отвечает.");
            return;
        };
        let fan = self.cfg.fans.get_mut(&id).unwrap();

        ui.add(TextEdit::singleline(&mut fan.label).font(bold(20.0)).frame(Frame::NONE).desired_width(f32::INFINITY).char_limit(32))
            .on_hover_text("Нажмите, чтобы переименовать");
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::hover());
        let ease = |n: &str, v: f32| ui.ctx().animate_value_with_time(Id::unique((n, &id)), v, 0.8);
        let (rpm, pct) = (ease("rpm", ctl.rpm.unwrap_or(0.0)), ease("pct", ctl.value.unwrap_or(0.0)));
        let g = ui.painter();
        let r = g.text(rect.left_center(), Align2::LEFT_CENTER, format!("{rpm:.0}"), num(62.0), p.ink);
        g.text(r.right_bottom() + vec2(8.0, -12.0), Align2::LEFT_BOTTOM, "об/мин", text(16.0), p.muted);
        g.text(rect.right_center() + vec2(0.0, 9.0), Align2::RIGHT_CENTER, format!("{pct:.0}%"), num(34.0), p.muted);
        let stalled = self.live.stalled.contains(&id);
        let why = self.live.why.get(&id).copied();
        if stalled {
            ui.add(Label::new(RichText::new("Команда есть, а оборотов нет. Проверьте провод и не мешает ли что-то лопастям. Остальные вентиляторы работают чуть быстрее.").color(p.hot)).wrap());
        } else if let Some((why, _)) = why {
            ui.label(if self.live.spinning.as_deref() == Some(&id) { "Раскручиваю, чтобы вы его узнали" } else { why.text() });
        }
        ui.add_space(6.0);

        let preset = &mut self.cfg.presets[pi];
        let mut mode = preset.mode(&id).clone();
        let kind = |m: &Mode| match m {
            Mode::Smart => Kind::Smart,
            Mode::Curve(_) => Kind::Curve,
            Mode::Fixed(_) => Kind::Fixed,
            Mode::Bios => Kind::Bios,
        };
        let mut k = kind(&mode);
        let was = mode.clone();
        if segmented(ui, "mode", &mut k, &[(Kind::Smart, "Умный"), (Kind::Curve, "Кривая"), (Kind::Fixed, "Ручной"), (Kind::Bios, "BIOS")], 15.0) {
            mode = match k {
                Kind::Smart => Mode::Smart,
                Kind::Curve => Mode::Curve(Curve::default()),
                Kind::Fixed => Mode::Fixed(ctl.value.unwrap_or(50.0).clamp(30.0, 100.0).round()),
                Kind::Bios => Mode::Bios,
            };
        }
        ui.add_space(4.0);
        let fan = &self.cfg.fans[&id];
        match &mut mode {
            Mode::Bios => {
                hint(ui, "Скоростью управляет материнская плата или видеокарта, «Тяга» не вмешивается.");
            }
            Mode::Fixed(v) => {
                slide(ui, "Скорость", v, 0.0..=100.0, "%");
                if *v < fan.low() && !(*v < 1.0 && fan.can_stop) {
                    hint(ui, format!("Меньше {:.0}% этому вентилятору не задаём, поэтому будет {:.0}%.", fan.low(), fan.low()));
                }
            }
            Mode::Curve(c) => {
                let t = self.live.inputs.pick(&c.source, fan.place, &self.live.frame);
                charts::curve_editor(ui, &mut c.points, t.map(|t| (t, ctl.value.unwrap_or(0.0))), fan.low());
                hint(ui, "Двойной щелчок добавляет точку, правый удаляет.");
                source_combo(ui, &mut c.source, fan.place, &self.live);
            }
            Mode::Smart => {
                let s = &mut preset.smart;
                hint(ui, "Держит температуру самыми низкими оборотами, разгоняется заранее и не дёргается на коротких скачках.");
                if let Some((_, n)) = why {
                    hint(ui, match n {
                        0 => "Пока учится: запоминает, каких оборотов хватает при разной нагрузке.".to_string(),
                        n => format!("Изучил {n} из 12 уровней нагрузки вашего ПК, на них встаёт сразу."),
                    });
                }
                slide(ui, "Держать температуру", &mut s.target, 45.0..=85.0, "°");
                slide(ui, "Не ниже", &mut s.min, 0.0..=60.0, "%");
                slide(ui, "Не выше", &mut s.max, 30.0..=100.0, "%");
                s.min = s.min.min(s.max - 5.0);
                let mut r = s.response * 100.0;
                if slide(ui, "Резкость", &mut r, 0.0..=100.0, "%") {
                    s.response = r / 100.0;
                }
                hint(ui, format!("Эти четыре настройки общие для всех умных вентиляторов в «{}».", preset.name));
            }
        }
        if mode != was {
            preset.fans.insert(id.clone(), mode.clone());
        }
        if ui.button("Применить режим ко всем").on_hover_text("Все вентиляторы этого пресета получат такой же режим").clicked() {
            let pr = &mut self.cfg.presets[pi];
            pr.fans.clear();
            pr.default_mode = mode;
            self.say("Режим применён ко всем вентиляторам", false);
        }

        section(ui, "Вентилятор");
        let fan = self.cfg.fans.get_mut(&id).unwrap();
        ComboBox::from_id_salt("place").width(ui.available_width() - 8.0).selected_text(fan.place.name()).show_ui(ui, |ui| {
            for pl in Place::ALL {
                ui.selectable_value(&mut fan.place, pl, pl.name());
            }
        });
        if ui.add_enabled(self.live.spinning.is_none(), Button::new("Раскрутить на пару секунд")).on_hover_text("Чтобы узнать на слух, какой это вентилятор").clicked() {
            self.engine.send(Cmd::Spin(id.clone()));
        }
        let mut check = None;
        if fan.place != Place::Pump {
            ui.horizontal(|ui| {
                toggle(ui, &mut fan.can_stop, "Можно останавливать");
                ui.label("Можно останавливать");
            });
            match &self.live.calibration {
                Some(Calibration { fan: f, progress }) if *f == id => {
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::hover());
                    meter(ui, r, *progress, p.signal);
                    if ui.button("Прервать").clicked() {
                        self.engine.send(Cmd::CancelCalibration);
                    }
                }
                other => {
                    let text = match (fan.max_rpm, fan.min) {
                        (Some(m), lo) => format!("Крутится от {lo:.0}%, на полном ходу {m:.0} об/мин."),
                        _ => "Узнайте, с какого процента он начинает крутиться. Займёт около минуты.".into(),
                    };
                    hint(ui, text);
                    if let Some(m) = fan.max_rpm.filter(|m| rpm > 100.0 && *m > rpm * 1.05) {
                        hint(ui, format!("Сейчас примерно на {:.0} дБ тише, чем на полном ходу.", 50.0 * (m / rpm).log10()));
                    }
                    let b = Button::new(if fan.max_rpm.is_some() { "Проверить заново" } else { "Проверить вентилятор" });
                    if ui.add_enabled(other.is_none(), b).clicked() {
                        check = Some(fan.label.clone());
                    }
                }
            }
            let fan = self.cfg.fans.get_mut(&id).unwrap();
            let mut on = fan.avoid.is_some();
            ui.horizontal(|ui| {
                if toggle(ui, &mut on, "Есть обороты, на которых он гудит").changed() {
                    fan.avoid = on.then_some((40.0, 48.0));
                }
                ui.label("Гудит на некоторых оборотах");
            });
            if let Some((lo, hi)) = &mut fan.avoid {
                slide(ui, "Гул начинается", lo, 20.0..=95.0, "%");
                slide(ui, "Гул проходит", hi, 25.0..=100.0, "%");
                *hi = hi.max(*lo + 3.0).min(100.0);
                hint(ui, "Этот участок вентилятор будет проскакивать.");
            }
        } else {
            hint(ui, format!("Помпа не опускается ниже {:.0}%, иначе процессор перегреется.", fan.low()));
        }
        if let Some(label) = check {
            let id = id.clone();
            self.ask(
                format!("Проверить «{label}»?"),
                "Вентилятор разгонится и ненадолго остановится. Если к этому разъёму подключена помпа водяного охлаждения, нажмите «Отмена» и выберите в списке «Помпа СЖО».",
                "Проверить",
                move |app, _| app.engine.send(Cmd::Calibrate(id)),
            );
        }
        self.empty_headers(ui);
        self.preset_tools(ui, pi);
    }

    fn empty_headers(&mut self, ui: &mut Ui) {
        let empty: Vec<_> = self.live.frame.controls.iter().filter(|c| self.cfg.fans.get(&c.id).is_some_and(|f| !f.seen)).cloned().collect();
        if empty.is_empty() {
            return;
        }
        section(ui, "Пустые разъёмы");
        hint(ui, "Оборотов не видно. Если вентилятор там всё же есть, выберите его и нажмите «Проверить».");
        ui.horizontal_wrapped(|ui| {
            for c in empty {
                if ui.selectable_label(self.cooling.selected.as_deref() == Some(&c.id), &c.name).clicked() {
                    self.cooling.selected = Some(c.id);
                }
            }
        });
    }

    fn preset_tools(&mut self, ui: &mut Ui, pi: usize) {
        let pr = &self.cfg.presets[pi];
        section(ui, &format!("Пресет «{}»", pr.name));
        let plans = self.pages.plans(ui.ctx());
        let pr = &mut self.cfg.presets[pi];
        let name = pr.power_plan.as_ref().and_then(|g| plans.iter().find(|p| p.guid == *g)).map_or("План питания не менять", |p| &p.name);
        ComboBox::from_id_salt("plan").width(ui.available_width() - 8.0).selected_text(name).show_ui(ui, |ui| {
            ui.selectable_value(&mut pr.power_plan, None, "План питания не менять");
            for p in &plans {
                ui.selectable_value(&mut pr.power_plan, Some(p.guid.clone()), &p.name);
            }
        });
        let own = "Общая настройка экономии";
        ComboBox::from_id_salt("eco").width(ui.available_width() - 8.0).selected_text(pr.eco.map_or(own, |m| m.name())).show_ui(ui, |ui| {
            ui.selectable_value(&mut pr.eco, None, own);
            for m in EcoMode::ALL {
                ui.selectable_value(&mut pr.eco, Some(m), m.name());
            }
        });
        if let Some(b) = Preset::builtin().into_iter().find(|b| b.id == pr.id) {
            if *pr != b && ui.button("Вернуть заводские настройки").clicked() {
                *pr = b;
            }
            return;
        }
        let mut done = false;
        if let Some(s) = &mut self.cooling.rename {
            let r = ui.add(TextEdit::singleline(s).char_limit(16).desired_width(f32::INFINITY));
            if !s.trim().is_empty() {
                pr.name = s.trim().to_string();
            }
            done = r.lost_focus();
        }
        if done {
            self.cooling.rename = None;
        }
        ui.horizontal(|ui| {
            let pr = &self.cfg.presets[pi];
            if self.cooling.rename.is_none() && ui.button("Переименовать").clicked() {
                self.cooling.rename = Some(pr.name.clone());
            }
            if ui.button("Удалить").clicked() {
                let (id, name) = (pr.id.clone(), pr.name.clone());
                self.ask(format!("Удалить пресет «{name}»?"), "Его кривые и настройки пропадут.", "Удалить", move |app, _| {
                    let mut g = app.engine.lock();
                    g.cfg.presets.retain(|p| p.id != id);
                    g.cfg.app_rules.retain(|r| r.preset != id);
                    if g.cfg.night.preset == id {
                        g.cfg.night.preset = "quiet".into();
                    }
                    if g.cfg.active == id {
                        g.cfg.active = "balance".into();
                    }
                });
            }
        });
    }
}

fn source_combo(ui: &mut Ui, src: &mut Source, place: Place, live: &Live) {
    let name = |s: &Source| match s {
        Source::Auto => match place {
            Place::Cpu | Place::Pump => "По месту: процессор".to_string(),
            Place::Gpu => "По месту: видеокарта".into(),
            _ => "По месту: самое горячее".into(),
        },
        Source::Cpu => "Процессор".into(),
        Source::Gpu => "Видеокарта".into(),
        Source::Hottest => "Самое горячее из двух".into(),
        Source::Sensor(id) => live.frame.sensors.iter().find(|s| s.id == *id).map_or("Датчик пропал".into(), |s| s.name.clone()),
    };
    ComboBox::from_id_salt("source").width(ui.available_width() - 8.0).selected_text(name(src)).show_ui(ui, |ui| {
        for s in [Source::Auto, Source::Cpu, Source::Gpu, Source::Hottest] {
            let n = name(&s);
            ui.selectable_value(src, s, n);
        }
        for (s, v) in live.frame.temps() {
            ui.selectable_value(src, Source::Sensor(s.id.clone()), format!("{}, {v:.0}° ({})", s.name, s.hw));
        }
    });
}
