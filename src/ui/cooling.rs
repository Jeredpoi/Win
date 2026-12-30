use super::*;
use crate::config::{Curve, Mode, Place, Preset, Source};
use crate::control::Why;
use crate::engine::Calibration;
use crate::health::{DIRTY, Trend};
use crate::sys::energy::EcoMode;

#[derive(Default)]
pub struct State {
    /// Ищем разъём передних вентиляторов.
    finding: bool,
    /// Человек расставляет вентиляторы: кого ещё показать.
    placing: Option<Placing>,
    case: case::CaseView,
    lap: lap::LapView,
    selected: Option<String>,
    rename: Option<String>,
    renaming: bool,
    span: Option<usize>,
    /// Кого уже проверили в этом заходе и идёт ли он ещё.
    checked: Vec<String>,
    checking: bool,
    check_total: usize,
    /// Режимы, с которых человек ушёл: пресет, вентилятор, режим.
    kept: Vec<(String, String, Mode)>,
}

/// Крутим вентиляторы по одному, а человек нажимает на схеме, где это.
struct Placing {
    queue: Vec<String>,
    at: usize,
    /// Когда раскрутить снова: разгон из тишины заметнее, чем ровный гул.
    again: std::time::Instant,
    /// Кнопка была внизу панели, а вопрос наверху: показать его.
    fresh: bool,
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
            .frame(Frame::new().fill(p.raised).inner_margin(Margin { left: 20, right: 14, top: 0, bottom: 0 }))
            .show(ui, |ui| {
                ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    ui.set_max_width(312.0);
                    ui.add_space(16.0);
                    if self.live.frame.laptop.is_some() {
                        self.laptop_panel(ui);
                    } else {
                        self.inspector(ui);
                    }
                    ui.add_space(12.0);
                });
            });
        let all = ui.available_rect_before_wrap();
        let strip = charts::height(all.width() - 40.0);
        let (scheme, hist) = all.split_top_bottom_at_y(all.bottom() - strip);
        if self.live.frame.laptop.is_some() {
            self.cooling.lap.show(ui, scheme.shrink2(vec2(18.0, 8.0)), &self.live, self.step);
            return charts::history(ui, hist.shrink2(vec2(20.0, 8.0)), &self.live, self.cooling.span.get_or_insert(300), None);
        }
        let asked = self.cooling.placing.as_ref().and_then(|p| p.queue.get(p.at)).cloned();
        let hit = self.cooling.case.show(ui, scheme.shrink2(vec2(18.0, 8.0)), &self.live, &self.cfg, &mut self.cooling.selected, self.step, asked.as_deref());
        if let (Some(id), Some(spot)) = (asked, hit) {
            self.place_here(&id, spot);
        }
        let preset = self.cfg.preset(&self.live.preset);
        let target = preset.filter(|p| p.default_mode == Mode::Smart || p.fans.values().any(|m| *m == Mode::Smart)).map(|p| p.smart.target);
        charts::history(ui, hist.shrink2(vec2(20.0, 8.0)), &self.live, self.cooling.span.get_or_insert(300), target);
    }

    fn preset_bar(&mut self, ui: &mut Ui) {
        Frame::new().inner_margin(Margin { left: 20, right: 16, top: 14, bottom: 4 }).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal_wrapped(|ui| {
                let list: Vec<(usize, String)> = self.cfg.presets.iter().map(|p| p.name.clone()).enumerate().collect();
                let opts: Vec<(usize, &str)> = list.iter().map(|(i, s)| (*i, s.as_str())).collect();
                let mut cur = self.shown_preset();
                if segmented(ui, "presets", &mut cur, &opts, 17.0) {
                    self.cfg.active = self.cfg.presets[cur].id.clone();
                    self.cooling.rename = None;
                }
                if self.cooling.rename.is_some() {
                    self.rename_box(ui, cur);
                } else if ui.button("Создать свой").on_hover_text("Копия выбранного пресета, которую можно менять как угодно").clicked() {
                    let mut n = self.cfg.presets[cur].clone();
                    let count = self.cfg.presets.iter().filter(|p| !p.is_builtin()).count();
                    n.id = format!("user-{}", (1..).find(|i| self.cfg.preset(&format!("user-{i}")).is_none()).unwrap());
                    n.name = format!("Свой {}", count + 1);
                    self.cooling.rename = Some(n.name.clone());
                    self.cfg.active = n.id.clone();
                    self.cfg.presets.push(n);
                }
            });
            // Строка есть всегда, поэтому схема не прыгает, когда вмешивается правило.
            let mine = &self.cfg.presets[self.shown_preset()];
            let line = match &self.live.reason {
                Some(why) => {
                    let name = self.cfg.preset(&self.live.preset).map(|p| p.name.as_str()).unwrap_or_default();
                    format!("Сейчас работает «{name}»: {why}. Потом вернётся «{}».", mine.name)
                }
                None if self.live.frame.laptop.is_some() => lap::about(mine.laptop.unwrap_or_else(|| crate::laptop::stock(mine))).into(),
                None => about(mine),
            };
            hint(ui, line);
        });
    }

    /// Название нового пресета вводится там же, где он появился.
    fn rename_box(&mut self, ui: &mut Ui, pi: usize) {
        let Some(s) = &mut self.cooling.rename else { return };
        let id = Id::unique("preset-name");
        let r = ui.add(TextEdit::singleline(s).id(id).char_limit(16).desired_width(150.0).hint_text("Название").margin(Margin::symmetric(10, 7)));
        if !self.cooling.renaming {
            self.cooling.renaming = true;
            r.request_focus();
            // Старое название выделено: можно сразу печатать новое.
            let mut st = text_edit::TextEditState::load(ui.ctx(), id).unwrap_or_default();
            let all = text::CCursorRange::two(text::CCursor::new(0), text::CCursor::new(s.chars().count()));
            st.cursor.set_char_range(Some(all));
            st.store(ui.ctx(), id);
        }
        if !s.trim().is_empty() {
            self.cfg.presets[pi].name = s.trim().to_string();
        }
        if ui.button("Готово").clicked() || r.lost_focus() {
            self.cooling.rename = None;
            self.cooling.renaming = false;
        }
    }

    /// Настройки показываем и меняем у того пресета, который работает.
    fn shown_preset(&self) -> usize {
        self.cfg.presets.iter().position(|p| p.id == self.cfg.active).unwrap_or(0)
    }

    // ---- Что сделать сейчас. Не больше одного дела за раз.

    pub(super) fn todo(&mut self, ui: &mut Ui) {
        if self.live.trial.is_some() {
            return block(ui, |ui| self.trial_progress(ui));
        }
        if self.live.effects.is_some() {
            return block(ui, |ui| self.trial_result(ui));
        }
        // Список проверенных копится, пока идёт проверка, и остаётся с итогом до «Понятно».
        if self.live.calibration.is_some() {
            self.cooling.placing = None;
        }
        if let Some((_, n)) = self.live.calib_queue {
            self.cooling.check_total = n;
            if !self.cooling.checking {
                self.cooling.checking = true;
                self.cooling.checked.clear();
            }
            if let Some(c) = &self.live.calibration
                && !self.cooling.checked.contains(&c.fan)
            {
                self.cooling.checked.push(c.fan.clone());
            }
            return block(ui, |ui| self.check_progress(ui));
        }
        self.cooling.checking = false;
        if !self.cooling.checked.is_empty() {
            return block(ui, |ui| self.check_result(ui));
        }
        if self.live.link != crate::hw::Link::Ok || !self.live.frame.driver {
            return;
        }
        if self.cooling.placing.is_some() {
            return block(ui, |ui| self.place_fans(ui));
        }
        if !self.cfg.cpu_fan_suspects().is_empty() {
            return block(ui, |ui| self.find_cpu_fan(ui));
        }
        let fresh = |s: &str| !self.cfg.skipped.iter().any(|x| x == s);
        if self.cfg.active == "bios" {
            if fresh("preset") {
                block(ui, |ui| self.offer_preset(ui));
            }
            return;
        }
        if fresh("autostart") && self.pages.autostart(ui.ctx()) == Some(false) {
            return block(ui, |ui| self.offer_autostart(ui));
        }
        // Плата не подписала разъёмы, поэтому места угаданы.
        let vague = self.live.frame.controls.iter().any(|c| c.name.starts_with("Fan #") && self.cfg.fans.get(&c.id).is_some_and(|f| f.seen));
        if vague && fresh("places") {
            return block(ui, |ui| {
                ui.label(RichText::new("Всё ли на своих местах?").font(bold(17.0)));
                hint(ui, "Плата не подписала разъёмы, и «Тяга» расставила вентиляторы сама. Если на схеме не так, как в корпусе, она раскрутит их по одному, а вы нажмёте, где крутится.");
                match pair(ui, "Расставить", "Всё верно") {
                    Some(true) => self.start_placing(),
                    Some(false) => self.placed(),
                    None => {}
                }
            });
        }
        if fresh("check") && self.to_check().iter().any(|id| self.cfg.fans[id].max_rpm.is_none()) {
            block(ui, |ui| {
                ui.label(RichText::new("Проверить вентиляторы?").font(bold(17.0)));
                hint(ui, format!("У каждого есть скорость, ниже которой он глохнет. «Тяга» сама найдёт её у всех по очереди и будет крутить тихо, но не слишком медленно. Займёт {}.", minutes(self.to_check().len() as f32)));
                match pair(ui, "Проверить все", "Не сейчас") {
                    Some(true) => self.ask_check_all(),
                    Some(false) => self.cfg.skipped.push("check".into()),
                    None => {}
                }
            });
        }
    }

    /// Кого проверит движок: всех, кроме помпы, ей останавливаться нельзя.
    fn to_check(&self) -> Vec<String> {
        let ok = |id: &str| self.cfg.fans.get(id).is_some_and(|f| f.seen && !f.blind && f.place != Place::Pump);
        self.live.frame.controls.iter().filter(|c| ok(&c.id)).map(|c| c.id.clone()).collect()
    }

    fn ask_check_all(&mut self) {
        let mut text = format!("По очереди каждый разгонится, потом замедлится, а корпусные ещё и ненадолго встанут. Это займёт {}. Если станет горячо, проверка прервётся сама.", minutes(self.to_check().len() as f32));
        if !self.cfg.fans.values().any(|f| f.place == Place::Pump) {
            text += "\n\nЕсли у вас водяное охлаждение, сначала укажите, где помпа: выберите её на схеме, откройте «Этот вентилятор» и поставьте «Помпа СЖО». Ей останавливаться нельзя.";
        }
        self.ask("Проверить все вентиляторы?", text, "Проверить", |app, _| app.engine.send(Cmd::CalibrateAll));
    }

    fn check_progress(&mut self, ui: &mut Ui) {
        let (Some((i, n)), Some(c)) = (self.live.calib_queue, self.live.calibration.clone()) else {
            ui.label("Начинаю проверку");
            return;
        };
        let name = self.cfg.fans.get(&c.fan).map_or("", |f| &f.label);
        ui.add(Label::new(RichText::new(format!("Проверяю {i} из {n}: {name}")).font(bold(17.0))).truncate());
        let done = (i.saturating_sub(1) as f32 + c.progress) / n.max(1) as f32;
        check_meter(ui, done);
        self.check_now(ui, &c);
        hint(ui, format!("Осталось {}. Можно заниматься своими делами.", minutes(n as f32 * (1.0 - done))));
        if ui.button("Остановить проверку").clicked() {
            self.engine.send(Cmd::CancelCalibration);
        }
    }

    /// Что вентилятор делает в эту секунду.
    fn check_now(&self, ui: &mut Ui, c: &Calibration) {
        if let Some(x) = self.live.frame.controls.iter().find(|x| x.id == c.fan) {
            let rpm = x.rpm.unwrap_or(0.0);
            let s = if rpm < 1.0 { "стоит".to_string() } else { format!("{rpm:.0} об/мин") };
            ui.label(format!("На {:.0}%: {s}", x.value.unwrap_or(0.0)));
        }
    }

    fn check_result(&mut self, ui: &mut Ui) {
        let ok = self.cooling.checked.iter().filter(|id| self.cfg.fans.get(*id).is_some_and(|f| f.max_rpm.is_some())).count();
        let all = ok >= self.cooling.check_total;
        let title = if all { "Вентиляторы проверены".to_string() } else { format!("Проверено {ok} из {}", self.cooling.check_total) };
        ui.label(RichText::new(title).font(bold(17.0)));
        self.check_list(ui, &self.cooling.checked);
        hint(ui, if all { "Медленнее этого «Тяга» их не крутит, поэтому в тихом режиме они не заглохнут." } else { "Остальные можно проверить позже, раздел «Проверка вентиляторов» ниже. Если было жарко, дайте ПК остыть." });
        if ui.button("Понятно").clicked() {
            self.cooling.checked.clear();
            // Кто не проверился сейчас, тот ждёт в своём разделе, а не напоминает о себе.
            if !self.cfg.skipped.iter().any(|x| x == "check") {
                self.cfg.skipped.push("check".into());
            }
        }
    }

    fn check_list(&self, ui: &mut Ui, ids: &[String]) {
        let p = pal(ui);
        for f in ids.iter().filter_map(|id| self.cfg.fans.get(id)) {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
            let (name, res) = r.split_left_right_at_fraction(0.5);
            cell(ui, name, &f.label, text(15.0), p.ink, Align::Min);
            let s = match f.max_rpm {
                None => "не проверен".into(),
                Some(_) if f.min < 1.0 => "не глохнет совсем".into(),
                Some(_) => format!("крутится от {:.0}%", f.min),
            };
            cell(ui, res, s, text(15.0), if f.max_rpm.is_some() { p.ink } else { p.muted }, Align::Max);
        }
    }

    /// Подключённые вентиляторы одного места.
    fn at_place(&self, place: Place) -> Vec<String> {
        let ok = |id: &str| self.cfg.fans.get(id).is_some_and(|f| f.seen && f.place == place);
        self.live.frame.controls.iter().filter(|c| ok(&c.id)).map(|c| c.id.clone()).collect()
    }

    /// Каналы карты, на которых есть вентиляторы.
    fn card(&self) -> Vec<String> {
        self.at_place(Place::Gpu)
    }

    fn start_placing(&mut self) {
        let on = |c: &&crate::hw::Control| self.cfg.fans.get(&c.id).is_some_and(|f| f.seen && f.place != Place::Gpu);
        let mut queue: Vec<String> = self.live.frame.controls.iter().filter(on).map(|c| c.id.clone()).collect();
        // Один канал крутит всю карту. Когда их два, достаточно показать первый: второму достанется остальное.
        let card = self.card();
        if card.iter().map(|id| self.cfg.fans[id].count()).sum::<usize>() > 1 {
            queue.extend(card.iter().take(card.len().saturating_sub(1)).cloned());
        }
        if let Some(id) = queue.first() {
            self.cooling.selected = Some(id.clone());
            self.cooling.placing = Some(Placing { queue, at: 0, again: std::time::Instant::now(), fresh: true });
        }
    }

    fn place_here(&mut self, id: &str, spot: case::Spot) {
        match spot {
            case::Spot::Card(i) => {
                let card = self.card();
                return self.cfg.claim(&card, id, i);
            }
            case::Spot::At(Place::Cpu) => self.cfg.set_cpu_fan(id),
            case::Spot::At(p) => self.cfg.put(id, p),
        }
        self.next_place();
    }

    fn next_place(&mut self) {
        let Some(p) = &mut self.cooling.placing else { return };
        p.at += 1;
        p.again = std::time::Instant::now();
        if let Some(id) = p.queue.get(p.at) {
            self.cooling.selected = Some(id.clone());
            return;
        }
        self.cooling.placing = None;
        self.placed();
        self.say("Готово, вентиляторы расставлены", false);
    }

    fn placed(&mut self) {
        if !self.cfg.skipped.iter().any(|x| x == "places") {
            self.cfg.skipped.push("places".into());
        }
    }

    fn place_fans(&mut self, ui: &mut Ui) {
        use std::time::{Duration, Instant};
        let Some(p) = &mut self.cooling.placing else { return };
        let (at, n) = (p.at + 1, p.queue.len());
        let id = p.queue[p.at].clone();
        if !self.cfg.fans.contains_key(&id) {
            return self.next_place();
        }
        let on = self.live.spinning.as_deref() == Some(&id);
        if on {
            p.again = Instant::now() + Duration::from_secs(5);
        } else if Instant::now() >= p.again {
            p.again = Instant::now() + Duration::from_secs(5);
            self.engine.send(Cmd::Spin(id.clone()));
        }
        let fresh = std::mem::take(&mut p.fresh);
        let title = ui.label(RichText::new(format!("Где он крутится? {at} из {n}")).font(bold(17.0)));
        if fresh {
            title.scroll_to_me(Some(Align::Center));
        }
        let state = if on { "Сейчас на полном ходу." } else { "Затихает, скоро разгонится снова." };
        if self.cfg.fans[&id].place == Place::Gpu {
            hint(ui, format!("Посмотрите на видеокарту: часть её вентиляторов то разгоняется, то стихает. Отметьте их на схеме или здесь, счёт от задней стенки. {state}"));
            self.card_spots(ui, &id);
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if primary(ui, "Готово").clicked() {
                    self.next_place();
                } else if ui.button("Прервать").clicked() {
                    self.cooling.placing = None;
                }
            });
            return;
        }
        hint(ui, format!("Загляните в корпус: один вентилятор то разгоняется, то стихает. Нажмите это место на схеме или здесь. {state}"));
        let mut hit = None;
        ui.horizontal_wrapped(|ui| {
            for pl in Place::BOARD {
                let name = match pl {
                    Place::Front => "Спереди",
                    Place::Top => "Сверху",
                    Place::Rear => "Сзади",
                    Place::Bottom => "Снизу",
                    _ => pl.name(),
                };
                if ui.button(name).clicked() {
                    hit = Some(pl);
                }
            }
        });
        if let Some(pl) = hit {
            return self.place_here(&id, case::Spot::At(pl));
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.button("Не вижу, дальше").clicked() {
                self.next_place();
            } else if ui.button("Прервать").clicked() {
                self.cooling.placing = None;
            }
        });
    }

    /// Какие вентиляторы карты крутит этот канал.
    fn card_spots(&mut self, ui: &mut Ui, id: &str) {
        let card = self.card();
        let n: usize = card.iter().map(|x| self.cfg.fans[x].count()).sum();
        if card.iter().any(|x| self.cfg.fans[x].spots == 0) {
            self.cfg.share_card(&card, n);
        }
        let mine = self.cfg.fans[id].spots;
        ui.horizontal(|ui| {
            for i in 0..n.min(3) {
                let (on, p) = (mine >> i & 1 == 1, pal(ui));
                let ink = if on { p.on_signal } else { p.ink };
                let b = Button::new(RichText::new((i + 1).to_string()).font(bold(16.0)).color(ink)).fill(if on { p.signal } else { p.panel }).min_size(vec2(44.0, 32.0));
                if ui.add(b).clicked() {
                    self.cfg.claim(&card, id, i);
                }
            }
        });
    }

    /// Сколько вентиляторов стоит на самом деле. Схема меняется сразу.
    fn layout(&mut self, ui: &mut Ui) {
        let (front, card) = (self.at_place(Place::Front), self.at_place(Place::Gpu));
        let sum = |app: &Self, ids: &[String]| ids.iter().map(|id| app.cfg.fans[id].count()).sum::<usize>();
        caption(ui, "Спереди в корпусе");
        let mut n = if front.is_empty() { self.cfg.hidden_front() } else { sum(self, &front) };
        if segmented(ui, "layout-front", &mut n, &[(0, "Нет"), (1, "1"), (2, "2"), (3, "3")], 15.0) {
            if front.is_empty() {
                self.cfg.front = Some(n as u8);
            }
            self.cfg.share_fans(&front, n);
        }
        if !card.is_empty() {
            caption(ui, "На видеокарте");
            let mut n = sum(self, &card);
            if segmented(ui, "layout-card", &mut n, &[(1, "1"), (2, "2"), (3, "3")], 15.0) {
                self.cfg.share_card(&card, n);
            }
        }
    }

    /// Передние часто сидят на разветвителе без датчика, и плата считает разъём пустым.
    fn find_front(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        caption(ui, "К какому разъёму подключены передние");
        hint(ui, "Плата их не видит, так бывает с разветвителем. Пробуйте разъёмы по очереди: вентиляторы 4 секунды крутятся быстро, потом 4 медленно.");
        let ok = |id: &str| self.cfg.fans.get(id).is_some_and(|f| !matches!(f.place, Place::Cpu | Place::Pump | Place::Gpu));
        let list: Vec<_> = self.live.frame.controls.iter().filter(|c| ok(&c.id)).cloned().collect();
        let n = self.cfg.hidden_front() as u8;
        for c in list {
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Это они").clicked() {
                    self.cfg.put(&c.id, Place::Front);
                    let f = self.cfg.fans.get_mut(&c.id).unwrap();
                    f.blind = !f.seen;
                    (f.seen, f.count) = (true, n.max(1));
                    self.cooling.finding = false;
                    self.cooling.selected = Some(c.id.clone());
                }
                let on = self.live.spinning.as_deref() == Some(&c.id);
                let free = self.live.spinning.is_none() && self.live.calibration.is_none();
                if ui.add_enabled(free, Button::new(if on { "Крутится" } else { "Проверить" })).clicked() {
                    self.engine.send(Cmd::Spin(c.id.clone()));
                }
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
                cell(ui, r, &c.name, if on { bold(15.0) } else { text(15.0) }, p.ink, Align::Min);
            });
        }
        if ui.button("Ни один не отозвался").on_hover_text("Значит, они питаются мимо платы. На схеме останутся, но управлять ими нельзя").clicked() {
            self.cooling.finding = false;
        }
    }

    /// Плата не сказала, где кулер процессора: помогаем найти его на слух.
    fn find_cpu_fan(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        ui.label(RichText::new("Где кулер процессора?").font(bold(17.0)));
        hint(ui, "Плата не подписала разъёмы. Раскрутите вентиляторы по очереди и посмотрите, какой из них стоит на радиаторе процессора.");
        for id in self.cfg.cpu_fan_suspects() {
            ui.allocate_ui_with_layout(vec2(ui.available_width(), 32.0), Layout::right_to_left(Align::Center), |ui| {
                if ui.button("Это он").clicked() {
                    self.cfg.set_cpu_fan(&id);
                    self.cooling.selected = Some(id.clone());
                }
                let on = self.live.spinning.as_deref() == Some(&id);
                if ui.add_enabled(!on, Button::new(if on { "Крутится" } else { "Раскрутить" })).clicked() {
                    self.cooling.selected = Some(id.clone());
                    self.engine.send(Cmd::Spin(id.clone()));
                }
                let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 32.0), Sense::hover());
                cell(ui, r, &self.cfg.fans[&id].label, if on { bold(15.0) } else { text(15.0) }, p.ink, Align::Min);
            });
        }
        if ui.button("Среди них его нет").clicked() {
            self.cfg.no_cpu_fan = true;
        }
    }

    fn offer_preset(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Вентиляторами управляет BIOS").font(bold(17.0)));
        hint(ui, "Включите «Баланс», и «Тяга» будет сама держать ПК прохладным без лишнего шума. Другие пресеты и возврат к BIOS вверху страницы.");
        match pair(ui, "Включить «Баланс»", "Оставить") {
            Some(true) => self.cfg.active = "balance".into(),
            Some(false) => self.cfg.skipped.push("preset".into()),
            None => {}
        }
    }

    fn offer_autostart(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Запускать вместе с Windows?").font(bold(17.0)));
        hint(ui, "Иначе после перезагрузки вентиляторами снова займётся BIOS. «Тяга» запустится тихо, значком у часов.");
        if self.act.busy() {
            ui.label("Включаю…");
            return;
        }
        match pair(ui, "Запускать", "Не надо") {
            Some(true) => self.act(ui.ctx(), "Автозапуск включён", || sys::set_autostart(true)),
            Some(false) => self.cfg.skipped.push("autostart".into()),
            None => {}
        }
    }

    // ---- Выбранный вентилятор

    /// Все вентиляторы и их скорость. Нажал и настраиваешь.
    fn fan_list(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let list: Vec<_> = self.live.frame.controls.iter().filter(|c| self.cfg.fans.get(&c.id).is_some_and(|f| f.seen)).cloned().collect();
        if list.is_empty() {
            return;
        }
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for c in list {
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
                let r = ui.interact(rect, Id::unique(("row", &c.id)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
                let on = self.cooling.selected.as_ref() == Some(&c.id);
                let label = &self.cfg.fans[&c.id].label;
                r.widget_info(|| WidgetInfo::selected(Role::Button, true, on, label));
                if on || r.hovered() {
                    ui.painter().rect_filled(rect, 4.0, if on { p.panel } else { p.panel.gamma_multiply(0.5) });
                }
                if on {
                    ui.painter().rect_filled(Rect::from_min_size(rect.min, vec2(4.0, rect.height())), 2.0, p.signal);
                }
                if r.has_focus() {
                    ui.painter().rect_stroke(rect, 4.0, Stroke::new(2.0, p.ink), StrokeKind::Inside);
                }
                let stuck = self.live.stalled.contains(&c.id);
                let speed = match c.rpm {
                    _ if stuck => "не крутится".into(),
                    _ if self.cfg.fans[&c.id].blind => "без датчика".into(),
                    None => "–".into(),
                    Some(v) if v < 1.0 => "стоит".into(),
                    Some(v) => format!("{:.0} об/мин", ease(ui, r.id.with("rpm"), v, 0.8)),
                };
                let pct = c.value.map_or("–".into(), |v| format!("{:.0}%", ease(ui, r.id.with("pct"), v, 0.8)));
                let row = rect.shrink2(vec2(12.0, 0.0));
                let (left, right) = row.split_left_right_at_x(row.right() - 52.0);
                let (name, mid) = left.split_left_right_at_x(left.right() - 92.0);
                cell(ui, name.with_max_x(name.right() - 6.0), label, if on { bold(16.0) } else { text(16.0) }, p.ink, Align::Min);
                cell(ui, mid, speed, text(15.0), if stuck { p.hot } else { p.ink }, Align::Max);
                cell(ui, right, pct, bold(15.0), p.muted, Align::Max);
                if r.clicked() {
                    self.cooling.selected = Some(c.id.clone());
                }
            }
        });
        ui.add_space(12.0);
    }

    fn inspector(&mut self, ui: &mut Ui) {
        self.fan_list(ui);
        self.todo(ui);
        let pi = self.shown_preset();
        match self.cooling.selected.clone() {
            None => {
                hint(ui, "Когда найдутся вентиляторы, здесь появятся их настройки.");
            }
            Some(id) => match self.live.frame.controls.iter().find(|c| c.id == id).cloned() {
                None => {
                    hint(ui, "Этот вентилятор сейчас не отвечает. Выберите другой на схеме.");
                }
                Some(ctl) => {
                    self.fan_now(ui, &ctl);
                    self.fan_mode(ui, &ctl, pi);
                    ui.add_space(8.0);
                    let place = self.cfg.fans[&id].place.name();
                    fold(ui, "fan", "Этот вентилятор", place, |ui| self.fan_setup(ui, &ctl, pi));
                }
            },
        }
        let ids = self.to_check();
        if !ids.is_empty() {
            let left = ids.iter().filter(|id| self.cfg.fans[*id].max_rpm.is_none()).count();
            let brief = if left == 0 { "все проверены".to_string() } else { format!("{} из {}", ids.len() - left, ids.len()) };
            fold(ui, "check", "Проверка вентиляторов", &brief, |ui| {
                hint(ui, "Находит самую тихую скорость, на которой каждый вентилятор ещё крутится. Ниже неё «Тяга» его не опустит.");
                self.check_list(ui, &ids);
                let b = Button::new(if left == 0 { "Проверить все заново" } else { "Проверить все вентиляторы" });
                if ui.add_enabled(self.live.calibration.is_none(), b).clicked() {
                    self.ask_check_all();
                }
            });
        }
        fold(ui, "layout", "Где какой вентилятор", "", |ui| {
            hint(ui, "«Тяга» прикинула сама. Если у вас не так, поправьте.");
            self.layout(ui);
            let free = self.live.calibration.is_none() && self.live.trial.is_none() && self.cooling.placing.is_none();
            if ui.add_enabled(free, Button::new("Показать, где какой")).on_hover_text("«Тяга» раскрутит вентиляторы по одному, а вы нажмёте на схеме, где крутится").clicked() {
                self.start_placing();
            }
            if self.cfg.hidden_front() == 0 {
                return;
            }
            if self.cooling.finding {
                ui.add_space(4.0);
                return self.find_front(ui);
            }
            hint(ui, "Обороты передних плата не видит. Если они на одном из её разъёмов, «Тяга» уже крутит их вместе с остальными корпусными.");
            if ui.button("Найти их разъём").on_hover_text("Чтобы видеть проценты и настраивать отдельно").clicked() {
                self.cooling.finding = true;
            }
        });
        if self.case_fans() > 0 {
            fold(ui, "trial", "Какой вентилятор помогает", "", |ui| {
                hint(ui, "«Тяга» под нагрузкой разгонит корпусные по одному и покажет, сколько градусов снимает каждый. Включите игру, стойте на одном месте или запустите тест.");
                let n = self.case_fans();
                hint(ui, format!("Займёт {} мин. Если станет слишком горячо, замер прервётся сам.", (n * 2 + 1) * 2));
                if ui.add_enabled(self.live.calibration.is_none() && self.live.trial.is_none(), Button::new("Начать замер")).clicked() {
                    self.engine.send(Cmd::Trial);
                }
            });
        }
        self.health(ui);
        self.preset_tools(ui, pi);
        self.empty_headers(ui);
    }

    fn case_fans(&self) -> usize {
        let case = |id: &str| self.cfg.fans.get(id).is_some_and(|f| f.seen && !matches!(f.place, Place::Cpu | Place::Pump | Place::Gpu));
        self.live.frame.controls.iter().filter(|c| case(&c.id)).count()
    }

    fn trial_progress(&mut self, ui: &mut Ui) {
        let Some((i, n, left)) = self.live.trial else { return };
        ui.label(RichText::new(format!("Замеряю пользу: {i} из {n}")).font(bold(17.0)));
        let all = (n * 2 + 1) as f32 * crate::trial::PHASE;
        check_meter(ui, 1.0 - left / all);
        hint(ui, format!("Осталось {} мин. Держите нагрузку ровной: оставайтесь в игре на одном месте.", (left / 60.0).ceil()));
        if ui.button("Остановить замер").clicked() {
            self.engine.send(Cmd::CancelTrial);
        }
    }

    fn trial_result(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let list = self.live.effects.clone().unwrap_or_default();
        ui.label(RichText::new("Сколько снимает каждый").font(bold(17.0)));
        for e in &list {
            let name = self.cfg.fans.get(&e.fan).map_or(e.fan.as_str(), |f| &f.label);
            ui.label(RichText::new(name).font(bold(15.0)));
            // Говорим только о том, что изменилось.
            let one = |s: &str, v: Option<f32>| v.filter(|v| *v <= -0.8).map(|v| format!("{s} холоднее на {:.0}°", -v));
            let mut line: Vec<String> = one("процессор", e.cpu).into_iter().chain(one("видеокарта", e.gpu)).collect();
            if line.is_empty() {
                line.push("почти не помогает".into());
            }
            ui.add(Label::new(RichText::new(line.join(", ")).size(15.0).color(if e.best() <= -0.8 { p.ink } else { p.muted })).wrap());
        }
        hint(ui, "Разница между 35% и 85% оборотов. Можно сразу поставить прибавку тем, кто помогает, и убавить тех, кто только шумит.");
        match pair(ui, "Настроить", "Закрыть") {
            Some(true) => {
                for e in &list {
                    if let Some(f) = self.cfg.fans.get_mut(&e.fan) {
                        f.trim = e.trim();
                    }
                }
                self.say("Прибавки поставлены, их видно у каждого вентилятора", false);
                self.engine.send(Cmd::ForgetEffects);
            }
            Some(false) => self.engine.send(Cmd::ForgetEffects),
            None => {}
        }
    }

    /// Не запылился ли ПК: сравнение с первой неделей при тех же ваттах и оборотах.
    fn health(&mut self, ui: &mut Ui) {
        let [cpu, gpu] = self.live.health;
        let dirty = |t: Option<Trend>| t.is_some_and(|t| t.delta >= DIRTY);
        let brief = match (cpu, gpu) {
            (None, None) => "собираю данные",
            _ if dirty(cpu) || dirty(gpu) => "пора почистить",
            _ => "в порядке",
        };
        fold(ui, "health", "Пыль и термопаста", brief, |ui| {
            for (name, t) in [("Процессор", cpu), ("Видеокарта", gpu)] {
                let s = match t {
                    None => "пока мало данных".into(),
                    Some(t) if t.delta >= 1.5 => format!("теплее на {:.0}° за {} нед.", t.delta, t.weeks),
                    Some(t) if t.delta <= -1.5 => format!("холоднее на {:.0}° за {} нед.", -t.delta, t.weeks),
                    Some(t) => format!("без изменений за {} нед.", t.weeks),
                };
                ui.label(format!("{name}: {s}"));
            }
            hint(ui, match (dirty(cpu), dirty(gpu)) {
                (true, true) => "Греется всё сразу. Обычно это пыль в фильтрах и радиаторах. Или в комнате стало заметно жарче.",
                (true, false) => "Греется только процессор. Почистите его радиатор, а если не поможет, замените термопасту.",
                (false, true) => "Греется только видеокарта. Почистите её радиатор и вентиляторы.",
                _ if cpu.is_none() && gpu.is_none() => "«Тяга» сравнивает температуру при одинаковых ваттах и оборотах. Первый ответ будет через две-три недели.",
                _ => "Сравнение с первой неделей при одинаковых ваттах и оборотах. Пара градусов бывает от погоды в комнате.",
            });
            if ui.button("Я почистил ПК").on_hover_text("Начать сравнение заново").clicked() {
                self.engine.send(Cmd::Cleaned);
                self.say("Начинаю сравнивать заново", false);
            }
        });
    }

    /// Имя и почему скорость такая.
    fn fan_now(&mut self, ui: &mut Ui, ctl: &crate::hw::Control) {
        let p = pal(ui);
        let id = &ctl.id;
        let fan = self.cfg.fans.get_mut(id).unwrap();
        ui.horizontal(|ui| {
            let field = Id::unique("fan-name");
            let r = ui.add(TextEdit::singleline(&mut fan.label).id(field).font(bold(20.0)).frame(Frame::NONE).desired_width(ui.available_width() - 36.0).char_limit(32).align(Align2::LEFT_CENTER));
            if !r.has_focus() && ui.add(Button::new("").frame(false).min_size(vec2(28.0, 28.0))).on_hover_text("Переименовать").clicked() {
                r.request_focus();
            }
            // Карандаш.
            if !r.has_focus() {
                let c = pos2(r.rect.right() + 8.0 + 14.0, r.rect.center().y);
                let at = |x: f32, y: f32| c + vec2(x, y);
                let ink = Stroke::new(1.5, p.muted);
                ui.painter().add(Shape::closed_line(vec![at(-6.0, 6.0), at(-5.0, 2.5), at(3.0, -5.5), at(5.5, -3.0), at(-2.5, 5.0)], ink));
            }
        });
        if !self.cfg.fans[id].seen {
            hint(ui, "Похоже, сюда ничего не подключено. Если вентилятор здесь есть, раскрутите его: «Тяга» увидит обороты и добавит его на схему.");
            self.spin_button(ui, id);
        } else if self.live.stalled.contains(id) {
            ui.add(Label::new(RichText::new("Команда есть, а оборотов нет. Проверьте провод и не мешает ли что-то лопастям. Остальные вентиляторы работают чуть быстрее.").color(p.hot)).wrap());
            if ui.button("Его больше нет").on_hover_text("Если вы вынули этот вентилятор. Вернёте, и он появится сам").clicked() {
                self.cfg.fans.get_mut(id).unwrap().seen = false;
                self.cooling.selected = None;
            }
        } else if self.live.spinning.as_deref() == Some(id) {
            ui.label("Раскручиваю, чтобы вы его узнали");
        } else if self.live.calibration.as_ref().is_some_and(|c| c.fan == *id) {
            ui.label("Идёт проверка");
        } else if let Some((why, _)) = self.live.why.get(id) {
            let bad = matches!(why, Why::NoSensor | Why::NoBios | Why::Fight | Why::Refused | Why::Panic);
            ui.add(Label::new(RichText::new(why.text()).color(if bad { p.hot } else { p.ink })).wrap());
        }
        if self.cfg.fans[id].seen && self.cfg.fans[id].blind {
            hint(ui, "Плата не видит его обороты, поэтому показываю только проценты.");
            if ui.button("Убрать со схемы").clicked() {
                let f = self.cfg.fans.get_mut(id).unwrap();
                (f.seen, f.blind) = (false, false);
                self.cooling.selected = None;
            }
        }
        ui.add_space(4.0);
    }

    fn fan_mode(&mut self, ui: &mut Ui, ctl: &crate::hw::Control, pi: usize) {
        let id = &ctl.id;
        let preset = &mut self.cfg.presets[pi];
        let mut mode = preset.mode(id).clone();
        let was = mode.clone();
        let mut k = kind(&mode);
        if segmented(ui, "mode", &mut k, &[(Kind::Smart, "Умный"), (Kind::Curve, "График"), (Kind::Fixed, "Ручной"), (Kind::Bios, "BIOS")], 15.0) {
            // Свой график не теряем, если человек просто посмотрел другой режим.
            let kept = &mut self.cooling.kept;
            kept.retain(|(pr, f, m)| !(*pr == preset.id && f == id && kind(m) == kind(&mode)));
            kept.push((preset.id.clone(), id.clone(), mode.clone()));
            let old = kept.iter().find(|(pr, f, m)| *pr == preset.id && f == id && kind(m) == k).map(|x| x.2.clone());
            mode = old.unwrap_or_else(|| match k {
                Kind::Smart => Mode::Smart,
                Kind::Curve => Mode::Curve(Curve::default()),
                Kind::Fixed => Mode::Fixed(ctl.value.unwrap_or(50.0).clamp(30.0, 100.0).round()),
                Kind::Bios => Mode::Bios,
            });
        }
        ui.add_space(2.0);
        let airy = self.cfg.fans.values().any(|f| f.seen && !matches!(f.place, Place::Cpu | Place::Pump | Place::Gpu));
        let fan = self.cfg.fans.get_mut(id).unwrap();
        match &mut mode {
            Mode::Bios => {
                hint(ui, "Скоростью управляет материнская плата или видеокарта, «Тяга» не вмешивается.");
            }
            Mode::Fixed(v) => {
                slide(ui, "Скорость", v, 0.0..=100.0, "%");
                if *v < fan.low() && !(*v < 1.0 && fan.can_stop) {
                    hint(ui, format!("Меньше {:.0}% этому вентилятору не задаём, поэтому будет {:.0}%.", fan.low(), fan.low()));
                } else {
                    hint(ui, "Всегда одна и та же. При перегреве «Тяга» всё равно даст полный ход.");
                }
            }
            Mode::Curve(c) => {
                let t = self.live.inputs.pick(&c.source, fan.place, &self.live.frame);
                charts::curve_editor(ui, &mut c.points, t.map(|t| (t, ctl.value.unwrap_or(0.0))), fan.low());
                hint(ui, "Тяните точки. Двойной щелчок добавляет точку, правый удаляет.");
                caption(ui, "По какой температуре");
                source_combo(ui, &mut c.source, fan.place, &self.live);
            }
            Mode::Smart => {
                slide_from(ui, "Этот вентилятор", &mut fan.trim, -20.0..=40.0, Some(0.0), |v| match v {
                    0.0 => "как подберёт «Тяга»".into(),
                    v if v < 0.0 => format!("тише на {:.0}%", -v),
                    v => format!("быстрее на {v:.0}%"),
                });
                hint(ui, "Нужна точная скорость? Включите «Ручной».");
                ui.add_space(6.0);
                caption(ui, &format!("Для всех умных в «{}»", preset.name));
                let s = &mut preset.smart;
                slide(ui, "Держать температуру", &mut s.target, 45.0..=85.0, "°");
                ends(ui, "прохладнее, но громче", "теплее, но тише");
                if airy {
                    let mut air = (s.air * 100.0).round();
                    if slide(ui, "Продув корпуса", &mut air, 0.0..=100.0, "%") {
                        s.air = air / 100.0;
                    }
                    ends(ui, "тише", "меньше жара в корпусе");
                }
                let paces = [(0.2, "Спокойно"), (0.5, "Средне"), (0.85, "Быстро")];
                let mut pace = paces.iter().min_by(|a, b| (a.0 - s.response).abs().total_cmp(&(b.0 - s.response).abs())).unwrap().0;
                let word = paces.iter().find(|x| x.0 == pace).unwrap().1.to_lowercase();
                let known = self.live.why.get(id).map_or(0, |w| w.1);
                fold(ui, "limits", "Пределы", &format!("{:.0}–{:.0}%, {word}", s.min, s.max), |ui| {
                    slide(ui, "Обороты не ниже", &mut s.min, 0.0..=60.0, "%");
                    slide(ui, "Обороты не выше", &mut s.max, 30.0..=100.0, "%");
                    s.min = s.min.min(s.max - 5.0);
                    hint(ui, "При перегреве верхний предел снимается сам.");
                    caption(ui, "Как быстро разгоняться");
                    if segmented(ui, "pace", &mut pace, &paces, 15.0) {
                        s.response = pace;
                    }
                    hint(ui, "«Спокойно» не замечает скачок от открытой вкладки, «Быстро» разгоняется сразу.");
                    hint(ui, match known {
                        0 => "Пока учится: запоминает, каких оборотов хватает при разной нагрузке.".to_string(),
                        n => format!("Изучил {n} из 12 уровней нагрузки вашего ПК, на них встаёт сразу."),
                    });
                });
            }
        }
        if mode != was {
            preset.fans.insert(id.clone(), mode.clone());
        }
        // Кнопка нужна, только когда у кого-то режим другой.
        let own = self.live.frame.controls.iter().filter(|c| self.cfg.fans.get(&c.id).is_some_and(|f| f.seen) && *preset.mode(&c.id) != mode).count();
        if own > 0 && ui.button("Такой же режим всем вентиляторам").clicked() {
            let name = preset.name.clone();
            let id = preset.id.clone();
            self.ask("Дать всем такой же режим?", format!("Вентиляторов, у которых в «{name}» сейчас другой режим: {own}. Он заменится этим."), "Заменить", move |app, _| {
                if let Some(pr) = app.cfg.presets.iter_mut().find(|p| p.id == id) {
                    pr.fans.clear();
                    pr.default_mode = mode;
                }
            });
        }
    }

    fn spin_button(&mut self, ui: &mut Ui, id: &str) {
        let free = self.live.spinning.is_none() && self.live.calibration.is_none();
        if ui.add_enabled(free, Button::new("Раскрутить на пару секунд")).on_hover_text("Чтобы узнать на слух, какой это вентилятор").clicked() {
            self.engine.send(Cmd::Spin(id.to_string()));
        }
    }

    fn fan_setup(&mut self, ui: &mut Ui, ctl: &crate::hw::Control, pi: usize) {
        let id = &ctl.id;
        let bios = *self.cfg.presets[pi].mode(id) == Mode::Bios;
        if ctl.is_gpu() {
            let card = self.card();
            if card.len() > 1 && card.contains(id) {
                caption(ui, "Какие вентиляторы карты он крутит");
                self.card_spots(ui, id);
                hint(ui, "Считая от задней стенки, где разъёмы для монитора. Отмеченные вместе крутятся вместе.");
            }
            self.spin_button(ui, id);
        } else {
            caption(ui, "Где стоит");
            let was = self.cfg.fans[id].place;
            let mut place = was;
            ComboBox::from_id_salt("place").width(ui.available_width()).selected_text(place.name()).show_ui(ui, |ui| {
                for pl in Place::BOARD {
                    ui.selectable_value(&mut place, pl, pl.name());
                }
            });
            if place == Place::Cpu && was != place {
                self.cfg.set_cpu_fan(id);
            } else if was != place {
                self.cfg.put(id, place);
            }
            let fan = self.cfg.fans.get_mut(id).unwrap();
            if fan.place == Place::Pump {
                hint(ui, format!("Помпа не опускается ниже {:.0}%, иначе процессор перегреется.", fan.low()));
                return self.spin_button(ui, id);
            }
            if fan.seen {
                caption(ui, "Сколько вентиляторов на этом разъёме");
                let mut n = fan.count();
                if segmented(ui, "fan-count", &mut n, &[(1, "1"), (2, "2"), (3, "3")], 15.0) {
                    fan.count = n as u8;
                }
                self.spin_button(ui, id);
            }
        }
        let fan = self.cfg.fans.get_mut(id).unwrap();
        ui.add_space(4.0);
        switch(ui, &mut fan.can_stop, "Останавливать в простое", "Когда прохладно, встаёт совсем. Потеплеет, включится сам. Работает в режиме «Умный».");

        ui.add_space(6.0);
        caption(ui, "Самая тихая скорость");
        match self.live.calibration.clone() {
            Some(c) if c.fan == *id && self.live.calib_queue.is_none() => {
                check_meter(ui, c.progress);
                self.check_now(ui, &c);
                if ui.button("Остановить проверку").clicked() {
                    self.engine.send(Cmd::CancelCalibration);
                }
            }
            busy => {
                let fan = &self.cfg.fans[id];
                if let Some(m) = fan.max_rpm {
                    range_bar(ui, fan.min, ctl.value.unwrap_or(0.0));
                    let from = if fan.min < 1.0 { "Не глохнет даже на самом малом ходу".into() } else { format!("Крутится от {:.0}%, ниже глохнет", fan.min) };
                    hint(ui, format!("{from}. На полном ходу {m:.0} об/мин. «Тяга» держит не меньше {:.0}%.", fan.low()));
                } else {
                    hint(ui, format!("Неизвестна, поэтому «Тяга» держит не меньше {:.0}%. Проверка разгонит вентилятор и замедлит до остановки, это около минуты.", fan.low()));
                }
                let b = Button::new(if fan.max_rpm.is_some() { "Проверить его заново" } else { "Проверить только его" });
                if ui.add_enabled(busy.is_none() && fan.seen && !fan.blind, b).clicked() {
                    let (id, label) = (id.clone(), fan.label.clone());
                    self.ask(
                        format!("Проверить «{label}»?"),
                        "Вентилятор разгонится и ненадолго остановится. Если к этому разъёму подключена помпа водяного охлаждения, нажмите «Отмена» и укажите в «Где стоит» «Помпа СЖО».",
                        "Проверить",
                        move |app, _| app.engine.send(Cmd::Calibrate(id)),
                    );
                }
            }
        }

        ui.add_space(6.0);
        caption(ui, "Если гудит");
        let fan = self.cfg.fans.get_mut(id).unwrap();
        let now = ctl.value.unwrap_or(0.0);
        if let Some((lo, hi)) = &mut fan.avoid {
            ui.label(format!("Проскакиваю {lo:.0}–{hi:.0}%"));
            slide(ui, "Гул начинается", lo, 20.0..=95.0, "%");
            slide(ui, "Гул проходит", hi, 25.0..=100.0, "%");
            *hi = hi.max(*lo + 3.0).min(100.0);
            hint(ui, if bios { "Сейчас не действует: скоростью управляет BIOS." } else { "Всё ещё гудит? Раздвиньте границы." });
            if ui.button("Не проскакивать").clicked() {
                fan.avoid = None;
            }
        } else {
            hint(ui, "Бывает, что гул слышен только на одной скорости. Услышите его, нажмите кнопку: «Тяга» запомнит эту скорость и будет её проскакивать.");
            let can = !bios && (5.0..95.0).contains(&now) && ctl.rpm != Some(0.0);
            let b = ui.add_enabled(can, Button::new(if can { format!("Гудит сейчас, на {now:.0}%") } else { "Гудит сейчас".into() }));
            if b.on_disabled_hover_text(if bios { "Скоростью управляет BIOS, «Тяга» не может её обойти" } else { "Вентилятор стоит или идёт на полном ходу" }).clicked() {
                fan.avoid = Some(hum_around(now));
            }
        }
    }

    fn empty_headers(&mut self, ui: &mut Ui) {
        let empty: Vec<_> = self.live.frame.controls.iter().filter(|c| self.cfg.fans.get(&c.id).is_some_and(|f| !f.seen)).cloned().collect();
        if empty.is_empty() {
            return;
        }
        fold(ui, "empty", "Свободные разъёмы", &empty.len().to_string(), |ui| {
            hint(ui, "Разъёмы на плате, к которым, похоже, ничего не подключено. Если вентилятор там есть, а на схеме его нет, нажмите на разъём.");
            ui.horizontal_wrapped(|ui| {
                for c in empty {
                    if ui.selectable_label(self.cooling.selected.as_deref() == Some(&c.id), &c.name).clicked() {
                        self.cooling.selected = Some(c.id);
                    }
                }
            });
        });
    }

    pub(super) fn preset_tools(&mut self, ui: &mut Ui, pi: usize) {
        let pr = &self.cfg.presets[pi];
        let (title, stock) = (format!("Пресет «{}»", pr.name), Preset::builtin().into_iter().find(|b| b.id == pr.id));
        let brief = match &stock {
            Some(b) if b == pr => "",
            Some(_) => "изменён",
            None => "ваш",
        };
        fold(ui, "preset", &title, brief, |ui| {
            let plans = self.pages.plans(ui.ctx());
            let pr = &mut self.cfg.presets[pi];
            let same = "Не менять";
            caption(ui, "План питания Windows");
            let name = pr.power_plan.as_ref().and_then(|g| plans.iter().find(|p| p.guid == *g)).map_or(same, |p| &p.name);
            ComboBox::from_id_salt("plan").width(ui.available_width()).selected_text(name).show_ui(ui, |ui| {
                ui.selectable_value(&mut pr.power_plan, None, same);
                for p in &plans {
                    ui.selectable_value(&mut pr.power_plan, Some(p.guid.clone()), &p.name);
                }
            });
            let own = "Как на странице «Энергия»";
            caption(ui, "Экономия энергии");
            ComboBox::from_id_salt("eco").width(ui.available_width()).selected_text(pr.eco.map_or(own, |m| m.name())).show_ui(ui, |ui| {
                ui.selectable_value(&mut pr.eco, None, own);
                for m in EcoMode::ALL {
                    ui.selectable_value(&mut pr.eco, Some(m), m.name());
                }
            });
            hint(ui, format!("Включаются вместе с «{}».", pr.name));
            let (id, name) = (pr.id.clone(), pr.name.clone());
            if let Some(b) = stock {
                if *pr != b && ui.button("Вернуть как было").on_hover_text("Заводские настройки этого пресета").clicked() {
                    self.ask(format!("Вернуть «{name}» как было?"), "Режимы, графики и пределы этого пресета станут заводскими.", "Вернуть", move |app, _| {
                        if let Some(pr) = app.cfg.presets.iter_mut().find(|p| p.id == id) {
                            *pr = b;
                        }
                    });
                }
                return;
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(self.cooling.rename.is_none(), Button::new("Переименовать")).clicked() {
                    self.cooling.rename = Some(name.clone());
                }
                if ui.button("Удалить").clicked() {
                    self.ask(format!("Удалить пресет «{name}»?"), "Его графики и настройки пропадут.", "Удалить", move |app, _| {
                        let c = &mut app.cfg;
                        c.presets.retain(|p| p.id != id);
                        c.app_rules.retain(|r| r.preset != id);
                        if c.night.preset == id {
                            c.night.preset = "quiet".into();
                        }
                        if c.active == id {
                            c.active = "balance".into();
                        }
                    });
                }
            });
        });
    }
}

fn kind(m: &Mode) -> Kind {
    match m {
        Mode::Smart => Kind::Smart,
        Mode::Curve(_) => Kind::Curve,
        Mode::Fixed(_) => Kind::Fixed,
        Mode::Bios => Kind::Bios,
    }
}

/// Пресет одной строкой: что он сделает с шумом и температурой.
fn about(p: &Preset) -> String {
    if p.fans.values().any(|m| *m != p.default_mode) {
        return "У вентиляторов в этом пресете разные режимы.".into();
    }
    match &p.default_mode {
        Mode::Smart => format!("Держит {:.0}° на самых тихих оборотах, без нужды не поднимает их выше {:.0}%.", p.smart.target, p.smart.max),
        Mode::Fixed(v) => format!("Все вентиляторы всегда на {v:.0}%."),
        Mode::Curve(_) => "Скорость идёт за температурой по вашему графику.".into(),
        Mode::Bios => "Вентиляторами управляет BIOS, «Тяга» только показывает.".into(),
    }
}

/// Дело, которое стоит сделать сейчас, наверху панели.
fn block(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    Frame::new().fill(pal(ui).panel).corner_radius(6.0).inner_margin(12.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        add(ui);
    });
    ui.add_space(10.0);
}

/// Главная кнопка и отказ рядом. `Some(true)`: согласился.
fn pair(ui: &mut Ui, yes: &str, no: &str) -> Option<bool> {
    ui.add_space(2.0);
    ui.horizontal(|ui| {
        let yes = primary(ui, yes).clicked().then_some(true);
        yes.or(ui.button(no).clicked().then_some(false))
    })
    .inner
}

fn caption(ui: &mut Ui, s: &str) {
    ui.label(RichText::new(s).font(bold(15.0)));
}

/// Что значат края ползунка.
fn ends(ui: &mut Ui, left: &str, right: &str) {
    ui.add_space(-8.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 16.0), Sense::hover());
    let muted = pal(ui).muted;
    cell(ui, r, left, text(14.0), muted, Align::Min);
    cell(ui, r, right, text(14.0), muted, Align::Max);
}

fn check_meter(ui: &mut Ui, k: f32) {
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 8.0), Sense::hover());
    let k = ease(ui, Id::unique("check-meter"), k, 0.8);
    meter(ui, r, k, pal(ui).ink);
}

/// Где вентилятор стоит, где крутится и где он сейчас.
fn range_bar(ui: &mut Ui, min: f32, now: f32) {
    let p = pal(ui);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 18.0), Sense::hover());
    let bar = Rect::from_min_max(pos2(r.left() + 6.0, r.center().y - 3.0), pos2(r.right() - 6.0, r.center().y + 3.0));
    let x = |v: f32| remap_clamp(v, 0.0..=100.0, bar.x_range());
    ui.painter().rect_filled(bar, 3.0, p.line);
    ui.painter().rect_filled(Rect::from_min_max(pos2(x(min), bar.top()), bar.max), 3.0, p.ink);
    let now = ease(ui, Id::unique("range-now"), now, 0.8);
    ui.painter().rect(Rect::from_center_size(pos2(x(now), bar.center().y), vec2(6.0, 16.0)), 2.0, p.signal, Stroke::new(1.5, p.ink), StrokeKind::Middle);
}

/// Проверка одного вентилятора занимает около 50 секунд.
fn minutes(fans: f32) -> String {
    match (fans * 50.0 / 60.0).ceil() as u32 {
        0 | 1 => "около минуты".into(),
        n => format!("около {n} мин"),
    }
}

/// Полоса вокруг скорости, на которой человек услышал гул.
fn hum_around(now: f32) -> (f32, f32) {
    let lo = (now - 4.0).round().clamp(20.0, 92.0);
    (lo, (now + 4.0).round().clamp(lo + 3.0, 100.0))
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
    ComboBox::from_id_salt("source").width(ui.available_width()).selected_text(name(src)).show_ui(ui, |ui| {
        for s in [Source::Auto, Source::Cpu, Source::Gpu, Source::Hottest] {
            let n = name(&s);
            ui.selectable_value(src, s, n);
        }
        for (s, v) in live.frame.temps() {
            ui.selectable_value(src, Source::Sensor(s.id.clone()), format!("{}, {v:.0}° ({})", s.name, s.hw));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hum_band_contains_what_was_heard() {
        for now in [6.0, 20.0, 43.0, 97.0, 100.0] {
            let (lo, hi) = hum_around(now);
            assert!((20.0..=95.0).contains(&lo) && hi <= 100.0 && hi - lo >= 3.0, "{now}");
            assert!(now < 20.0 || (lo <= now && now <= hi), "{now}");
        }
    }

    #[test]
    fn check_time_is_human() {
        assert_eq!(minutes(1.0), "около минуты");
        assert_eq!(minutes(4.0), "около 4 мин");
    }
}
