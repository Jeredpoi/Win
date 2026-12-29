use super::theme::*;
use eframe::egui::*;

pub fn bytes(b: u64) -> String {
    let (v, u) = match b as f64 {
        // Двоичные единицы, как в Проводнике: иначе цифры не сойдутся.
        x if x >= 1024f64.powi(4) => (x / 1024f64.powi(4), "ТБ"),
        x if x >= 1024f64.powi(3) => (x / 1024f64.powi(3), "ГБ"),
        x if x >= 1024f64.powi(2) => (x / 1024f64.powi(2), "МБ"),
        x if x >= 1024.0 => (x / 1024.0, "КБ"),
        x => (x, "Б"),
    };
    let s = if v >= 100.0 || u == "Б" || u == "КБ" { format!("{v:.0}") } else { format!("{v:.1}") };
    format!("{} {u}", s.replace('.', ","))
}

pub fn duration(s: u64) -> String {
    let (d, h, m) = (s / 86400, s / 3600 % 24, s / 60 % 60);
    if d > 0 { format!("{d} д {h} ч") } else if h > 0 { format!("{h} ч {m} мин") } else { format!("{m} мин") }
}

/// Одна строка текста, лишнее обрезается многоточием.
pub fn cell(ui: &Ui, rect: Rect, s: impl Into<String>, font: FontId, color: Color32, align: Align) {
    let mut job = text::LayoutJob::simple_singleline(s.into(), font, color);
    job.wrap = text::TextWrapping::truncate_at_width(rect.width());
    let g = ui.painter().layout_job(job);
    let x = match align {
        Align::Min => rect.left(),
        Align::Center => rect.center().x - g.size().x / 2.0,
        Align::Max => rect.right() - g.size().x,
    };
    ui.painter().galley(pos2(x, rect.center().y - g.size().y / 2.0), g, color);
}

/// Название и подпись под ним, вместе по центру строки.
pub fn two_lines(ui: &Ui, r: Rect, name: impl Into<String>, note: impl Into<String>, color: Color32) {
    let at = |dy: f32| Rect::from_center_size(r.center() + vec2(0.0, dy), vec2(r.width(), 20.0));
    cell(ui, at(-9.0), name, bold(16.0), color, Align::Min);
    cell(ui, at(10.0), note, text(14.0), pal(ui).muted, Align::Min);
}

fn calm_id() -> Id {
    Id::unique("calm")
}
/// Когда движение выключено или окна не видно, показания меняются сразу.
pub fn set_calm(ctx: &Context, calm: bool) {
    ctx.data_mut(|d| d.insert_temp(calm_id(), calm));
}

/// Плавная смена показания. В отличие от анимаций egui не просит лишних кадров:
/// датчики меняются каждую секунду, и иначе окно рисовалось бы без остановки.
pub fn ease(ui: &Ui, id: Id, to: f32, secs: f32) -> f32 {
    let now = ui.input(|i| i.time);
    ui.data_mut(|d| {
        let calm = d.get_temp(calm_id()).unwrap_or(false);
        let was: Option<(f32, f32, f64)> = d.get_temp(id);
        let at = |(from, to, start): (f32, f32, f64)| lerp(from..=to, (((now - start) as f32) / secs).clamp(0.0, 1.0));
        let next = match was {
            Some(w) if !calm && w.1 == to => w,
            Some(w) if !calm => (at(w), to, now),
            _ => (to, to, now),
        };
        if was != Some(next) {
            d.insert_temp(id, next);
        }
        at(next)
    })
}

pub fn heading(ui: &mut Ui, s: &str) {
    ui.label(RichText::new(s).font(bold(26.0)));
}
pub fn section(ui: &mut Ui, s: &str) {
    ui.add_space(14.0);
    ui.label(RichText::new(s).font(bold(18.0)));
}
pub fn hint(ui: &mut Ui, s: impl Into<String>) -> Response {
    let c = pal(ui).muted;
    ui.add(Label::new(RichText::new(s).size(15.0).color(c)).wrap())
}

pub fn primary(ui: &mut Ui, s: &str) -> Response {
    let p = pal(ui);
    ui.add(Button::new(RichText::new(s).font(bold(16.0)).color(p.on_signal)).fill(p.signal).stroke(Stroke::NONE))
}

/// Переключатель из нескольких положений: выбранное закрашено сигнальным.
pub fn segmented<T: PartialEq + Copy>(ui: &mut Ui, id: &str, value: &mut T, options: &[(T, &str)], size: f32) -> bool {
    let p = pal(ui);
    let pad = size * 0.8;
    let widths: Vec<f32> = options
        .iter()
        .map(|(_, s)| ui.painter().layout_no_wrap(s.to_string(), bold(size), p.ink).size().x + pad * 2.0)
        .collect();
    let h = size * 2.1;
    let (rect, _) = ui.allocate_exact_size(vec2(widths.iter().sum(), h), Sense::hover());
    ui.painter().rect_filled(rect, 4.0, p.bg);
    // Жёлтая плашка переезжает к новому положению, а не перескакивает.
    if let Some(i) = options.iter().position(|(v, _)| v == value) {
        let key = ui.scope_id().with((id, "plate"));
        let ease = |n: &str, v: f32| ui.ctx().animate_value_with_time(key.with(n), v, 0.14);
        let left = ease("x", widths[..i].iter().sum());
        let plate = Rect::from_min_size(rect.min + vec2(left, 0.0), vec2(ease("w", widths[i]), h));
        ui.painter().rect_filled(plate, 4.0, p.signal);
    }
    let (mut x, mut changed) = (rect.left(), false);
    for ((v, label), w) in options.iter().zip(widths) {
        let r = Rect::from_min_size(pos2(x, rect.top()), vec2(w, h));
        x += w;
        let resp = ui.interact(r, ui.scope_id().with((id, *label)), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let on = *value == *v;
        resp.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, *label));
        if !on && resp.hovered() {
            ui.painter().rect_filled(r, 4.0, p.line.gamma_multiply(0.6));
        }
        if resp.has_focus() {
            ui.painter().rect_stroke(r.shrink(1.0), 4.0, Stroke::new(2.0, p.ink), StrokeKind::Inside);
        }
        ui.painter().text(r.center(), Align2::CENTER_CENTER, label, bold(size), if on { p.on_signal } else { p.ink });
        if resp.clicked() && !on {
            *value = *v;
            changed = true;
        }
    }
    changed
}

pub fn toggle(ui: &mut Ui, on: &mut bool, name: &str) -> Response {
    let p = pal(ui);
    let (rect, mut r) = ui.allocate_exact_size(vec2(44.0, 24.0), Sense::click());
    r = r.on_hover_cursor(CursorIcon::PointingHand);
    if r.clicked() {
        *on = !*on;
        r.mark_changed();
    }
    r.widget_info(|| WidgetInfo::selected(Role::Switch, true, *on, name));
    let k = ui.ctx().animate_bool_responsive(r.id, *on);
    let track = p.line.lerp_to_gamma(p.signal, k);
    ui.painter().rect_filled(rect, 4.0, track);
    let knob = Rect::from_center_size(pos2(lerp(rect.left() + 12.0..=rect.right() - 12.0, k), rect.center().y), vec2(16.0, 16.0));
    ui.painter().rect_filled(knob, 2.0, if *on { p.on_signal } else { p.raised });
    if r.has_focus() {
        ui.painter().rect_stroke(rect, 4.0, Stroke::new(2.0, p.ink), StrokeKind::Outside);
    }
    r
}

/// Строка настройки: название и пояснение слева, управление справа.
pub fn setting(ui: &mut Ui, name: &str, note: &str, control: impl FnOnce(&mut Ui)) {
    let p = pal(ui);
    ui.horizontal(|ui| {
        let w = ui.available_width();
        ui.allocate_ui_with_layout(vec2((w - 300.0).max(200.0), 0.0), Layout::top_down(Align::Min), |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            ui.label(name);
            if !note.is_empty() {
                hint(ui, note);
            }
        });
        ui.with_layout(Layout::right_to_left(Align::Center), control);
    });
    ui.add_space(4.0);
    let y = ui.cursor().top();
    ui.painter().hline(ui.max_rect().x_range(), y, Stroke::new(1.0, p.line.gamma_multiply(0.6)));
}

/// Ползунок с подписью и значением над дорожкой.
pub fn slide(ui: &mut Ui, label: &str, v: &mut f32, range: std::ops::RangeInclusive<f32>, unit: &str) -> bool {
    let p = pal(ui);
    let (rect, mut r) = ui.allocate_exact_size(vec2(ui.available_width(), 46.0), Sense::click_and_drag());
    r = r.on_hover_cursor(CursorIcon::ResizeHorizontal);
    let (lo, hi) = (*range.start(), *range.end());
    let track = Rect::from_min_max(pos2(rect.left() + 6.0, rect.bottom() - 16.0), pos2(rect.right() - 6.0, rect.bottom() - 10.0));
    let before = *v;
    if (r.dragged() || r.clicked())
        && let Some(m) = r.interact_pointer_pos()
    {
        *v = remap_clamp(m.x, track.x_range(), lo..=hi).round();
    }
    if r.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(r.id, EventFilter { horizontal_arrows: true, ..Default::default() }));
        let d = ui.input(|i| i.num_presses(Key::ArrowRight) as f32 - i.num_presses(Key::ArrowLeft) as f32);
        *v = (*v + d).clamp(lo, hi);
    }
    r.widget_info(|| WidgetInfo::slider(true, *v as f64, label));
    let x = remap_clamp(*v, lo..=hi, track.x_range());
    let top = Rect::from_min_max(rect.min, pos2(rect.right(), rect.bottom() - 20.0));
    cell(ui, top, label, text(15.0), p.muted, Align::Min);
    cell(ui, top, format!("{v:.0}{unit}"), bold(16.0), p.ink, Align::Max);
    ui.painter().rect_filled(track, 3.0, p.line);
    ui.painter().rect_filled(Rect::from_min_max(track.min, pos2(x, track.bottom())), 3.0, p.ink);
    let h = Rect::from_center_size(pos2(x, track.center().y), vec2(12.0, 20.0));
    ui.painter().rect(h, 3.0, p.signal, Stroke::new(if r.has_focus() || r.dragged() { 2.5 } else { 1.5 }, p.ink), StrokeKind::Middle);
    *v != before
}

/// Полоса заполнения.
pub fn meter(ui: &Ui, rect: Rect, k: f32, color: Color32) {
    let p = pal(ui);
    ui.painter().rect_filled(rect, 2.0, p.line.gamma_multiply(0.7));
    let mut r = rect;
    r.set_width(rect.width() * k.clamp(0.0, 1.0));
    ui.painter().rect_filled(r, 2.0, color);
}

/// Строка таблицы с подсветкой под курсором.
pub fn row(ui: &mut Ui, h: f32) -> (Rect, Response) {
    let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
    let p = pal(ui);
    if ui.rect_contains_pointer(rect) {
        ui.painter().rect_filled(rect, 3.0, p.raised);
    }
    ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, p.line.gamma_multiply(0.45)));
    (rect.shrink2(vec2(8.0, 0.0)), r)
}

/// Место под кнопки в конце строки.
pub fn tail(ui: &mut Ui, rect: Rect, width: f32, salt: impl std::hash::Hash + std::fmt::Debug, f: impl FnOnce(&mut Ui)) {
    let r = Rect::from_min_max(pos2(rect.right() - width, rect.top()), rect.max);
    ui.scope_builder(UiBuilder::new().max_rect(r).id_salt(salt).layout(Layout::right_to_left(Align::Center)), f);
}

pub fn search(ui: &mut Ui, s: &mut String, what: &str) {
    ui.add(TextEdit::singleline(s).hint_text(what).desired_width(240.0).margin(Margin::symmetric(10, 7)));
}
pub fn matches(q: &str, fields: &[&str]) -> bool {
    let q = q.trim().to_lowercase();
    q.is_empty() || fields.iter().any(|f| f.to_lowercase().contains(&q))
}
