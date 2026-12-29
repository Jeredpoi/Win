//! Разрез корпуса. Внутри тёмная камера, в ней настоящие вентиляторы на своих местах и живой поток:
//! струйки рождаются у тех, что дуют внутрь, греются о радиаторы и уходят в те, что дуют наружу.
use super::theme::*;
use crate::config::{Config, Place};
use crate::engine::Live;
use crate::hw::Control;
use eframe::egui::*;
use std::collections::{HashMap, VecDeque};
use std::f32::consts::TAU;

/// Шаг, с которым считается воздух, и длина следа в шагах.
const STEP: f32 = 1.0 / 40.0;
const TRAIL: usize = 18;

/// Чертёж корпуса: всё ниже в этих единицах.
const SIZE: Vec2 = vec2(640.0, 480.0);
const ROOM: Rect = Rect { min: pos2(22.0, 20.0), max: pos2(618.0, 450.0) };
const TOWER: Rect = Rect { min: pos2(162.0, 108.0), max: pos2(298.0, 244.0) };
const CARD: Rect = Rect { min: pos2(112.0, 278.0), max: pos2(496.0, 360.0) };

#[derive(Default)]
pub struct CaseView {
    /// Угол и сглаженные обороты: датчик приходит раз в секунду, а крутиться надо плавно.
    spin: HashMap<String, (f32, f32)>,
    air: Air,
}

/// Один вентилятор как источник или сток воздуха.
struct Jet {
    pos: Pos2,
    dir: Vec2,
    r: f32,
    /// 0..1
    power: f32,
}

struct Puff {
    pos: Pos2,
    vel: Vec2,
    heat: f32,
    age: f32,
    gone: bool,
    trail: VecDeque<(Pos2, f32)>,
}

#[derive(Default)]
struct Air {
    puffs: Vec<Puff>,
    clock: f32,
    left: f32,
    /// Дробная часть ещё не выпущенных струек.
    due: f32,
    seed: u32,
}

impl Air {
    fn rand(&mut self) -> f32 {
        self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.seed >> 8) as f32 / (1u32 << 24) as f32
    }

    fn advance(&mut self, dt: f32, inn: &[Jet], out: &[Jet], cooler: f32, hot: (f32, f32)) {
        self.left += dt;
        while self.left >= STEP {
            self.left -= STEP;
            self.step(inn, out, cooler, hot);
        }
    }

    fn step(&mut self, inn: &[Jet], out: &[Jet], cooler: f32, (cpu, gpu): (f32, f32)) {
        self.clock += STEP;
        let sum = |v: &[Jet]| v.iter().map(|j| j.power).sum::<f32>();
        // Если внутрь никто не дует, вытяжка тянет воздух через переднюю решётку.
        let grille = [Jet { pos: pos2(600.0, 210.0), dir: vec2(-1.0, 0.0), r: 130.0, power: sum(out).min(1.0) * 0.6 }];
        let inn = if sum(inn) > 0.03 { inn } else { &grille };
        let total = sum(inn);

        self.due += (total * 24.0).min(80.0) * STEP;
        while self.due >= 1.0 {
            self.due -= 1.0;
            let mut pick = self.rand() * total;
            let Some(j) = inn.iter().find(|j| {
                pick -= j.power;
                pick <= 0.0
            }) else {
                continue;
            };
            let side = (self.rand() * 2.0 - 1.0) * j.r * 0.85;
            let pos = j.pos + j.dir.rot90() * side + j.dir * j.r * 0.3;
            self.puffs.push(Puff { pos, vel: j.dir * 120.0, heat: 0.0, age: 0.0, gone: false, trail: VecDeque::with_capacity(TRAIL) });
        }

        let t = self.clock;
        for f in &mut self.puffs {
            f.age += STEP;
            if f.gone {
                f.trail.pop_back();
                continue;
            }
            let mut v = vec2(-14.0, -6.0);
            for j in inn {
                let rel = f.pos - j.pos;
                let along = rel.dot(j.dir);
                if along > -12.0 {
                    let off = (rel - j.dir * along).length() / (j.r * 1.15 + along * 0.28);
                    v += j.dir * (40.0 + 250.0 * j.power) * (-off * off - along / 230.0).exp() * j.power.min(1.0).sqrt();
                }
            }
            for j in out {
                let to = j.pos - f.pos;
                v += to.normalized() * (30.0 + 230.0 * j.power) * j.power.sqrt() * (90.0 / (to.length() + 70.0));
                f.gone |= to.length() < j.r * 0.7;
            }
            // Башенный кулер сам прокачивает воздух через рёбра в сторону задней стенки.
            let near = (f.pos - TOWER.center()).length() / 95.0;
            v.x -= 190.0 * cooler * (-near * near).exp();
            // Видеокарту воздух огибает.
            let gap = (f.pos.y - CARD.center().y) / (CARD.height() / 2.0 + 12.0);
            if CARD.x_range().expand(26.0).contains(f.pos.x) && gap.abs() < 1.35 {
                let side = if gap < 0.0 { -1.0 } else { 1.0 };
                let k = ((1.35 - gap.abs()) / 0.35).min(1.0);
                v.y = v.y * (1.0 - k) + side * 120.0 * k * (1.2 - gap.abs()).max(0.0);
                v.x = v.x.min(-70.0);
            }
            // Лёгкая турбулентность, чтобы струи жили.
            let swirl = (f.pos.x * 0.021 + t * 0.9).sin() + (f.pos.y * 0.027 - t * 0.7).cos();
            v += v.rot90() * 0.16 * swirl;

            let warm = |r: Rect, h: f32| if r.expand(16.0).contains(f.pos) { h } else { 0.0 };
            let source = warm(TOWER, cpu).max(warm(CARD, gpu));
            f.heat += (source - f.heat).max(0.0) * STEP * 2.6;
            // У стенок воздух поворачивает, а инерция сглаживает изломы.
            let wall = |d: f32| 160.0 * (-d.max(0.0) / 16.0).exp();
            v.x += wall(f.pos.x - ROOM.left()) - wall(ROOM.right() - f.pos.x);
            v.y += wall(f.pos.y - ROOM.top()) - wall(388.0 - f.pos.y);
            f.vel += (v - f.vel) * 0.16;
            f.pos += f.vel * STEP;
            f.gone |= f.age > 7.0 || !ROOM.shrink(2.0).contains(f.pos);
            f.trail.push_front((f.pos, f.heat));
            f.trail.truncate(TRAIL);
        }
        self.puffs.retain(|f| !f.gone || f.trail.len() > 1);
    }

    /// Все следы одной сеткой: яркая середина, прозрачные края, хвост сходит на нет.
    fn draw(&self, g: &Painter, k: f32, at: impl Fn(Pos2) -> Pos2) {
        let mut m = Mesh::default();
        for f in &self.puffs {
            let n = f.trail.len();
            if n < 3 {
                continue;
            }
            let fresh = (f.age / 0.5).min(1.0);
            let first = m.vertices.len() as u32;
            for i in 0..n {
                let (a, b) = (f.trail[i.saturating_sub(1)].0, f.trail[(i + 1).min(n - 1)].0);
                let side = (a - b).normalized().rot90();
                let q = i as f32 / (TRAIL - 1) as f32;
                let w = k * (3.4 - 2.4 * q);
                let shade = (1.0 - q).powf(1.3) * fresh * if i == 0 { 0.35 } else { 0.85 };
                let c = heat_color(f.trail[i].1).gamma_multiply(shade);
                let p = at(f.trail[i].0);
                m.colored_vertex(p + side * w, Color32::TRANSPARENT);
                m.colored_vertex(p, c);
                m.colored_vertex(p - side * w, Color32::TRANSPARENT);
                if i > 0 {
                    let b = first + i as u32 * 3;
                    for (x, y, z) in [(b - 3, b - 2, b), (b - 2, b, b + 1), (b - 2, b - 1, b + 1), (b - 1, b + 1, b + 2)] {
                        m.add_triangle(x, y, z);
                    }
                }
            }
        }
        g.add(m);
    }
}

/// 0 холодный, 0.6 тёплый, 1 горячий.
fn heat_color(h: f32) -> Color32 {
    if h < 0.55 { AIR_COLD.lerp_to_gamma(AIR_WARM, (h / 0.55).max(0.0)) } else { AIR_WARM.lerp_to_gamma(AIR_HOT, ((h - 0.55) / 0.45).min(1.0)) }
}
fn hotness(t: Option<f32>) -> f32 {
    t.map_or(0.0, |t| ((t - 36.0) / 50.0).clamp(0.0, 1.0))
}

/// Мягкое пятно света.
fn glow(g: &Painter, c: Pos2, r: Vec2, color: Color32) {
    let mut m = Mesh::default();
    m.colored_vertex(c, color);
    // Два кольца вместо одного: свет спадает мягче, без видимого конуса.
    for (k, a) in [(0.45, 0.42), (1.0, 0.0)] {
        for i in 0..40 {
            m.colored_vertex(c + Vec2::angled(TAU * i as f32 / 40.0) * r * k, color.gamma_multiply(a));
        }
    }
    for i in 0..40u32 {
        let j = (i + 1) % 40;
        m.add_triangle(0, 1 + i, 1 + j);
        m.add_triangle(1 + i, 1 + j, 41 + i);
        m.add_triangle(1 + j, 41 + i, 41 + j);
    }
    g.add(m);
}

fn arc(g: &Painter, c: Pos2, r: f32, from: f32, to: f32, s: Stroke) {
    let n = ((to - from).abs() * 14.0).ceil().max(2.0) as usize;
    g.add(Shape::line((0..=n).map(|i| c + Vec2::angled(lerp(from..=to, i as f32 / n as f32)) * r).collect(), s));
}

/// Крыльчатка. Чем быстрее, тем сильнее смазан задний край лопастей.
fn blades(g: &Painter, c: Pos2, r: f32, angle: f32, count: usize, rpm: f32, color: Color32, hub: Color32) {
    let blur = (rpm / 1500.0).clamp(0.0, 1.0);
    let pitch = TAU / count as f32;
    let spread = pitch * (0.66 + 0.22 * blur);
    for i in 0..count {
        let a0 = angle + pitch * i as f32;
        // Серповидная лопасть: к краю уходит назад.
        let at = |back: f32, q: f32| c + Vec2::angled(a0 - back * (0.72 + 0.28 * q) - 0.6 * q * q) * r * (0.24 + 0.68 * q);
        let mut m = Mesh::default();
        let n = 7;
        for j in 0..=n {
            let q = j as f32 / n as f32;
            m.colored_vertex(at(0.0, q), color);
            m.colored_vertex(at(spread * 0.55, q), color.gamma_multiply(0.86 - 0.3 * blur));
            m.colored_vertex(at(spread, q), color.gamma_multiply(0.62 * (1.0 - blur)));
            if j > 0 {
                let b = j as u32 * 3;
                for (x, y, z) in [(b - 3, b - 2, b), (b - 2, b, b + 1), (b - 2, b - 1, b + 1), (b - 1, b + 1, b + 2)] {
                    m.add_triangle(x, y, z);
                }
            }
        }
        g.add(m);
        // Тонкая линия сглаживает зубцы сетки и даёт блик на передней кромке.
        g.add(Shape::line((0..=n).map(|j| at(0.0, j as f32 / n as f32)).collect(), Stroke::new(1.2, color)));
        g.add(Shape::line((0..=n).map(|j| at(spread, j as f32 / n as f32)).collect(), Stroke::new(1.0, color.gamma_multiply(0.62 * (1.0 - blur)))));
    }
    g.circle_filled(c, r * 0.3, color);
    g.circle_filled(c, r * 0.235, hub);
    g.circle_filled(c, r * 0.07, color);
}

impl CaseView {
    pub fn show(&mut self, ui: &mut Ui, rect: Rect, live: &Live, cfg: &Config, selected: &mut Option<String>, animate: bool) {
        let p = pal(ui);
        let g = ui.painter_at(rect);
        let dt = if animate { ui.input(|i| i.stable_dt).min(0.1) } else { 0.0 };

        // Корпус держит пропорции и стоит по центру.
        let k = (rect.width() / SIZE.x).min(rect.height() / SIZE.y);
        let case = Rect::from_center_size(rect.center(), SIZE * k);
        let at = |q: Pos2| case.min + q.to_vec2() * k;
        let area = |r: Rect| Rect::from_min_max(at(r.min), at(r.max));
        let block = |x0: f32, y0: f32, x1: f32, y1: f32| area(Rect::from_min_max(pos2(x0, y0), pos2(x1, y1)));

        let seen: Vec<&Control> = live.frame.controls.iter().filter(|c| cfg.fans.get(&c.id).is_some_and(|f| f.seen)).collect();
        for c in &seen {
            let rpm = c.rpm.unwrap_or(0.0);
            let s = self.spin.entry(c.id.clone()).or_insert((c.id.len() as f32, if animate { 0.0 } else { rpm }));
            s.1 += (rpm - s.1) * (dt * 2.2).min(1.0);
            // Настоящие 25 оборотов в секунду слились бы в пятно, поэтому замедляем, но разницу сохраняем.
            s.0 = (s.0 + dt * s.1 / 60.0 * 0.055 * TAU) % TAU;
        }

        // Куда встал каждый вентилятор: место, отрезок, наибольший радиус.
        let line = |a: (f32, f32), b: (f32, f32), r: f32| (vec2(a.0, a.1), vec2(b.0, b.1), r);
        let mut fans: Vec<(&Control, Place, Pos2, f32)> = vec![];
        for (place, (a, b, max_r)) in [
            (Place::Front, line((580.0, 44.0), (580.0, 372.0), 35.0)),
            (Place::Top, line((170.0, 57.0), (510.0, 57.0), 30.0)),
            (Place::Rear, line((62.0, 104.0), (62.0, 258.0), 35.0)),
            (Place::Bottom, line((150.0, 419.0), (520.0, 419.0), 25.0)),
            (Place::Cpu, line((172.0, 176.0), (288.0, 176.0), 54.0)),
            (Place::Pump, line((318.0, 120.0), (318.0, 210.0), 17.0)),
            (Place::Gpu, line((118.0, 319.0), (408.0, 319.0), 34.0)),
        ] {
            let here: Vec<_> = seen.iter().filter(|c| cfg.fans[&c.id].place == place).collect();
            let n = here.len() as f32;
            let r = max_r.min((b - a).length() / n.max(1.0) / 2.3);
            for (i, c) in here.into_iter().enumerate() {
                fans.push((c, place, (a + (b - a) * ((i as f32 + 0.5) / n)).to_pos2(), r));
            }
        }

        // Корпус.
        for x in [74.0, 506.0] {
            g.rect_filled(block(x, 460.0, x + 60.0, 473.0), 3.0 * k, p.ink);
        }
        g.rect(block(9.0, 7.0, 631.0, 463.0), 15.0 * k, p.raised, Stroke::new(1.5, p.ink), StrokeKind::Middle);
        let room = area(ROOM);
        g.rect_filled(room, 7.0 * k, CHAMBER);
        // Плата, разъёмы, радиаторы питания, память.
        g.rect(block(104.0, 92.0, 426.0, 374.0), 4.0 * k, BOARD, Stroke::new(1.0, EDGE), StrokeKind::Middle);
        g.rect_filled(block(114.0, 104.0, 138.0, 236.0), 3.0 * k, PART);
        for i in 1..9 {
            g.hline(block(114.0, 0.0, 138.0, 1.0).x_range(), at(pos2(0.0, 104.0 + 14.6 * i as f32)).y, Stroke::new(1.0, BOARD));
        }
        for i in 0..4 {
            let x = 336.0 + 15.0 * i as f32;
            g.rect_filled(block(x, 106.0, x + 8.0, 232.0), 2.0 * k, if i % 2 == 0 { PART } else { PART.lerp_to_gamma(EDGE, 0.5) });
        }
        g.rect_filled(block(150.0, 256.0, 330.0, 264.0), 2.0 * k, PART);
        // Отсек блока питания.
        g.rect_filled(block(22.0, 388.0, 618.0, 450.0), CornerRadius { sw: (7.0 * k) as u8, se: (7.0 * k) as u8, nw: 0, ne: 0 }, BOARD);
        g.hline(room.x_range(), at(pos2(0.0, 388.0)).y, Stroke::new(1.0, EDGE));
        if let Some(w) = live.history.back().and_then(|s| s.watts)
            && !fans.iter().any(|f| f.1 == Place::Bottom)
        {
            let w = ui.ctx().animate_value_with_time(Id::unique("case-watts"), w, 0.8);
            let r = g.text(at(pos2(42.0, 419.0)), Align2::LEFT_CENTER, format!("{w:.0} Вт"), num(30.0 * k), CHAMBER_INK);
            g.text(pos2(r.right() + 10.0 * k, r.center().y + 2.0 * k), Align2::LEFT_CENTER, "процессор и видеокарта", text((13.0 * k).max(12.0)), CHAMBER_MUTED);
        }

        // Горячее железо подсвечивает камеру изнутри.
        let (cpu, gpu) = (hotness(live.inputs.cpu), hotness(live.inputs.gpu));
        let ease = |name: &str, v: f32| ui.ctx().animate_value_with_time(Id::unique(("case", name)), v, 0.9);
        let (cpu, gpu) = (ease("cpu", cpu), ease("gpu", gpu));
        let inside = g.with_clip_rect(room.intersect(rect));
        glow(&inside, at(TOWER.center()), Vec2::splat(190.0 * k), heat_color(cpu).gamma_multiply(0.10 + 0.30 * cpu));
        glow(&inside, at(CARD.center()), vec2(290.0, 120.0) * k, heat_color(gpu).gamma_multiply(0.10 + 0.30 * gpu));

        let jets = |list: &[(Place, Vec2)]| -> Vec<Jet> {
            fans.iter()
                .filter_map(|(c, pl, pos, r)| {
                    let dir = list.iter().find(|l| l.0 == *pl)?.1;
                    let top = cfg.fans[&c.id].max_rpm.unwrap_or(1500.0).max(400.0);
                    Some(Jet { pos: *pos, dir, r: *r, power: (self.spin[&c.id].1 / top).clamp(0.0, 1.0) })
                })
                .collect()
        };
        let inn = jets(&[(Place::Front, vec2(-1.0, 0.0)), (Place::Bottom, vec2(0.0, -1.0))]);
        let out = jets(&[(Place::Rear, vec2(-1.0, 0.0)), (Place::Top, vec2(0.0, -1.0))]);
        let cooler = jets(&[(Place::Cpu, vec2(-1.0, 0.0))]).iter().map(|j| j.power).fold(0.0, f32::max);
        // Без анимации поток стоит на месте, но виден.
        let run = if animate { dt } else if self.air.puffs.is_empty() { 4.0 } else { 0.0 };
        self.air.advance(run, &inn, &out, cooler, (cpu, gpu));
        self.air.draw(&inside, k, at);

        // Башня: тепловые трубки и рёбра в цвет температуры.
        let tower = area(TOWER);
        for i in 0..5 {
            let x = 186.0 + 22.0 * i as f32;
            g.rect_filled(block(x, 101.0, x + 7.0, 112.0), 3.0 * k, heat_color(cpu).lerp_to_gamma(PART, 0.35));
        }
        g.rect(tower, 5.0 * k, PART, Stroke::new(1.0, EDGE), StrokeKind::Middle);
        for i in 1..18 {
            let y = lerp(tower.y_range(), i as f32 / 18.0);
            g.hline(tower.shrink(4.0 * k).x_range(), y, Stroke::new(1.0, heat_color(cpu).gamma_multiply(0.35)));
        }
        // Видеокарта.
        let card = area(CARD);
        g.rect(card, 9.0 * k, PART, Stroke::new(1.0, EDGE), StrokeKind::Middle);
        g.rect_filled(block(124.0, 352.0, 484.0, 355.0), 2.0, heat_color(gpu).gamma_multiply(0.85));
        g.rect_filled(block(104.0, 284.0, 111.0, 354.0), 2.0, EDGE);

        // Показания стоят у самого железа.
        let i = &live.inputs;
        let show = |x: f32, mid: f32, size: f32, name: &str, t: Option<f32>, load: f32| {
            let shown = t.map(|t| ease(name, t));
            let s = shown.map_or("–".into(), |t| format!("{t:.0}°"));
            let small = |s: f32| (s * k).max(12.0);
            g.text(at(pos2(x, mid - size * 0.5)), Align2::LEFT_BOTTOM, name, bold(small(14.5)), CHAMBER_INK);
            g.text(at(pos2(x, mid)), Align2::LEFT_CENTER, s, num(size * k), heat_color(hotness(shown)).lerp_to_gamma(CHAMBER_INK, 0.25));
            g.text(at(pos2(x, mid + size * 0.42)), Align2::LEFT_TOP, format!("загрузка {load:.0}%"), text(small(13.0)), CHAMBER_MUTED);
        };
        show(442.0, 176.0, 58.0, "Процессор", i.cpu, i.cpu_load);
        show(402.0, 317.0, 36.0, "Видео", i.gpu, i.gpu_load);

        for (c, place, pos, r) in &fans {
            self.fan(ui, at(*pos), r * k, c, cfg, *place, live.stalled.contains(&c.id), selected);
        }
        if seen.is_empty() {
            g.text(at(pos2(320.0, 419.0)), Align2::CENTER_CENTER, "Вентиляторы пока не найдены", text(16.0), CHAMBER_INK);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn fan(&mut self, ui: &mut Ui, c: Pos2, r: f32, ctl: &Control, cfg: &Config, place: Place, stalled: bool, selected: &mut Option<String>) {
        let p = pal(ui);
        let (angle, rpm) = self.spin[&ctl.id];
        let hit = Rect::from_center_size(c, Vec2::splat(r * 2.2));
        let resp = ui.interact(hit, Id::unique(("fan", &ctl.id)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let label = &cfg.fans[&ctl.id].label;
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));

        let on = ui.ctx().animate_bool_with_time(resp.id.with("on"), selected.as_deref() == Some(&ctl.id), 0.16);
        let hover = ui.ctx().animate_bool_with_time(resp.id.with("hover"), resp.hovered(), 0.12);
        let base = if stalled { p.hot } else { FAN_FRAME.lerp_to_gamma(EDGE, hover) };
        let fill = base.lerp_to_gamma(p.signal, on);
        let still = if rpm < 50.0 { 0.45 } else { 1.0 };
        let blade = BLADE.gamma_multiply(still).lerp_to_gamma(p.on_signal, on);
        let ring = CHAMBER_INK.lerp_to_gamma(p.on_signal, on);
        let g = ui.painter();
        let round = matches!(place, Place::Gpu | Place::Pump);
        let edge = Stroke::new(1.0, EDGE.lerp_to_gamma(CHAMBER_INK, hover * 0.5).lerp_to_gamma(p.signal, on));
        let well = fill.lerp_to_gamma(CHAMBER, 0.55 * (1.0 - on));
        if round {
            g.circle(c, r * 1.05, well, edge);
        } else {
            let sq = Rect::from_center_size(c, Vec2::splat(r * 2.16));
            g.rect(sq, r * 0.24, fill, edge, StrokeKind::Middle);
            for d in [vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(-1.0, 1.0), vec2(1.0, 1.0)] {
                g.circle_filled(c + d * r * 0.89, r * 0.065, CHAMBER.lerp_to_gamma(p.on_signal, on));
            }
            g.circle_filled(c, r * 1.0, well);
        }
        blades(g, c, r * 0.93, angle, if round { 9 } else { 7 }, rpm, blade, well);
        // Дуга по ободу показывает, на сколько процентов он загружен.
        let part = ui.ctx().animate_value_with_time(resp.id.with("pct"), ctl.value.unwrap_or(0.0) / 100.0, 0.8);
        arc(g, c, r * 0.985, -TAU / 4.0, TAU * 0.75, Stroke::new(1.5, ring.gamma_multiply(0.16)));
        if part > 0.01 {
            arc(g, c, r * 0.985, -TAU / 4.0, -TAU / 4.0 + TAU * part.min(1.0), Stroke::new((r * 0.06).clamp(1.8, 3.0), ring.gamma_multiply(0.9)));
        }
        if resp.has_focus() {
            g.rect_stroke(hit.expand(3.0), 6.0, Stroke::new(2.0, CHAMBER_INK), StrokeKind::Outside);
        }
        let now = ctl.rpm.unwrap_or(0.0);
        let s = if stalled { "не крутится, хотя должен".to_string() } else if now < 1.0 { "стоит".into() } else { format!("{now:.0} об/мин") };
        let resp = resp.on_hover_text(format!("{label}\n{s}, {:.0}%", ctl.value.unwrap_or(0.0)));
        if resp.clicked() {
            *selected = Some(ctl.id.clone());
        }
    }
}
