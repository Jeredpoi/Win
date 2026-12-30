//! Одна камера на весь корпус: детали заданы в миллиметрах и рисуются в общую сетку.
use eframe::egui::*;
use std::collections::HashMap;
use std::ops::{Add, Mul, Sub};

/// x от задней стенки к передней, y вниз от крыши, z от платы к стеклу.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct V {
    pub x: f32,
    pub y: f32,
    pub z: f32,
}

pub const fn v(x: f32, y: f32, z: f32) -> V {
    V { x, y, z }
}

impl Add for V {
    type Output = V;
    fn add(self, o: V) -> V {
        v(self.x + o.x, self.y + o.y, self.z + o.z)
    }
}
impl Sub for V {
    type Output = V;
    fn sub(self, o: V) -> V {
        v(self.x - o.x, self.y - o.y, self.z - o.z)
    }
}
impl Mul<f32> for V {
    type Output = V;
    fn mul(self, k: f32) -> V {
        v(self.x * k, self.y * k, self.z * k)
    }
}
impl V {
    pub fn dot(self, o: V) -> f32 {
        self.x * o.x + self.y * o.y + self.z * o.z
    }
    pub fn len(self) -> f32 {
        self.dot(self).sqrt()
    }
    pub fn unit(self) -> V {
        self * (1.0 / self.len().max(1e-6))
    }
    pub fn cross(self, o: V) -> V {
        v(self.y * o.z - self.z * o.y, self.z * o.x - self.x * o.z, self.x * o.y - self.y * o.x)
    }
}

/// Стекло: здесь миллиметр чертежа равен миллиметру экрана.
pub const GLASS: f32 = 190.0;
/// Глаз чуть ниже видеокарты и между кулером и передней стенкой: видны лопасти у всех вентиляторов.
pub const EYE: V = v(322.0, 372.0, 670.0);
/// Свет падает сверху спереди.
pub const LIGHT: V = v(0.36, -0.70, 0.62);

#[derive(Clone, Copy)]
pub struct Bx {
    pub lo: V,
    pub hi: V,
}

pub const fn bx(x: (f32, f32), y: (f32, f32), z: (f32, f32)) -> Bx {
    Bx { lo: v(x.0, y.0, z.0), hi: v(x.1, y.1, z.1) }
}

impl Bx {
    /// Закрывает ли деталь точку от глаза.
    pub fn hides(&self, p: V) -> bool {
        let d = p - EYE;
        let (mut near, mut far) = (0.0f32, 0.995f32);
        for (o, d, lo, hi) in [(EYE.x, d.x, self.lo.x, self.hi.x), (EYE.y, d.y, self.lo.y, self.hi.y), (EYE.z, d.z, self.lo.z, self.hi.z)] {
            if d.abs() < 1e-4 {
                if o < lo || o > hi {
                    return false;
                }
                continue;
            }
            let (a, b) = ((lo - o) / d, (hi - o) / d);
            near = near.max(a.min(b));
            far = far.min(a.max(b));
        }
        near < far
    }
}

/// Плавный переход между двумя порогами.
pub fn step(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Готовые слои неподвижных деталей. Пока размер окна и цвет те же, пересчитывать их незачем.
#[derive(Default)]
pub struct Layers(HashMap<&'static str, (Vec<u32>, Mesh)>);

/// Ярче или темнее с тем же оттенком.
pub fn lit(c: Color32, f: f32) -> Color32 {
    let m = |x: u8| (x as f32 * f).min(255.0) as u8;
    Color32::from_rgba_premultiplied(m(c.r()), m(c.g()), m(c.b()), c.a())
}

pub fn shade(n: V) -> f32 {
    0.66 + 0.52 * n.dot(LIGHT).max(-0.35)
}

pub struct Draft {
    pub m: Mesh,
    org: Pos2,
    k: f32,
}

impl Draft {
    /// `org` на экране соответствует верхнему заднему углу камеры на стекле.
    pub fn new(org: Pos2, k: f32) -> Self {
        Self { m: Mesh::default(), org, k }
    }

    /// Место под прошлый кадр сразу: иначе сетка каждый раз растёт с нуля и копируется.
    pub fn room_for(&mut self, (v, i): (usize, usize)) {
        self.m.reserve_vertices(v);
        self.m.indices.reserve(i);
    }

    /// Рисует слой или берёт готовый. `key` перечисляет всё, от чего он зависит.
    pub fn keep(&mut self, all: &mut Layers, name: &'static str, key: &[u32], make: impl FnOnce(&mut Draft)) {
        let mut full = vec![self.org.x.to_bits(), self.org.y.to_bits(), self.k.to_bits()];
        full.extend(key);
        let slot = all.0.entry(name).or_default();
        if slot.0 != full || slot.1.is_empty() {
            let mut d = Draft::new(self.org, self.k);
            make(&mut d);
            *slot = (full, d.m);
        }
        self.m.append_ref(&slot.1);
    }

    pub fn at(&self, p: V) -> Pos2 {
        let s = scale(p);
        self.org + vec2(EYE.x + (p.x - EYE.x) * s, EYE.y + (p.y - EYE.y) * s) * self.k
    }

    /// Выпуклый многоугольник с растушёванным на пиксель краем.
    pub fn poly(&mut self, pts: &[Pos2], color: impl Fn(usize) -> Color32) {
        let n = pts.len();
        let area: f32 = (0..n).map(|i| pts[i].to_vec2().rot90().dot(pts[(i + 1) % n].to_vec2())).sum();
        let turn = if area > 0.0 { -1.0 } else { 1.0 };
        let base = self.m.vertices.len() as u32;
        for i in 0..n {
            let (a, b, c) = (pts[(i + n - 1) % n], pts[i], pts[(i + 1) % n]);
            let (p, q) = ((b - a).normalized().rot90() * turn, (c - b).normalized().rot90() * turn);
            let s = (p + q) * 0.5;
            let out = s / s.length_sq().max(0.25) * 0.5;
            let col = color(i);
            self.m.colored_vertex(b - out, col);
            self.m.colored_vertex(b + out, Color32::TRANSPARENT);
        }
        for i in 0..n as u32 {
            let (a, b) = (base + i * 2, base + (i + 1) % n as u32 * 2);
            if i > 1 {
                self.m.add_triangle(base, a - 2, a);
            }
            self.m.add_triangle(a, a + 1, b);
            self.m.add_triangle(a + 1, b, b + 1);
        }
    }

    pub fn face(&mut self, pts: &[V], c: Color32) {
        let pts: Vec<Pos2> = pts.iter().map(|p| self.at(*p)).collect();
        self.poly(&pts, |_| c);
    }

    /// Плоскость `o + a·p + b·q`, где цвет задан в каждой точке: блики, тени у стыков и мягкий свет. Края закрывают линии.
    pub fn sheet(&mut self, o: V, a: V, b: V, (n, m): (u32, u32), color: impl Fn(f32, f32) -> Color32) {
        let base = self.m.vertices.len() as u32;
        for j in 0..=m {
            for i in 0..=n {
                let (p, q) = (i as f32 / n as f32, j as f32 / m as f32);
                self.m.colored_vertex(self.at(o + a * p + b * q), color(p, q));
                if i > 0 && j > 0 {
                    let c = base + j * (n + 1) + i;
                    self.m.add_triangle(c, c - 1, c - n - 1);
                    self.m.add_triangle(c - 1, c - n - 1, c - n - 2);
                }
            }
        }
    }

    /// Тень прямоугольника на плоскости: размыта на `blur` в обе стороны от края.
    pub fn shadow(&mut self, o: V, a: V, b: V, blur: f32, dark: f32) {
        let (la, lb) = (a.len(), b.len());
        let (ua, ub) = (a.unit(), b.unit());
        let cut = |l: f32| [-1.0, -0.5, 0.0, 0.5, 1.0].map(|k| k * blur.min(l / 2.0)).into_iter().chain([1.0, 0.5, 0.0, -0.5, -1.0].map(|k| l - k * blur.min(l / 2.0))).collect::<Vec<f32>>();
        let (xs, ys) = (cut(la), cut(lb));
        let fade = |x: f32, l: f32| step(-blur, blur, x.min(l - x));
        let base = self.m.vertices.len() as u32;
        for (j, y) in ys.iter().enumerate() {
            for (i, x) in xs.iter().enumerate() {
                let c = Color32::from_black_alpha((dark * fade(*x, la) * fade(*y, lb) * 255.0) as u8);
                self.m.colored_vertex(self.at(o + ua * *x + ub * *y), c);
                if i > 0 && j > 0 {
                    let c = base + (j * xs.len() + i) as u32;
                    let w = xs.len() as u32;
                    self.m.add_triangle(c, c - 1, c - w);
                    self.m.add_triangle(c - 1, c - w, c - w - 1);
                }
            }
        }
    }

    /// Прорезь с круглыми концами вдоль `a` и светлой кромкой там, где толщина листа ловит свет.
    pub fn slot(&mut self, c: V, a: V, b: V, r: f32, fill: Color32, lip: Color32) {
        let (l, ua, ub) = (a.len(), a.unit(), b.unit());
        let n = (3.0 + self.mm(c, r) * 0.45).min(10.0) as usize;
        let half = |side: f32| {
            (0..=n).map(move |i| {
                let (s, k) = (std::f32::consts::PI * i as f32 / n as f32).sin_cos();
                c + ua * (side * (l + s * r)) - ub * (side * k * r)
            })
        };
        let pts: Vec<Pos2> = half(1.0).chain(half(-1.0)).map(|p| self.at(p)).collect();
        self.poly(&pts, |_| fill);
        self.path(&pts[n / 2..n + 1 + n / 2 + 1], 1.0, |_| lip);
    }

    /// Гнутая поверхность по готовым точкам.
    pub fn skin<const N: usize, const M: usize>(&mut self, g: &[[(Pos2, Color32); N]; M]) {
        let (base, w) = (self.m.vertices.len() as u32, N as u32);
        for (j, row) in g.iter().enumerate() {
            for (i, (p, c)) in row.iter().enumerate() {
                self.m.colored_vertex(*p, *c);
                if i > 0 && j > 0 {
                    let c = base + j as u32 * w + i as u32;
                    self.m.add_triangle(c, c - 1, c - w);
                    self.m.add_triangle(c - 1, c - w, c - w - 1);
                }
            }
        }
    }

    /// Лента между двумя рядами точек, без сглаживания краёв: их закрывают линии.
    pub fn strip(&mut self, n: usize, at: impl Fn(usize) -> [(Pos2, Color32); 2]) {
        let base = self.m.vertices.len() as u32;
        for i in 0..n {
            for (p, c) in at(i) {
                self.m.colored_vertex(p, c);
            }
            if i > 0 {
                let b = base + i as u32 * 2;
                self.m.add_triangle(b - 2, b - 1, b);
                self.m.add_triangle(b - 1, b, b + 1);
            }
        }
    }

    /// Сглаженная линия, толщина в пикселях.
    pub fn path(&mut self, pts: &[Pos2], width: f32, color: impl Fn(usize) -> Color32) {
        let n = pts.len();
        if n < 2 {
            return;
        }
        let thin = width.min(1.0);
        let (inner, outer) = ((width.max(1.0) - 1.0) / 2.0, (width.max(1.0) + 1.0) / 2.0);
        let base = self.m.vertices.len() as u32;
        for i in 0..n {
            let side = (pts[(i + 1).min(n - 1)] - pts[i.saturating_sub(1)]).normalized().rot90();
            let c = color(i).gamma_multiply(thin);
            for (d, c) in [(-outer, Color32::TRANSPARENT), (-inner, c), (inner, c), (outer, Color32::TRANSPARENT)] {
                self.m.colored_vertex(pts[i] + side * d, c);
            }
            if i > 0 {
                let b = base + i as u32 * 4;
                for j in 0..3 {
                    self.m.add_triangle(b - 4 + j, b - 3 + j, b + j);
                    self.m.add_triangle(b - 3 + j, b + j, b + 1 + j);
                }
            }
        }
    }

    pub fn line(&mut self, a: V, b: V, width: f32, c: Color32) {
        let pts = [self.at(a), self.at(b)];
        self.path(&pts, width, |_| c);
    }

    /// Толщина задана в миллиметрах и уменьшается с расстоянием.
    pub fn mm(&self, p: V, w: f32) -> f32 {
        w * scale(p) * self.k
    }

    /// Коробка: только видимые грани, у верхних кромок тонкий блик.
    pub fn block(&mut self, b: Bx, c: Color32, rim: Color32) {
        let (l, h) = (b.lo, b.hi);
        let sides = [
            (EYE.y < l.y, v(0.0, -1.0, 0.0), [v(l.x, l.y, l.z), v(h.x, l.y, l.z), v(h.x, l.y, h.z), v(l.x, l.y, h.z)]),
            (EYE.y > h.y, v(0.0, 1.0, 0.0), [v(l.x, h.y, l.z), v(h.x, h.y, l.z), v(h.x, h.y, h.z), v(l.x, h.y, h.z)]),
            (EYE.x < l.x, v(-1.0, 0.0, 0.0), [v(l.x, l.y, l.z), v(l.x, h.y, l.z), v(l.x, h.y, h.z), v(l.x, l.y, h.z)]),
            (EYE.x > h.x, v(1.0, 0.0, 0.0), [v(h.x, l.y, l.z), v(h.x, h.y, l.z), v(h.x, h.y, h.z), v(h.x, l.y, h.z)]),
            (true, v(0.0, 0.0, 1.0), [v(l.x, l.y, h.z), v(h.x, l.y, h.z), v(h.x, h.y, h.z), v(l.x, h.y, h.z)]),
        ];
        for (seen, n, q) in sides {
            if seen {
                self.face(&q, lit(c, shade(n)));
            }
        }
        self.line(v(l.x, l.y, h.z), v(h.x, l.y, h.z), 1.0, rim);
        let x = if EYE.x > h.x { h.x } else { l.x };
        self.line(v(x, l.y, h.z), v(x, h.y, h.z), 1.0, rim.gamma_multiply(0.55));
    }

    /// Круг в плоскости, заданной двумя осями.
    pub fn disc(&mut self, c: V, a: V, b: V, r: f32, color: Color32) {
        // Граней столько, чтобы углов не было видно, но не больше.
        let n = (8.0 + self.mm(c, r) * 1.3).min(32.0) as usize;
        let pts: Vec<Pos2> = (0..n)
            .map(|i| {
                let (s, k) = (i as f32 / n as f32 * std::f32::consts::TAU).sin_cos();
                self.at(c + a * (k * r) + b * (s * r))
            })
            .collect();
        self.poly(&pts, |_| color);
    }

    /// Мягкое пятно света или тени в плоскости двух осей.
    pub fn glow(&mut self, c: V, a: V, b: V, color: Color32) {
        const N: u32 = 36;
        let base = self.m.vertices.len() as u32;
        let p = self.at(c);
        self.m.colored_vertex(p, color);
        let rings = [(0.25, 0.80), (0.5, 0.42), (0.75, 0.13), (1.0, 0.0)];
        for (k, f) in rings {
            for i in 0..N {
                let (s, q) = (i as f32 / N as f32 * std::f32::consts::TAU).sin_cos();
                let p = self.at(c + a * (q * k) + b * (s * k));
                self.m.colored_vertex(p, color.gamma_multiply(f));
            }
        }
        for i in 0..N {
            let j = (i + 1) % N;
            self.m.add_triangle(base, base + 1 + i, base + 1 + j);
            for r in 0..rings.len() as u32 - 1 {
                let (a, b) = (base + 1 + r * N, base + 1 + (r + 1) * N);
                self.m.add_triangle(a + i, a + j, b + i);
                self.m.add_triangle(a + j, b + i, b + j);
            }
        }
    }
}

fn scale(p: V) -> f32 {
    (EYE.z - GLASS) / (EYE.z - p.z)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn occlusion_follows_the_eye() {
        let card = bx((8.0, 310.0), (205.0, 258.0), (12.0, 138.0));
        assert!(card.hides(v(150.0, 230.0, 5.0)));
        assert!(card.hides(v(150.0, 230.0, 80.0)));
        assert!(!card.hides(v(150.0, 262.0, 80.0)));
        assert!(!card.hides(v(150.0, 230.0, 150.0)));
        assert!(!card.hides(v(400.0, 230.0, 80.0)));
    }

    #[test]
    fn far_things_shrink_towards_the_eye() {
        let s = Draft::new(pos2(0.0, 0.0), 1.0);
        assert_eq!(s.at(v(0.0, 0.0, GLASS)), pos2(0.0, 0.0));
        let p = s.at(v(0.0, 0.0, 0.0));
        assert!(p.x > 50.0 && p.y > 50.0);
    }
}
