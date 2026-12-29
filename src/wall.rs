//! Оценка расхода от розетки: сверяем датчики чипов с показаниями ваттметра.
//! От розетки = добавка (плата, память, диски, монитор) + потери × (процессор + видеокарта).
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;

/// Один замер: прибор и чипы в те же секунды.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Point {
    pub wall: f32,
    pub chips: f32,
    /// Была ли видна мощность видеокарты: без неё сумма означает другое.
    pub gpu: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub base: f32,
    pub k: f32,
}

impl Line {
    pub fn at(&self, chips: f32) -> f32 {
        self.base + self.k * chips
    }
}

/// Блок питания теряет от нуля до четверти взятого из розетки.
const K: (f32, f32) = (1.0, 1.35);
/// Наклон виден, только если нагрузка в замерах заметно разная.
pub const SPREAD: f32 = 40.0;
const MOST: usize = 8;
/// Сначала даём вернуться в игру, потом столько же секунд усредняем.
pub const PREPARE: u64 = 10;
pub const AVERAGE: u64 = 10;

pub fn spread(points: &[Point]) -> f32 {
    let ends = points.iter().fold((f32::MAX, f32::MIN), |a, p| (a.0.min(p.chips), a.1.max(p.chips)));
    (ends.1 - ends.0).max(0.0)
}

pub fn fit(points: &[Point]) -> Option<Line> {
    if points.is_empty() {
        return None;
    }
    let n = points.len() as f32;
    let (x, y) = points.iter().fold((0.0, 0.0), |a, p| (a.0 + p.chips / n, a.1 + p.wall / n));
    let mut k = 1.0;
    if spread(points) >= SPREAD {
        let (xy, xx) = points.iter().fold((0.0, 0.0), |a, p| (a.0 + (p.chips - x) * (p.wall - y), a.1 + (p.chips - x).powi(2)));
        k = (xy / xx).clamp(K.0, K.1);
    }
    Some(Line { base: (y - k * x).max(0.0), k })
}

/// Добавляет замер или объясняет, почему он не годится.
pub fn add(points: &mut Vec<Point>, p: Point) -> Result<(), String> {
    if !p.wall.is_finite() || !p.chips.is_finite() || p.wall <= 0.0 || p.wall > 3000.0 {
        return Err("Введите число ватт с прибора, например 340".into());
    }
    if p.wall < p.chips {
        return Err(format!(
            "Так не бывает: прибор показал {:.0} Вт, а процессор и видеокарта взяли {:.0} Вт. Проверьте, что ПК включён через ваттметр",
            p.wall, p.chips
        ));
    }
    if points.iter().any(|o| o.gpu != p.gpu) {
        return Err("В прежних замерах был другой набор датчиков. Сбросьте их и начните заново".into());
    }
    let mut all = points.clone();
    all.push(p);
    let line = fit(&all).unwrap();
    if all.iter().any(|o| (line.at(o.chips) - o.wall).abs() > (o.wall * 0.08).max(15.0)) {
        return Err("Замер не сходится с прежними. Повторите при ровной нагрузке, а если к прибору подключили что-то ещё, сбросьте прежние".into());
    }
    if all.len() > MOST {
        all.remove(0);
    }
    *points = all;
    Ok(())
}

/// Ватты от розетки сейчас. `None`, если замеров нет или датчики видят не то, что при замере.
pub fn estimate(points: &[Point], cpu: Option<f32>, gpu: Option<f32>) -> Option<f32> {
    let cpu = cpu?;
    if points.first()?.gpu != gpu.is_some() {
        return None;
    }
    Some(fit(points)?.at(cpu + gpu.unwrap_or(0.0)))
}

/// Ход замера, начатого на показании с номером `start`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Progress {
    /// Осталось до начала усреднения.
    Prepare(u64),
    Average(u64),
    Done(f32),
    /// Нагрузка менялась, усреднять нечего.
    Jumpy,
    Lost,
}

/// Считает по истории, а не по кадрам окна: в игре окно «Тяги» может не рисоваться.
pub fn progress(history: &VecDeque<Option<f32>>, seq: u64, start: u64) -> Progress {
    let past = seq.saturating_sub(start);
    if past < PREPARE {
        return Progress::Prepare(PREPARE - past);
    }
    if past < PREPARE + AVERAGE {
        return Progress::Average(PREPARE + AVERAGE - past);
    }
    let end = (past - PREPARE - AVERAGE) as usize;
    let Some(from) = history.len().checked_sub(end + AVERAGE as usize) else { return Progress::Lost };
    let Some(v) = history.range(from..from + AVERAGE as usize).copied().collect::<Option<Vec<f32>>>() else { return Progress::Lost };
    let avg = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
    let (a, b) = v.split_at(v.len() / 2);
    if (avg(a) - avg(b)).abs() > 15.0 + avg(&v) * 0.15 {
        return Progress::Jumpy;
    }
    Progress::Done(avg(&v))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(wall: f32, chips: f32) -> Point {
        Point { wall, chips, gpu: true }
    }

    #[test]
    fn one_point_is_a_constant_addition() {
        let mut v = vec![];
        add(&mut v, p(340.0, 120.0)).unwrap();
        assert_eq!(fit(&v), Some(Line { base: 220.0, k: 1.0 }));
        assert_eq!(estimate(&v, Some(60.0), Some(80.0)), Some(360.0));
        assert_eq!(estimate(&[], Some(60.0), Some(80.0)), None);
        // Датчик пропал: сумма уже не та, что при замере.
        assert_eq!(estimate(&v, None, Some(80.0)), None);
        assert_eq!(estimate(&v, Some(60.0), None), None);
    }

    #[test]
    fn two_loads_give_a_line_within_reason() {
        let mut v = vec![];
        add(&mut v, p(130.0, 50.0)).unwrap();
        add(&mut v, p(414.0, 300.0)).unwrap();
        let l = fit(&v).unwrap();
        assert!((l.k - 1.136).abs() < 1e-3 && (l.at(50.0) - 130.0).abs() < 0.1 && (l.at(300.0) - 414.0).abs() < 0.1);
        // Почти одинаковая нагрузка наклона не даёт, только среднюю добавку.
        let l = fit(&[p(130.0, 50.0), p(150.0, 60.0)]).unwrap();
        assert_eq!((l.k, l.base), (1.0, 85.0));
        // Наклон за границами обрезается, оценка не бывает ниже самих чипов.
        for v in [[p(100.0, 50.0), p(900.0, 250.0)], [p(200.0, 50.0), p(205.0, 200.0)]] {
            let l = fit(&v).unwrap();
            assert!((K.0..=K.1).contains(&l.k) && l.base >= 0.0 && l.at(80.0) >= 80.0);
        }
    }

    #[test]
    fn bad_points_are_refused_and_change_nothing() {
        let mut v = vec![p(130.0, 50.0)];
        for bad in [p(100.0, 180.0), p(f32::NAN, 50.0), p(0.0, 50.0), p(9000.0, 50.0), p(900.0, 250.0), p(300.0, 52.0), Point { gpu: false, ..p(130.0, 50.0) }] {
            assert!(add(&mut v, bad).is_err(), "{bad:?}");
            assert_eq!(v.len(), 1);
        }
        for i in 0..20 {
            add(&mut v, p(131.0 + i as f32 * 0.1, 50.0)).unwrap();
        }
        assert_eq!(v.len(), MOST);
    }

    #[test]
    fn measurement_reads_its_own_seconds() {
        // Замер начат на 100-м показании: 10 секунд подготовки по 40 Вт, 10 секунд игры по 300 Вт, потом снова 40.
        let h = |n: usize| (0..n).map(|i| Some(if (110..120).contains(&i) { 300.0 } else { 40.0 })).collect::<VecDeque<_>>();
        assert_eq!(progress(&h(103), 103, 100), Progress::Prepare(7));
        assert_eq!(progress(&h(115), 115, 100), Progress::Average(5));
        assert_eq!(progress(&h(120), 120, 100), Progress::Done(300.0));
        assert_eq!(progress(&h(500), 500, 100), Progress::Done(300.0));
        // Нагрузка началась посреди замера.
        assert_eq!(progress(&h(115), 115, 95), Progress::Jumpy);
        let mut old = h(500);
        old.drain(..200);
        assert_eq!(progress(&old, 500, 100), Progress::Lost);
        let mut gap = h(120);
        gap[114] = None;
        assert_eq!(progress(&gap, 120, 100), Progress::Lost);
    }
}
