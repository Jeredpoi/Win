//! Вентилятор как объёмная деталь: рамка, колодец, лопасти с наклоном и ступица.
use super::super::theme::*;
use super::scene::*;
use eframe::egui::*;
use std::f32::consts::{PI, TAU};

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// Квадратная рамка 25 мм.
    Case,
    /// Крыльчатка прямо в кожухе видеокарты.
    Card,
    /// Помпа на процессоре.
    Pump,
}

#[derive(Clone, Copy)]
pub struct Rotor {
    pub c: V,
    /// Куда дует.
    pub n: V,
    /// Половина стороны рамки.
    pub half: f32,
    pub kind: Kind,
    toward: V,
    u: V,
    w: V,
}

/// Что показать на вентиляторе прямо сейчас.
pub struct Look {
    pub angle: f32,
    pub rpm: f32,
    /// Загрузка, 0..1.
    pub part: f32,
    /// Выбран и под курсором, 0..1.
    pub on: f32,
    pub hover: f32,
    pub stalled: bool,
    pub signal: Color32,
    pub on_signal: Color32,
    pub hot: Color32,
}

const DEEP: f32 = 12.5;

impl Rotor {
    pub fn new(c: V, n: V, half: f32, kind: Kind) -> Self {
        let toward = if (EYE - c).dot(n) > 0.0 { n } else { n * -1.0 };
        // Одна ось рамки всегда вдоль корпуса или вверх, вторая в глубину.
        let u = if n.x.abs() > 0.5 { v(0.0, 1.0, 0.0) } else { v(1.0, 0.0, 0.0) };
        let w = v(n.y * u.z - n.z * u.y, n.z * u.x - n.x * u.z, n.x * u.y - n.y * u.x);
        Self { c, n, half, kind, toward, u, w }
    }

    pub fn r(&self) -> f32 {
        self.half * if self.kind == Kind::Case { 0.94 } else { 0.95 }
    }

    fn spot(&self, a: f32, r: f32, d: f32) -> V {
        self.c + self.u * (a.cos() * r) + self.w * (a.sin() * r) + self.toward * d
    }

    /// Точка в плоскости крыльчатки.
    pub fn on_disc(&self, a: f32, q: f32) -> V {
        self.spot(a, self.r() * q, 0.0)
    }

    fn deep(&self) -> f32 {
        if self.kind == Kind::Case { DEEP } else { 0.0 }
    }

    /// Точка внутри колодца не вылезает на экране за его край.
    fn sunk(&self, s: &Draft, a: f32, r: f32, d: f32) -> Pos2 {
        let (p, front) = (self.spot(a, r, d), self.c + self.toward * self.deep());
        let ray = p - EYE;
        let q = EYE + ray * ((front - EYE).dot(self.toward) / ray.dot(self.toward)) - front;
        let (len, max) = (q.len(), self.r());
        s.at(if len > max { front + q * (max / len) } else { p })
    }

    pub fn bounds(&self, s: &Draft) -> Rect {
        let mut b = Rect::NOTHING;
        for i in 0..4 {
            for d in [-self.deep(), self.deep()] {
                let a = PI / 4.0 + PI / 2.0 * i as f32;
                b.extend_with(s.at(self.spot(a, self.half * if self.kind == Kind::Case { 1.4 } else { 1.0 }, d)));
            }
        }
        b
    }

    pub fn draw(&self, s: &mut Draft, l: &Look) {
        const N: usize = 48;
        let ang = |i: usize| TAU * i as f32 / N as f32;
        let r = self.r();
        let deep = self.deep();
        let base = if l.stalled { l.hot } else { FAN_FRAME.lerp_to_gamma(EDGE, l.hover * 0.8) }.lerp_to_gamma(l.signal, l.on);
        // Яркая рамка остаётся сигналом: тени на ней слабее.
        let sun = |n: V| shade(n) + (1.0 - shade(n)) * 0.55 * l.on.max(l.stalled as u8 as f32);
        let rim = EDGE.lerp_to_gamma(CHAMBER_INK, 0.35 + 0.3 * l.hover).lerp_to_gamma(l.signal, l.on);

        // Скруглённый квадрат в полярных координатах.
        let square = |a: f32| {
            let (h, k) = (self.half, self.half * 0.16);
            let (x, y) = (a.cos().abs(), a.sin().abs());
            let flat = h / x.max(y);
            let m = h - k;
            if flat * x.min(y) <= m {
                flat
            } else {
                let b = (x + y) * m;
                b + (b * b - 2.0 * m * m + k * k).max(0.0).sqrt()
            }
        };
        if self.kind == Kind::Case {
            for i in 0..4 {
                let n = [self.u, self.w, self.u * -1.0, self.w * -1.0][i];
                if (EYE - (self.c + n * self.half)).dot(n) <= 0.0 {
                    continue;
                }
                let t = [self.w, self.u][i % 2];
                let p = |a: f32, d: f32| self.c + n * self.half + t * (self.half * a) + self.toward * d;
                let q = [p(-0.92, -deep), p(0.92, -deep), p(0.92, deep), p(-0.92, deep)];
                s.face(&q, lit(base, sun(n)));
                // Проточка между фланцами рамки.
                let g = [p(-0.92, -deep * 0.66), p(0.92, -deep * 0.66), p(0.92, deep * 0.62), p(-0.92, deep * 0.62)];
                s.face(&g, lit(base, sun(n) * 0.74));
                for a in [-0.62, 0.62] {
                    let g = [p(a - 0.05, -deep * 0.66), p(a + 0.05, -deep * 0.66), p(a + 0.05, deep * 0.62), p(a - 0.05, deep * 0.62)];
                    s.face(&g, lit(base, sun(n) * 0.9));
                }
                s.line(p(-0.92, deep), p(0.92, deep), 1.0, rim.gamma_multiply(0.8));
                s.line(p(-0.92, -deep), p(0.92, -deep), 1.0, rim.gamma_multiply(0.5));
            }
        }

        // Колодец: дно и стенка, освещённая с одной стороны.
        let well = WELL;
        if self.kind != Kind::Case {
            // У вентилятора без рамки сигналом служат обод и сами лопасти.
            let lip: Vec<Pos2> = (0..=N).map(|i| s.at(self.spot(ang(i), r * 1.07, 0.0))).collect();
            let c = if l.stalled { l.hot } else { lit(PART, 1.4) }.lerp_to_gamma(l.signal, l.on);
            s.poly(&lip[..N], |_| c);
            s.path(&lip, 1.2 + 1.6 * l.on.max(l.stalled as u8 as f32), |_| c);
        }
        let hole: Vec<Pos2> = (0..N).map(|i| s.at(self.spot(ang(i), r, deep))).collect();
        s.poly(&hole, |i| {
            let inward = self.u * -ang(i).cos() + self.w * -ang(i).sin();
            lit(well, 0.75 + 0.75 * (shade(inward) - 0.5))
        });
        let far = if self.kind == Kind::Case { -deep } else { -10.0 };
        let floor: Vec<Pos2> = (0..N).map(|i| self.sunk(s, ang(i), r * 0.98, far)).collect();
        let dark = lit(well, 0.62);
        let mid = self.sunk(s, 0.0, 0.0, far);
        let b = s.m.vertices.len() as u32;
        s.m.colored_vertex(mid, dark);
        for (i, p) in floor.iter().enumerate() {
            s.m.colored_vertex(*p, dark);
            s.m.add_triangle(b, b + 1 + i as u32, b + 1 + (i as u32 + 1) % N as u32);
        }
        self.blades(s, l, deep);

        // Ступица с наклейкой.
        let hub = if self.kind == Kind::Card { 0.30 } else { 0.32 };
        let up = deep - 1.5;
        let tone = lit(self.tint(l), 0.62);
        let ring = |s: &Draft, q: f32, d: f32| -> Vec<Pos2> { (0..28).map(|i| self.sunk(s, TAU * i as f32 / 28.0, r * q, d)).collect() };
        for (q, d, c) in [(hub, up - 7.0, lit(tone, 0.6)), (hub, up, tone), (hub * 0.72, up, lit(tone, 0.55)), (hub * 0.2, up, tone)] {
            let pts = ring(s, q, d);
            s.poly(&pts, |_| c);
        }

        if self.kind == Kind::Case {
            // Крестовина мотора стоит с той стороны, куда вентилятор дует.
            if self.toward.dot(self.n) > 0.0 {
                for i in 0..4 {
                    let a = PI / 4.0 + PI / 2.0 * i as f32;
                    let p = [self.sunk(s, a, r * hub, up), self.sunk(s, a + 0.3, r, up)];
                    s.path(&p, s.mm(self.c, 3.2).max(1.4), |_| lit(base, 0.9));
                }
            }
            let c = lit(base, sun(self.toward));
            let edge: Vec<Pos2> = (0..=N).map(|i| s.at(self.spot(ang(i), square(ang(i)), deep))).collect();
            s.strip(N + 1, |i| [(hole[i % N], c), (edge[i], c)]);
            s.path(&edge, 1.1, |_| rim);
            let lip: Vec<Pos2> = (0..=N).map(|i| hole[i % N]).collect();
            s.path(&lip, 1.4, |_| lit(c, 0.7));
            for i in 0..4 {
                let a = PI / 4.0 + PI / 2.0 * i as f32;
                let c = self.spot(a, self.half * 1.26, deep);
                s.disc(c, self.u, self.w, self.half * 0.06, lit(CHAMBER, 0.8).lerp_to_gamma(l.on_signal, l.on));
            }
        }

        // Обод: сколько процентов вентилятору задано.
        let track = r * if self.kind == Kind::Case { 0.99 } else { 1.0 };
        let arc = |s: &Draft, part: f32| -> Vec<Pos2> {
            let n = ((part * 64.0).ceil() as usize).max(2);
            // Начало сверху, у лежачих ближе к стеклу. Дальше по часовой стрелке, как её видит глаз.
            let up = if self.n.y.abs() > 0.5 { v(0.0, 0.0, 1.0) } else { v(0.0, -1.0, 0.0) };
            let (from, dir) = (self.w.dot(up).atan2(self.u.dot(up)), self.toward.dot(self.n).signum());
            (0..=n).map(|i| s.at(self.spot(from + dir * TAU * part * i as f32 / n as f32, track, deep))).collect()
        };
        let full = arc(s, 1.0);
        s.path(&full, 1.6, |_| lit(CHAMBER, 0.5).gamma_multiply(0.8));
        if l.part > 0.01 {
            let p = arc(s, l.part.min(1.0));
            s.path(&p, s.mm(self.c, 3.0).clamp(2.0, 3.6), |_| CHAMBER_INK);
        }
    }

    fn tint(&self, l: &Look) -> Color32 {
        if self.kind == Kind::Case { BLADE } else if l.stalled { l.hot.lerp_to_gamma(l.signal, l.on) } else { BLADE.lerp_to_gamma(l.signal, l.on) }
    }

    /// Чем быстрее, тем сильнее смазан задний край лопастей.
    fn blades(&self, s: &mut Draft, l: &Look, deep: f32) {
        let (count, r) = (if self.kind == Kind::Card { 11 } else { 7 }, self.r() * 0.97);
        let blur = (l.rpm / 1700.0).clamp(0.0, 1.0);
        let pitch = TAU / count as f32;
        let wide = pitch * (0.70 + 0.16 * blur);
        let ink = self.tint(l).gamma_multiply(if l.rpm < 50.0 { 0.55 } else { 1.0 });
        const M: usize = 6;
        // Вращаются все в сторону, куда смотрит передняя кромка.
        for i in 0..count {
            let a0 = l.angle + pitch * i as f32;
            let at = |s: &Draft, back: f32, q: f32| {
                let a = a0 - wide * back * (0.74 + 0.26 * q) - 0.55 * q * q;
                self.sunk(s, a, r * (0.28 + 0.72 * q), deep - 2.5 - 13.0 * back)
            };
            // Лопасть ловит свет, когда проходит верхнюю часть круга.
            let glint = (self.u * a0.cos() + self.w * a0.sin()).dot(v(0.3, -0.75, 0.55).unit());
            let ink = lit(ink, 0.80 + 0.20 * glint);
            let rows: Vec<[Pos2; 3]> = (0..=M).map(|j| { let q = j as f32 / M as f32; [at(s, 0.0, q), at(s, 0.5, q), at(s, 1.0, q)] }).collect();
            let tail = ink.gamma_multiply(0.50 * (1.0 - blur) + 0.06);
            let body = ink.gamma_multiply(0.80 - 0.26 * blur);
            s.strip(M + 1, |j| [(rows[j][0], ink), (rows[j][1], body)]);
            s.strip(M + 1, |j| [(rows[j][1], body), (rows[j][2], tail)]);
            let lead: Vec<Pos2> = rows.iter().map(|r| r[0]).collect();
            s.path(&lead, 1.1, |_| ink);
            let back: Vec<Pos2> = rows.iter().map(|r| r[2]).collect();
            s.path(&back, 1.0, |_| tail);
            s.path(&rows[M], 1.0, |j| [ink, body, tail][j]);
        }
    }
}
