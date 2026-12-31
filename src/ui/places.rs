//! Где какой вентилятор. Никакого мастера: нажал на вентилятор, выбрал разъём, услышал, он ли это.
use super::cooling::{caption, spin_hint};
use super::*;
use crate::config::Place;

impl App {
    /// Каналы карты, на которых есть вентиляторы.
    pub(super) fn card(&self) -> Vec<String> {
        let ok = |id: &str| self.cfg.fans.get(id).is_some_and(|f| f.seen && f.place == Place::Gpu);
        self.live.frame.controls.iter().filter(|c| ok(&c.id)).map(|c| c.id.clone()).collect()
    }

    /// Место, на которое нажали на схеме. Выбрали строку в списке, значит первое место этого разъёма.
    pub(super) fn picked_seat(&self) -> Option<usize> {
        let id = self.cooling.selected.as_deref()?;
        let here = |i: &usize| self.cfg.seats.get(*i).is_some_and(|s| s.by.as_deref() == Some(id));
        self.cooling.case.picked.get().filter(here).or_else(|| (0..self.cfg.seats.len()).find(here)).or_else(|| self.orphan_seat(id))
    }

    /// Разъёмы платы кнопками. Нажал, вентилятор привязан, а разъём раскрутился: сразу слышно, тот ли.
    pub(super) fn headers(&mut self, ui: &mut Ui, seat: usize) {
        let now = self.cfg.seats[seat].by.clone();
        caption(ui, "На каком разъёме этот вентилятор");
        let list: Vec<_> = self.live.frame.controls.iter().filter(|c| !c.is_gpu()).cloned().collect();
        let free = !self.testing();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for (i, c) in list.iter().enumerate() {
                let on = now.as_ref() == Some(&c.id);
                let p = pal(ui);
                let rpm = c.rpm.filter(|r| *r > 50.0 || self.cfg.sighted(&c.id));
                let ink = if on { p.on_signal } else { p.ink };
                let mut job = text::LayoutJob::default();
                job.append(&(i + 1).to_string(), 0.0, TextFormat::simple(bold(16.0), ink));
                job.append(&rpm.map_or("нет датчика".into(), |r| format!("{r:.0} об/мин")), 6.0, TextFormat::simple(text(13.0), if on { ink } else { p.muted }));
                let b = Button::new(job).fill(if on { p.signal } else { p.panel }).min_size(vec2(97.0, 32.0));
                let r = ui.add_enabled(free, b).on_hover_text(self.cfg.fans.get(&c.id).map_or("", |f| &f.label));
                if r.clicked() {
                    if !on {
                        self.cfg.bind(seat, Some(&c.id));
                    }
                    self.cooling.selected = Some(c.id.clone());
                    self.cooling.case.picked.set(Some(seat));
                    self.engine.send(Cmd::Spin(c.id.clone()));
                }
            }
        });
        let spinning = self.live.spinning.is_some() && self.live.spinning == now;
        hint(ui, if spinning { "Раскручиваю. Разогнался этот? Отлично, готово. Другой? Нажмите следующий разъём." } else { "Нажмите разъём, и он раскрутится. Разогнался этот вентилятор, значит, угадали." });
        if now.as_ref().is_some_and(|id| !self.cfg.sighted(id)) {
            hint(ui, "На этом разъёме плата не видит обороты, поэтому вместо них проценты. Если вентилятор сидит на разветвителе с другими, выберите их разъём.");
        }
    }

    /// Вентилятор, который пока никто не крутит.
    pub(super) fn orphan(&mut self, ui: &mut Ui, seat: usize) {
        let place = self.cfg.seats[seat].place;
        ui.label(RichText::new(place.name()).font(bold(20.0)));
        let cooler = place == Place::Cpu;
        if cooler && self.cfg.cooler_apart {
            hint(ui, "Поиск показал, что он питается мимо разъёмов платы. Это не страшно, если он крутится.");
        } else {
            hint(ui, "Ещё не знаю, на каком он разъёме. Выберите, и появятся скорость и настройки.");
        }
        ui.add_space(4.0);
        self.headers(ui, seat);
        if cooler && ui.add_enabled(!self.testing(), Button::new("Найти по температуре")).on_hover_text("Без вас, 5–10 минут").clicked() {
            self.engine.send(Cmd::Seek);
        }
    }

    /// Разъём крутит вентилятор, а какой, неизвестно.
    pub(super) fn stray(&mut self, ui: &mut Ui, id: &str) {
        caption(ui, "Где он стоит");
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for (place, name) in [(Place::Cpu, "На кулере"), (Place::Front, "Спереди"), (Place::Rear, "Сзади"), (Place::Top, "Сверху"), (Place::Bottom, "Снизу")] {
                if ui.button(name).clicked() {
                    self.cfg.seat_header(id, place);
                }
            }
        });
        spin_hint(ui);
    }

    /// Сколько чего стоит в корпусе. Схема меняется сразу.
    pub(super) fn case_parts(&mut self, ui: &mut Ui) {
        hint(ui, "Поставьте как у вас, схема изменится сразу.");
        caption(ui, "Охлаждение процессора");
        let mut water = self.cfg.water();
        if segmented(ui, "place-water", &mut water, &[(false, "Башня"), (true, "Водянка")], 15.0) {
            self.cfg.set_water(water);
        }
        let rows = [
            (if water { "На радиаторе" } else { "На башне" }, Place::Cpu, 1..=3),
            ("Спереди", Place::Front, 0..=3),
            ("Сзади", Place::Rear, 0..=2),
            ("Сверху", Place::Top, 0..=3),
            ("Снизу", Place::Bottom, 0..=3),
        ];
        let words = ["Нет", "1", "2", "3"];
        for (name, place, range) in rows {
            let mut n = self.cfg.seats_at(place);
            let opts: Vec<(usize, &str)> = range.map(|i| (i, words[i])).collect();
            if line(ui, name, |ui| segmented(ui, &format!("place-{name}"), &mut n, &opts, 15.0)) {
                self.cfg.set_seats(place, n);
            }
        }
        let card = self.card();
        if !card.is_empty() {
            let mut n = card.iter().map(|id| self.cfg.fans[id].count()).sum::<usize>();
            if line(ui, "На видеокарте", |ui| segmented(ui, "place-card", &mut n, &[(1, "1"), (2, "2"), (3, "3")], 15.0)) {
                self.cfg.share_card(&card, n);
            }
        }
    }

    /// Какие вентиляторы карты крутит этот канал.
    pub(super) fn card_spots(&mut self, ui: &mut Ui, id: &str) {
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
}

/// Подпись слева, выбор справа.
fn line(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui) -> bool) -> bool {
    ui.horizontal(|ui| {
        let (r, _) = ui.allocate_exact_size(vec2(118.0, 32.0), Sense::hover());
        cell(ui, r, name, text(16.0), pal(ui).ink, Align::Min);
        add(ui)
    })
    .inner
}
