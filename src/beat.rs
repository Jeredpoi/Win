//! Два вентилятора почти на одних оборотах дают плавающий гул: звук то складывается, то гасится.
//! Noctua советует разводить такие пары на 50-100 об/мин, это мы и делаем.
use std::collections::HashMap;

/// Ближе этого гул слышно, дальше уже нет.
const CLOSE: f32 = 45.0;
/// Сколько секунд обороты должны быть рядом, прежде чем вмешаться.
const PATIENCE: f32 = 25.0;
const STEP: f32 = 5.0;
const MOST: f32 = 10.0;

pub struct Spin<'a> {
    pub id: &'a str,
    pub rpm: f32,
    /// Корпусный в умном режиме: его можно сдвинуть. Кулер процессора не трогаем.
    pub free: bool,
}

#[derive(Default)]
pub struct Beat {
    near: HashMap<String, f32>,
    extra: HashMap<String, f32>,
}

impl Beat {
    /// Прибавка вентилятору в процентах.
    pub fn extra(&self, id: &str) -> f32 {
        self.extra.get(id).copied().unwrap_or(0.0)
    }
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    pub fn step(&mut self, fans: &[Spin], dt: f32) {
        let mut close: Vec<&str> = vec![];
        for (i, a) in fans.iter().enumerate() {
            for b in &fans[i + 1..] {
                if a.rpm < 300.0 || b.rpm < 300.0 || (a.rpm - b.rpm).abs() > CLOSE {
                    continue;
                }
                // Сдвигаем второго, а первого только если второй не наш.
                if let Some(x) = [b, a].into_iter().find(|x| x.free)
                    && !close.contains(&x.id)
                {
                    close.push(x.id);
                }
            }
        }
        self.near.retain(|id, _| close.contains(&id.as_str()));
        for id in close {
            let t = self.near.entry(id.into()).or_default();
            *t += dt;
            if *t >= PATIENCE {
                *t = 0.0;
                let e = self.extra.entry(id.into()).or_default();
                *e = (*e + STEP).min(MOST);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn twins_are_spread_and_strangers_left_alone() {
        let mut b = Beat::default();
        let rpm = |b: &Beat, id: &str, pct: f32| (pct + b.extra(id)) * 14.0;
        for _ in 0..300 {
            let list = [("cpu", 45.0, false), ("a", 45.0, true), ("b", 45.0, true), ("c", 70.0, true)];
            let v: Vec<Spin> = list.iter().map(|(id, p, free)| Spin { id, rpm: rpm(&b, id, *p), free: *free }).collect();
            b.step(&v, 1.0);
        }
        assert_eq!((b.extra("cpu"), b.extra("c")), (0.0, 0.0));
        let (x, y) = (rpm(&b, "a", 45.0), rpm(&b, "b", 45.0));
        assert!(x - 630.0 > 45.0 && y - 630.0 > 45.0 && (x - y).abs() > 45.0, "{x} {y}");
    }

    #[test]
    fn passing_by_does_not_count() {
        let mut b = Beat::default();
        for t in 0..200 {
            let r = if t % 20 < 10 { 700.0 } else { 900.0 };
            b.step(&[Spin { id: "a", rpm: 700.0, free: true }, Spin { id: "b", rpm: r, free: true }], 1.0);
        }
        assert_eq!(b.extra("b"), 0.0);
    }
}
