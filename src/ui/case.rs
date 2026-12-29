//! Разрез корпуса: вентиляторы стоят на своих местах, крутятся и гонят воздух.
use super::theme::*;
use crate::config::{Config, Place};
use crate::engine::Live;
use crate::hw::Control;
use eframe::egui::*;
use std::collections::HashMap;
use std::f32::consts::TAU;

#[derive(Default)]
pub struct CaseView {
    angles: HashMap<String, f32>,
    flow: f32,
}

fn bezier(p: [Pos2; 4], t: f32) -> Pos2 {
    let u = 1.0 - t;
    let k = [u * u * u, 3.0 * u * u * t, 3.0 * u * t * t, t * t * t];
    let mut out = Vec2::ZERO;
    for (p, k) in p.iter().zip(k) {
        out += p.to_vec2() * k;
    }
    out.to_pos2()
}

fn draw_fan(ui: &Ui, c: Pos2, r: f32, angle: f32, blades: usize, color: Color32, frame: Option<(Color32, Color32)>) {
    let g = ui.painter();
    if let Some((fill, line)) = frame {
        let sq = Rect::from_center_size(c, Vec2::splat(r * 2.16));
        g.rect(sq, r * 0.22, fill, Stroke::new(1.5, line), StrokeKind::Middle);
        for d in [vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(-1.0, 1.0), vec2(1.0, 1.0)] {
            g.circle_filled(c + d * r * 0.88, r * 0.07, line);
        }
    }
    for i in 0..blades {
        let a0 = angle + TAU * i as f32 / blades as f32;
        // Серповидная лопасть: угол растёт к краю.
        let edge = |lead: f32, k: f32| {
            let rad = r * (0.26 + 0.66 * k);
            c + Vec2::angled(a0 + lead + 0.55 * k * k) * rad
        };
        let (n, spread) = (6, TAU / blades as f32 * 0.62);
        let mut mesh = Mesh::default();
        for j in 0..=n {
            let k = j as f32 / n as f32;
            mesh.colored_vertex(edge(0.0, k), color);
            mesh.colored_vertex(edge(spread * (0.75 + 0.25 * k), k), color);
            if j > 0 {
                let b = (j * 2) as u32;
                mesh.add_triangle(b - 2, b - 1, b);
                mesh.add_triangle(b - 1, b, b + 1);
            }
        }
        // Контур тем же цветом сглаживает края: у голой сетки они зубчатые.
        let rim = (0..=n).map(|j| edge(0.0, j as f32 / n as f32)).chain((0..=n).rev().map(|j| {
            let k = j as f32 / n as f32;
            edge(spread * (0.75 + 0.25 * k), k)
        }));
        g.add(mesh);
        g.add(Shape::closed_line(rim.collect(), Stroke::new(1.0, color)));
    }
    g.circle_filled(c, r * 0.3, color);
}

impl CaseView {
    pub fn show(&mut self, ui: &mut Ui, rect: Rect, live: &Live, cfg: &Config, selected: &mut Option<String>, animate: bool) {
        let p = pal(ui);
        let g = ui.painter_at(rect);
        let dt = if animate { ui.input(|i| i.stable_dt).min(0.1) } else { 0.0 };

        // Корпус держит пропорции и стоит по центру.
        let k = (rect.width() / 640.0).min(rect.height() / 492.0);
        let case = Rect::from_center_size(rect.center(), vec2(640.0, 492.0) * k);
        let at = |x: f32, y: f32| case.min + vec2(x, y * 492.0 / 440.0) * k;
        let ink = Stroke::new(2.0, p.ink);
        let thin = Stroke::new(1.2, p.line);

        for x in [70.0, 520.0] {
            g.rect_filled(Rect::from_min_max(at(x, 424.0), at(x + 50.0, 438.0)), 2.0, p.ink);
        }
        let shell = Rect::from_min_max(at(8.0, 6.0), at(632.0, 426.0));
        g.rect(shell, 10.0 * k, p.raised, ink, StrokeKind::Middle);
        g.rect_stroke(Rect::from_min_max(at(98.0, 82.0), at(420.0, 356.0)), 3.0, thin, StrokeKind::Middle);
        g.hline(shell.x_range(), at(0.0, 372.0).y, thin);
        // Память: четыре планки.
        for i in 0..4 {
            let x = 344.0 + 13.0 * i as f32;
            g.rect_filled(Rect::from_min_max(at(x, 104.0), at(x + 6.0, 210.0)), 1.0, p.line);
        }

        let seen: Vec<&Control> = live.frame.controls.iter().filter(|c| cfg.fans.get(&c.id).is_some_and(|f| f.seen)).collect();
        let of = |pl: Place| seen.iter().filter(|c| cfg.fans[&c.id].place == pl).copied().collect::<Vec<_>>();
        let speed = |v: &[&Control]| {
            if v.is_empty() { 0.0 } else { v.iter().map(|c| c.value.unwrap_or(0.0)).sum::<f32>() / v.len() as f32 / 100.0 }
        };

        self.air(&g, &p, &at, k, live, dt, [
            speed(&of(Place::Front)),
            speed(&of(Place::Top)),
            speed(&of(Place::Rear)),
            speed(&of(Place::Bottom)),
        ]);

        // Кулер процессора: рёбра радиатора краснеют вместе с температурой.
        let cpu_t = live.inputs.cpu;
        let gpu_t = live.inputs.gpu;
        let heat = |t: Option<f32>| t.map_or(p.line, |t| p.heat(t));
        let tower = Rect::from_min_max(at(160.0, 100.0), at(292.0, 232.0));
        g.rect(tower, 4.0, p.panel, ink, StrokeKind::Middle);
        for i in 1..12 {
            let y = lerp(tower.y_range(), i as f32 / 12.0);
            g.hline(tower.shrink(4.0).x_range(), y, Stroke::new(1.5, heat(cpu_t).gamma_multiply(0.55)));
        }
        // Видеокарта.
        let card = Rect::from_min_max(at(112.0, 262.0), at(476.0, 340.0));
        g.rect(card, 6.0, p.panel, ink, StrokeKind::Middle);
        g.rect_filled(Rect::from_min_max(card.left_bottom() + vec2(6.0, -7.0 * k), card.right_bottom() - vec2(6.0, 3.0 * k)), 1.0, heat(gpu_t).gamma_multiply(0.7));

        // Показания у самого железа.
        let show = |pos: Pos2, name: &str, t: Option<f32>, load: f32| {
            let s = t.map_or("–".into(), |t| format!("{t:.0}°"));
            let r = g.text(pos, Align2::LEFT_CENTER, s, num(50.0 * k), heat(t).lerp_to_gamma(p.ink, 0.15));
            g.text(pos2(pos.x, r.top() + 2.0), Align2::LEFT_BOTTOM, name, bold((15.0 * k).max(13.0)), p.ink);
            r.union(g.text(pos2(pos.x, r.bottom() - 4.0), Align2::LEFT_TOP, format!("загрузка {load:.0}%"), text((14.0 * k).max(12.0)), p.muted))
        };
        show(at(432.0, 158.0), "Процессор", cpu_t, live.inputs.cpu_load);
        let gp = at(388.0, 301.0);
        let s = gpu_t.map_or("–".into(), |t| format!("{t:.0}°"));
        g.text(gp, Align2::LEFT_CENTER, s, num(44.0 * k), heat(gpu_t).lerp_to_gamma(p.ink, 0.15));
        g.text(at(484.0, 292.0), Align2::LEFT_CENTER, "Видео", bold((15.0 * k).max(13.0)), p.ink);
        g.text(at(484.0, 310.0), Align2::LEFT_CENTER, format!("{:.0}%", live.inputs.gpu_load), text((14.0 * k).max(12.0)), p.muted);

        // Вентиляторы по местам: откуда, куда, наибольший радиус.
        let line = |a: (f32, f32), b: (f32, f32), r: f32| (vec2(a.0, a.1), vec2(b.0, b.1), r);
        for (place, (a, b, max_r)) in [
            (Place::Front, line((590.0, 62.0), (590.0, 344.0), 32.0)),
            (Place::Top, line((180.0, 42.0), (500.0, 42.0), 28.0)),
            (Place::Rear, line((52.0, 118.0), (52.0, 230.0), 32.0)),
            (Place::Bottom, line((150.0, 398.0), (500.0, 398.0), 21.0)),
            (Place::Cpu, line((172.0, 166.0), (280.0, 166.0), 52.0)),
            (Place::Pump, line((318.0, 120.0), (318.0, 200.0), 18.0)),
            (Place::Gpu, line((118.0, 299.0), (384.0, 299.0), 31.0)),
        ] {
            let fans = of(place);
            let n = fans.len() as f32;
            let step = (b - a).length() / n.max(1.0);
            let r = max_r.min(step / 2.3);
            for (i, c) in fans.iter().enumerate() {
                let pos = a + (b - a) * ((i as f32 + 0.5) / n);
                self.fan(ui, at(pos.x, pos.y), r * k, c, cfg, place, selected, dt);
            }
        }
        if seen.is_empty() {
            g.text(at(320.0, 398.0), Align2::CENTER_CENTER, "Вентиляторы пока не найдены", text(16.0), p.muted);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn fan(&mut self, ui: &mut Ui, c: Pos2, r: f32, ctl: &Control, cfg: &Config, place: Place, selected: &mut Option<String>, dt: f32) {
        let p = pal(ui);
        let rpm = ctl.rpm.unwrap_or(0.0);
        let angle = self.angles.entry(ctl.id.clone()).or_insert(ctl.id.len() as f32);
        // Настоящие 25 оборотов в секунду слились бы в пятно, поэтому замедляем, но сохраняем разницу.
        *angle = (*angle + dt * rpm / 60.0 * 0.05 * TAU) % TAU;
        let hit = Rect::from_center_size(c, Vec2::splat(r * 2.2));
        let resp = ui.interact(hit, Id::unique(("fan", &ctl.id)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let label = &cfg.fans[&ctl.id].label;
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
        let on = selected.as_deref() == Some(&ctl.id);
        let inside = matches!(place, Place::Gpu);
        let fill = if on { p.signal } else if resp.hovered() { p.line } else { p.panel };
        let color = if on { p.on_signal } else if rpm < 50.0 { p.muted.gamma_multiply(0.6) } else { p.ink };
        if inside {
            ui.painter().circle(c, r * 1.02, fill, Stroke::new(1.5, p.ink));
            draw_fan(ui, c, r * 0.94, *angle, 9, color, None);
        } else {
            draw_fan(ui, c, r, *angle, 7, color, Some((fill, p.ink)));
        }
        if resp.has_focus() {
            ui.painter().rect_stroke(hit.expand(3.0), 6.0, Stroke::new(2.0, p.ink), StrokeKind::Outside);
        }
        let s = if rpm < 1.0 { "стоит".to_string() } else { format!("{rpm:.0} об/мин") };
        let resp = resp.on_hover_text(format!("{label}\n{s}, {:.0}%", ctl.value.unwrap_or(0.0)));
        if resp.clicked() {
            *selected = Some(ctl.id.clone());
        }
    }

    /// Струйки воздуха: холодные входят спереди и снизу, тёплые уходят сзади и сверху.
    #[allow(clippy::too_many_arguments)]
    fn air(&mut self, g: &Painter, p: &Pal, at: &dyn Fn(f32, f32) -> Pos2, k: f32, live: &Live, dt: f32, [front, top, rear, bottom]: [f32; 4]) {
        let push = (front + top + rear + bottom) / 4.0;
        self.flow += dt * (0.05 + 0.4 * push);
        let warm = live.inputs.cpu.into_iter().chain(live.inputs.gpu).reduce(f32::max).unwrap_or(45.0);
        let paths = [
            (front.max(rear), [(566.0, 90.0), (440.0, 60.0), (330.0, 90.0), (78.0, 160.0)]),
            (front.max(rear), [(566.0, 205.0), (470.0, 270.0), (320.0, 225.0), (78.0, 190.0)]),
            (front.max(top), [(566.0, 225.0), (430.0, 265.0), (310.0, 260.0), (322.0, 60.0)]),
            (front.max(top), [(566.0, 80.0), (520.0, 70.0), (440.0, 95.0), (420.0, 40.0)]),
            (front.max(rear), [(566.0, 320.0), (420.0, 370.0), (150.0, 300.0), (78.0, 210.0)]),
            (bottom, [(300.0, 376.0), (420.0, 340.0), (420.0, 260.0), (322.0, 60.0)]),
        ];
        for (n, (power, pts)) in paths.into_iter().enumerate() {
            let count = (power * 16.0).ceil() as usize;
            let pts = pts.map(|(x, y)| at(x, y));
            for i in 0..count {
                let phase = (i as f32 / count as f32 + n as f32 * 0.137 + self.flow) % 1.0;
                let len = 0.035 + 0.05 * power;
                let c = p.cold.lerp_to_gamma(p.heat(warm), phase).gamma_multiply((phase * (1.0 - phase) * 4.0).min(1.0) * 0.75);
                let pts: Vec<Pos2> = (0..5).map(|j| bezier(pts, (phase + len * j as f32 / 4.0).min(1.0))).collect();
                g.add(Shape::line(pts, Stroke::new(2.2 * k, c)));
            }
        }
    }
}
