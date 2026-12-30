use super::theme::*;
use crate::control::curve_at;
use super::widgets::{ease, segmented};
use crate::engine::{Live, Sample};
use eframe::egui::*;
use std::collections::VecDeque;

/// Кривая без ложных горбов через точки с растущим x (монотонный кубический сплайн).
fn spline(q: &[Pos2]) -> Vec<Pos2> {
    if q.len() < 3 {
        return q.to_vec();
    }
    let d: Vec<f32> = q.windows(2).map(|w| (w[1].y - w[0].y) / (w[1].x - w[0].x).max(0.01)).collect();
    let mut m = vec![d[0]];
    m.extend(d.windows(2).map(|w| if w[0] * w[1] <= 0.0 { 0.0 } else { 2.0 * w[0] * w[1] / (w[0] + w[1]) }));
    m.push(*d.last().unwrap());
    let mut out = vec![q[0]];
    for i in 0..q.len() - 1 {
        let h = q[i + 1].x - q[i].x;
        for n in 1..=4 {
            let t = n as f32 / 4.0;
            let (t2, t3) = (t * t, t * t * t);
            let y = (2.0 * t3 - 3.0 * t2 + 1.0) * q[i].y + (t3 - 2.0 * t2 + t) * h * m[i] + (3.0 * t2 - 2.0 * t3) * q[i + 1].y + (t3 - t2) * h * m[i + 1];
            out.push(pos2(q[i].x + h * t, y));
        }
    }
    out
}

/// Заливка под линией, тающая к основанию.
fn shade(g: &Painter, line: &[Pos2], bottom: f32, color: Color32, k: f32) {
    let top = line.iter().map(|q| q.y).fold(f32::MAX, f32::min);
    let mut m = Mesh::default();
    for (i, q) in line.iter().enumerate() {
        m.colored_vertex(*q, color.gamma_multiply(k * remap_clamp(q.y, top..=bottom, 1.0..=0.15)));
        m.colored_vertex(pos2(q.x, bottom), Color32::TRANSPARENT);
        if i > 0 {
            let b = i as u32 * 2;
            m.add_triangle(b - 2, b - 1, b);
            m.add_triangle(b - 1, b, b + 1);
        }
    }
    g.add(m);
}

/// Сколько точек истории в одной точке линии. Всегда около сотни на график, поэтому линия спокойная.
fn series(h: &VecDeque<Sample>, seq: u64, span: usize, get: fn(&Sample) -> Option<f32>) -> Vec<Vec<(f32, f32)>> {
    let size = (span / 100).max(1);
    let first = seq as i64 - h.len() as i64;
    let mut runs: Vec<Vec<(f32, f32)>> = vec![vec![]];
    let start = h.len().saturating_sub(span + size * 2);
    let (mut sum, mut n, mut pos) = (0.0, 0, 0.0);
    for i in start..h.len() {
        // Границы привязаны к номеру замера, а не к краю экрана: иначе линия дрожит при движении.
        let edge = (first + i as i64 + 1) % size as i64 == 0;
        match get(&h[i]) {
            Some(v) => {
                sum += v;
                pos += (h.len() - 1 - i) as f32;
                n += 1;
            }
            None if !runs.last().unwrap().is_empty() => runs.push(vec![]),
            None => {}
        }
        if n > 0 && (edge || i + 1 == h.len()) {
            runs.last_mut().unwrap().push((pos / n as f32, sum / n as f32));
            (sum, n, pos) = (0.0, 0, 0.0);
        }
    }
    runs
}

fn ago(s: f32) -> String {
    let s = s.round() as u32;
    if s < 2 { "сейчас".into() } else if s < 60 { format!("{s} с назад") } else { format!("{}:{:02} назад", s / 60, s % 60) }
}

/// Подписям и кнопкам нужно около 590 точек. На узком окне подписи встают под кнопками.
fn narrow(width: f32) -> bool {
    width < 600.0
}
pub fn height(width: f32) -> f32 {
    if narrow(width) { 226.0 } else { 200.0 }
}

/// Температуры и под ними обороты. Подписи сверху показывают «сейчас», а под курсором то, что было в ту минуту.
pub fn history(ui: &mut Ui, rect: Rect, live: &Live, span: &mut usize, target: Option<f32>) {
    let p = pal(ui);
    let h = &live.history;
    let head = Rect::from_min_size(rect.min, vec2(rect.width(), 30.0));
    let legend = if narrow(rect.width()) { head.translate(vec2(0.0, 28.0)) } else { head };
    let plot = Rect::from_min_max(pos2(rect.left() + 30.0, legend.bottom() + 8.0), pos2(rect.right() - 4.0, rect.bottom() - 62.0));
    let fans = Rect::from_min_max(pos2(plot.left(), plot.bottom() + 12.0), pos2(plot.right(), rect.bottom() - 20.0));

    ui.scope_builder(UiBuilder::new().max_rect(head).layout(Layout::right_to_left(Align::Center)), |ui| {
        segmented(ui, "span", span, &[(300, "5 мин"), (1800, "30 мин"), (3600, "Час")], 13.5);
    });

    let g = ui.painter_at(rect);
    let inside = ui.painter_at(plot.union(fans).expand2(vec2(0.0, 6.0)).intersect(rect));
    let secs = *span as f32;
    // Между замерами график едет сам: новая точка вплывает из-за края.
    let lag = if h.is_empty() { 0.0 } else { live.sampled.elapsed().as_secs_f32().min(1.0) - 1.0 };
    let px = plot.width() / secs;
    let x = |back: f32| plot.right() - (back + lag) * px;
    let y = |v: f32| remap_clamp(v, 30.0..=95.0, plot.bottom()..=plot.top());
    let yf = |v: f32| remap_clamp(v, 0.0..=100.0, fans.bottom()..=fans.top());
    let grid = Stroke::new(1.0, p.line.gamma_multiply(0.55));
    for v in [40.0, 60.0, 80.0] {
        g.hline(plot.x_range(), y(v), grid);
        g.text(pos2(plot.left() - 8.0, y(v)), Align2::RIGHT_CENTER, format!("{v:.0}°"), text(12.5), p.muted);
    }
    g.hline(fans.x_range(), fans.bottom(), grid);
    let n = if *span == 300 { 5 } else { 6 };
    for i in 0..=n {
        let q = i as f32 / n as f32;
        let min = (1.0 - q) * secs / 60.0;
        let a = if i == 0 { Align2::LEFT_TOP } else if i == n { Align2::RIGHT_TOP } else { Align2::CENTER_TOP };
        let s = if i == n { "сейчас".into() } else { format!("{min:.0} мин") };
        g.text(pos2(lerp(plot.x_range(), q), fans.bottom() + 4.0), a, s, text(12.5), p.muted);
    }
    if let Some(t) = target {
        g.add(Shape::dashed_line(&[pos2(plot.left(), y(t)), pos2(plot.right(), y(t))], Stroke::new(1.2, p.ink.gamma_multiply(0.55)), 5.0, 4.0));
        g.text(pos2(plot.left() + 4.0, y(t) - 2.0), Align2::LEFT_BOTTOM, format!("цель {t:.0}°"), text(12.5), p.ink);
    }

    let mouse = ui.input(|i| i.pointer.hover_pos()).filter(|m| plot.union(fans).contains(*m) && ui.rect_contains_pointer(rect));
    let back = mouse.map(|m| ((plot.right() - m.x) / px).round().max(0.0));
    let at = |get: fn(&Sample) -> Option<f32>| h.len().checked_sub(1 + back.unwrap_or(0.0) as usize).and_then(|i| get(&h[i]));

    type Get = fn(&Sample) -> Option<f32>;
    let rows: [(&str, &str, Color32, Get, bool); 3] = [
        ("Процессор", "°", p.hot, |s| s.cpu, true),
        ("Видео", "°", p.cold, |s| s.gpu, true),
        ("Вентиляторы", "%", p.muted, |s| Some(s.fans + 0.0), false),
    ];
    let mut lx = plot.left();
    for (name, unit, color, get, temp) in rows {
        let (area, w) = if temp { (plot, 2.0) } else { (fans, 1.5) };
        for run in series(h, live.seq, *span, get) {
            let q: Vec<Pos2> = run.iter().map(|(b, v)| pos2(x(*b), if temp { y(*v) } else { yf(*v) })).collect();
            let line = spline(&q);
            if line.len() > 1 {
                shade(&inside, &line, area.bottom(), color, if temp { 0.20 } else { 0.38 });
                inside.add(Shape::line(line, Stroke::new(w, color)));
            }
        }
        let v = at(get);
        if let (Some(b), Some(v)) = (back, v) {
            let c = pos2(plot.right() - b * px, if temp { y(v) } else { yf(v) });
            inside.circle(c, 4.5, color, Stroke::new(2.0, p.panel));
        }
        // Подпись чернилами, цвет линии несёт метка рядом.
        g.rect_filled(Rect::from_center_size(pos2(lx + 7.0, legend.center().y), vec2(14.0, 4.0)), 2.0, color);
        let r = g.text(pos2(lx + 21.0, legend.center().y), Align2::LEFT_CENTER, name, text(14.5), p.muted);
        let val = v.map_or("–".into(), |v| format!("{v:.0}{unit}"));
        g.text(pos2(r.right() + 6.0, legend.center().y), Align2::LEFT_CENTER, val, bold(15.0), p.ink);
        lx = r.right() + 56.0;
    }
    if let (Some(m), Some(b)) = (mouse, back) {
        g.vline(m.x, plot.top()..=fans.bottom(), Stroke::new(1.0, p.ink.gamma_multiply(0.5)));
        let left = m.x > plot.center().x;
        let (a, dx) = if left { (Align2::RIGHT_TOP, -8.0) } else { (Align2::LEFT_TOP, 8.0) };
        g.text(pos2(m.x + dx, plot.top()), a, ago(b), bold(13.5), p.ink);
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
    shade(&g, &line, plot.bottom(), p.ink, 0.22);
    g.add(Shape::line(line, Stroke::new(2.5, p.ink)));
    if let Some((t, v)) = now {
        let (t, v) = (ease(ui, resp.id.with("now-t"), t, 0.8), ease(ui, resp.id.with("now-v"), v, 0.8));
        let c = to((t.clamp(20.0, 100.0), v));
        g.add(Shape::dashed_line(&[pos2(c.x, plot.bottom()), c], Stroke::new(1.5, p.heat(t)), 4.0, 3.0));
        g.circle(c, 5.5, p.heat(t), Stroke::new(2.0, p.raised));
    }
    for (i, q) in points.iter().enumerate() {
        let focus = ui.memory(|m| m.has_focus(resp.id.with(i)));
        let near = ui.input(|i| i.pointer.hover_pos()).is_some_and(|m| m.distance(to(*q)) < 14.0);
        let size = 12.0 + 4.0 * ui.ctx().animate_bool_with_time(resp.id.with(("grow", i)), focus || near, 0.1);
        g.rect(Rect::from_center_size(to(*q), Vec2::splat(size)), 3.0, p.signal, Stroke::new(1.5, p.ink), StrokeKind::Middle);
    }
    changed
}
