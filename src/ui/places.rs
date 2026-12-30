//! Мастер «Где какой вентилятор»: сначала человек говорит, что стоит в корпусе, потом «Тяга» крутит
//! разъёмы по одному, а он отмечает на схеме всех, кто откликнулся.
use super::cooling::{block, caption, pair};
use super::*;
use crate::config::{Place, Seat};
use std::collections::HashMap;

/// Отдых между разгонами: разгон из тишины заметнее, чем ровный гул.
const REST: Duration = Duration::from_secs(5);

pub struct Placing {
    stage: Stage,
    queue: Vec<String>,
    /// Разъёмы без датчика уже добавлены в очередь.
    deep: bool,
    again: Instant,
    /// Как было до начала, чтобы «Отмена» ничего не испортила.
    seats: Vec<Seat>,
    loose: Vec<String>,
    spots: HashMap<String, u8>,
    /// Кулер не откликнулся ни на один разъём. Крутится ли он вообще, видит только человек.
    cooler: Option<bool>,
}

#[derive(Clone, Copy, PartialEq)]
enum Stage {
    Count,
    Spin(usize),
    Done,
}

impl Placing {
    pub fn asked(&self) -> Option<&str> {
        match self.stage {
            Stage::Spin(i) => self.queue.get(i).map(String::as_str),
            _ => None,
        }
    }
}

fn step(ui: &mut Ui, n: &str, title: &str) {
    ui.label(RichText::new(title).font(bold(20.0)));
    hint(ui, n);
    ui.add_space(6.0);
}

impl App {
    /// Каналы карты, на которых есть вентиляторы.
    pub(super) fn card(&self) -> Vec<String> {
        let ok = |id: &str| self.cfg.fans.get(id).is_some_and(|f| f.seen && f.place == Place::Gpu);
        self.live.frame.controls.iter().filter(|c| ok(&c.id)).map(|c| c.id.clone()).collect()
    }

    fn headers(&self, seen: bool) -> Vec<String> {
        let ok = |c: &&crate::hw::Control| !c.is_gpu() && self.cfg.fans.get(&c.id).is_some_and(|f| (f.seen && !f.blind) == seen);
        self.live.frame.controls.iter().filter(ok).map(|c| c.id.clone()).collect()
    }

    pub(super) fn offer_placing(&mut self, ui: &mut Ui) {
        block(ui, |ui| {
            let lost = self.cfg.seats.iter().any(|s| s.place == Place::Cpu && s.by.is_none());
            ui.label(RichText::new(if lost { "Кто крутит кулер процессора?" } else { "Сверим вентиляторы?" }).font(bold(17.0)));
            hint(ui, "Плата не говорит, какой вентилятор на каком разъёме. «Тяга» раскрутит разъёмы по одному, а вы отметите на схеме, кто разогнался. Нужно видеть вентиляторы, займёт пару минут.");
            match pair(ui, "Начать", "Не сейчас") {
                Some(true) => self.start_placing(),
                Some(false) => self.cfg.skipped.push("seats".into()),
                None => {}
            }
        });
    }

    pub(super) fn start_placing(&mut self) {
        let spots = self.card().into_iter().map(|id| (id.clone(), self.cfg.fans[&id].spots)).collect();
        self.cooling.placing =
            Some(Placing { stage: Stage::Count, queue: vec![], deep: false, again: Instant::now(), seats: self.cfg.seats.clone(), loose: self.cfg.loose.clone(), spots, cooler: None });
    }

    fn cancel_placing(&mut self) {
        let Some(p) = self.cooling.placing.take() else { return };
        for (id, spots) in p.spots {
            if let Some(f) = self.cfg.fans.get_mut(&id) {
                f.spots = spots;
            }
        }
        self.cfg.restore_seats(p.seats, p.loose);
    }

    /// Пока мастер открыт, вся панель его: рядом нет ничего, что отвлекает.
    pub(super) fn place_fans(&mut self, ui: &mut Ui) {
        if self.live.calibration.is_some() || self.live.trial.is_some() || self.live.link != crate::hw::Link::Ok {
            return self.cancel_placing();
        }
        let Some(p) = &self.cooling.placing else { return };
        match p.stage {
            Stage::Count => self.count_fans(ui),
            Stage::Spin(i) => self.spin_step(ui, i),
            Stage::Done => self.placing_done(ui),
        }
    }

    fn count_fans(&mut self, ui: &mut Ui) {
        step(ui, "Шаг 1 из 2. Загляните через стекло и посчитайте. Схема слева меняется сразу.", "Что стоит в корпусе?");
        caption(ui, "Охлаждение процессора");
        let mut water = self.cfg.water();
        if segmented(ui, "place-water", &mut water, &[(false, "Башня с вентилятором"), (true, "Водянка")], 15.0) {
            self.cfg.set_water(water);
        }
        let rows = [
            (if water { "На радиаторе" } else { "На башне" }, Place::Cpu, 1..=3),
            ("Спереди в корпусе", Place::Front, 0..=3),
            ("Сзади", Place::Rear, 0..=2),
            ("Сверху", Place::Top, 0..=3),
            ("Снизу", Place::Bottom, 0..=3),
        ];
        for (name, place, range) in rows {
            caption(ui, name);
            let mut n = self.cfg.seats_at(place);
            let words = ["Нет", "1", "2", "3"];
            let opts: Vec<(usize, &str)> = range.map(|i| (i, words[i])).collect();
            if segmented(ui, &format!("place-{name}"), &mut n, &opts, 15.0) {
                self.cfg.set_seats(place, n);
            }
        }
        let card = self.card();
        if !card.is_empty() {
            caption(ui, "На видеокарте");
            let mut n = card.iter().map(|id| self.cfg.fans[id].count()).sum::<usize>();
            if segmented(ui, "place-card", &mut n, &[(1, "1"), (2, "2"), (3, "3")], 15.0) {
                self.cfg.share_card(&card, n);
            }
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if primary(ui, "Дальше").clicked() {
                self.begin_spins();
            } else if ui.button("Отмена").clicked() {
                self.cancel_placing();
            }
        });
    }

    fn begin_spins(&mut self) {
        let mut queue = self.headers(true);
        // Прежние догадки стираем: отмечать легче с чистого листа, чем искать в них ошибку.
        self.cfg.unplug(&queue);
        // Один канал крутит всю карту. Когда их два, достаточно показать первый: второму достанется остальное.
        let card = self.card();
        if card.iter().map(|id| self.cfg.fans[id].count()).sum::<usize>() > 1 {
            queue.extend(card.iter().take(card.len().saturating_sub(1)).cloned());
        }
        if let Some(p) = &mut self.cooling.placing {
            (p.queue, p.deep) = (queue, false);
        }
        self.go_to(0);
    }

    fn go_to(&mut self, i: usize) {
        let orphans = self.cfg.seats.iter().any(|s| s.by.is_none());
        let blind = self.headers(false);
        let Some(p) = &mut self.cooling.placing else { return };
        if i >= p.queue.len() && !p.deep && orphans {
            // Кто-то не откликнулся: пробуем разъёмы, на которых плата не видит оборотов.
            p.deep = true;
            p.queue.extend(blind);
        }
        p.again = Instant::now();
        p.cooler = None;
        p.stage = if i < p.queue.len() && (orphans || !p.deep) { Stage::Spin(i) } else { Stage::Done };
        self.cooling.selected = p.asked().map(String::from).or(self.cooling.selected.take());
        if p.stage == Stage::Done && !self.cfg.skipped.iter().any(|x| x == "seats") {
            self.cfg.skipped.push("seats".into());
        }
    }

    fn spin_step(&mut self, ui: &mut Ui, i: usize) {
        let p = self.cooling.placing.as_mut().unwrap();
        let (id, n) = (p.queue[i].clone(), p.queue.len());
        let Some(fan) = self.cfg.fans.get(&id) else { return self.go_to(i + 1) };
        let (card, blind) = (fan.place == Place::Gpu, !fan.seen || fan.blind);
        let on = self.live.spinning.as_deref() == Some(&id);
        if on {
            p.again = Instant::now() + REST;
        } else if Instant::now() >= p.again {
            p.again = Instant::now() + REST;
            self.engine.send(Cmd::Spin(id.clone()));
        }
        step(ui, &format!("Шаг 2 из 2. Разъём {} из {n}.", i + 1), "Кто разогнался?");
        ui.add(Label::new(RichText::new(if on { "Сейчас крутится на полном ходу" } else { "Стихает, скоро разгонится снова" }).font(bold(16.0))).wrap());
        ui.add_space(4.0);
        if card {
            hint(ui, "Теперь видеокарта. Отметьте на схеме те её вентиляторы, которые разгоняются. Счёт от задней стенки.");
            self.card_spots(ui, &id);
        } else {
            hint(ui, "Нажмите на схеме каждый вентилятор, который то разгоняется, то стихает. Если их несколько, отметьте всех: на одном проводе бывают и кулер, и передние.");
            if blind {
                hint(ui, "На этом разъёме плата не видит оборотов. Чаще всего он пустой, но проверить стоит: кого-то мы ещё не нашли.");
            }
        }
        let marked = card || self.cfg.owns(&id);
        ui.add_space(10.0);
        if marked {
            if primary(ui, "Дальше").clicked() {
                self.go_to(i + 1);
            }
        } else if ui.button("Никто не разогнался").clicked() {
            self.go_to(i + 1);
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            if ui.button("Назад").clicked() {
                if i == 0 {
                    self.cooling.placing.as_mut().unwrap().stage = Stage::Count;
                } else {
                    self.go_to(i - 1);
                }
            } else if ui.button("Отмена").on_hover_text("Вернуть всё, как было до начала").clicked() {
                self.cancel_placing();
            }
        });
    }

    fn placing_done(&mut self, ui: &mut Ui) {
        step(ui, "Схема теперь такая же, как ваш корпус.", "Готово");
        let mine = |id: &String| self.cfg.owns(id) || self.cfg.fans.get(id).is_some_and(|f| f.place == Place::Gpu);
        for id in self.live.frame.controls.iter().map(|c| &c.id).filter(|id| mine(id)) {
            ui.label(&self.cfg.fans[id].label);
        }
        let orphans: Vec<Place> = self.cfg.seats.iter().filter(|s| s.by.is_none()).map(|s| s.place).collect();
        if orphans.contains(&Place::Cpu) {
            ui.add_space(6.0);
            caption(ui, "Кулер процессора не откликнулся");
            let cooler = &mut self.cooling.placing.as_mut().unwrap().cooler;
            match *cooler {
                None => {
                    hint(ui, "Посмотрите на большой радиатор над процессором. Его вентилятор сейчас крутится?");
                    *cooler = pair(ui, "Крутится", "Стоит");
                }
                Some(true) => {
                    hint(ui, "Часто он сидит на одном проводе с задним или передними. Пройдём разъёмы ещё раз, а вы смотрите только на него. Если скорость не меняется, он подключён мимо платы: это не страшно, просто управлять им нельзя.");
                    if ui.button("Поискать его ещё раз").clicked() {
                        self.go_to(0);
                    }
                }
                Some(false) => {
                    ui.add(Label::new(RichText::new("Так нельзя: процессор перегреется. Выключите ПК и проверьте провод кулера. Его место на плате подписано CPU_FAN.").color(pal(ui).hot)).wrap());
                }
            }
        }
        if orphans.iter().any(|p| *p != Place::Cpu) {
            ui.add_space(6.0);
            caption(ui, "Часть корпусных не откликнулась");
            hint(ui, "Скорее всего, они подключены к блоку питания или кнопке на корпусе и всегда крутятся одинаково.");
        }
        ui.add_space(10.0);
        let bare = self.to_check().iter().any(|id| self.cfg.fans[id].max_rpm.is_none());
        if bare {
            hint(ui, format!("Осталось найти самую тихую скорость для каждого. Это без вас, займёт {}.", super::cooling::minutes(self.to_check().len() as f32)));
        }
        ui.horizontal(|ui| {
            if bare && primary(ui, "Найти").clicked() {
                self.cooling.placing = None;
                self.ask_check_all();
            } else if (if bare { ui.button("Не сейчас") } else { primary(ui, "Готово") }).clicked() {
                self.cooling.placing = None;
            } else if ui.button("Заново").on_hover_text("Пройти сверку с начала").clicked() {
                self.cooling.placing.as_mut().unwrap().stage = Stage::Count;
            }
        });
    }

    pub(super) fn mark_fan(&mut self, id: &str, who: case::Who) {
        match who {
            case::Who::Seat(i) => self.cfg.claim_seat(i, id),
            case::Who::Card(i) => {
                let card = self.card();
                self.cfg.claim(&card, id, i);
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

    /// Нажали на вентилятор, который никто не крутит.
    pub(super) fn orphan(&mut self, ui: &mut Ui, seat: usize) {
        let place = self.cfg.seats[seat].place;
        ui.label(RichText::new(place.name()).font(bold(20.0)));
        hint(ui, "Этот вентилятор есть в корпусе, но «Тяга» не знает, кто его крутит. Скорость и настройки появятся, когда найдётся его разъём.");
        ui.add_space(4.0);
        if primary(ui, "Найти его разъём").clicked() {
            self.start_placing();
        }
        if place != Place::Cpu && ui.button("Такого вентилятора нет").clicked() {
            self.cfg.set_seats(place, self.cfg.seats_at(place) - 1);
            self.cooling.selected = None;
        }
    }
}
