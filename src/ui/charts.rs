use super::theme::*;
use crate::control::curve_at;
use crate::engine::Sample;
use eframe::egui::*;
use std::collections::VecDeque;

/// Пять минут температур и оборотов. Подписи стоят у концов линий, легенда не нужна.
pub fn history(ui: &mut Ui, rect: Rect, h: &VecDeque<Sample>) {
    let p = pal(ui);
    let g = ui.painter_at(rect);
    let plot = Rect::from_min_max(rect.min + vec2(34.0, 8.0), rect.max - vec2(118.0, 22.0));
    let y = |v: f32| remap_clamp(v, 20.0..=100.0, plot.bottom()..=plot.top());
    let x = |i: usize| plot.right() - (h.len() - 1 - i) as f32 / 299 as f32 * plot.width();
    for v in [20.0, 60.0, 100.0] {
        g.hline(plot.x_range(), y(v), Stroke::new(1.0, p.line.gamma_multiply(0.7)));
        g.text(pos2(plot.left() - 8.0, y(v)), Align2::RIGHT_CENTER, format!("{v:.0}"), text(13.0), p.muted);
    }
    for (k, s) in [(0.0, "5 минут назад"), (1.0, "сейчас")] {
        let a = if k == 0.0 { Align2::LEFT_TOP } else { Align2::RIGHT_TOP };
        g.text(pos2(lerp(plot.x_range(), k), plot.bottom() + 4.0), a, s, text(13.0), p.muted);
    }
    if h.is_empty() {
        return;
    }
    type Get = fn(&Sample) -> Option<f32>;
    let series: [(&str, &str, Color32, f32, Get); 3] = [
        ("Обороты", "%", p.muted, 1.5, |s| Some(s.fans)),
        ("Видео", "°", p.cold, 2.5, |s| s.gpu),
        ("Процессор", "°", p.hot, 2.5, |s| s.cpu),
    ];
    let mut ends = vec![];
    for (name, unit, color, w, get) in series {
        let mut run: Vec<Pos2> = vec![];
        for (i, s) in h.iter().enumerate() {
            match get(s) {
                Some(v) => run.push(pos2(x(i), y(v))),
                None if run.len() > 1 => drop(g.add(Shape::line(std::mem::take(&mut run), Stroke::new(w, color)))),
                None => run.clear(),
            }
        }
        if run.len() > 1 {
            g.add(Shape::line(run, Stroke::new(w, color)));
        }
        if let Some(v) = h.back().and_then(get) {
            ends.push((y(v), format!("{name} {v:.0}{unit}"), color));
        }
    }
    // Раздвигаем подписи, чтобы не налезали друг на друга.
    ends.sort_by(|a, b| a.0.total_cmp(&b.0));
    for i in 1..ends.len() {
        ends[i].0 = ends[i].0.max(ends[i - 1].0 + 17.0);
    }
    let over = ends.last().map_or(0.0, |e| (e.0 - plot.bottom()).max(0.0));
    for (yy, s, c) in ends {
        g.text(pos2(plot.right() + 10.0, yy - over), Align2::LEFT_CENTER, s, bold(14.0), c);
    }
}

/// Редактор кривой. Точки тянутся мышью, двойной щелчок добавляет, правый удаляет.
pub fn curve_editor(ui: &mut Ui, points: &mut Vec<(f32, f32)>, now: Option<(f32, f32)>, floor: f32) -> bool {
    let p = pal(ui);
    let (resp, g) = ui.allocate_painter(vec2(ui.available_width(), 210.0), Sense::click());
    let plot = Rect::from_min_max(resp.rect.min + vec2(40.0, 8.0), resp.rect.max - vec2(18.0, 24.0));
    let (tr, pr) = (20.0..=100.0, 0.0..=100.0);
    let to = |(t, v): (f32, f32)| pos2(remap(t, tr.clone(), plot.x_range()), remap(v, pr.clone(), plot.bottom()..=plot.top()));
    let from = |q: Pos2| {
        (remap_clamp(q.x, plot.x_range(), tr.clone()).round(), remap_clamp(q.y, plot.bottom()..=plot.top(), pr.clone()).round())
    };
    g.rect_filled(plot, 0.0, p.panel);
    for v in [0.0, 25.0, 50.0, 75.0, 100.0] {
        g.hline(plot.x_range(), to((20.0, v)).y, Stroke::new(1.0, p.line.gamma_multiply(0.7)));
        if v % 50.0 == 0.0 {
            g.text(pos2(plot.left() - 6.0, to((20.0, v)).y), Align2::RIGHT_CENTER, format!("{v:.0}%"), text(12.5), p.muted);
        }
    }
    for t in [20.0, 40.0, 60.0, 80.0, 100.0] {
        g.vline(to((t, 0.0)).x, plot.y_range(), Stroke::new(1.0, p.line.gamma_multiply(0.7)));
        g.text(pos2(to((t, 0.0)).x, plot.bottom() + 5.0), Align2::CENTER_TOP, format!("{t:.0}°"), text(12.5), p.muted);
    }
    if floor > 0.0 {
        let r = Rect::from_min_max(pos2(plot.left(), to((0.0, floor)).y), plot.max);
        g.rect_filled(r, 0.0, p.line.gamma_multiply(0.45));
    }

    let mut changed = false;
    let mut remove = None;
    let mut over_point = false;
    for i in 0..points.len() {
        let c = to(points[i]);
        let r = ui.interact(Rect::from_center_size(c, Vec2::splat(22.0)), resp.id.with(i), Sense::click_and_drag()).on_hover_cursor(CursorIcon::Grab);
        over_point |= r.hovered() || r.dragged();
        if r.dragged()
            && let Some(m) = r.interact_pointer_pos()
        {
            let (t, v) = from(m);
            let lo = if i > 0 { points[i - 1].0 + 1.0 } else { 20.0 };
            let hi = if i + 1 < points.len() { points[i + 1].0 - 1.0 } else { 100.0 };
            points[i] = (t.clamp(lo, hi.max(lo)), v);
            changed = true;
        }
        if r.has_focus() {
            let filter = EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() };
            ui.memory_mut(|m| m.set_focus_lock_filter(r.id, filter));
            let (dx, dy) = ui.input(|i| {
                let n = |k| i.num_presses(k) as f32;
                (n(Key::ArrowRight) - n(Key::ArrowLeft), n(Key::ArrowUp) - n(Key::ArrowDown))
            });
            if dx != 0.0 || dy != 0.0 {
                let lo = if i > 0 { points[i - 1].0 + 1.0 } else { 20.0 };
                let hi = if i + 1 < points.len() { points[i + 1].0 - 1.0 } else { 100.0 };
                points[i] = ((points[i].0 + dx).clamp(lo, hi.max(lo)), (points[i].1 + dy).clamp(0.0, 100.0));
                changed = true;
            }
            if ui.input(|i| i.key_pressed(Key::Delete)) {
                remove = Some(i);
            }
        }
        if r.secondary_clicked() {
            remove = Some(i);
        }
        let (t, v) = points[i];
        r.on_hover_text(format!("{t:.0}° и выше: {v:.0}%"));
    }
    if let Some(i) = remove
        && points.len() > 2
    {
        points.remove(i);
        changed = true;
    }
    if resp.double_clicked()
        && !over_point
        && points.len() < 10
        && let Some(m) = resp.interact_pointer_pos()
        && plot.contains(m)
    {
        let q = from(m);
        if points.iter().all(|p| (p.0 - q.0).abs() >= 1.0) {
            points.push(q);
            points.sort_by(|a, b| a.0.total_cmp(&b.0));
            changed = true;
        }
    }

    let mut line = vec![to((20.0, curve_at(points, 20.0)))];
    line.extend(points.iter().map(|q| to(*q)));
    line.push(to((100.0, curve_at(points, 100.0))));
    g.add(Shape::line(line, Stroke::new(2.5, p.ink)));
    if let Some((t, v)) = now {
        let c = to((t.clamp(20.0, 100.0), v));
        g.add(Shape::dashed_line(&[pos2(c.x, plot.bottom()), c], Stroke::new(1.5, p.heat(t)), 4.0, 3.0));
        g.circle(c, 5.0, p.heat(t), Stroke::new(1.5, p.raised));
    }
    for (i, q) in points.iter().enumerate() {
        let focus = ui.memory(|m| m.has_focus(resp.id.with(i)));
        g.rect(Rect::from_center_size(to(*q), Vec2::splat(if focus { 15.0 } else { 12.0 })), 2.0, p.signal, Stroke::new(1.5, p.ink), StrokeKind::Middle);
    }
    changed
}
