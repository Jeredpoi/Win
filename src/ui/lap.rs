//! Ноутбук со снятой нижней крышкой: турбинки по углам, медные трубки между ними, память, накопители, батарея.
//! Раскладка как у настоящих игровых моделей на 15 дюймов, размеры в миллиметрах.
use super::theme::*;
use super::widgets::*;
use super::*;
use crate::laptop::{LapMode, LapWhy, Wish, stock};
use std::f32::consts::{PI, TAU};

/// Корпус вместе с воздухом, который выходит назад.
const OUTER: Rect = Rect { min: pos2(-6.0, -26.0), max: pos2(366.0, 262.0) };
const BODY: Rect = Rect { min: pos2(0.0, 0.0), max: pos2(360.0, 256.0) };
const INSIDE: Rect = Rect { min: pos2(9.0, 9.0), max: pos2(351.0, 247.0) };
const CPU: Pos2 = pos2(143.0, 74.0);
const GPU: Pos2 = pos2(217.0, 74.0);
/// Турбинки: центр и радиус колеса.
const LEFT: (Pos2, f32) = (pos2(61.0, 76.0), 36.0);
const RIGHT: (Pos2, f32) = (pos2(299.0, 76.0), 36.0);
const MIDDLE: (Pos2, f32) = (pos2(180.0, 128.0), 17.0);

#[derive(Default)]
pub struct LapView {
    /// Угол и сглаженные обороты.
    spin: Vec<(f32, f32)>,
    clock: f32,
}

fn hotness(t: Option<f32>) -> f32 {
    t.map_or(0.0, |t| ((t - 40.0) / 52.0).clamp(0.0, 1.0))
}

fn heat_color(h: f32) -> Color32 {
    if h < 0.55 { AIR_COLD.lerp_to_gamma(AIR_WARM, h / 0.55) } else { AIR_WARM.lerp_to_gamma(AIR_HOT, (h - 0.55) / 0.45) }
}

fn dim(c: Color32, k: f32) -> Color32 {
    let f = |v: u8| (v as f32 * k).min(255.0) as u8;
    Color32::from_rgb(f(c.r()), f(c.g()), f(c.b()))
}

/// Гладкая линия через точки (Катмулл — Ром).
fn smooth(p: &[Pos2]) -> Vec<Pos2> {
    let at = |i: isize| p[i.clamp(0, p.len() as isize - 1) as usize].to_vec2();
    let mut out = vec![];
    for i in 0..p.len() as isize - 1 {
        let (a, b, c, d) = (at(i - 1), at(i), at(i + 1), at(i + 2));
        for k in 0..12 {
            let t = k as f32 / 12.0;
            let v = 0.5 * (2.0 * b + (c - a) * t + (2.0 * a - 5.0 * b + 4.0 * c - d) * t * t + (3.0 * b - a - 3.0 * c + d) * t * t * t);
            out.push(v.to_pos2());
        }
    }
    out.push(p[p.len() - 1]);
    out
}

/// Псевдослучайное 0..1, одно и то же для одного номера.
fn noise(n: u32) -> f32 {
    let x = (n as f32 * 12.9898).sin() * 43758.547;
    x - x.floor()
}

impl LapView {
    pub fn show(&mut self, ui: &mut Ui, rect: Rect, live: &Live, step: Option<f32>) {
        let Some(l) = &live.frame.laptop else { return };
        let p = pal(ui);
        let g = ui.painter_at(rect);
        let k = (rect.width() / OUTER.width()).min(rect.height() / OUTER.height());
        let org = rect.center() - OUTER.center().to_vec2() * k;
        let at = |q: Pos2| org + q.to_vec2() * k;
        let area = |r: Rect| Rect::from_min_max(at(r.min), at(r.max));
        let mm = |x: f32, y: f32, w: f32, h: f32| area(Rect::from_min_size(pos2(x, y), vec2(w, h)));
        let line = |a: Pos2, b: Pos2, w: f32, c: Color32| g.line_segment([at(a), at(b)], Stroke::new(w * k, c));
        let dt = step.unwrap_or(0.0);
        self.clock = (self.clock + dt) % 3600.0;

        // Прошивка без счётчика оборотов: вентиляторы есть, но рисуем их стоящими и без чисел.
        let known = !l.fans.is_empty();
        let seats: Vec<(Pos2, f32)> = if l.fans.len() == 1 { vec![LEFT] } else { [LEFT, RIGHT, MIDDLE].into_iter().take(l.fans.len().max(2)).collect() };
        self.spin.resize(seats.len(), (0.0, 0.0));
        for (i, s) in self.spin.iter_mut().enumerate() {
            let rpm = l.fans.get(i).map_or(0.0, |f| f.rpm);
            s.1 += (rpm - s.1) * if step.is_some() { (dt * 2.2).min(1.0) } else { 1.0 };
            s.0 = (s.0 + dt * s.1 / 60.0 * 0.03 * TAU) % TAU;
        }
        let soft = |name: &str, v: f32| ease(ui, Id::unique(("lap", name)), v, 0.9);
        let inp = &live.inputs;
        let (cpu, gpu) = (soft("cpu", hotness(inp.cpu)), soft("gpu", hotness(inp.gpu)));
        let card = inp.gpu.is_some() || seats.len() > 1;

        // Корпус: петли сзади, магниевая рама, тёмное нутро.
        for x in [44.0, 256.0] {
            g.rect(mm(x, -7.0, 60.0, 12.0), 3.0 * k, dim(p.raised, 0.8), Stroke::new(1.2, p.ink), StrokeKind::Middle);
        }
        g.rect(area(BODY), CornerRadius { nw: (7.0 * k) as u8, ne: (7.0 * k) as u8, sw: (13.0 * k) as u8, se: (13.0 * k) as u8 }, p.raised, Stroke::new(1.5, p.ink), StrokeKind::Middle);
        g.rect_filled(area(INSIDE), 6.0 * k, CHAMBER);
        // Рёбра жёсткости рамы.
        for i in 0..22 {
            let x = 16.0 + 15.5 * i as f32;
            line(pos2(x, 238.0), pos2(x + 9.0, 238.0), 1.2, dim(CHAMBER, 0.55));
        }

        // Плата огибает турбинки и батарею.
        for r in [mm(104.0, 14.0, 152.0, 151.0), mm(14.0, 121.0, 332.0, 44.0)] {
            g.rect_filled(r, 2.0 * k, BOARD);
        }
        let trace = dim(BOARD, 1.28);
        for i in 0..9 {
            let y = 128.0 + 4.0 * i as f32;
            line(pos2(108.0 - i as f32 * 2.0, y), pos2(236.0 + i as f32 * 2.0, y), 0.5, trace);
        }

        // Память: два модуля SO-DIMM под рамкой с защёлками.
        for i in 0..2 {
            let y = 122.0 + 21.0 * i as f32;
            if seats.len() > 2 && i == 0 {
                continue;
            }
            let r = mm(147.0, y, 66.0, 18.0);
            g.rect_filled(r, 1.0 * k, dim(PART, 1.05));
            for c in 0..4 {
                g.rect_filled(mm(151.0 + 15.0 * c as f32, y + 3.5, 12.0, 8.0), 0.8 * k, dim(CHAMBER, 0.7));
            }
            for c in 0..30 {
                line(pos2(149.0 + 2.1 * c as f32, y + 15.0), pos2(149.0 + 2.1 * c as f32, y + 17.4), 0.9, dim(COPPER, 0.95));
            }
            for x in [144.6, 213.4] {
                g.rect_filled(mm(x, y + 2.0, 2.0, 13.0), 0.6 * k, FIN);
            }
        }
        // Накопители M.2 и карта Wi-Fi с двумя проводами антенн.
        for (x, w) in [(24.0, 80.0), (256.0, 80.0)] {
            g.rect_filled(mm(x, 128.0, w, 20.0), 1.0 * k, dim(PART, 1.15));
            for (dx, dw) in [(8.0, 14.0), (27.0, 18.0), (50.0, 18.0)] {
                g.rect_filled(mm(x + dx, 131.0, dw, 14.0), 0.8 * k, dim(CHAMBER, 0.75));
            }
            g.circle_filled(at(pos2(x + w - 2.5, 138.0)), 2.2 * k, FIN);
        }
        g.rect_filled(mm(116.0, 126.0, 22.0, 28.0), 1.0 * k, dim(PART, 1.2));
        g.rect_filled(mm(119.0, 131.0, 16.0, 16.0), 0.8 * k, dim(FIN, 0.75));
        for (d, c) in [(0.0, EDGE), (4.0, FIN)] {
            let w = smooth(&[pos2(122.0 + d, 127.0), pos2(117.0 + d, 121.0), pos2(108.0, 119.0 - d), pos2(60.0, 118.5 - d), pos2(16.0, 119.0 - d), pos2(12.5, 100.0)]);
            g.add(Shape::line(w.into_iter().map(at).collect(), Stroke::new(0.9 * k, c.gamma_multiply(0.7))));
        }

        // Рёбра радиаторов: сзади во всю турбинку и сбоку.
        let sides: Vec<bool> = seats.iter().take(2).map(|s| s.0.x > 180.0).collect();
        for right in &sides {
            let h = if *right && card { gpu } else { cpu };
            let x = |v: f32| if *right { 360.0 - v } else { v };
            let warm = FIN.lerp_to_gamma(heat_color(h), 0.10 + 0.35 * h);
            for i in 0..34 {
                let a = x(24.0 + 2.25 * i as f32);
                line(pos2(a, 11.0), pos2(a, 27.0), 1.0, if i % 2 == 0 { warm } else { dim(warm, 0.55) });
            }
            for i in 0..24 {
                let y = 46.0 + 2.4 * i as f32;
                line(pos2(x(11.0), y), pos2(x(19.0), y), 1.0, if i % 2 == 0 { warm } else { dim(warm, 0.55) });
            }
        }

        // Улитки и колёса.
        for (i, (c, r)) in seats.iter().enumerate() {
            self.blower(&g, &at, k, i, *c, *r, p.signal);
        }

        // Медь: пластины над чипами и трубки, расплющенные под рёбрами.
        let hot_copper = |h: f32| COPPER.lerp_to_gamma(heat_color(h), 0.28 * h);
        let pipes: &[[(f32, f32); 6]] = if card && seats.len() > 1 {
            &[
                [(22.0, 31.0), (92.0, 31.0), (118.0, 47.0), (180.0, 52.0), (270.0, 34.0), (338.0, 31.0)],
                [(22.0, 37.0), (90.0, 37.0), (114.0, 58.0), (180.0, 66.0), (268.0, 40.0), (338.0, 37.0)],
                [(338.0, 43.5), (274.0, 43.5), (250.0, 62.0), (228.0, 84.0), (180.0, 88.0), (128.0, 84.0)],
            ]
        } else {
            &[
                [(22.0, 31.0), (92.0, 31.0), (112.0, 46.0), (128.0, 62.0), (148.0, 66.0), (166.0, 66.0)],
                [(22.0, 37.0), (90.0, 37.0), (106.0, 54.0), (122.0, 78.0), (146.0, 82.0), (166.0, 82.0)],
                [(22.0, 31.0), (30.0, 31.0), (40.0, 31.0), (50.0, 31.0), (60.0, 31.0), (70.0, 31.0)],
            ]
        };
        let chip = |c: Pos2, half: f32, h: f32| {
            let r = area(Rect::from_center_size(c, Vec2::splat(half * 2.0)));
            for j in (1..5).rev() {
                g.rect_filled(r.expand(j as f32 * 4.0 * k), 8.0 * k, heat_color(h).gamma_multiply(0.05 + 0.07 * h));
            }
            // Память видеокарты и питание прячутся под чёрной рамкой, как у настоящих радиаторов.
            g.rect_filled(r.expand(6.0 * k), 2.0 * k, dim(CHAMBER, 0.62));
            g.rect(r, 1.5 * k, hot_copper(h), Stroke::new(0.8 * k, dim(COPPER, 0.6)), StrokeKind::Inside);
            for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                let q = at(c + vec2(sx, sy) * (half + 3.2));
                g.circle_filled(q, 1.9 * k, FIN);
                g.line_segment([q - vec2(1.1, 0.0) * k, q + vec2(1.1, 0.0) * k], Stroke::new(0.6 * k, CHAMBER));
            }
        };
        chip(CPU, 23.0, cpu);
        if card {
            chip(GPU, 23.0, gpu);
        }
        for way in pipes {
            let pts: Vec<Pos2> = smooth(&way.map(|(x, y)| pos2(x, y))).into_iter().map(at).collect();
            let h = cpu.max(if card { gpu } else { 0.0 });
            g.add(Shape::line(pts.clone(), Stroke::new(6.2 * k, dim(COPPER, 0.42))));
            g.add(Shape::line(pts.clone(), Stroke::new(4.8 * k, hot_copper(h))));
            let up = vec2(0.0, -1.1 * k);
            g.add(Shape::line(pts.into_iter().map(|q| q + up).collect(), Stroke::new(1.0 * k, dim(COPPER, 1.3))));
        }

        // Динамики по углам, батарея между ними.
        for x in [16.0, 300.0] {
            g.rect_filled(mm(x, 174.0, 44.0, 58.0), 5.0 * k, dim(PART, 0.8));
            g.rect_filled(mm(x + 7.0, 182.0, 30.0, 42.0), 12.0 * k, dim(CHAMBER, 0.62));
            g.rect_stroke(mm(x + 12.0, 188.0, 20.0, 30.0), 9.0 * k, Stroke::new(1.0 * k, dim(PART, 1.1)), StrokeKind::Inside);
        }
        let pack = mm(68.0, 172.0, 224.0, 62.0);
        g.rect_filled(pack, 3.0 * k, dim(PART, 0.95));
        let left = l.battery.map(|b| soft("battery", b));
        for i in 0..4 {
            let cell = mm(72.0 + 54.5 * i as f32, 176.0, 52.5, 54.0);
            g.rect_filled(cell, 2.0 * k, dim(CHAMBER, 0.78));
            // Заряд заполняет ячейки по очереди.
            let part = left.map_or(0.0, |b| (b / 25.0 - i as f32).clamp(0.0, 1.0));
            let mut fill = cell.shrink(2.0 * k);
            fill.max.x = fill.min.x + fill.width() * part;
            let low = left.is_some_and(|b| b < 20.0) && !l.ac;
            g.rect_filled(fill, 1.5 * k, (if low { AIR_HOT } else { BLADE }).gamma_multiply(0.22));
        }

        // Воздух: втягивается турбинкой и вылетает тёплым через рёбра назад и вбок.
        for (i, (c, r)) in seats.iter().enumerate().take(2) {
            let power = (self.spin[i].1 / live.lap_top).clamp(0.0, 1.0);
            let right = c.x > 180.0;
            self.air(&g, &at, k, i as u32, *c, *r, power, right, if right && card { gpu } else { cpu });
        }

        // Подписи.
        let small = |s: f32| (s * k).max(12.0);
        let plate = |q: Pos2, s: String, f: FontId, c: Color32| {
            let job = g.layout_no_wrap(s, f, c);
            let r = Rect::from_center_size(q, job.size() + vec2(10.0, 2.0));
            g.rect_filled(r, 3.0, CHAMBER.gamma_multiply(0.86));
            g.galley(r.min + vec2(5.0, 1.0), job, c);
        };
        let mark = |c: Pos2, name: &str, t: Option<f32>, load: f32, id: &str| {
            let t = t.map_or("–".into(), |t| format!("{:.0}°", soft(id, t)));
            let r = area(Rect::from_center_size(c, vec2(43.0, 43.0)));
            g.rect_filled(r, 2.0 * k, CHAMBER.gamma_multiply(0.88));
            g.text(at(c - vec2(0.0, 13.5)), Align2::CENTER_CENTER, name, bold((8.0 * k).max(11.0)), CHAMBER_INK);
            g.text(at(c + vec2(0.0, 1.0)), Align2::CENTER_CENTER, t, num(21.0 * k), CHAMBER_INK);
            g.text(at(c + vec2(0.0, 15.0)), Align2::CENTER_CENTER, format!("{load:.0}%"), text((8.0 * k).max(11.0)), CHAMBER_MUTED);
        };
        mark(CPU, "Процессор", inp.cpu, inp.cpu_load, "cpu-t");
        if card {
            mark(GPU, "Видео", inp.gpu, inp.gpu_load, "gpu-t");
        }
        for (i, (c, r)) in seats.iter().enumerate() {
            if let Some(f) = l.fans.get(i) {
                let s = if f.rpm < 1.0 { "стоит".into() } else { format!("{:.0} об/мин", ease(ui, Id::unique(("lap-rpm", i)), f.rpm, 0.8)) };
                plate(at(*c + vec2(0.0, r + 1.0)), s, bold(13.0), CHAMBER_INK);
            }
        }
        if !known {
            plate(at(pos2(180.0, 160.0)), "Обороты прошивка не сообщает".into(), text(13.0), CHAMBER_MUTED);
        }
        let mid = pack.center();
        if let Some(b) = left {
            let r = g.text(mid - vec2(9.0, 0.0), Align2::RIGHT_CENTER, format!("{b:.0}%"), num(30.0 * k), CHAMBER_INK);
            g.text(pos2(mid.x + 9.0, r.center().y - 1.0), Align2::LEFT_BOTTOM, "Батарея", bold(small(10.0)), CHAMBER_INK);
            g.text(pos2(mid.x + 9.0, r.center().y + 1.0), Align2::LEFT_TOP, if l.ac { "от розетки" } else { "расходуется" }, text(small(10.0)), CHAMBER_MUTED);
        }
    }

    /// Турбинка: улитка, тонкие загнутые лопасти и втулка.
    #[allow(clippy::too_many_arguments)]
    fn blower(&self, g: &Painter, at: &impl Fn(Pos2) -> Pos2, k: f32, i: usize, c: Pos2, r: f32, signal: Color32) {
        let (angle, rpm) = self.spin[i];
        let mirror = if c.x > 180.0 { -1.0 } else { 1.0 };
        let o = at(c);
        // Улитка: круглая спереди, прямой канал к рёбрам сзади.
        g.rect_filled(Rect::from_min_max(at(c - vec2(r + 5.0, r + 11.0)), at(c + vec2(r + 5.0, 0.0))), 3.0 * k, FAN_FRAME);
        g.circle_filled(o, (r + 5.0) * k, FAN_FRAME);
        // Язычок, где поток отрывается от колеса.
        g.circle_filled(at(c + vec2((r + 1.5) * mirror, -r * 0.55)), 3.2 * k, EDGE);
        g.circle_filled(o, r * k, WELL);
        let blades = if r > 25.0 { 59 } else { 37 };
        // На ходу тонкие лопасти сливаются: чем быстрее, тем мягче каждая и ярче общий круг.
        let blur = (rpm / 5000.0).clamp(0.0, 1.0);
        g.circle_filled(o, r * 0.93 * k, BLADE.gamma_multiply(0.07 + 0.13 * blur));
        for j in 0..blades {
            let a = (angle + j as f32 / blades as f32 * TAU) * mirror;
            let p = |rr: f32, da: f32| o + Vec2::angled(a + da * mirror) * rr * r * k;
            let c = BLADE.gamma_multiply((0.95 - 0.45 * blur) * if j % 2 == 0 { 1.0 } else { 0.72 });
            g.line_segment([p(0.52, 0.0), p(0.74, 0.12)], Stroke::new(0.75 * k, c));
            g.line_segment([p(0.74, 0.12), p(0.94, 0.32)], Stroke::new(0.75 * k, c));
        }
        // Кольцо стягивает концы лопастей.
        g.circle_stroke(o, r * 0.95 * k, Stroke::new(1.0 * k, dim(BLADE, 0.62)));
        g.circle(o, r * 0.5 * k, dim(PART, 1.05), Stroke::new(1.0 * k, EDGE));
        for j in 0..3 {
            let a = angle * mirror + j as f32 / 3.0 * TAU;
            g.line_segment([o + Vec2::angled(a) * r * 0.2 * k, o + Vec2::angled(a) * r * 0.42 * k], Stroke::new(1.6 * k, dim(PART, 1.5)));
        }
        g.circle_filled(o, r * 0.17 * k, signal);
    }

    #[allow(clippy::too_many_arguments)]
    fn air(&self, g: &Painter, at: &impl Fn(Pos2) -> Pos2, k: f32, salt: u32, c: Pos2, r: f32, power: f32, right: bool, heat: f32) {
        if power < 0.04 {
            return;
        }
        let side = if right { -1.0 } else { 1.0 };
        let n = (10.0 + 26.0 * power) as u32;
        let trail = |p: &dyn Fn(f32) -> Pos2, t: f32, len: f32, c: Color32, w: f32| {
            // След тает к хвосту.
            for j in 0..6 {
                let (a, b) = (t - len * j as f32 / 6.0, t - len * (j + 1) as f32 / 6.0);
                if b > 0.0 {
                    g.line_segment([at(p(a)), at(p(b))], Stroke::new(w * k, c.gamma_multiply(1.0 - j as f32 / 6.0)));
                }
            }
        };
        for i in 0..n {
            let (a, b) = (noise(i * 7 + salt * 991), noise(i * 13 + salt * 577 + 5));
            let t = (self.clock * (0.28 + 0.75 * power) * (0.8 + 0.4 * b) + a) % 1.0;
            let fade = (t * PI).sin();
            // Вход по спирали к втулке.
            let inlet = |t: f32| c + Vec2::angled((b * TAU + t * 2.3) * side) * (r * (1.22 - 0.68 * t));
            trail(&inlet, t, 0.16, AIR_COLD.gamma_multiply(0.5 * fade), 1.1);
            // Выход: две трети назад, треть вбок.
            let out = heat_color(heat).gamma_multiply(0.75 * fade);
            if i % 3 != 0 {
                let x = 26.0 + 72.0 * a;
                let x = if right { 360.0 - x } else { x };
                let drift = (b - 0.5) * 9.0;
                let rear = |t: f32| pos2(x + drift * t * t, 28.0 - 52.0 * t);
                trail(&rear, t, 0.28, out, 1.5);
            } else {
                let y = 48.0 + 52.0 * a;
                let edge = |t: f32| {
                    let x = 20.0 - 25.0 * t;
                    pos2(if right { 360.0 - x } else { x }, y + (b - 0.5) * 6.0 * t)
                };
                trail(&edge, t, 0.35, out, 1.4);
            }
        }
    }
}

/// Пресет одной строкой, когда скоростью распоряжается прошивка.
pub fn about(w: Wish) -> &'static str {
    match (w.mode, w.full) {
        (None, _) => "Режимом распоряжается сам ноутбук, «Тяга» только показывает.",
        (_, true) => "Быстрый режим и вентиляторы на полном ходу.",
        (Some(LapMode::Quiet), _) => "Тихий режим прошивки: меньше ватт, меньше шума.",
        (Some(LapMode::Performance), _) => "Быстрый режим прошивки: больше ватт, вентиляторы громче.",
        _ => "Средний режим прошивки: скорость и шум поровну.",
    }
}

impl App {
    pub(super) fn laptop_panel(&mut self, ui: &mut Ui) {
        let Some(l) = self.live.frame.laptop.clone() else { return };
        let p = pal(ui);
        let title = if l.model.is_empty() { "Ноутбук".to_string() } else { l.model.clone() };
        ui.add(Label::new(RichText::new(title).font(bold(20.0))).truncate());
        for f in &l.fans {
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::hover());
            cell(ui, r, f.name.as_str(), text(16.0), p.ink, Align::Min);
            let s = if f.rpm < 1.0 { "стоит".into() } else { format!("{:.0} об/мин", f.rpm) };
            cell(ui, r, s, text(15.0), p.ink, Align::Max);
        }
        ui.add_space(6.0);
        self.todo(ui);
        if l.modes.is_empty() {
            let text = if l.fans.is_empty() {
                "Прошивка этого ноутбука не открывает ни обороты, ни режимы, поэтому вентиляторами он управляет сам."
            } else {
                "Обороты видно, а переключать режим вентиляторов прошивка этой модели не даёт."
            };
            hint(ui, text);
            hint(ui, "Тише и прохладнее его можно сделать на странице «Энергия»: меньше ватт, меньше шума.");
            if ui.button("Открыть «Энергию»").clicked() {
                self.page = Page::Energy;
            }
            return;
        }
        let pi = self.cfg.presets.iter().position(|p| p.id == self.cfg.active).unwrap_or(0);
        let own = self.cfg.active == self.live.preset;
        let pr = &mut self.cfg.presets[pi];
        let mut w = pr.laptop.unwrap_or_else(|| stock(pr));
        let was = w;
        ui.label(RichText::new(format!("Режим в «{}»", pr.name)).font(bold(17.0)));
        let mut opts: Vec<(Option<LapMode>, &str)> = l.modes.iter().map(|m| (Some(*m), m.name())).collect();
        opts.push((None, "Сам"));
        segmented(ui, "lap-mode", &mut w.mode, &opts, 15.0);
        w.full &= w.mode.is_some();
        if l.full.is_some() {
            switch(ui, &mut w.full, "Вентиляторы на максимум", "Очень громко, зато прохладнее. Только от розетки");
            if w.full && w.mode.is_none() {
                w.mode = Some(LapMode::Performance);
            }
        }
        if w != was {
            pr.laptop = Some(w).filter(|w| *w != stock(pr));
        }
        let (wish, why) = self.live.lap;
        // Человек сменил режим клавишами ноутбука: не спорим, но даём вернуть.
        let moved = own && w == was && wish.mode.zip(l.mode).is_some_and(|(a, b)| a != b);
        if moved {
            hint(ui, format!("Сейчас на ноутбуке включён режим «{}»: его сменили клавишами или другой программой.", l.mode.map_or("другой", |m| m.name())));
            if ui.button("Вернуть режим «Тяги»").clicked() {
                self.engine.send(Cmd::LaptopAgain);
            }
        } else {
            let hot = why == LapWhy::Hot;
            ui.add(Label::new(RichText::new(why.text()).color(if hot { p.hot } else { p.muted })).wrap());
        }
        ui.add_space(8.0);
        self.preset_tools(ui, pi);
        fold(ui, "lap-tips", "Чтобы было прохладнее", "", |ui| {
            hint(ui, "Приподнимите заднюю часть: воздух заходит снизу, и на столе ему тесно.");
            hint(ui, "На кровати или коленях ткань закрывает забор воздуха полностью.");
            hint(ui, "На странице «Энергия» отключите разгон процессора: в ноутбуке это снимает больше градусов, чем вентиляторы.");
        });
    }
}
