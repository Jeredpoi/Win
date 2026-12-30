//! Поле скоростей в корпусе. Вентиляторы задают расход, железо и стенки не пускают, решётки дышат,
//! а давление само находит, куда деться остальному воздуху.
use super::air::Flow;
use super::parts::{CARD, DECK, RAM, TOWER, WIDTH};
use super::rotor::{Kind, Rotor};
use super::scene::*;

/// Крупнее ячейка: струи теряют форму. Мельче: счёт дольше, а на глаз то же.
const CELL: f32 = 15.0;
/// Половина толщины корпусного вентилятора.
const DEEP: f32 = 12.5;
/// Медленнее вентилятор считаем стоящим.
pub const STILL: f32 = 0.03;

type A3 = [f32; 3];
const fn arr(p: V) -> A3 {
    [p.x, p.y, p.z]
}
fn vec(p: A3) -> V {
    v(p[0], p[1], p[2])
}
/// Ближе к стенке деталь считаем стоящей вплотную: щели в несколько миллиметров воздух не водят.
const TIGHT: f32 = 8.0;

fn has(b: Bx, p: V) -> bool {
    (0..3).all(|a| {
        let (lo, x) = (arr(b.lo)[a], arr(p)[a]);
        (x >= lo || lo <= TIGHT) && x < arr(b.hi)[a]
    })
}

/// Где находится точка.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Part {
    Room,
    Card,
    Tower,
    /// Память, радиатор, рамка вентилятора, всё за стенками.
    Solid,
}

/// Точка пути и скорость в ней в долях от полного хода вентилятора.
#[derive(Clone, Copy)]
pub struct Dot {
    pub p: V,
    pub speed: f32,
    /// Где путь был перед этой точкой: сама она часто лежит ровно на грани.
    pub part: Part,
}

/// Чем кончился путь.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum End {
    /// Вентилятор или решётка на стенке.
    Open,
    /// Вернулся в тот же внутренний вентилятор.
    Fan,
}

/// Сетка с одной пустой ячейкой вокруг. Скорости живут на гранях: `u[a][i]` на нижней по оси `a` грани ячейки `i`.
pub struct Wind {
    ax: [Vec<f32>; 3],
    step: [usize; 3],
    part: Vec<Part>,
    /// Насколько грань проницаема: 0 глухая или с заданной скоростью, 1 свободная.
    open: [Vec<f32>; 3],
    u: [Vec<f32>; 3],
    /// Номер внутреннего вентилятора на грани, с единицы.
    gate: [Vec<u8>; 3],
    warm: Vec<f32>,
    /// Наибольшая невязка ячейки в долях её расхода.
    #[cfg(test)]
    pub slack: f32,
}

/// Внутренний вентилятор: процессора или карты.
pub struct Inner {
    pub fan: Rotor,
    pub speed: f32,
}

/// Кулер продувает рёбра одним потоком, сколько бы вентиляторов на нём ни стояло. У карты каждый сам по себе.
pub fn inner(flow: &Flow) -> Vec<Inner> {
    let mean = flow.cpu.iter().map(|j| j.power).sum::<f32>() / flow.cpu.len().max(1) as f32;
    let on = |p: f32| if p < STILL { 0.0 } else { p };
    let cpu = flow.cpu.iter().map(|j| Inner { fan: j.fan, speed: on(mean) * 0.8 });
    cpu.chain(flow.gpu.iter().map(|j| Inner { fan: j.fan, speed: on(j.power) * 0.7 })).collect()
}

/// Кольцо лопастей: у ступицы и за краем тяги нет.
fn ring(q: f32) -> f32 {
    ((q - 0.22) / 0.12).clamp(0.0, 1.0) * ((1.02 - q) / 0.10).clamp(0.0, 1.0)
}

pub fn area(f: &Rotor) -> f32 {
    std::f32::consts::PI * f.r() * f.r() * 0.86
}

/// Положение относительно вентилятора: вдоль оси, по сторонам рамки, поперёк оси.
struct Rel {
    d: f32,
    side: f32,
    lat: V,
}

fn rel(f: &Rotor, p: V) -> Rel {
    let o = p - f.c;
    let d = o.dot(f.n);
    let (u, w) = (f.on_disc(0.0, 1.0) - f.c, f.on_disc(std::f32::consts::FRAC_PI_2, 1.0) - f.c);
    Rel { d, side: o.dot(u.unit()).abs().max(o.dot(w.unit()).abs()), lat: o - f.n * d }
}

impl Wind {
    pub fn new(flow: &Flow) -> Self {
        let mut w = Self::room(flow);
        let edge: Vec<(Rotor, f32, bool)> = flow.inn.iter().map(|j| (j, false)).chain(flow.out.iter().map(|j| (j, true))).map(|(j, out)| (j.fan, if j.power < STILL { 0.0 } else { j.power }, out)).collect();
        let inside = inner(flow);

        // Вентилятор на стенке вместе со всем, что между ним и стенкой, это труба с заданным расходом.
        let mut own = vec![0usize; w.part.len()];
        w.each(|w, id, _, c| {
            if let Some(i) = edge.iter().position(|(f, _, out)| {
                let r = rel(f, c);
                r.side < f.half && if *out { r.d > -DEEP } else { r.d < DEEP }
            }) {
                w.part[id] = Part::Solid;
                own[id] = i + 1;
            }
        });
        // Радиатор СЖО занимает и промежутки между своими вентиляторами.
        if flow.tower.is_none() {
            let top: Vec<_> = flow.out.iter().filter(|j| j.fan.n.y < -0.5 && j.fan.c.y > DEEP * 2.0).map(|j| j.fan).collect();
            if let (Some(a), Some(b)) = (top.first(), top.last()) {
                w.each(|w, id, _, p| {
                    if p.y < a.c.y - DEEP && p.x > a.c.x - a.half && p.x < b.c.x + b.half {
                        w.part[id] = Part::Solid;
                    }
                });
            }
        }
        w.doors(flow);
        let mut aim: [Vec<f32>; 3] = std::array::from_fn(|_| vec![0.0; w.part.len()]);

        let mut sums = vec![0.0; edge.len()];
        w.faces(|w, a, id, c| {
            let (lo, hi) = (id - w.step[a], id);
            let i = own[lo].max(own[hi]);
            if i == 0 || (w.part[lo] == Part::Solid) == (w.part[hi] == Part::Solid) {
                return;
            }
            let (f, power, _) = &edge[i - 1];
            let q = rel(f, c).lat.len() / f.r();
            if *power > 0.0 {
                w.open[a][id] = 0.0;
                aim[a][id] = arr(f.n)[a] * ring(q);
                sums[i - 1] += (aim[a][id] * w.size(a, id)).abs();
            } else {
                // Сквозь стоящие лопасти воздух только сочится.
                w.open[a][id] = if q < 1.0 { 0.08 * arr(f.n)[a].abs() } else { 0.0 };
            }
        });
        w.faces(|w, a, id, _| {
            let i = own[id - w.step[a]].max(own[id]);
            if i > 0 && sums[i - 1] > 0.0 {
                aim[a][id] *= edge[i - 1].1 * area(&edge[i - 1].0) / sums[i - 1];
            }
        });

        for (n, x) in inside.iter().enumerate() {
            // Вентиляторы одного кулера гонят один и тот же воздух: разным расходам между ними некуда деться.
            let all = x.speed * area(if x.fan.kind == Kind::Case { &inside[0].fan } else { &x.fan });
            let (f, axis) = (&x.fan, if x.fan.n.x.abs() > 0.5 { 0 } else { 1 });
            let at = w.ax[axis].iter().copied().min_by(|a, b| (a - arr(f.c)[axis]).abs().total_cmp(&(b - arr(f.c)[axis]).abs())).unwrap();
            let slab = |p: V| f.kind == Kind::Case && rel(f, p).d.abs() < DEEP + 1.0 && rel(f, p).side < f.half;
            let mut sum = 0.0;
            w.faces(|w, a, id, c| {
                let lo = id - w.step[a];
                if w.part[lo] == Part::Solid || w.part[id] == Part::Solid {
                    return;
                }
                if a != axis {
                    if slab(w.mid(lo)) != slab(w.mid(id)) {
                        w.open[a][id] = 0.0;
                    }
                } else if (arr(c)[a] - at).abs() < 0.1 && rel(f, c).side < f.half {
                    let q = rel(f, c).lat.len() / f.r();
                    w.gate[a][id] = n as u8 + 1;
                    w.open[a][id] = if x.speed == 0.0 && f.kind == Kind::Case && q < 1.0 { 0.4 } else { 0.0 };
                    aim[a][id] = arr(f.n)[a] * ring(q) * (x.speed > 0.0) as u8 as f32;
                    sum += (aim[a][id] * w.size(a, id)).abs();
                }
            });
            w.faces(|w, a, id, _| {
                if w.gate[a][id] as usize == n + 1 && sum > 0.0 {
                    aim[a][id] *= all / sum;
                }
            });
        }

        // Струя за лопастями держится сама и закручена: без неё воздух расползался бы от вентилятора во все стороны.
        let jets: Vec<(Rotor, f32)> = edge.iter().filter(|e| !e.2).map(|e| (e.0, e.1)).chain(inside.iter().filter(|x| x.fan.kind == Kind::Case).map(|x| (x.fan, x.speed))).filter(|j| j.1 > 0.0).collect();
        w.faces(|w, a, id, c| {
            if w.open[a][id] == 1.0 && w.part[id] == Part::Room && w.part[id - w.step[a]] == Part::Room {
                aim[a][id] = jets.iter().map(|(f, power)| arr(w.jet(f, *power, c))[a]).sum();
            }
        });

        let mut p = vec![0.0; w.part.len()];
        w.settle(&aim, &mut p);
        w.mix(flow.heat);
        // Горячее всплывает: слабее любого вентилятора, но без вентиляторов решает только это.
        w.faces(|w, a, id, _| {
            if a == 1 && w.open[a][id] == 1.0 {
                aim[a][id] -= 0.12 * (w.warm[id] + w.warm[id - w.step[a]]);
            }
        });
        w.settle(&aim, &mut p);
        w.mix(flow.heat);
        w
    }

    /// Пустая сетка: линии ложатся точно на грани деталей и вентиляторов.
    fn room(flow: &Flow) -> Self {
        let mut ax = [vec![0.0, WIDTH], vec![0.0, DECK], vec![0.0, GLASS]];
        let boxes = [Some(CARD), flow.tower, Some(RAM)];
        let mut marks: Vec<(usize, f32)> = boxes.iter().flatten().flat_map(|b| (0..3).flat_map(|a| [(a, arr(b.lo)[a]), (a, arr(b.hi)[a])])).collect();
        for j in [&flow.gpu, &flow.cpu, &flow.inn, &flow.out].into_iter().flatten() {
            for a in 0..3 {
                if arr(j.fan.n)[a].abs() > 0.95 {
                    let c = arr(j.fan.c)[a];
                    marks.extend([(a, c), (a, c - DEEP), (a, c + DEEP)]);
                }
            }
        }
        for (a, x) in marks {
            if x > TIGHT && x < ax[a][1] - TIGHT && ax[a].iter().all(|y| (x - y).abs() > 2.0) {
                ax[a].push(x);
            }
        }
        let ax = ax.map(|mut l| {
            l.sort_by(f32::total_cmp);
            let mut all = vec![0.0];
            for s in l.windows(2) {
                let n = ((s[1] - s[0]) / CELL).ceil().max(1.0) as usize;
                all.extend((1..=n).map(|i| s[0] + (s[1] - s[0]) * i as f32 / n as f32));
            }
            all
        });
        let n = [0, 1, 2].map(|a: usize| ax[a].len() + 1);
        let step = [n[1] * n[2], n[2], 1];
        let len = n[0] * step[0];
        let zero = || std::array::from_fn(|_| vec![0.0; len]);
        let mut w = Self {
            ax,
            step,
            part: vec![Part::Solid; len],
            open: zero(),
            u: zero(),
            gate: std::array::from_fn(|_| vec![0; len]),
            warm: vec![0.0; len],
            #[cfg(test)]
            slack: 0.0,
        };
        w.each(|w, id, _, c| {
            w.part[id] = if has(CARD, c) {
                Part::Card
            } else if flow.tower.is_some_and(|t| has(t, c)) {
                Part::Tower
            } else if has(RAM, c) {
                Part::Solid
            } else {
                Part::Room
            }
        });
        w
    }

    /// Что пропускает каждая грань.
    fn doors(&mut self, flow: &Flow) {
        let front = flow.inn.iter().any(|j| j.fan.n.x < -0.5);
        let rear = flow.out.iter().any(|j| j.fan.n.x < -0.5);
        self.faces(|w, a, id, c| {
            let (lo, hi) = (w.part[id - w.step[a]], w.part[id]);
            // Верх карты у торцов открыт, снизу кожух.
            let slot = c.y < CARD.lo.y + (CARD.hi.y - CARD.lo.y) * 0.4;
            let at = arr(c)[a];
            let wall = at < 0.1 || at > *w.ax[a].last().unwrap() - 0.1;
            w.open[a][id] = if wall {
                if lo == Part::Solid && hi == Part::Solid {
                    return;
                }
                match a {
                    // Заглушки слотов и решётка на месте заднего вентилятора.
                    0 if at < 0.1 && c.y > CARD.lo.y && c.z < CARD.hi.z => 0.05,
                    0 if at < 0.1 && !rear && c.y > TOWER.lo.y && c.y < TOWER.hi.y && c.z > RAM.hi.z => 0.25,
                    // Спереди решётка дышит, только если её не заняли вентиляторы.
                    0 if at > 0.1 && !front && c.y > 12.0 && c.z > 30.0 && c.z < 165.0 => 0.35,
                    1 if at < 0.1 && c.x > TOWER.lo.x && c.z > 40.0 && c.z < 175.0 => 0.10,
                    _ => 0.0,
                }
            } else {
                match (lo, hi) {
                    (Part::Solid, _) | (_, Part::Solid) => 0.0,
                    // Рёбра карты стоят поперёк неё, рёбра башни вдоль потока.
                    (Part::Card, Part::Card) => [0.05, 1.0, 1.0][a],
                    (Part::Tower, Part::Tower) => [0.6, 0.6, 0.05][a],
                    (Part::Card, _) | (_, Part::Card) => if slot { [0.3, 0.0, 1.0][a] } else { 0.0 },
                    (Part::Tower, _) | (_, Part::Tower) => [0.6, 0.0, 0.0][a],
                    _ => 1.0,
                }
            };
        });
    }

    /// Скорость затопленной струи в точке: расширяется, слабеет и упирается в железо.
    fn jet(&self, f: &Rotor, power: f32, p: V) -> V {
        let r = rel(f, p);
        let d = r.d - DEEP;
        if d < 0.0 {
            return v(0.0, 0.0, 0.0);
        }
        let wide = f.r() + d * 0.17;
        let q = r.lat.len() / wide;
        if q >= 1.0 {
            return v(0.0, 0.0, 0.0);
        }
        let from = f.c + f.n * DEEP + r.lat * (f.r() / wide);
        let n = ((p - from).len() / 11.0) as usize;
        let clear = (1..n).all(|i| matches!(self.part(from + (p - from) * (i as f32 / n as f32)), Part::Room | Part::Tower));
        if !clear {
            return v(0.0, 0.0, 0.0);
        }
        let speed = power * f.r() / wide * (1.0 - q * q);
        let (n, l) = (f.n, r.lat * (1.0 / f.r()));
        let turn = v(n.y * l.z - n.z * l.y, n.z * l.x - n.x * l.z, n.x * l.y - n.y * l.x);
        n * speed + turn * (speed * 0.45 * (-d / 90.0).exp())
    }

    /// Поправить желаемые скорости так, чтобы воздух нигде не копился и не пропадал.
    fn settle(&mut self, aim: &[Vec<f32>; 3], p: &mut [f32]) {
        let len = p.len();
        let mut c: [Vec<f32>; 3] = std::array::from_fn(|_| vec![0.0; len]);
        self.faces(|w, a, id, _| c[a][id] = w.open[a][id] * w.size(a, id) / w.gap(a, id));
        let mut wet = vec![];
        self.each(|w, id, _, _| {
            if w.part[id] == Part::Solid {
                return;
            }
            let sum: f32 = (0..3).map(|a| c[a][id] + c[a][id + w.step[a]]).sum();
            if sum > 0.0 {
                let div: f32 = (0..3).map(|a| aim[a][id + w.step[a]] * w.size(a, id + w.step[a]) - aim[a][id] * w.size(a, id)).sum();
                let out: f32 = (0..3).map(|a| [(id, id - w.step[a]), (id + w.step[a], id + w.step[a])].iter().filter(|x| w.part[x.1] == Part::Solid).map(|x| c[a][x.0]).sum::<f32>()).sum();
                wet.push((id, div, 1.0 / sum, out));
            }
        });
        let vents: f32 = wet.iter().map(|x| x.3).sum();
        let s = self.step;
        for turn in 0..500 {
            let mut worst = 0.0f32;
            for &(id, div, k, _) in &wet {
                let pull = c[0][id] * p[id - s[0]] + c[0][id + s[0]] * p[id + s[0]] + c[1][id] * p[id - s[1]] + c[1][id + s[1]] * p[id + s[1]] + c[2][id] * p[id - 1] + c[2][id + 1] * p[id + 1];
                let gap = (pull - div) * k - p[id];
                worst = worst.max((gap / k).abs());
                p[id] += gap * 1.86;
            }
            if worst < CELL * CELL * 0.002 {
                break;
            }
            // Общее давление через тесные решётки сходится медленно, поэтому двигаем его сразу целиком.
            if turn % 10 == 9 && vents > 0.0 {
                let up = -wet.iter().map(|x| x.1 + x.3 * p[x.0]).sum::<f32>() / vents;
                wet.iter().for_each(|x| p[x.0] += up);
            }
        }
        self.faces(|w, a, id, _| w.u[a][id] = aim[a][id] - w.open[a][id] * (p[id] - p[id - w.step[a]]) / w.gap(a, id));
        #[cfg(test)]
        {
            let mut worst = 0.0f32;
            for x in &wet {
                worst = worst.max((0..3).map(|a| self.flux(a, x.0 + s[a]) - self.flux(a, x.0)).sum::<f32>().abs());
            }
            self.slack = worst / (CELL * CELL);
        }
    }

    /// Температура воздуха, 0..1: приходит вместе с потоком, растёт только в горячих рёбрах.
    fn mix(&mut self, (cpu, gpu): (f32, f32)) {
        let mut cells = vec![];
        self.each(|w, id, _, _| if w.part[id] != Part::Solid { cells.push(id) });
        for turn in 0..16 {
            for i in 0..cells.len() {
                let id = cells[if turn % 2 == 0 { i } else { cells.len() - 1 - i }];
                let (mut sum, mut heat) = (1e-3, 0.0);
                for a in 0..3 {
                    let s = self.step[a];
                    for (q, from) in [(self.flux(a, id), id - s), (-self.flux(a, id + s), id + s)] {
                        if q > 0.0 {
                            sum += q;
                            heat += q * self.warm[from];
                        }
                    }
                }
                let t = heat / sum;
                let hot = match self.part[id] {
                    Part::Card => gpu,
                    Part::Tower => cpu,
                    _ => 0.0,
                };
                self.warm[id] = t + (hot - t).max(0.0) * 0.35;
            }
        }
    }

    /// Все ячейки корпуса: номер, место в сетке, центр.
    fn each(&mut self, mut f: impl FnMut(&mut Self, usize, [usize; 3], V)) {
        let n = [0, 1, 2].map(|a: usize| self.ax[a].len() - 1);
        for i in 1..=n[0] {
            for j in 1..=n[1] {
                for k in 1..=n[2] {
                    let id = i * self.step[0] + j * self.step[1] + k;
                    let c = self.mid(id);
                    f(self, id, [i, j, k], c);
                }
            }
        }
    }

    /// Все грани: ось, номер, центр.
    fn faces(&mut self, mut f: impl FnMut(&mut Self, usize, usize, V)) {
        let n = [0, 1, 2].map(|a: usize| self.ax[a].len() - 1);
        for a in 0..3 {
            let up = [0, 1, 2].map(|b: usize| n[b] + (a == b) as usize);
            for i in 1..=up[0] {
                for j in 1..=up[1] {
                    for k in 1..=up[2] {
                        let id = i * self.step[0] + j * self.step[1] + k;
                        let at = [i, j, k];
                        let c = std::array::from_fn(|b| if a == b { self.ax[b][at[b] - 1] } else { (self.ax[b][at[b] - 1] + self.ax[b][at[b]]) / 2.0 });
                        f(self, a, id, vec(c));
                    }
                }
            }
        }
    }

    fn cell(&self, id: usize) -> [usize; 3] {
        [id / self.step[0], id % self.step[0] / self.step[1], id % self.step[1]]
    }
    /// Ширина ячейки, у внешних пустых как у соседей по порядку величины.
    fn wide(&self, a: usize, i: usize) -> f32 {
        if i == 0 || i >= self.ax[a].len() { CELL } else { self.ax[a][i] - self.ax[a][i - 1] }
    }
    fn mid(&self, id: usize) -> V {
        let c = self.cell(id);
        vec(std::array::from_fn(|a| (self.ax[a][c[a] - 1] + self.ax[a][c[a].min(self.ax[a].len() - 1)]) / 2.0))
    }
    /// Площадь грани.
    fn size(&self, a: usize, id: usize) -> f32 {
        let c = self.cell(id);
        (0..3).filter(|b| *b != a).map(|b| self.wide(b, c[b])).product()
    }
    /// Расстояние между центрами по обе стороны грани.
    fn gap(&self, a: usize, id: usize) -> f32 {
        let i = self.cell(id)[a];
        (self.wide(a, i) + self.wide(a, i - 1)) / 2.0
    }
    fn flux(&self, a: usize, id: usize) -> f32 {
        self.u[a][id] * self.size(a, id)
    }

    fn find(&self, p: V) -> Option<usize> {
        let mut id = 0;
        for a in 0..3 {
            let (x, l) = (arr(p)[a], &self.ax[a]);
            if x < 0.0 || x > *l.last().unwrap() {
                return None;
            }
            id += l.partition_point(|y| *y <= x).clamp(1, l.len() - 1) * self.step[a];
        }
        Some(id)
    }
    pub fn part(&self, p: V) -> Part {
        self.find(p).map_or(Part::Solid, |i| self.part[i])
    }
    pub fn warm(&self, p: V) -> f32 {
        self.find(p).map_or(0.0, |i| self.warm[i])
    }

    /// Щели, через которые воздух входит сам: точка на стенке, куда вдувает, расход.
    pub fn gaps(&self) -> Vec<(V, V, f32)> {
        let mut out = vec![];
        for id in 0..self.part.len() {
            if self.part[id] == Part::Solid {
                continue;
            }
            for a in 0..3 {
                let s = self.step[a];
                for (face, next, sign) in [(id, id - s, 1.0), (id + s, id + s, -1.0)] {
                    let q = self.flux(a, face) * sign;
                    if self.part[next] == Part::Solid && self.open[a][face] > 0.0 && q > 0.0 {
                        let mut p = arr(self.mid(id));
                        p[a] = self.ax[a][self.cell(face)[a] - 1];
                        let mut n = [0.0; 3];
                        n[a] = sign;
                        out.push((vec(p), vec(n), q));
                    }
                }
            }
        }
        out
    }

    /// Путь вдоль потока, `dir` -1 ведёт назад. Внутри ячейки решение точное (метод Поллока),
    /// поэтому сквозь глухую грань путь не пройдёт. `hits` считает проходы внутренних вентиляторов.
    pub fn trace(&self, from: V, dir: f32, hits: &mut [u32], limit: u32) -> Option<(Vec<Dot>, End)> {
        let mut id = self.find(from).filter(|i| self.part[*i] != Part::Solid)?;
        let mut p = arr(from);
        let mut out = vec![];
        for _ in 0..700 {
            let at = self.cell(id);
            let (mut vel, mut bend, mut time, mut way) = ([0.0; 3], [0.0; 3], f32::INFINITY, (0, true));
            for a in 0..3 {
                let (lo, hi) = (self.u[a][id] * dir, self.u[a][id + self.step[a]] * dir);
                let (x0, x1) = (self.ax[a][at[a] - 1], self.ax[a][at[a]]);
                bend[a] = (hi - lo) / (x1 - x0);
                vel[a] = lo + bend[a] * (p[a] - x0);
                let (end, left) = if vel[a] > 0.0 { (hi, x1 - p[a]) } else { (lo, x0 - p[a]) };
                if vel[a] == 0.0 || end * vel[a] <= 0.0 {
                    continue;
                }
                let k = end / vel[a];
                let t = if (k - 1.0).abs() < 1e-3 { left / vel[a] } else { k.ln() / bend[a] };
                if t < time {
                    (time, way) = (t.max(0.0), (a, vel[a] > 0.0));
                }
            }
            if !time.is_finite() {
                return None;
            }
            let start = p;
            for h in [0.5, 1.0] {
                let t = time * h;
                let mut now = [0.0; 3];
                for a in 0..3 {
                    let g = bend[a] * t;
                    now[a] = vel[a] * g.exp();
                    p[a] = (start[a] + vel[a] * if g.abs() < 1e-4 { t } else { (g.exp() - 1.0) / bend[a] }).clamp(self.ax[a][at[a] - 1], self.ax[a][at[a]]);
                }
                if h == 1.0 {
                    p[way.0] = self.ax[way.0][if way.1 { at[way.0] } else { at[way.0] - 1 }];
                }
                out.push(Dot { p: vec(p), speed: vec(now).len(), part: self.part[id] });
            }
            let face = if way.1 { id + self.step[way.0] } else { id };
            let gate = self.gate[way.0][face];
            if gate > 0 {
                let h = &mut hits[gate as usize - 1];
                if *h >= limit {
                    return Some((out, End::Fan));
                }
                *h += 1;
            }
            id = if way.1 { face } else { id - self.step[way.0] };
            if self.part[id] == Part::Solid {
                return Some((out, End::Open));
            }
        }
        None
    }

    /// Расход через внешние отверстия: внутрь и наружу.
    #[cfg(test)]
    pub fn through(&self) -> (f32, f32) {
        let mut io = (0.0, 0.0);
        for id in 0..self.part.len() {
            if self.part[id] == Part::Solid {
                continue;
            }
            for a in 0..3 {
                let s = self.step[a];
                for (q, next) in [(self.flux(a, id), id - s), (-self.flux(a, id + s), id + s)] {
                    if self.part[next] == Part::Solid {
                        if q > 0.0 { io.0 += q } else { io.1 -= q }
                    }
                }
            }
        }
        io
    }
}
