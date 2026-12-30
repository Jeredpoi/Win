//! Вентилятор как объёмная деталь: рамка, колодец, лопасти с наклоном и ступица.
use super::super::theme::*;
use super::parts::VOID;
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
/// Ступица по отношению к крыльчатке: 42 мм у вентилятора на 120.
const HUB: f32 = 0.35;
/// Литой пластик рамки: почти без цвета, чтобы не спорил с воздухом.
const FRAME: Color32 = Color32::from_rgb(0x39, 0x45, 0x42);
const Z: V = v(0.0, 0.0, 1.0);

impl Rotor {
    pub fn new(c: V, n: V, half: f32, kind: Kind) -> Self {
        let toward = if (EYE - c).dot(n) > 0.0 { n } else { n * -1.0 };
        // Одна ось рамки всегда вдоль корпуса или вверх, вторая в глубину.
        let u = if n.x.abs() > 0.5 { v(0.0, 1.0, 0.0) } else { v(1.0, 0.0, 0.0) };
        let w = v(n.y * u.z - n.z * u.y, n.z * u.x - n.x * u.z, n.x * u.y - n.y * u.x);
        Self { c, n, half, kind, toward, u, w }
    }

    pub fn r(&self) -> f32 {
        self.half * if self.kind == Kind::Case { 0.955 } else { 0.95 }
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
        self.inside(s, self.spot(a, r, d))
    }

    fn inside(&self, s: &Draft, p: V) -> Pos2 {
        let front = self.c + self.toward * self.deep();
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
        if self.kind == Kind::Pump {
            return self.pump(s, l);
        }
        const N: usize = 48;
        let ang = |i: usize| TAU * i as f32 / N as f32;
        let r = self.r();
        let deep = self.deep();
        let case = self.kind == Kind::Case;
        let alarm = l.stalled as u8 as f32;
        // Рамка из тёмного пластика. Выбранная становится сигнальной, заглохшая красной.
        let base = lit(FRAME, 1.0 + 0.45 * l.hover).lerp_to_gamma(l.hot, alarm).lerp_to_gamma(l.signal, l.on);
        // Яркая рамка остаётся сигналом: тени на ней слабее.
        let sun = |n: V| shade(n) + (1.0 - shade(n)) * 0.55 * l.on.max(alarm);
        let rim = lit(base, 1.75);
        if case {
            self.sides(s, base, rim, sun);
        } else {
            // У вентилятора без рамки сигналом служат обод и сами лопасти.
            let lip: Vec<Pos2> = (0..=N).map(|i| s.at(self.spot(ang(i), r * 1.05, 0.0))).collect();
            let c = lit(PART, 1.45).lerp_to_gamma(l.hot, alarm).lerp_to_gamma(l.signal, l.on);
            s.poly(&lip[..N], |_| c);
            s.path(&lip, 1.0 + 1.6 * l.on.max(alarm), |_| c);
        }

        // Колодец: дно в тени и стенка, на которую падает свет.
        let far = if case { -deep } else { -9.0 };
        let hole: Vec<Pos2> = (0..N).map(|i| s.at(self.spot(ang(i), r, deep))).collect();
        s.poly(&hole, |_| lit(WELL, 0.55));
        let wall: Vec<[(Pos2, Color32); 2]> = (0..=N)
            .map(|i| {
                let a = ang(i % N);
                let c = lit(base.lerp_to_gamma(WELL, 0.45), (0.25 + 0.95 * self.out(a).dot(LIGHT * -1.0).max(0.0)).min(1.1));
                [(hole[i % N], c), (self.sunk(s, a, r, far), lit(c, 0.35))]
            })
            .collect();
        s.strip(N + 1, |i| wall[i]);
        self.blades(s, l);

        let hub = r * HUB;
        let away = self.toward.dot(self.n) > 0.0;
        if case && away {
            // С этой стороны стоит неподвижная крестовина с мотором: лопасти крутятся за ней.
            for i in 0..4 {
                let a = PI / 4.0 + PI / 2.0 * i as f32;
                let p: [Pos2; 5] = std::array::from_fn(|j| {
                    let q = j as f32 / 4.0;
                    self.sunk(s, a + 0.34 * (q - q * q * 0.35), hub * 0.9 + (r - hub * 0.9) * q, deep - 1.0)
                });
                let w = s.mm(self.c, 4.2).max(1.5);
                s.path(&p, w + 1.0, |_| VOID.gamma_multiply(0.55));
                s.path(&p, w, |_| lit(base, 0.95));
                s.path(&p, 1.0, |_| lit(base, 1.35));
            }
        }
        let cap = |s: &mut Draft, q: f32, d: f32, c: &dyn Fn(V) -> Color32| {
            let pts: [Pos2; 28] = std::array::from_fn(|i| self.sunk(s, TAU * i as f32 / 28.0, hub * q, d));
            s.poly(&pts, |i| c(self.out(TAU * i as f32 / 28.0)));
        };
        let up = if case { deep - 1.5 } else { -0.5 };
        let tone = if case && away { lit(base, 0.95) } else { lit(self.tint(l), 0.46) };
        // Юбка ступицы, купол и наклейка: по ним видно, что она выпуклая.
        cap(s, 1.0, up - 7.0, &|n| lit(tone, 0.45 + 0.35 * n.dot(LIGHT).max(0.0)));
        cap(s, 1.0, up, &|n| lit(tone, 0.86 + 0.55 * n.dot(LIGHT)));
        cap(s, 0.80, up, &|n| lit(tone, 0.80 - 0.22 * n.dot(LIGHT)));
        if !(case && away) {
            // Метка на наклейке: вращение заметно, даже когда лопасти слились.
            let p: [Pos2; 6] = std::array::from_fn(|i| self.sunk(s, l.angle + 1.5 * i as f32 / 5.0, hub * 0.56, up));
            s.path(&p, s.mm(self.c, 2.0).max(1.0), |_| lit(tone, 1.7));
        }

        if case {
            let c = lit(base, sun(self.toward));
            let edge: Vec<Pos2> = (0..=N).map(|i| s.at(self.spot(ang(i), self.square(ang(i)), deep))).collect();
            s.strip(N + 1, |i| [(hole[i % N], lit(c, 0.90)), (edge[i], c)]);
            s.path(&edge, 1.1, |_| rim);
            // Фаска вокруг проёма светлеет там, где повёрнута к свету.
            let lip: Vec<Pos2> = (0..=N).map(|i| hole[i % N]).collect();
            s.path(&lip, 1.5, |i| lit(c, 0.55 + 0.95 * self.out(ang(i)).dot(LIGHT * -1.0).max(0.0)));
            for i in 0..4 {
                let at = self.spot(PI / 4.0 + PI / 2.0 * i as f32, self.half * 1.24, deep);
                s.disc(at, self.u, self.w, self.half * 0.085, lit(c, 0.62));
                s.disc(at, self.u, self.w, self.half * 0.045, lit(FIN, 0.62).lerp_to_gamma(l.on_signal, l.on));
            }
        }

        // Тонкая дуга по проёму: сколько процентов вентилятору задано.
        if l.part > 0.01 {
            let n = ((l.part * 56.0).ceil() as usize).max(2);
            // Начало сверху, у лежачих ближе к стеклу. Дальше по часовой стрелке, как её видит глаз.
            let top = if self.n.y.abs() > 0.5 { Z } else { v(0.0, -1.0, 0.0) };
            let (from, dir) = (self.w.dot(top).atan2(self.u.dot(top)), self.toward.dot(self.n).signum());
            let p: Vec<Pos2> = (0..=n).map(|i| s.at(self.spot(from + dir * TAU * l.part.min(1.0) * i as f32 / n as f32, r, deep))).collect();
            let c = CHAMBER_MUTED.lerp_to_gamma(l.on_signal, l.on * case as u8 as f32);
            s.path(&p, s.mm(self.c, 1.8).clamp(1.2, 2.2), |_| c.gamma_multiply(0.9));
        }
    }

    /// Наружу от оси.
    fn out(&self, a: f32) -> V {
        self.u * a.cos() + self.w * a.sin()
    }

    /// Скруглённый квадрат рамки в полярных координатах.
    fn square(&self, a: f32) -> f32 {
        let (h, k) = (self.half, self.half * 0.12);
        let (x, y) = (a.cos().abs(), a.sin().abs());
        let flat = h / x.max(y);
        let m = h - k;
        if flat * x.min(y) <= m {
            return flat;
        }
        let b = (x + y) * m;
        b + (b * b - 2.0 * m * m + k * k).max(0.0).sqrt()
    }

    /// Бока рамки: два фланца, между ними проточка с перемычками.
    fn sides(&self, s: &mut Draft, base: Color32, rim: Color32, sun: impl Fn(V) -> f32) {
        let deep = self.deep();
        for i in 0..4 {
            let n = [self.u, self.w, self.u * -1.0, self.w * -1.0][i];
            if (EYE - (self.c + n * self.half)).dot(n) <= 0.0 {
                continue;
            }
            let t = [self.w, self.u][i % 2];
            let p = |a: f32, d: f32| self.c + n * self.half + t * (self.half * a) + self.toward * (deep * d);
            let k = sun(n);
            let mut band = |a: (f32, f32), d: (f32, f32), f: f32| s.face(&[p(a.0, d.0), p(a.1, d.0), p(a.1, d.1), p(a.0, d.1)], lit(base, k * f));
            band((-0.94, 0.94), (-1.0, 1.0), 1.0);
            band((-0.94, 0.94), (-0.62, 0.62), 0.68);
            for a in [-0.94, -0.33, 0.27, 0.88] {
                band((a, a + 0.06), (-0.62, 0.62), 0.88);
            }
            for (d, a) in [(1.0, 0.9), (0.62, 0.35), (-1.0, 0.45)] {
                s.line(p(-0.94, d), p(0.94, d), 1.0, rim.gamma_multiply(a));
            }
        }
    }

    /// Помпа: круглая крышка, под прозрачным кольцом видно, что крыльчатка идёт.
    fn pump(&self, s: &mut Draft, l: &Look) {
        let ring = |s: &Draft, q: f32, d: f32| -> [Pos2; 40] { std::array::from_fn(|i| s.at(self.spot(TAU * i as f32 / 40.0, self.half * q, d))) };
        let base = lit(PART, 0.75 + 0.3 * l.hover);
        let alarm = l.stalled as u8 as f32;
        let mark = lit(FIN, 0.62).lerp_to_gamma(l.hot, alarm).lerp_to_gamma(l.signal, l.on);
        for (q, c, k) in [(1.0, base, 0.7), (0.93, lit(base, 0.8), -0.4), (0.84, mark, 0.35), (0.78, lit(WELL, 0.7), -0.3)] {
            let p = ring(s, q, 0.0);
            s.poly(&p, |i| lit(c, 0.95 + k * self.out(TAU * i as f32 / 40.0).dot(LIGHT)));
        }
        let blur = (l.rpm / 3000.0).clamp(0.0, 1.0);
        let ink = lit(self.tint(l), 0.62).gamma_multiply(1.0 - 0.45 * blur);
        for i in 0..6 {
            let a = l.angle + TAU * i as f32 / 6.0;
            let edge: [[Pos2; 2]; 6] = std::array::from_fn(|j| {
                let q = j as f32 / 5.0;
                let at = |back: f32| s.at(self.spot(a - 0.9 * q * q - back, self.half * (0.20 + 0.54 * q), 0.0));
                [at(0.0), at(0.10 + 0.34 * q + 0.2 * blur)]
            });
            s.strip(6, |j| [(edge[j][0], ink), (edge[j][1], ink.gamma_multiply(0.08))]);
        }
        let p = ring(s, 0.22, 0.0);
        s.poly(&p, |_| lit(base, 1.5));
        if l.part > 0.01 {
            let n = ((l.part * 56.0).ceil() as usize).max(2);
            let p: Vec<Pos2> = (0..=n).map(|i| s.at(self.spot(-PI / 2.0 + TAU * l.part.min(1.0) * i as f32 / n as f32, self.half * 0.81, 0.0))).collect();
            s.path(&p, s.mm(self.c, 1.8).clamp(1.2, 2.2), |_| CHAMBER_INK.lerp_to_gamma(l.on_signal, l.on).gamma_multiply(0.9));
        }
    }

    fn tint(&self, l: &Look) -> Color32 {
        if self.kind == Kind::Case { BLADE } else { BLADE.lerp_to_gamma(l.hot, l.stalled as u8 as f32).lerp_to_gamma(l.signal, l.on) }
    }

    /// Лопасти: закручены от ступицы к краю, передняя кромка серпом. Свет считается по настоящей нормали.
    fn blades(&self, s: &mut Draft, l: &Look) {
        const M: usize = 6;
        const C: usize = 4;
        let card = self.kind == Kind::Card;
        let (count, r) = (if card { 11 } else { 9 }, self.r() * 0.975);
        let blur = (l.rpm / 1500.0).clamp(0.0, 1.0);
        let pitch = TAU / count as f32;
        // Передняя кромка стоит со стороны забора.
        let intake = -self.toward.dot(self.n).signum();
        let mid = if card { -5.0 } else { -1.5 };
        let tall = if card { 7.0 } else { self.half * 0.15 };
        // Точка лопасти: доля радиуса, доля хорды от передней кромки.
        let form = |q: f32, c: f32| {
            let wide = pitch * (0.98 - 0.20 * q);
            let bend = 0.36 * q * q - 0.10 * q;
            // Хорда выгнута, у ступицы стоит круче.
            let rise = (0.5 - c) * (1.0 - 0.45 * q) + 0.22 * c * (1.0 - c);
            (bend - wide * c, HUB + (1.0 - HUB) * q, mid + intake * 2.0 * tall * rise)
        };
        let ink = self.tint(l).gamma_multiply(if l.rpm < 50.0 { 0.72 } else { 1.0 });
        // Смаз: быстрые лопасти сливаются в полупрозрачный диск.
        if blur > 0.05 {
            let haze: [[(Pos2, Color32); 2]; 37] = std::array::from_fn(|i| {
                let a = TAU * i as f32 / 36.0;
                let c = lit(ink, 0.44 + 0.30 * self.out(a).dot(LIGHT).max(0.0)).gamma_multiply(0.42 * blur);
                [(self.sunk(s, a, r * HUB, mid), c.gamma_multiply(0.5)), (self.sunk(s, a, r, mid), c)]
            });
            s.strip(37, |i| haze[i]);
        }
        let solid = 1.0 - 0.40 * blur;
        // Лопасти одинаковые: форма и нормали считаются один раз, дальше только поворот.
        let local = |q: f32, c: f32| {
            let (a, k, d) = form(q, c);
            v(a.cos() * r * k, a.sin() * r * k, d)
        };
        let blade: [[(V, V); C + 1]; M + 1] = std::array::from_fn(|j| {
            std::array::from_fn(|k| {
                let (q, c) = (j as f32 / M as f32, k as f32 / C as f32);
                let p = local(q, c);
                (p, (local(q + 0.05, c) - p).cross(local(q, c + 0.05) - p).unit())
            })
        });
        for i in 0..count {
            let (sin, cos) = (l.angle + pitch * i as f32).sin_cos();
            let (u, w) = (self.u * cos + self.w * sin, self.w * cos - self.u * sin);
            let world = |p: V| u * p.x + w * p.y + self.toward * p.z;
            let grid: [[(Pos2, Color32); C + 1]; M + 1] = std::array::from_fn(|j| {
                std::array::from_fn(|k| {
                    let c = k as f32 / C as f32;
                    let (p, n) = (self.c + world(blade[j][k].0), world(blade[j][k].1));
                    let look = (EYE - p).unit();
                    let n = if n.dot(look) < 0.0 { n * -1.0 } else { n };
                    let gleam = n.dot((LIGHT + look).unit()).max(0.0).powi(18);
                    let light = 0.56 + 0.50 * n.dot(LIGHT).max(0.0) + 0.14 * n.dot(LIGHT).min(0.0) + 0.40 * gleam;
                    // Задний край уходит под соседнюю лопасть, а на ходу ещё и смазан.
                    let fade = solid * (1.0 - blur * 0.85 * c * c);
                    (self.inside(s, p), lit(ink, light * (1.0 - 0.30 * c)).gamma_multiply(fade))
                })
            });
            s.skin(&grid);
            let lead: [Pos2; M + 1] = std::array::from_fn(|j| grid[j][0].0);
            s.path(&lead, 1.2, |j| lit(ink, 1.05).gamma_multiply(solid * (0.35 + 0.65 * j as f32 / M as f32)));
            let tip: [Pos2; C + 1] = std::array::from_fn(|k| grid[M][k].0);
            s.path(&tip, 1.0, |k| grid[M][k].1);
            let back: [Pos2; M + 1] = std::array::from_fn(|j| grid[j][C].0);
            s.path(&back, 1.0, |j| grid[j][C].1);
        }
    }
}
