//! Воздух: каждая струйка идёт по своей гладкой кривой через настоящие вентиляторы и рёбра.
use super::super::theme::*;
use super::parts::CARD;
use super::rotor::Rotor;
use super::scene::*;
use eframe::egui::*;
use std::f32::consts::{PI, TAU};

/// Шаг, с которым кривая разложена на точки, мм.
const GRAIN: f32 = 6.0;
const POINTS: usize = 18;

/// Один вентилятор как источник или сток воздуха.
#[derive(Clone, Copy)]
pub struct Jet {
    pub fan: Rotor,
    /// 0..1
    pub power: f32,
}

/// Всё, что решает, куда потечёт воздух.
#[derive(Default)]
pub struct Flow {
    pub inn: Vec<Jet>,
    pub out: Vec<Jet>,
    pub cpu: Vec<Jet>,
    pub gpu: Vec<Jet>,
    /// Насколько горячи процессор и видеокарта, 0..1.
    pub heat: (f32, f32),
    pub tower: Option<Bx>,
}

struct Streak {
    path: Vec<(V, f32)>,
    head: f32,
    tail: f32,
    speed: f32,
    bright: f32,
    /// Во сколько раз шире обычной: редкие широкие струи дают объём.
    wide: f32,
}

#[derive(Default)]
pub struct Air {
    streaks: Vec<Streak>,
    /// Дробная часть ещё не выпущенных струек.
    due: f32,
    seed: u32,
}

fn sum(j: &[Jet]) -> f32 {
    j.iter().map(|j| j.power).sum()
}

impl Air {
    fn rand(&mut self) -> f32 {
        self.seed = self.seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.seed >> 8) as f32 / (1u32 << 24) as f32
    }
    fn wide(&mut self, r: f32) -> f32 {
        (self.rand() * 2.0 - 1.0) * r
    }
    /// Случайный номер с заданными весами.
    fn pick(&mut self, w: &[f32]) -> Option<usize> {
        let total: f32 = w.iter().sum();
        let mut x = self.rand() * total;
        w.iter().position(|w| {
            x -= w;
            x <= 0.0 && *w > 0.0
        })
    }

    pub fn is_empty(&self) -> bool {
        self.streaks.is_empty()
    }

    pub fn advance(&mut self, dt: f32, flow: &Flow) {
        let push = sum(&flow.inn).max(sum(&flow.out) * 0.6);
        self.due += (push * 26.0).min(60.0) * dt;
        while self.due >= 1.0 {
            self.due -= 1.0;
            let s = self.launch(flow);
            self.streaks.extend(s);
        }
        for s in &mut self.streaks {
            s.head += s.speed * dt;
        }
        self.streaks.retain(|s| s.head - s.tail < s.path.len() as f32 * GRAIN);
    }

    /// Пути `n` струек, для проверок.
    #[cfg(test)]
    pub fn sample(&mut self, n: usize, flow: &Flow) -> Vec<Vec<V>> {
        (0..n).filter_map(|_| self.launch(flow)).map(|s| s.path.iter().map(|p| p.0).collect()).collect()
    }

    fn launch(&mut self, flow: &Flow) -> Option<Streak> {
        let (mut a, q) = (self.rand() * TAU, self.rand().sqrt() * 0.88);
        // Место в круге сохраняется от вентилятора к вентилятору, поэтому струи не путаются.
        let mut way: Vec<(V, f32)> = vec![];
        let from = self.pick(&flow.inn.iter().map(|j| if j.power > 0.03 { j.power } else { 0.0 }).collect::<Vec<_>>());
        let (start, power) = match from {
            Some(i) => {
                let j = flow.inn[i];
                let p = j.fan.on_disc(a, q);
                way.push((p - j.fan.n * 4.0, 0.0));
                way.push((p + j.fan.n * if j.fan.n.y < -0.5 { 26.0 } else { 55.0 }, 0.0));
                (p, j.power)
            }
            // Внутрь никто не дует: вытяжка тянет воздух через переднюю решётку.
            None => {
                let p = v(494.0, 175.0 + self.wide(140.0), 95.0 + self.wide(55.0));
                way.push((p, 0.0));
                way.push((p - v(60.0, 0.0, 0.0), 0.0));
                (p, sum(&flow.out).min(1.0) * 0.6)
            }
        };
        let near = |y: f32, span: f32| (-((start.y - y) / span).powi(2)).exp();
        let (cpu, gpu) = flow.heat;
        let draw = sum(&flow.cpu).min(1.0);
        let mut goals = vec![if flow.tower.is_some() { (0.25 + draw) * near(110.0, 130.0) } else { 0.0 }, (0.08 + 0.5 * sum(&flow.out)) * near(60.0, 90.0), 0.10 * near(300.0, 80.0)];
        // Прямо под картой: вверх дороги нет.
        let under = start.y > CARD.hi.y && start.x < CARD.hi.x + 14.0;
        if under {
            goals[0] = 0.0;
            goals[1] = 0.0;
        }
        goals.extend(flow.gpu.iter().map(|j| 0.95 * j.power * near(300.0, 130.0)));
        let goal = self.pick(&goals)?;

        let mut heat = 0.0;
        let mut through_tower = goal == 0;
        let mut leak = goal == 2;
        // Спереди карта закрывает середину корпуса: воздух сразу решает, пройти над ней или под ней.
        if !under {
            let y = if goal < 2 { start.y.min(CARD.lo.y - 22.0) } else { start.y.clamp(CARD.hi.y + 22.0, CARD.hi.y + 74.0) };
            if (y - start.y).abs() > 1.0 {
                way.push((v(CARD.hi.x + 38.0, y, start.z), 0.0));
            }
        }
        if goal >= 3 {
            // Видеокарта тянет снизу, греет и отпускает вверх и к стеклу.
            let f = flow.gpu[goal - 3].fan;
            let p = f.on_disc(a, q * 0.9);
            if start.x > p.x + 110.0 && p.x + 74.0 < CARD.hi.x + 10.0 {
                way.push((p + v(74.0, 36.0, 4.0), 0.0));
            }
            way.push((p + v(20.0, 13.0, 0.0), 0.0));
            way.push((p + v(-6.0, -22.0, 14.0), gpu * 0.6));
            way.push((v(p.x - 12.0, 217.0, 150.0 + self.wide(5.0)), gpu));
            way.push((v(p.x - 24.0, 193.0 + self.wide(5.0), 150.0 + self.wide(12.0)), gpu));
            heat = gpu;
            // Тёплый воздух поднимается, поэтому дальше входит в нижнюю половину круга.
            a = TAU * (-0.05 + 0.3 * self.rand());
            through_tower = flow.tower.is_some_and(|t| p.x > t.hi.x + 100.0) && draw > 0.1;
        }
        if through_tower && let Some(t) = flow.tower {
            let (y, z) = match flow.cpu.first() {
                Some(j) => (j.fan.on_disc(a, q).y, j.fan.on_disc(a, q).z),
                None => ((t.lo.y + t.hi.y) / 2.0 + a.sin() * q * 55.0, (t.lo.z + t.hi.z) / 2.0 + a.cos() * q * 55.0),
            };
            if goal == 0 {
                way.push((v(t.hi.x + 80.0, y, z), heat));
            }
            way.push((v(t.hi.x + 20.0, y, z), heat));
            heat = f32::max(heat, cpu);
            way.push((v(t.lo.x - 6.0, y, z), heat));
        }
        // Кто не попал в башню, проходит над ней.
        let over = flow.tower.filter(|_| goal == 1);
        let x = way.last()?.0.x;
        let exits: Vec<f32> = flow
            .out
            .iter()
            .map(|j| {
                if j.power < 0.03 {
                    0.0
                } else if j.fan.n.x < -0.5 {
                    // К задней стенке путь только мимо башни или сквозь неё.
                    if through_tower || over.is_some() || flow.tower.is_none_or(|t| x < t.lo.x + 30.0) { j.power * 3.0 } else { 0.0 }
                } else if through_tower {
                    0.05 * j.power
                } else {
                    j.power
                }
            })
            .collect();
        match self.pick(&exits).filter(|_| !leak) {
            Some(i) => {
                let f = flow.out[i].fan;
                let back = f.n.x < -0.5;
                if let Some(t) = over.filter(|_| back) {
                    a = PI + self.wide(1.1);
                    skim(&mut way, t, self.rand());
                }
                let p = f.on_disc(a, q);
                if let Some(t) = flow.tower.filter(|t| goal >= 3 && !back && !through_tower && x < t.hi.x + 20.0) {
                    // Из-под башни к крыше только в обход.
                    way.push((v(t.hi.x + 44.0, 172.0, 148.0), heat));
                    way.push((v(t.hi.x + 50.0, 100.0, 130.0), heat));
                }
                if goal < 3 || through_tower {
                    way.push((p - f.n * if back { 46.0 } else { 32.0 }, heat));
                }
                way.push((p - f.n * 6.0, heat));
            }
            None => {
                leak &= !through_tower;
                // Лишний воздух уходит сквозь решётку над картой или заглушки слотов под ней.
                let (y, z) = if leak {
                    (298.0 + self.wide(20.0), 70.0)
                } else if let Some(t) = over {
                    skim(&mut way, t, self.rand());
                    (70.0 + self.wide(12.0), 110.0)
                } else {
                    (191.0 + self.wide(6.0), 150.0)
                };
                way.push((v(if over.is_some() { 48.0 } else { 70.0 }, y, z), heat));
                way.push((v(6.0, y, z), heat));
            }
        }
        let path = smooth(&way);
        let speed = (95.0 + 250.0 * power) * (0.85 + 0.3 * self.rand());
        let wide = self.rand() < 0.4;
        let bright = 0.45 + 0.55 * self.rand();
        Some(Streak {
            path,
            head: 0.0,
            tail: (70.0 + 80.0 * power) * if wide { 1.5 } else { 1.0 },
            speed,
            bright: bright * if wide { 0.30 } else { 1.0 },
            wide: if wide { 3.6 } else { 1.0 },
        })
    }

    /// Все следы одной сеткой. `hush` приглушает струи у показаний, чтобы цифры читались.
    pub fn draw(&self, s: &mut Draft, solids: &[Bx], hush: &[Rect]) {
        for f in &self.streaks {
            let end = (f.path.len() - 1) as f32 * GRAIN;
            let base = s.m.vertices.len() as u32;
            let pts: Vec<(V, f32)> = (0..POINTS).map(|i| along(&f.path, f.head - f.tail * i as f32 / (POINTS - 1) as f32)).collect();
            let flat: Vec<Pos2> = pts.iter().map(|p| s.at(p.0)).collect();
            for i in 0..POINTS {
                let at = f.head - f.tail * i as f32 / (POINTS - 1) as f32;
                let q = i as f32 / (POINTS - 1) as f32;
                let (p, heat) = pts[i];
                // Рождается и гаснет плавно, голова мягкая, хвост сходит на нет.
                let ends = (at / 40.0).clamp(0.0, 1.0) * ((end - at) / 24.0).clamp(0.0, 1.0);
                let body = (q / 0.12).min(1.0) * (1.0 - q).powf(1.2);
                let calm = hush.iter().fold(1.0f32, |a, r| a.min((0.10 + r.distance_to_pos(flat[i]) / 26.0).min(1.0)));
                let mut a = ends * body * calm * f.bright;
                if a > 0.01 && solids.iter().any(|b| b.hides(p)) {
                    a = 0.0;
                }
                let c = heat_color(heat).gamma_multiply(a * 0.85);
                // Свет, а не краска: фон под струёй просвечивает.
                let c = Color32::from_rgba_premultiplied(c.r(), c.g(), c.b(), (c.a() as f32 * 0.55) as u8);
                let side = (flat[i.saturating_sub(1)] - flat[(i + 1).min(POINTS - 1)]).normalized().rot90() * s.mm(p, (2.9 - 1.6 * q) * f.wide).max(1.1);
                s.m.colored_vertex(flat[i] + side, Color32::TRANSPARENT);
                s.m.colored_vertex(flat[i], c);
                s.m.colored_vertex(flat[i] - side, Color32::TRANSPARENT);
                if i > 0 {
                    let b = base + i as u32 * 3;
                    for (x, y, z) in [(b - 3, b - 2, b), (b - 2, b, b + 1), (b - 2, b - 1, b + 1), (b - 1, b + 1, b + 2)] {
                        s.m.add_triangle(x, y, z);
                    }
                }
            }
        }
    }
}

/// Над башней к задней стенке.
fn skim(way: &mut Vec<(V, f32)>, t: Bx, r: f32) {
    let (y, z) = (t.lo.y - 16.0 - 18.0 * r, 80.0 + 70.0 * r);
    way.push((v(t.hi.x + 24.0, y, z), 0.0));
    way.push((v(t.lo.x + 4.0, y, z), 0.0));
}

fn along(path: &[(V, f32)], at: f32) -> (V, f32) {
    let k = (at / GRAIN).clamp(0.0, (path.len() - 1) as f32);
    let i = (k as usize).min(path.len().saturating_sub(2));
    let (a, b, f) = (path[i], path[(i + 1).min(path.len() - 1)], k - i as f32);
    (a.0 + (b.0 - a.0) * f, a.1 + (b.1 - a.1) * f)
}

/// Кривая Катмулла и Рома через все точки, разложенная равным шагом. Центростремительная: без петель и изломов.
fn smooth(way: &[(V, f32)]) -> Vec<(V, f32)> {
    let mut out = vec![way[0]];
    let mut rest = 0.0;
    let mut last = way[0];
    let n = way.len();
    for i in 0..n - 1 {
        let (p1, p2) = (way[i].0, way[i + 1].0);
        let p0 = if i > 0 { way[i - 1].0 } else { p1 * 2.0 - p2 };
        let p3 = if i + 2 < n { way[i + 2].0 } else { p2 * 2.0 - p1 };
        let gap = |a: V, b: V| (b - a).len().sqrt().max(1e-3);
        let (t1, t2, t3) = (gap(p0, p1), gap(p0, p1) + gap(p1, p2), gap(p0, p1) + gap(p1, p2) + gap(p2, p3));
        for j in 1..=24 {
            let q = j as f32 / 24.0;
            let t = t1 + (t2 - t1) * q;
            let mix = |a: V, b: V, x: f32, y: f32| a * ((y - t) / (y - x)) + b * ((t - x) / (y - x));
            let (a1, a2, a3) = (mix(p0, p1, 0.0, t1), mix(p1, p2, t1, t2), mix(p2, p3, t2, t3));
            let (b1, b2) = (mix(a1, a2, 0.0, t2), mix(a2, a3, t1, t3));
            let now = (mix(b1, b2, t1, t2), way[i].1 + (way[i + 1].1 - way[i].1) * q * q * (3.0 - 2.0 * q));
            let step = (now.0 - last.0).len();
            let mut d = GRAIN - rest;
            while d <= step {
                let f = d / step;
                out.push((last.0 + (now.0 - last.0) * f, last.1 + (now.1 - last.1) * f));
                d += GRAIN;
            }
            rest = step - (d - GRAIN);
            last = now;
        }
    }
    out
}

/// 0 холодный, 0.55 тёплый, 1 горячий.
pub fn heat_color(h: f32) -> Color32 {
    if h < 0.55 { AIR_COLD.lerp_to_gamma(AIR_WARM, (h / 0.55).max(0.0)) } else { AIR_WARM.lerp_to_gamma(AIR_HOT, ((h - 0.55) / 0.45).min(1.0)) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_is_even_and_has_no_sharp_turns() {
        let way = [v(470.0, 90.0, 90.0), v(415.0, 90.0, 90.0), v(200.0, 120.0, 110.0), v(150.0, 120.0, 110.0), v(70.0, 120.0, 110.0), v(10.0, 100.0, 120.0)];
        let p = smooth(&way.map(|p| (p, 0.0)));
        for w in p.windows(3) {
            let (a, b) = (w[1].0 - w[0].0, w[2].0 - w[1].0);
            assert!(a.len() < GRAIN * 1.05 && a.len() > GRAIN * 0.8);
            assert!(a.unit().dot(b.unit()) > 0.9);
        }
    }

    #[test]
    fn streaks_end_at_the_exhaust() {
        use super::super::rotor::Kind;
        let jet = |c, n| Jet { fan: Rotor::new(c, n, 60.0, Kind::Case), power: 0.6 };
        let flow = Flow {
            inn: vec![jet(v(487.0, 90.0, 95.0), v(-1.0, 0.0, 0.0))],
            out: vec![jet(v(12.0, 110.0, 118.0), v(-1.0, 0.0, 0.0))],
            ..Default::default()
        };
        let mut air = Air::default();
        for _ in 0..200 {
            air.advance(0.05, &flow);
            assert!(air.streaks.len() < 200);
        }
        assert!(!air.is_empty());
        assert!(air.streaks.iter().any(|s| s.path.last().unwrap().0.x < 30.0));
    }
}
