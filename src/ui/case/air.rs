//! Воздух: линии тока через весь корпус, по которым бегут порывы. Каждая линия несёт одинаковый расход,
//! поэтому густота и есть сила потока, а начинается и кончается линия только у вентилятора или решётки.
use super::super::theme::*;
use super::parts::{CARD, RAM};
use super::rotor::Rotor;
use super::scene::*;
use super::wind::{Dot, End, Part, STILL, Wind, area, inner};
use eframe::egui::*;
use std::thread::{JoinHandle, spawn};

/// Шаг точек на линии, мм.
const GRAIN: f32 = 9.0;
/// Расход одной линии: вентилятор 120 мм на полном ходу даёт десяток.
const SHARE: f32 = 520.0;
/// Больше линий сливаются в сплошной фон.
const MOST: f32 = 72.0;
/// За сколько секунд новая картина сменяет старую.
const FADE: f32 = 0.9;

/// Один вентилятор как источник или сток воздуха.
#[derive(Clone, Copy)]
pub struct Jet {
    pub fan: Rotor,
    /// 0..1
    pub power: f32,
}

/// Всё, что решает, куда потечёт воздух.
#[derive(Clone, Default)]
pub struct Flow {
    pub inn: Vec<Jet>,
    pub out: Vec<Jet>,
    pub cpu: Vec<Jet>,
    pub gpu: Vec<Jet>,
    /// Насколько горячи процессор и видеокарта, 0..1.
    pub heat: (f32, f32),
    pub tower: Option<Bx>,
}

impl Flow {
    fn jets(&self) -> impl Iterator<Item = &Jet> {
        [&self.inn, &self.out, &self.cpu, &self.gpu].into_iter().flatten()
    }

    /// Поле то же самое, пока разницу не увидит глаз.
    fn near(&self, o: &Flow) -> bool {
        let count = |f: &Flow| [f.inn.len(), f.out.len(), f.cpu.len(), f.gpu.len(), f.tower.is_some() as usize];
        count(self) == count(o)
            && (self.heat.0 - o.heat.0).abs() < 0.12
            && (self.heat.1 - o.heat.1).abs() < 0.12
            && self.jets().zip(o.jets()).all(|(a, b)| a.fan.c == b.fan.c && (a.power - b.power).abs() < 0.05 && (a.power < STILL) == (b.power < STILL))
    }

    /// Что закрывает воздух от глаза.
    fn solids(&self) -> Vec<Bx> {
        let mut all = vec![CARD, RAM];
        all.extend(self.tower);
        all.extend(self.cpu.iter().map(|j| {
            let (c, h) = (j.fan.c, j.fan.half);
            bx((c.x - 12.0, c.x + 11.5), (c.y - h, c.y + h), (c.z - h, c.z + h))
        }));
        all
    }
}

/// Точка линии, готовая к рисованию. Экран в миллиметрах на стекле.
struct Knot {
    at: Pos2,
    side: Vec2,
    /// Секунды от начала линии.
    time: f32,
    color: Color32,
    /// Видимость: края линии, железо впереди, глубина.
    light: f32,
    wide: f32,
}

struct Line {
    knots: Vec<Knot>,
    /// Порывы идут раз в столько секунд, у каждой линии по-своему.
    every: f32,
    phase: f32,
}

#[derive(Default)]
pub struct Air {
    clock: f64,
    /// Для какого состояния посчитана картина.
    key: Option<Flow>,
    now: Vec<Line>,
    old: Vec<Line>,
    /// 0..1, доля новой картины.
    turn: f32,
    job: Option<JoinHandle<Vec<Line>>>,
}

/// Путь в миллиметрах с температурой, до проекции на экран.
pub struct Path {
    pub p: Vec<(V, f32, f32)>,
}

impl Air {
    /// Без анимации поток стоит на месте, но виден сразу.
    pub fn still(&mut self, flow: &Flow) {
        if self.job.is_some() || self.key.as_ref().is_none_or(|k| !k.near(flow)) {
            self.now = lines(flow);
            self.key = Some(flow.clone());
            (self.old, self.job, self.turn) = (vec![], None, 1.0);
        }
    }

    pub fn advance(&mut self, dt: f32, flow: &Flow) {
        self.clock += dt as f64;
        self.turn = (self.turn + dt / FADE).min(1.0);
        if self.turn >= 1.0 {
            self.old.clear();
        }
        if let Some(job) = self.job.take_if(|j| j.is_finished()) {
            self.old = std::mem::replace(&mut self.now, job.join().unwrap_or_default());
            self.turn = 0.0;
        }
        // Пока картина сменяется, новую не считаем: на разгоне иначе мелькало бы.
        let free = self.job.is_none() && (self.turn >= 1.0 || self.now.is_empty());
        if free && self.key.as_ref().is_none_or(|k| !k.near(flow)) {
            let f = flow.clone();
            self.key = Some(flow.clone());
            self.job = Some(spawn(move || lines(&f)));
        }
    }

    /// Все линии одной сеткой. `hush` приглушает их у показаний, чтобы цифры читались.
    pub fn draw(&self, s: &mut Draft, hush: &[Rect]) {
        let (org, k) = (s.at(v(0.0, 0.0, GLASS)), s.mm(v(0.0, 0.0, GLASS), 1.0));
        let turn = self.turn * self.turn * (3.0 - 2.0 * self.turn);
        for (set, fade) in [(&self.old, 1.0 - turn), (&self.now, turn)] {
            if fade <= 0.0 {
                continue;
            }
            for l in set {
                let start = (self.clock % l.every as f64) as f32 + l.phase;
                let mut last = None;
                for n in &l.knots {
                    let at = org + n.at.to_vec2() * k;
                    // Порыв: мягкая голова и длинный хвост, между порывами видно только русло.
                    let since = (start - n.time).rem_euclid(l.every);
                    let gust = (since / 0.10).min(1.0) * (1.0 - since / 0.95).max(0.0).powi(2);
                    let calm = hush.iter().fold(1.0f32, |a, r| a.min((0.10 + r.distance_to_pos(at) / 26.0).min(1.0)));
                    let a = (n.light * (0.17 + 0.83 * gust)).min(1.0) * fade * calm;
                    if a < 0.006 {
                        last = None;
                        continue;
                    }
                    let c = n.color.gamma_multiply(a);
                    // Свет, а не краска: фон под струёй просвечивает.
                    let c = Color32::from_rgba_premultiplied(c.r(), c.g(), c.b(), (c.a() as f32 * 0.6) as u8);
                    let side = n.side * (n.wide * (0.75 + 0.6 * gust) * k).max(1.1);
                    let b = s.m.vertices.len() as u32;
                    s.m.colored_vertex(at + side, Color32::TRANSPARENT);
                    s.m.colored_vertex(at, c);
                    s.m.colored_vertex(at - side, Color32::TRANSPARENT);
                    if let Some(a) = last {
                        for (x, y, z) in [(a, a + 1, b), (a + 1, b, b + 1), (a + 1, a + 2, b + 1), (a + 2, b + 1, b + 2)] {
                            s.m.add_triangle(x, y, z);
                        }
                    }
                    last = Some(b);
                }
            }
        }
    }
}

/// Дробное число из номера, без повторов на глаз.
fn odd(i: usize, k: f32) -> f32 {
    (i as f32 * k + 0.37).fract()
}

/// `i`-я из `n` точек, ровно рассыпанных по кольцу лопастей.
fn seat(f: &Rotor, i: usize, n: usize) -> V {
    let q = (0.13 + 0.70 * (i as f32 + 0.5) / n as f32).sqrt();
    f.on_disc(i as f32 * 2.399_963 + 0.6, q)
}

/// Пути воздуха: сначала всё, что входит в корпус, потом то, что гоняют внутри кулер и карта.
pub fn paths(flow: &Flow, wind: &Wind) -> Vec<Path> {
    let on: Vec<&Jet> = flow.inn.iter().filter(|j| j.power >= STILL).collect();
    let gaps = wind.gaps();
    let drawn: f32 = gaps.iter().map(|g| g.2).sum();
    let total = on.iter().map(|j| j.power * area(&j.fan)).sum::<f32>() + drawn;
    let share = SHARE.max(total / MOST);
    let count = |q: f32| (q / share).round() as usize;

    let fans = inner(flow);
    let mut passed = vec![0u32; fans.len()];
    let mut out = vec![];
    let mut run = |from: Vec<Dot>, start: V, passed: &mut Vec<u32>| {
        let mut hits = vec![0; fans.len()];
        if let Some((way, _)) = wind.trace(start, 1.0, &mut hits, 1) {
            passed.iter_mut().zip(&hits).for_each(|(a, b)| *a += b);
            out.push(finish(from.into_iter().chain(way).collect(), 0.0, flow, wind));
        }
    };
    for j in &on {
        let n = count(j.power * area(&j.fan)).max(3);
        for i in 0..n {
            let p = seat(&j.fan, i, n);
            // От лопастей до выхода из рамки.
            let d = |x: f32| Dot { p: p + j.fan.n * x, speed: j.power, part: Part::Room };
            let Some(edge) = (8..70).map(|x| x as f32).find(|x| wind.part(p + j.fan.n * *x) != Part::Solid) else { continue };
            run(vec![d(6.0), d(edge)], p + j.fan.n * (edge + 0.5), &mut passed);
        }
    }
    let n = count(drawn);
    let (mut sum, mut i) = (0.0, 0);
    for (p, dir, q) in &gaps {
        sum += q;
        while i < n && sum >= (i as f32 + 0.5) / n as f32 * drawn {
            let jog = v(0.0, 6.0 * odd(i, 0.618) - 3.0, 6.0 * odd(i, 0.755) - 3.0);
            let jog = jog - *dir * jog.dot(*dir);
            run(vec![], *p + jog + *dir * 0.5, &mut passed);
            i += 1;
        }
    }

    // Кулер и карта прогоняют больше, чем входит в корпус: недостающее ходит по кругу через них.
    for (f, x) in fans.iter().enumerate() {
        let n = count(x.speed * area(&x.fan));
        let lack = n.saturating_sub(passed[f] as usize);
        let mut loops = 0;
        for i in 0..lack {
            let p = seat(&x.fan, i, lack);
            let (mut back, mut hits) = (vec![0; fans.len()], vec![0; fans.len()]);
            let Some((mut way, from)) = wind.trace(p - x.fan.n * 1.0, -1.0, &mut back, 0) else { continue };
            let Some((rest, to)) = wind.trace(p + x.fan.n * 1.0, 1.0, &mut hits, 0) else { continue };
            // Круги у самого вентилятора это каракули: одного хватает, чтобы показать, что воздух гоняется зря.
            if from == End::Fan && to == End::Fan {
                loops += 1;
                if loops > 1 {
                    continue;
                }
            }
            // Назад шли от вентилятора: у перевёрнутого пути каждый отрезок отдаёт свою деталь следующей точке.
            way.insert(0, Dot { p, speed: x.speed, part: way[0].part });
            way.reverse();
            (1..way.len()).rev().for_each(|i| way[i].part = way[i - 1].part);
            let start = if from == End::Open { 0.0 } else { wind.warm(way[0].p) };
            passed[f] += 1;
            way.extend(rest);
            out.push(finish(way, start, flow, wind));
        }
    }
    out
}

/// Сгладить изломы на гранях ячеек, разложить равным шагом и нагреть там, где путь идёт сквозь рёбра.
fn finish(way: Vec<Dot>, start: f32, flow: &Flow, wind: &Wind) -> Path {
    let mut p = vec![way[0]];
    let mut left = GRAIN;
    for w in way.windows(2) {
        let (a, b) = (w[0], w[1]);
        let len = (b.p - a.p).len();
        // Где путь входит в деталь или выходит из неё, точка нужна обязательно: иначе угол срежется.
        if a.part != b.part && left < GRAIN - 0.05 {
            p.push(a);
            left = GRAIN;
        }
        let mut d = left;
        while d <= len {
            let q = d / len;
            p.push(Dot { p: a.p + (b.p - a.p) * q, speed: a.speed + (b.speed - a.speed) * q, part: b.part });
            d += GRAIN;
        }
        left = d - len;
    }
    for _ in 0..5 {
        let old = p.clone();
        for i in 1..p.len().saturating_sub(1) {
            let (a, b, c) = (old[i - 1], old[i], old[i + 1]);
            let q = (a.p + b.p * 2.0 + c.p) * 0.25;
            // Угол детали не срезаем, вход и выход остаются на месте.
            if c.part == b.part && wind.part(q) == b.part {
                p[i] = Dot { p: q, speed: (a.speed + 2.0 * b.speed + c.speed) / 4.0, ..b };
            }
        }
    }
    let (mut heat, mut time) = (start, 0.0);
    let mut out = vec![];
    for i in 0..p.len() {
        if i > 0 {
            let len = (p[i].p - p[i - 1].p).len();
            // Медленный воздух рисуем чуть живее настоящего, иначе он стоит на месте.
            time += len / (60.0 + 330.0 * ((p[i].speed + p[i - 1].speed) / 2.0).powf(0.7));
            let hot = match p[i].part {
                Part::Tower => flow.heat.0,
                Part::Card => flow.heat.1,
                _ => 0.0,
            };
            // Греется в рёбрах, потом смешивается с соседним воздухом.
            let (goal, reach) = if hot > heat { (hot, 16.0) } else { (wind.warm(p[i].p).min(heat), 260.0) };
            heat += (goal - heat) * (1.0 - (-len / reach).exp());
        }
        out.push((p[i].p, heat, time));
    }
    Path { p: out }
}

/// Вся картина для одного состояния. Считается в стороне от кадра.
fn lines(flow: &Flow) -> Vec<Line> {
    let wind = Wind::new(flow);
    let solids = flow.solids();
    let flat = Draft::new(Pos2::ZERO, 1.0);
    let all = paths(flow, &wind);
    all.iter()
        .enumerate()
        .filter(|(_, w)| w.p.len() > 3)
        .map(|(i, w)| {
            let n = w.p.len();
            let at: Vec<Pos2> = w.p.iter().map(|p| flat.at(p.0)).collect();
            let seen: Vec<f32> = w
                .p
                .iter()
                .map(|p| {
                    // Тот же луч зрения, но до самой платы: есть ли деталь позади струи.
                    let far = EYE + (p.0 - EYE) * (EYE.z / (EYE.z - p.0.z));
                    if solids.iter().any(|b| b.hides(p.0)) {
                        0.0
                    } else if solids.iter().any(|b| b.hides(far)) {
                        // Перед самой деталью струя бледнее, чтобы не казалось, что она идёт сквозь неё.
                        0.4
                    } else {
                        1.0
                    }
                })
                .collect();
            let knots = (0..n)
                .map(|j| {
                    let (p, heat, time) = w.p[j];
                    let (a, b) = (j.saturating_sub(1), (j + 1).min(n - 1));
                    let ends = (j as f32 / 3.0).min(1.0) * ((n - 1 - j) as f32 / 2.0).min(1.0);
                    // Из-за железа выходит без резкого края, но поверх железа не ложится.
                    let seen = seen[j].min((seen[a] + seen[b]) / 2.0);
                    Knot {
                        at: at[j],
                        side: (at[b] - at[a]).normalized().rot90(),
                        time,
                        color: tint(heat),
                        // Янтарное на тёмном заметно слабее голубого.
                        light: ends * seen * (0.55 + 0.45 * p.z / GLASS) * (1.0 + 2.2 * heat).min(1.9),
                        wide: flat.mm(p, 3.3),
                    }
                })
                .collect();
            let every = 1.7 + 1.5 * odd(i, 0.618);
            Line { knots, every, phase: every * odd(i, 0.755) }
        })
        .collect()
}

/// Середина между голубым и янтарным серая и ничего не говорит, поэтому воздух проходит её быстро.
fn tint(h: f32) -> Color32 {
    heat_color(if h < 0.55 { 0.55 * (1.0 - (1.0 - h / 0.55).powf(2.2)) } else { h })
}

/// 0 холодный, 0.55 тёплый, 1 горячий.
pub fn heat_color(h: f32) -> Color32 {
    if h < 0.55 { AIR_COLD.lerp_to_gamma(AIR_WARM, (h / 0.55).max(0.0)) } else { AIR_WARM.lerp_to_gamma(AIR_HOT, ((h - 0.55) / 0.45).min(1.0)) }
}

#[cfg(test)]
mod tests {
    use super::super::rotor::Kind;
    use super::*;

    fn flow(power: f32) -> Flow {
        let jet = |c| Jet { fan: Rotor::new(c, v(-1.0, 0.0, 0.0), 60.0, Kind::Case), power };
        Flow { inn: vec![jet(v(487.0, 90.0, 95.0))], out: vec![jet(v(13.0, 116.0, 118.0))], ..Default::default() }
    }

    #[test]
    fn small_changes_keep_the_picture() {
        assert!(flow(0.50).near(&flow(0.53)));
        assert!(!flow(0.50).near(&flow(0.60)));
        // Остановка видна всегда, даже если скорость и была мала.
        assert!(!flow(0.04).near(&flow(0.0)));
    }

    #[test]
    fn faster_fans_give_more_and_faster_air() {
        let total = |power| {
            let f = flow(power);
            let p = paths(&f, &Wind::new(&f));
            (p.len(), p.iter().map(|p| p.p.last().unwrap().2).sum::<f32>() / p.len() as f32)
        };
        let ((few, slow), (many, fast)) = (total(0.3), total(0.9));
        assert!(many as f32 > few as f32 * 1.8, "{few} {many}");
        assert!(fast < slow * 0.7, "{fast} {slow}");
    }

    #[test]
    fn picture_comes_from_the_side_and_replaces_the_old_one() {
        let mut air = Air::default();
        let settle = |air: &mut Air, f: &Flow| {
            air.advance(0.01, f);
            while air.job.as_ref().is_some_and(|j| !j.is_finished()) {
                std::thread::yield_now();
            }
            (0..100).for_each(|_| air.advance(0.02, f));
        };
        settle(&mut air, &flow(0.8));
        assert!(!air.now.is_empty() && air.old.is_empty() && air.turn == 1.0);
        settle(&mut air, &flow(0.0));
        assert!(air.now.is_empty() && air.old.is_empty());
    }
}
