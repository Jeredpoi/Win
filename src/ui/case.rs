//! Корпус сквозь боковое стекло: задняя стенка слева, передняя справа, плата за железом.
//! Детали стоят в миллиметрах на своих местах, поэтому вентиляторы, воздух и тени живут в одной перспективе.
mod air;
mod parts;
mod rotor;
mod scene;
mod wind;

use super::theme::*;
use super::widgets::ease;
use crate::config::{Config, Fan, Place};
use crate::engine::Live;
use crate::hw::Control;
use air::{Air, Flow, Jet, heat_color};
use eframe::egui::*;
use parts::*;
use rotor::{Kind, Look, Rotor};
use scene::*;
use std::collections::HashMap;
use std::f32::consts::TAU;

/// Корпус вместе со стенками и ножками, мм.
const OUTER: Rect = Rect { min: pos2(-14.0, -13.0), max: pos2(534.0, 451.0) };

#[derive(Default)]
pub struct CaseView {
    /// Угол и сглаженные обороты: датчик приходит раз в секунду, а крутиться надо плавно.
    spin: HashMap<String, (f32, f32)>,
    air: Air,
    still: Layers,
    /// Вершины и индексы прошлого кадра.
    size: (usize, usize),
}

/// Один вентилятор на схеме.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Who {
    /// Номер места в `Config::seats`.
    Seat(usize),
    /// Вентилятор карты, считая от задней стенки с нуля.
    Card(usize),
}

/// Начало номера у вентиляторов, которые никто не крутит. Дальше номер места.
pub const FREE: &str = "free/";

/// С какой скоростью крутить на схеме. Без датчика судим по команде.
fn pace(c: &Control, f: &Fan) -> f32 {
    match (f.blind, c.value) {
        (false, _) => c.rpm.unwrap_or(0.0),
        (true, Some(p)) => p * 13.0,
        (true, None) => 800.0,
    }
}

fn hotness(t: Option<f32>) -> f32 {
    t.map_or(0.0, |t| ((t - 36.0) / 50.0).clamp(0.0, 1.0))
}

/// Места для `n` вентиляторов в ряд от `a` до `b`, не больше `max` в поперечнике.
fn row(n: usize, a: V, b: V, max: f32) -> impl Iterator<Item = (V, f32)> {
    let half = max.min((b - a).len() / n.max(1) as f32 - 2.0) / 2.0;
    (0..n).map(move |i| (a + (b - a) * ((i as f32 + 0.5) / n as f32), half))
}

/// Где и какой стоит вентилятор номер `i` из `n` на своём месте.
fn mount(place: Place, i: usize, n: usize, water: bool) -> Rotor {
    let at = |a, b, max| row(n, a, b, max).nth(i).unwrap();
    let (left, up) = (v(-1.0, 0.0, 0.0), v(0.0, -1.0, 0.0));
    match place {
        Place::Front => {
            // Один или два спереди обычно большие, на всю высоту.
            let (c, h) = at(v(487.0, 2.0, 98.0), v(487.0, 353.0, 98.0), if n < 3 { 180.0 } else { 140.0 });
            Rotor::new(c, left, h, Kind::Case)
        }
        Place::Rear => {
            let (c, h) = at(v(13.0, 34.0, 118.0), v(13.0, 200.0, 118.0), 122.0);
            Rotor::new(c, left, h, Kind::Case)
        }
        // Под радиатором СЖО вентиляторы висят ниже.
        Place::Top => {
            let y = if water { 40.0 } else { 13.0 };
            let (c, h) = at(v(96.0, y, 109.0), v(470.0, y, 109.0), 122.0);
            Rotor::new(c, up, h, Kind::Case)
        }
        // На кожухе они наклонены к видеокарте и к стеклу.
        Place::Bottom => {
            let (c, h) = at(v(70.0, 318.0, 110.0), v(466.0, 318.0, 110.0), 116.0);
            Rotor::new(c, v(0.0, -0.87, 0.493), h, Kind::Case)
        }
        // Первый дует в рёбра спереди, второй вытягивает сзади, остальные встают впереди.
        Place::Cpu => {
            let x = match i {
                0 => TOWER.hi.x + 13.5,
                1 => TOWER.lo.x - 13.5,
                i => TOWER.hi.x + 13.5 + 26.0 * (i as f32 - 1.0),
            };
            Rotor::new(v(x, 116.0, 108.0), left, 60.0, Kind::Case)
        }
        Place::Pump => {
            let (c, h) = at(v(SOCKET.x, SOCKET.y - 34.0, 58.0), v(SOCKET.x, SOCKET.y + 34.0, 58.0), 60.0);
            Rotor::new(c, v(0.0, 0.0, 1.0), h, Kind::Pump)
        }
        Place::Gpu => {
            let (c, h) = at(v(10.0, CARD.hi.y, 79.0), v(308.0, CARD.hi.y, 79.0), 112.0);
            Rotor::new(c, up, h, Kind::Card)
        }
    }
}

impl CaseView {
    pub fn show(&mut self, ui: &mut Ui, rect: Rect, live: &Live, cfg: &Config, selected: &mut Option<String>, step: Option<f32>, asked: Option<&str>) -> Option<Who> {
        let p = pal(ui);
        let g = ui.painter_at(rect);
        let (animate, dt) = (step.is_some(), step.unwrap_or(0.0));

        // Корпус держит пропорции и стоит по центру.
        let k = (rect.width() / OUTER.width()).min(rect.height() / OUTER.height());
        let org = rect.center() - OUTER.center().to_vec2() * k;
        let mm = |x: f32, y: f32| org + vec2(x, y) * k;
        let mut s = Draft::new(org, k);
        s.room_for(self.size);

        // У места без разъёма обороты знает только человек, поэтому крутим с обычной скоростью.
        let mut cards = cfg.fans.clone();
        let found = |id: &Option<String>| id.as_ref().and_then(|id| live.frame.controls.iter().find(|c| c.id == *id));
        let ghosts: Vec<Option<Control>> = (0..).zip(&cfg.seats).map(|(i, s)| found(&s.by).is_none().then(|| Control { id: format!("{FREE}{i}"), ..Default::default() })).collect();
        for (g, s) in ghosts.iter().zip(&cfg.seats) {
            let Some(g) = g else { continue };
            let label = format!("{}\nСкорость плата не показывает. Нажмите, чтобы разобраться", s.place.name());
            cards.insert(g.id.clone(), Fan { label, own_name: false, place: s.place, min: 0.0, max_rpm: None, can_stop: false, seen: true, avoid: None, trim: 0.0, blind: true, count: 1, spots: 0 });
        }
        let cards = &cards;
        let gpus: Vec<&Control> = live.frame.controls.iter().filter(|c| c.is_gpu() && cards.get(&c.id).is_some_and(|f| f.seen)).collect();
        let seats: Vec<&Control> = ghosts.iter().zip(&cfg.seats).map(|(g, s)| g.as_ref().or_else(|| found(&s.by)).unwrap()).collect();
        let mut seen: Vec<&Control> = seats.iter().chain(&gpus).copied().collect();
        seen.sort_by(|a, b| a.id.cmp(&b.id));
        seen.dedup_by(|a, b| a.id == b.id);
        for c in &seen {
            let rpm = pace(c, &cards[&c.id]);
            let s = self.spin.entry(c.id.clone()).or_insert((c.id.len() as f32, if animate { 0.0 } else { rpm }));
            s.1 += (rpm - s.1) * if animate { (dt * 2.2).min(1.0) } else { 1.0 };
            // Настоящие 25 оборотов в секунду слились бы в пятно, поэтому замедляем, но разницу сохраняем.
            s.0 = (s.0 + dt * s.1 / 60.0 * 0.055 * TAU) % TAU;
        }

        let water = cfg.water();
        // Порядок мест и есть порядок рисования: от дальних к ближним.
        let mut fans: Vec<(&Control, Place, Rotor)> = vec![];
        let mut whos: Vec<Who> = vec![];
        for place in [Place::Rear, Place::Top, Place::Front, Place::Pump, Place::Cpu, Place::Gpu, Place::Bottom] {
            if place == Place::Gpu {
                // Про эти вентиляторы известно точно, какой где. Остальные встают на свободные места.
                let mut here: Vec<(usize, &Control)> = gpus.iter().flat_map(|c| cards[&c.id].spots().map(move |i| (i, *c))).collect();
                for c in gpus.iter().filter(|c| cards[&c.id].spots == 0) {
                    for _ in 0..cards[&c.id].count() {
                        let i = (0..).find(|i| here.iter().all(|h| h.0 != *i)).unwrap();
                        here.push((i, c));
                    }
                }
                here.sort_by_key(|h| h.0);
                let n = here.last().map_or(0, |h| h.0 + 1);
                whos.extend(here.iter().map(|h| Who::Card(h.0)));
                fans.extend(here.iter().map(|(i, c)| (*c, place, mount(place, *i, n, water))));
                continue;
            }
            // У СЖО вентиляторы радиатора стоят под крышей.
            let stand = |p: Place| if p == Place::Cpu && water { Place::Top } else { p };
            let here: Vec<usize> = (0..seats.len()).filter(|i| stand(cfg.seats[*i].place) == place).collect();
            whos.extend(here.iter().map(|i| Who::Seat(*i)));
            fans.extend(here.iter().enumerate().map(|(k, i)| (seats[*i], place, mount(place, k, here.len(), water))));
        }
        // Второй вентилятор кулера стоит за рёбрами: нажимается только его видимый край.
        let shown = |s: &Draft, r: &Rotor| {
            let mut b = r.bounds(s);
            if !water && r.kind == Kind::Case && r.c.x < TOWER.lo.x && r.c.x > 40.0 && r.n.x != 0.0 {
                b.max.x = s.at(v(TOWER.lo.x, SOCKET.y, TOWER.hi.z)).x;
                b.max.y = s.at(v(TOWER.lo.x, TOWER.hi.y, TOWER.hi.z)).y;
            }
            b
        };
        let (looks, focus): (Vec<Look>, Vec<Option<Rect>>) = fans.iter().zip(&whos).map(|((c, _, r), w)| self.touch(ui, shown(&s, r), (c, *w), &cards[&c.id], (live.stalled.contains(&c.id), fans.iter().filter(|f| f.0.id == c.id).count() > 1), selected)).unzip();

        let soft = |name: &str, v: f32| ease(ui, Id::unique(("case", name)), v, 0.9);
        let i = &live.inputs;
        let (cpu, gpu) = (soft("cpu", hotness(i.cpu)), soft("gpu", hotness(i.gpu)));

        let foot = if ui.visuals().dark_mode { lit(p.raised, 0.62) } else { p.ink };
        for x in [38.0, 404.0] {
            g.rect_filled(Rect::from_min_max(mm(x, 434.0), mm(x + 58.0, 451.0)), 3.0 * k, foot);
        }
        g.rect(Rect::from_min_max(mm(-13.0, -12.0), mm(533.0, 437.0)), 11.0 * k, p.raised, Stroke::new(1.5, p.ink), StrokeKind::Middle);

        // Неподвижное железо рисуется один раз и ждёт готовым. От нагрева меняется только цвет, и то ступенями.
        let still = &mut self.still;
        let step = |h: f32| (h * 24.0).round();
        let (warm, hot) = (step(cpu), step(gpu));
        s.keep(still, "room", &p.raised.to_array().map(u32::from), |s| {
            shell(s, p.raised, p.ink);
            room(s);
            board(s);
        });
        // Горячее железо подсвечивает стенки изнутри.
        let light = |h: f32| {
            let c = heat_color(h).gamma_multiply(0.08 + 0.30 * h);
            Color32::from_rgba_premultiplied(c.r(), c.g(), c.b(), c.a() / 4)
        };
        s.glow(v(110.0, 120.0, 1.0), v(190.0, 0.0, 0.0), v(0.0, 150.0, 0.0), light(cpu));
        s.glow(v(170.0, 290.0, 1.0), v(230.0, 0.0, 0.0), v(0.0, 78.0, 0.0), light(gpu).gamma_multiply(0.45));

        let draw = |s: &mut Draft, want: &[Place]| {
            for ((_, place, r), l) in fans.iter().zip(&looks) {
                if want.contains(place) {
                    r.draw(s, l);
                }
            }
        };
        if water {
            draw(&mut s, &[Place::Rear, Place::Front]);
            s.keep(still, "loop", &[], |s| {
                memory(s);
                water_loop(s);
            });
            draw(&mut s, &[Place::Top, Place::Pump]);
        } else {
            draw(&mut s, &[Place::Rear, Place::Top, Place::Front]);
            // Тяга сзади башни прячется за рёбрами, поэтому рисуется раньше них.
            let blowers: Vec<_> = fans.iter().zip(&looks).filter(|(f, _)| f.1 == Place::Cpu).collect();
            if let Some((f, l)) = blowers.get(1) {
                f.2.draw(&mut s, l);
            }
            s.keep(still, "tower", &[warm as u32], |s| tower(s, warm / 24.0));
            if blowers.len() > 1 {
                clips(&mut s, false);
            }
            for (i, (f, l)) in blowers.iter().enumerate().filter(|(i, _)| *i != 1) {
                f.2.draw(&mut s, l);
                if i == 0 {
                    clips(&mut s, true);
                }
            }
            s.keep(still, "memory", &[], memory);
        }
        s.keep(still, "card", &[hot as u32], |s| card(s, hot / 24.0));
        draw(&mut s, &[Place::Gpu]);
        s.keep(still, "power", &[], card_power);
        draw(&mut s, &[Place::Bottom]);
        s.keep(still, "front", &[], |s| {
            shroud(s);
            glass(s);
        });

        let jets = |want: &[Place]| -> Vec<Jet> {
            fans.iter()
                .filter(|f| want.contains(&f.1))
                .map(|(c, _, fan)| {
                    let top = cards[&c.id].max_rpm.unwrap_or(1500.0).max(400.0);
                    Jet { fan: *fan, power: (self.spin[&c.id].1 / top).clamp(0.0, 1.0) }
                })
                .collect()
        };
        let flow = Flow {
            inn: jets(&[Place::Front, Place::Bottom]),
            out: jets(&[Place::Rear, Place::Top]),
            cpu: jets(&[Place::Cpu]),
            gpu: jets(&[Place::Gpu]),
            heat: (cpu, gpu),
            tower: (!water).then_some(TOWER),
        };

        // Под радиатором СЖО висят вентиляторы, поэтому показания ниже.
        let cpu_at = if water { mm(319.0, 190.0) } else { mm(306.0, 172.0) };
        let gpu_at = s.at(v(20.0, 240.5, CARD.hi.z));
        let hush = [
            Rect::from_min_size(cpu_at - vec2(0.0, 44.0) * k, vec2(104.0, 92.0) * k),
            Rect::from_min_size(gpu_at - vec2(0.0, 12.0) * k, vec2(190.0, 24.0) * k),
        ];
        // Без анимации поток стоит на месте, но виден.
        if animate {
            self.air.advance(dt, &flow);
        } else {
            self.air.still(&flow);
        }
        self.air.draw(&mut s, &hush);
        self.size = (s.m.vertices.len(), s.m.indices.len());
        g.add(std::mem::take(&mut s.m));
        for r in focus.into_iter().flatten() {
            g.rect_stroke(r, 6.0, Stroke::new(2.0, CHAMBER_INK), StrokeKind::Outside);
        }

        // Обороты под каждым вентилятором, если им есть место.
        if k > 0.8 && asked.is_none() {
            for (i, (c, place, r)) in fans.iter().enumerate() {
                // На одном разъёме обороты одни на всех, повторять их незачем.
                if c.id.starts_with(FREE) || fans[..i].iter().any(|f| f.0.id == c.id && f.1 == *place) {
                    continue;
                }
                let b = shown(&s, r);
                let v = c.rpm.unwrap_or(0.0);
                let label = if cards[&c.id].blind { format!("{:.0}%", c.value.unwrap_or(0.0)) } else if v < 1.0 { "стоит".into() } else { format!("{:.0} об/мин", ease(ui, Id::unique(("case-rpm", &c.id)), v, 0.8)) };
                let job = ui.painter().layout_no_wrap(label, bold(13.0), CHAMBER_INK);
                // У карты вентилятор лежит, подпись под ним. У стоячих она поверх нижнего края рамки.
                let at = if *place == Place::Gpu { b.center_bottom() + vec2(0.0, 9.0) } else { b.center_bottom() - vec2(0.0, 6.0) };
                let half = job.size() / 2.0 + vec2(5.0, 1.0);
                let at = at.clamp(rect.min + half, rect.max - half);
                g.rect_filled(Rect::from_center_size(at, half * 2.0), 3.0, CHAMBER.gamma_multiply(0.82));
                g.galley(at - job.size() / 2.0, job, CHAMBER_INK);
            }
        }

        // Показания стоят у самого железа: у процессора рядом с башней, у карты на её торце.
        let small = |s: f32| (s * k).max(12.0);
        let grade = |t: Option<f32>, name: &str| {
            let t = t.map(|t| soft(name, t));
            (t.map_or("–".into(), |t| format!("{t:.0}°")), heat_color(hotness(t)).lerp_to_gamma(CHAMBER_INK, 0.25))
        };
        let (t, c) = grade(i.cpu, "cpu-t");
        g.text(cpu_at - vec2(0.0, 24.0) * k, Align2::LEFT_BOTTOM, "Процессор", bold(small(14.5)), CHAMBER_INK);
        g.text(cpu_at, Align2::LEFT_CENTER, t, num(54.0 * k), c);
        g.text(cpu_at + vec2(0.0, 22.0) * k, Align2::LEFT_TOP, format!("загрузка {:.0}%", i.cpu_load), text(small(13.0)), CHAMBER_MUTED);

        let (t, c) = grade(i.gpu, "gpu-t");
        let r = g.text(gpu_at, Align2::LEFT_CENTER, "Видео", bold(small(14.5)), CHAMBER_INK);
        let r = g.text(pos2(r.right() + 9.0 * k, gpu_at.y), Align2::LEFT_CENTER, t, num(31.0 * k), c);
        g.text(pos2(r.right() + 9.0 * k, gpu_at.y), Align2::LEFT_CENTER, format!("загрузка {:.0}%", i.gpu_load), text(small(13.0)), CHAMBER_MUTED);

        let deck = mm(20.0, (DECK + FLOOR) / 2.0);
        if seen.is_empty() {
            g.text(deck, Align2::LEFT_CENTER, "Вентиляторы пока не найдены", text(small(17.0)), CHAMBER_INK);
        } else if let Some(w) = live.wall.or(live.history.back().and_then(|s| s.watts)) {
            // Ваттметр в розетке показывает вдвое больше чипов: прямо говорим, что посчитано.
            let what = match (live.wall, i.cpu_w, i.gpu_w) {
                (Some(_), ..) => "от розетки, примерно",
                (_, Some(_), Some(_)) => "только процессор и видеокарта",
                (_, Some(_), _) => "только процессор",
                _ => "только видеокарта",
            };
            let r = g.text(deck, Align2::LEFT_CENTER, format!("{:.0} Вт", soft("watts", w)), num(30.0 * k), CHAMBER_INK);
            let r = r | g.text(pos2(r.right() + 10.0 * k, r.center().y + 2.0 * k), Align2::LEFT_CENTER, what, text(small(13.0)), CHAMBER_MUTED);
            let tip = ui.interact(r, Id::unique("watts-tip"), Sense::hover());
            if live.wall.is_none() {
                tip.on_hover_text("Ваттметр в розетке покажет больше: сюда не входят плата, память, диски, монитор и потери блока питания.\nЕсли он у вас есть, сверьте показания на странице «Энергия», и здесь будет расход от розетки.");
            }
        }

        // Человек показывает, какие вентиляторы откликнулись: обводим каждый.
        let asked = asked?;
        let mut hit = None;
        for ((_, place, r), who) in fans.iter().zip(&whos) {
            let on = match who {
                Who::Seat(i) => cfg.seats[*i].by.as_deref() == Some(asked),
                Who::Card(i) => cfg.fans.get(asked).is_some_and(|f| f.spots >> i & 1 == 1),
            };
            // Пока крутится разъём платы, карту не спрашиваем, и наоборот.
            if (*place == Place::Gpu) != cfg.fans.get(asked).is_some_and(|f| f.place == Place::Gpu) {
                continue;
            }
            let b = shown(&s, r);
            let area = Rect::from_center_size(b.center(), b.size().max(Vec2::splat(30.0))).expand(3.0).intersect(rect);
            let resp = ui.interact(area, Id::unique(("mark", format!("{who:?}"))), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
            resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, on, place.name()));
            let hover = ui.ctx().animate_bool_with_time(resp.id.with("hover"), resp.hovered() || resp.has_focus(), 0.12);
            g.rect_filled(area, 7.0, p.signal.gamma_multiply(if on { 0.28 } else { 0.0 } + 0.22 * hover));
            g.rect_stroke(area, 7.0, Stroke::new(1.5 + hover, p.signal), StrokeKind::Inside);
            // Галочка или пустой кружок.
            let c = area.center();
            g.circle(c, 13.0, if on { p.signal } else { CHAMBER.gamma_multiply(0.85) }, Stroke::new(2.0, if on { p.on_signal } else { CHAMBER_INK }));
            if on {
                g.add(Shape::line(vec![c + vec2(-5.5, 0.5), c + vec2(-1.5, 4.5), c + vec2(6.0, -4.5)], Stroke::new(2.5, p.on_signal)));
            }
            if resp.clicked() {
                hit = Some(*who);
            }
        }
        hit
    }

    /// Нажатие, подсказка и фокус. Область не меньше 28 точек, даже если вентилятор виден почти с торца.
    fn touch(&self, ui: &Ui, seen: Rect, (ctl, who): (&Control, Who), fan: &Fan, (stalled, wired): (bool, bool), selected: &mut Option<String>) -> (Look, Option<Rect>) {
        let p = pal(ui);
        let (angle, rpm) = self.spin[&ctl.id];
        let hit = Rect::from_center_size(seen.center(), seen.size().max(Vec2::splat(28.0)));
        let resp = ui.interact(hit, Id::unique(("fan", format!("{who:?}"))), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let label = &fan.label;
        let free = ctl.id.starts_with(FREE);
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
        if resp.clicked() {
            *selected = Some(ctl.id.clone());
        }
        let focus = resp.has_focus().then(|| hit.expand(3.0));
        let look = Look {
            angle,
            rpm,
            part: ease(ui, resp.id.with("pct"), ctl.value.unwrap_or(0.0) / 100.0, 0.8),
            on: ui.ctx().animate_bool_with_time(resp.id.with("on"), selected.as_deref() == Some(&ctl.id), 0.16),
            hover: ui.ctx().animate_bool_with_time(resp.id.with("hover"), resp.hovered(), 0.12),
            stalled,
            signal: p.signal,
            on_signal: p.on_signal,
            hot: p.hot,
        };
        if free {
            resp.on_hover_text(label);
            return (look, focus);
        }
        let now = ctl.rpm.unwrap_or(0.0);
        let s = if fan.blind { "обороты плате не видны".to_string() } else if stalled { "не крутится, хотя должен".to_string() } else if now < 1.0 { "стоит".into() } else { format!("{now:.0} об/мин") };
        let pair = if wired { "\nНа одном проводе с соседом, поэтому крутятся вместе" } else { "" };
        resp.on_hover_text(format!("{label}\n{s}, {:.0}%{pair}", ctl.value.unwrap_or(0.0)));
        (look, focus)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Сборки от одного вентилятора до полного корпуса.
    fn builds() -> Vec<(bool, Vec<Place>)> {
        use Place::*;
        vec![
            (false, vec![Cpu]),
            (false, vec![Rear, Front, Gpu, Gpu]),
            (false, vec![Cpu, Rear]),
            (false, vec![Cpu, Rear, Front, Gpu]),
            (false, vec![Cpu, Cpu, Rear, Front, Front, Gpu, Gpu]),
            (false, vec![Rear, Top, Top, Front, Front, Front, Cpu, Gpu, Gpu, Gpu, Bottom, Bottom, Bottom]),
            (true, vec![Pump, Top, Top, Top, Rear, Front, Front, Gpu]),
            (true, vec![Pump, Top, Bottom, Bottom, Gpu, Gpu]),
        ]
    }

    fn flow(water: bool, places: &[Place]) -> Flow {
        let jets = |want: &[Place]| -> Vec<Jet> {
            want.iter()
                .flat_map(|w| {
                    let n = places.iter().filter(|p| *p == w).count();
                    (0..n).map(|i| Jet { fan: mount(*w, i, n, water), power: 0.7 }).collect::<Vec<_>>()
                })
                .collect()
        };
        Flow {
            inn: jets(&[Place::Front, Place::Bottom]),
            out: jets(&[Place::Rear, Place::Top]),
            cpu: jets(&[Place::Cpu]),
            gpu: jets(&[Place::Gpu]),
            heat: (0.5, 0.5),
            tower: (!water).then_some(TOWER),
        }
    }

    fn sky(f: &Flow) -> (wind::Wind, Vec<Vec<(V, f32, f32)>>) {
        let w = wind::Wind::new(f);
        let p = air::paths(f, &w).into_iter().map(|p| p.p).collect();
        (w, p)
    }
    fn all(f: &Flow) -> impl Iterator<Item = &Jet> {
        [&f.inn, &f.out, &f.cpu, &f.gpu].into_iter().flatten()
    }
    /// Насколько глубоко точка внутри детали, мм. Снаружи меньше нуля.
    fn deep(b: Bx, a: V) -> f32 {
        [a.x - b.lo.x, b.hi.x - a.x, a.y - b.lo.y, b.hi.y - a.y, a.z - b.lo.z, b.hi.z - a.z].into_iter().fold(f32::MAX, f32::min)
    }
    /// Входит ли путь в деталь или выходит из неё не там, где можно. `ok` смотрит на ближайшую точку снаружи.
    /// Скольжение по самой грани не считается ни тем ни другим.
    fn wrong(p: &[(V, f32, f32)], b: Bx, ok: impl Fn(V) -> bool) -> bool {
        let sure: Vec<(bool, V)> = p.iter().map(|a| (deep(b, a.0), a.0)).filter(|d| d.0 > 1.5 || d.0 < 0.1).map(|d| (d.0 > 1.5, d.1)).collect();
        sure.windows(2).any(|w| w[0].0 != w[1].0 && !ok(if w[0].0 { w[1].1 } else { w[0].1 }))
    }

    #[test]
    fn air_goes_around_the_parts() {
        for (water, places) in builds() {
            let f = flow(water, &places);
            for p in sky(&f).1 {
                assert!(!p.iter().any(|a| deep(RAM, a.0) > 1.5), "{places:?}: память");
                // Сверху у карты пластина, снизу кожух: только через вентиляторы, щели у торцов и прорези в планке.
                let fan = |o: V| o.y < CARD.hi.y - 2.0 || o.x < CARD.lo.x || f.gpu.iter().any(|j| (o - j.fan.c).len() < j.fan.half * 1.2);
                assert!(!wrong(&p, CARD, |o| o.y > CARD.lo.y - 0.1 && fan(o)), "{places:?}: карта");
                // В башню только вдоль рёбер: спереди или сзади.
                assert!(water || !wrong(&p, TOWER, |o| o.x < TOWER.lo.x + 3.0 || o.x > TOWER.hi.x - 3.0), "{places:?}: башня");
                for (a, ..) in &p {
                    let ok = (-0.1..=WIDTH + 0.1).contains(&a.x) && (-0.1..=DECK + 0.1).contains(&a.y) && (-0.1..=GLASS + 0.1).contains(&a.z);
                    assert!(ok, "{places:?}: {a:?}");
                }
            }
        }
    }

    #[test]
    fn air_is_born_and_ends_only_at_fans_and_openings() {
        for (water, places) in builds() {
            let f = flow(water, &places);
            let paths = sky(&f).1;
            assert!(paths.len() >= 5, "{places:?}: {}", paths.len());
            for p in &paths {
                for (a, ..) in [p[0], *p.last().unwrap()] {
                    let wall = a.x.min(WIDTH - a.x).min(a.y) < 10.0;
                    let fan = all(&f).any(|j| (a - j.fan.c).dot(j.fan.n).abs() < 45.0 && (a - j.fan.c).len() < j.fan.half * 1.5);
                    assert!(wall || fan, "{places:?}: {a:?}");
                }
            }
        }
    }

    #[test]
    fn air_never_goes_backwards_through_a_fan() {
        for (water, places) in builds() {
            let f = flow(water, &places);
            for p in sky(&f).1 {
                for j in all(&f) {
                    let side = |a: V| (a - j.fan.c).dot(j.fan.n);
                    assert!(!p.windows(2).any(|w| side(w[0].0) > 0.5 && side(w[1].0) < -0.5 && (w[1].0 - j.fan.c).len() < j.fan.r() * 0.95), "{places:?}");
                }
            }
        }
    }

    #[test]
    fn as_much_air_leaves_as_enters() {
        for (water, places) in builds() {
            let f = flow(water, &places);
            let (w, paths) = sky(&f);
            let (inn, out) = w.through();
            assert!(inn > 0.0 && (inn - out).abs() < inn * 0.02, "{places:?}: {inn} {out}");
            assert!(w.slack < 0.01, "{places:?}: {}", w.slack);
            // Лишнее уходит решётками, недостающее ими же приходит.
            let sum = |j: &[Jet]| j.iter().map(|j| j.power * wind::area(&j.fan)).sum::<f32>();
            let near = |a: V, j: &[Jet]| {
                j.iter().any(|j| {
                    let (o, d) = (a - j.fan.c, (a - j.fan.c).dot(j.fan.n));
                    d.abs() < 45.0 && (o - j.fan.n * d).len() < j.fan.half * 1.05
                })
            };
            let leaks = paths.iter().filter(|p| !near(p.last().unwrap().0, &f.out) && !near(p.last().unwrap().0, &f.cpu) && !near(p.last().unwrap().0, &f.gpu)).count();
            let drawn = paths.iter().filter(|p| !near(p[0].0, &f.inn) && !near(p[0].0, &f.cpu) && !near(p[0].0, &f.gpu)).count();
            if sum(&f.inn) > sum(&f.out) * 1.5 {
                assert!(leaks > paths.len() / 6, "{places:?}: {leaks}");
            }
            if sum(&f.out) > sum(&f.inn) * 1.5 {
                assert!(drawn > paths.len() / 6, "{places:?}: {drawn}");
            }
        }
    }

    #[test]
    fn air_warms_only_in_hot_parts() {
        for (water, places) in builds() {
            let mut f = flow(water, &places);
            f.heat = (0.6, 0.9);
            let mut top = 0.0f32;
            for p in sky(&f).1 {
                // Кто ходит по кругу через кулер или карту, начинает уже тёплым.
                let mut hot = f.cpu.iter().chain(&f.gpu).any(|j| (p[0].0 - j.fan.c).len() < j.fan.half * 1.5);
                for w in p.windows(2) {
                    hot |= w.iter().any(|a| deep(CARD, a.0) >= 0.0 || !water && deep(TOWER, a.0) >= 0.0);
                    assert!(hot || w[1].1 == 0.0, "{places:?}: {w:?}");
                    top = top.max(w[1].1);
                }
            }
            assert!(top <= 0.9);
            f.heat = (0.0, 0.0);
            assert!(sky(&f).1.iter().flatten().all(|a| a.1 == 0.0));
        }
    }

    #[test]
    fn stopped_fans_blow_nothing() {
        for (water, places) in builds() {
            let mut f = flow(water, &places);
            for j in [&mut f.inn, &mut f.out, &mut f.cpu, &mut f.gpu].into_iter().flatten() {
                j.power = 0.0;
            }
            f.heat = (0.0, 0.0);
            assert!(sky(&f).1.is_empty(), "{places:?}");
            // Горячая карта без вентиляторов гонит воздух только вверх, и слабо.
            f.heat = (0.0, 1.0);
            let paths = sky(&f).1;
            assert!(paths.len() < 12, "{places:?}: {}", paths.len());
            assert!(paths.iter().all(|p| p.last().unwrap().0.y < p[0].0.y + 1.0), "{places:?}");
        }
        // Из двух передних крутится один: второй не дует.
        let mut f = flow(false, &[Place::Cpu, Place::Rear, Place::Front, Place::Front]);
        f.inn[1].power = 0.0;
        let (c, h) = (f.inn[1].fan.c, f.inn[1].fan.half);
        assert!(!sky(&f).1.iter().any(|p| (p[0].0 - c).len() < h));
    }

    /// Время кадра. Запуск: cargo test --release frame_time -- --ignored --nocapture
    #[test]
    #[ignore]
    fn frame_time() {
        for (water, places) in builds() {
            let f = flow(water, &places);
            let mut air = Air::default();
            air.still(&f);
            let now = std::time::Instant::now();
            for _ in 0..600 {
                air.advance(0.016, &f);
                let mut s = Draft::new(Pos2::ZERO, 1.4);
                air.draw(&mut s, &[Rect::from_min_size(pos2(400.0, 200.0), vec2(120.0, 110.0)), Rect::from_min_size(pos2(40.0, 330.0), vec2(250.0, 34.0))]);
                std::hint::black_box(&s.m);
            }
            let frame = now.elapsed().as_secs_f32() / 600.0 * 1e6;
            let now = std::time::Instant::now();
            Air::default().still(&f);
            println!("{frame:4.0} мкс, поле {:3.0} мс {places:?}", now.elapsed().as_secs_f32() * 1e3);
        }
    }
}
