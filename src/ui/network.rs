//! Страница «Сеть»: скорости карт, живое качество связи и подбор DNS.
use super::pages::cols;
use super::*;
use crate::sys::dns::{self, Bench, Net, Now, Row, Server, Verdict};
use crate::sys::link::{Link, Probe, WINDOW};
use std::sync::Arc;

#[derive(Default)]
pub struct State {
    net: Option<Arc<dyn Net>>,
    now: Job<Now>,
    asked: Option<Instant>,
    /// Мы начали менять DNS: когда действие закончится, перечитаем настройки.
    acting: bool,
    bench: Option<Bench>,
    link: Link,
}

const ROW: f32 = 54.0;

/// Миллисекунды: у быстрых ответов с десятыми.
fn ms(v: f32) -> String {
    if v < 9.95 { format!("{v:.1}").replace('.', ",") } else { format!("{v:.0}") }
}

/// Короткая отметка рядом с названием. Возвращает, где она кончилась.
fn mark(ui: &Ui, left: Pos2, s: &str, fill: Color32, ink: Color32) -> f32 {
    let g = ui.painter().layout_no_wrap(s.into(), bold(13.0), ink);
    let r = Rect::from_min_size(left - vec2(0.0, 9.0), vec2(g.size().x + 12.0, 18.0));
    ui.painter().rect_filled(r, 4.0, fill);
    ui.painter().galley(pos2(r.left() + 6.0, r.center().y - g.size().y / 2.0), g, ink);
    r.right()
}

impl App {
    pub(super) fn network(&mut self, ui: &mut Ui) {
        heading(ui, "Сеть");
        self.nics(ui);
        section(ui, "Качество связи");
        self.quality(ui);
        self.dns(ui);
    }

    fn nics(&self, ui: &mut Ui) {
        let p = pal(ui);
        for n in &self.live.nics {
            let (r, _) = row(ui, 58.0);
            let c = cols(r, &[0.0, 170.0, 170.0]);
            let (a, b) = c[0].split_top_bottom_at_fraction(0.55);
            cell(ui, a, &n.name, bold(17.0), p.ink, Align::Min);
            cell(ui, b, &n.ip, text(15.0), p.muted, Align::Min);
            for (c, now, total, what) in [(c[1], n.down, n.total_down, "принято"), (c[2], n.up, n.total_up, "отдано")] {
                let (a, b) = c.split_top_bottom_at_fraction(0.55);
                cell(ui, a, format!("{}/с", bytes(now)), num(24.0), p.ink, Align::Max);
                cell(ui, b, format!("{what} {}", bytes(total)), text(14.0), p.muted, Align::Max);
            }
        }
        if self.live.nics.is_empty() {
            hint(ui, "Активных подключений нет.");
        }
    }

    /// Длительность анимации. Выключенные анимации срабатывают мгновенно.
    fn ease(&self, t: f32) -> f32 {
        if self.cfg.animate { t } else { 0.0 }
    }

    // ---- Качество связи

    fn quality(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        let ctx = ui.ctx().clone();
        let (probes, host) = self.network.link.watch(self.demo, move || ctx.request_repaint());
        let recent: Vec<Option<f32>> = probes.iter().filter(|q| q.0.elapsed() <= WINDOW).map(|q| q.1).collect();
        let stats = dns::stats(&recent);
        let last = recent.last().copied().flatten();
        let loss = if recent.is_empty() { None } else { Some(stats.map_or(100.0, |s| s.loss)) };

        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 66.0), Sense::hover());
        let c = cols(rect.shrink2(vec2(8.0, 0.0)), &[96.0, 96.0, 96.0, 0.0]);
        let dash = || "–".to_string();
        for (r, name, v, bad) in [
            (c[0], "Задержка", last.map_or_else(dash, |v| format!("{} мс", ms(v))), false),
            (c[1], "Разброс", stats.map_or_else(dash, |s| format!("{} мс", ms(s.jitter))), false),
            (c[2], "Потери", loss.map_or_else(dash, |l| format!("{l:.0}%")), loss.is_some_and(|l| l >= 5.0)),
        ] {
            let (a, b) = r.split_top_bottom_at_fraction(0.58);
            cell(ui, a, v, num(28.0), if bad { p.hot } else { p.ink }, Align::Min);
            cell(ui, b, name, text(14.0), p.muted, Align::Min);
        }
        self.spark(ui, c[3], &probes);
        hint(ui, match (loss, stats) {
            (None, _) => "Меряю раз в секунду, пока открыта эта страница.".into(),
            (Some(_), None) => "Сервер не отвечает. Интернета нет или соединение закрыто файрволом.".to_string(),
            _ => format!("Соединение с {host} за последнюю минуту. Красные отметки под графиком показывают потери."),
        });
    }

    /// Плавная линия задержки за минуту. Едет вместе со временем, новые точки въезжают справа.
    fn spark(&self, ui: &Ui, rect: Rect, probes: &[Probe]) {
        let p = pal(ui);
        let top = probes.iter().filter_map(|q| q.1).fold(30.0, f32::max) * 1.15;
        let top = ui.ctx().animate_value_with_time(Id::unique("spark-top"), top, self.ease(0.6));
        let plot = Rect::from_min_max(rect.min + vec2(0.0, 6.0), rect.max - vec2(62.0, 10.0));
        let g = ui.painter_at(Rect::from_min_max(plot.min - vec2(0.0, 6.0), pos2(plot.right(), rect.bottom())));
        for (k, label) in [(0.0, "0 мс".to_string()), (1.0, format!("{top:.0} мс"))] {
            let y = lerp(plot.bottom()..=plot.top(), k);
            g.hline(plot.x_range(), y, Stroke::new(1.0, p.line.gamma_multiply(0.7)));
            ui.painter().text(pos2(plot.right() + 8.0, y), Align2::LEFT_CENTER, label, text(13.0), p.muted);
        }
        // Правый край отстаёт на секунду с запасом: следующая точка успевает появиться за кадром.
        let to = |at: Instant| plot.right() + 14.0 - at.elapsed().as_secs_f32() / WINDOW.as_secs_f32() * plot.width();
        let y = |v: f32| remap_clamp(v, 0.0..=top, plot.bottom()..=plot.top());
        let mut run: Vec<Pos2> = vec![];
        let draw = |run: &mut Vec<Pos2>| {
            let v = smooth(run);
            if v.len() > 1 {
                let mut m = Mesh::default();
                for q in &v {
                    m.colored_vertex(*q, p.cold.gamma_multiply(0.28));
                    m.colored_vertex(pos2(q.x, plot.bottom()), p.cold.gamma_multiply(0.03));
                }
                for i in 0..v.len() as u32 - 1 {
                    let i = i * 2;
                    m.add_triangle(i, i + 1, i + 2);
                    m.add_triangle(i + 1, i + 3, i + 2);
                }
                g.add(m);
                g.add(Shape::line(v, Stroke::new(2.0, p.cold)));
            }
            run.clear();
        };
        let mut prev: Option<Instant> = None;
        for (at, v) in probes {
            // Страницу закрывали: не тянем линию через пустоту.
            if prev.is_some_and(|b| at.duration_since(b) > Duration::from_secs(4)) {
                draw(&mut run);
            }
            prev = Some(*at);
            match v {
                Some(v) => run.push(pos2(to(*at), y(*v))),
                None => {
                    let r = Rect::from_center_size(pos2(to(*at), plot.bottom() + 6.0), vec2(3.0, 7.0));
                    g.rect_filled(r, 1.5, p.hot);
                }
            }
        }
        draw(&mut run);
        if self.cfg.animate && ui.input(|i| i.viewport().focused.unwrap_or(true)) {
            ui.ctx().request_repaint_after(Duration::from_millis(50));
        }
    }

    // ---- DNS

    fn dns(&mut self, ui: &mut Ui) {
        let demo = self.demo;
        let busy = self.act.busy();
        let s = &mut self.network;
        let net = s.net.get_or_insert_with(|| dns::net(demo)).clone();
        // DNS могли сменить и мимо нас, поэтому заглядываем раз в несколько секунд.
        let stale = s.asked.is_none_or(|t| t.elapsed() > Duration::from_secs(4)) || (s.acting && !busy);
        s.acting |= busy;
        if stale && !s.now.busy() {
            s.acting = busy;
            s.asked = Some(Instant::now());
            let net = net.clone();
            s.now.start(ui.ctx(), move || dns::now(&*net));
        }
        s.now.poll();
        let now = s.now.value.clone().unwrap_or_default();
        let rows = match &s.bench {
            Some(b) => b.rows(),
            None => now.servers().into_iter().map(|server| Row { server, ..Default::default() }).collect(),
        };
        let measured = s.bench.is_some();
        let running = measured && !rows.iter().all(|r| r.done);
        let cur = rows.iter().position(|r| now.is(&r.server));

        section(ui, "DNS-сервер");
        hint(ui, "DNS ускоряет открытие сайтов и поиск серверов, а пинг в самой игре от него почти не зависит.");
        if let Some(c) = now.caveat() {
            ui.label(c);
        }
        ui.add_space(4.0);
        let result = (measured && !running).then(|| dns::verdict(&rows, cur));
        self.dns_head(ui, &rows, cur, running, result, self.network.now.value.is_some(), &net);
        ui.add_space(4.0);
        self.dns_rows(ui, &rows, cur, running, result, &net);

        ui.add_space(6.0);
        let was = now.backup.first().map(|b| if b.profile.is_empty() { &b.servers } else { &b.profile });
        let note = match was {
            None => "Здесь появится прежний DNS, когда вы его смените".to_string(),
            Some(v) if v.is_empty() => "До первой смены адрес выдавался автоматически".into(),
            Some(v) => format!("До первой смены стоял {}", dns::join(v, ", ")),
        };
        setting(ui, "Прежние настройки", &note, |ui| {
            if ui.add_enabled(was.is_some() && !busy, Button::new("Вернуть как было")).clicked() {
                self.act(ui.ctx(), "Прежний DNS возвращён", move || {
                    dns::restore(&*net)?;
                    if !demo {
                        let _ = sys::flush_dns();
                    }
                    Ok(())
                });
                self.network.acting = true;
            }
        });
        setting(ui, "Кэш DNS", "Сбросьте, если сайт переехал или не открывается", |ui| {
            if ui.add_enabled(!busy, Button::new("Сбросить")).clicked() {
                self.act(ui.ctx(), "Кэш DNS сброшен", sys::flush_dns);
            }
        });
    }

    /// Итог замера словами и главная кнопка.
    #[allow(clippy::too_many_arguments)]
    fn dns_head(&mut self, ui: &mut Ui, rows: &[Row], cur: Option<usize>, running: bool, result: Option<Verdict>, ready: bool, net: &Arc<dyn Net>) {
        let p = pal(ui);
        let of = |i: usize| rows[i].stats().unwrap_or_default().median;
        let name = |i: usize| rows[i].server.name.as_str();
        let (title, note) = match result {
            None if running => {
                let n = rows.iter().filter(|r| r.done).count();
                ("Измеряю серверы".to_string(), format!("Готово {n} из {}. Это займёт несколько секунд", rows.len()))
            }
            None => ("Какой DNS быстрее у вас, видно только из замера".into(), "Спросим у каждого сервера адреса популярных сайтов и сравним время ответа".into()),
            Some(Verdict::Nobody) => {
                ("Подходящего сервера не нашлось".into(), "Серверы молчат или теряют запросы. Проверьте интернет и файрвол".into())
            }
            Some(Verdict::Already(i)) => {
                (format!("У вас уже самый быстрый DNS, {} мс", ms(of(i))), format!("{}. Менять ничего не нужно", name(i)))
            }
            Some(Verdict::Same(i)) => (
                "Менять DNS незачем".into(),
                format!("Сейчас {} мс, а {} отвечает за {} мс. Разницу вы не заметите", ms(cur.map_or(0.0, of)), name(i), ms(of(i))),
            ),
            Some(Verdict::Switch(i)) => {
                let now = match cur.map(|c| rows[c].stats()) {
                    Some(Some(s)) if s.fit() => format!("Сейчас у вас {} мс", ms(s.median)),
                    Some(Some(s)) => format!("Нынешний сервер теряет {:.0}% запросов", s.loss),
                    Some(None) => "Нынешний сервер не отвечает".into(),
                    None => "Нынешний сервер измерить не удалось".into(),
                };
                (format!("Быстрее всех {}, {} мс", name(i), ms(of(i))), format!("{now}. {}", rows[i].server.about))
            }
        };
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 58.0), Sense::hover());
        ui.painter().rect_filled(rect, 4.0, p.raised);
        let inner = rect.shrink2(vec2(14.0, 0.0));
        let busy = self.act.busy();
        let mut go = None;
        let mut again = false;
        let mut left = 0.0;
        tail(ui, inner, inner.width() * 0.6, "dns-go", |ui| {
            if busy {
                ui.label("Меняю и проверяю");
                ui.spinner();
            } else if running {
                let k = rows.iter().map(|r| if r.done { 1.0 } else { r.answers.len() as f32 / 18.0 }).sum::<f32>() / rows.len() as f32;
                let k = ui.ctx().animate_value_with_time(Id::unique("dns-progress"), k, self.ease(0.3));
                let (r, _) = ui.allocate_exact_size(vec2(200.0, 6.0), Sense::hover());
                ui.painter().rect_filled(r, 3.0, p.line);
                ui.painter().rect_filled(r.with_max_x(lerp(r.x_range(), k)), 3.0, p.ink);
            } else if result.is_none() {
                again = ui.add_enabled_ui(ready, |ui| primary(ui, "Найти самый быстрый")).inner.clicked();
            } else {
                if let Some(Verdict::Switch(i)) = result
                    && primary(ui, &format!("Включить {}", name(i))).clicked()
                {
                    go = Some(i);
                }
                again = ui.button("Измерить ещё раз").clicked();
            }
            left = ui.min_rect().left();
        });
        two_lines(ui, inner.with_max_x(left - 12.0), title, note, p.ink);
        if again {
            // Прогресс нового замера начинается с нуля, а не едет назад.
            ui.ctx().animate_value_with_time(Id::unique("dns-progress"), 0.0, 0.0);
            let ctx = ui.ctx().clone();
            let list: Vec<Server> = self.network.now.value.as_ref().map(Now::servers).unwrap_or_default();
            self.network.bench = Some(Bench::start(list, self.demo, move || ctx.request_repaint()));
        }
        if let Some(i) = go {
            self.dns_switch(ui.ctx(), &rows[i].server, net);
        }
    }

    fn dns_switch(&mut self, ctx: &Context, s: &Server, net: &Arc<dyn Net>) {
        let (to, net) = (if s.auto { vec![] } else { s.addrs.clone() }, net.clone());
        self.act(ctx, format!("Включён DNS: {}", s.name), move || dns::switch(&*net, &to));
        self.network.acting = true;
    }

    /// Строки серверов. Каждая сама едет на своё место, когда порядок меняется.
    fn dns_rows(&mut self, ui: &mut Ui, rows: &[Row], cur: Option<usize>, running: bool, result: Option<Verdict>, net: &Arc<dyn Net>) {
        let p = pal(ui);
        let order = dns::order(rows);
        let best = match result {
            Some(Verdict::Switch(i) | Verdict::Same(i) | Verdict::Already(i)) => Some(i),
            _ => None,
        };
        let worst = rows.iter().filter_map(Row::stats).map(|s| s.median).fold(1.0, f32::max);
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), ROW * rows.len() as f32), Sense::hover());
        // Отдельный слой: кнопки внутри строк не должны сдвигать остальную страницу.
        let ui = &mut ui.new_child(UiBuilder::new().max_rect(area));
        let mut go = None;
        // Снизу вверх: обгоняющая строка проходит поверх остальных.
        for (place, &i) in order.iter().enumerate().rev() {
            let (r, s) = (&rows[i], rows[i].stats());
            let id = Id::unique(("dns-row", &r.server.name));
            let y = ui.ctx().animate_value_with_time(id.with("y"), place as f32, self.ease(0.4));
            let rect = Rect::from_min_size(area.min + vec2(0.0, y * ROW), vec2(area.width(), ROW));
            let hover = ui.rect_contains_pointer(rect);
            ui.painter().rect_filled(rect, 3.0, if hover { p.raised } else { p.panel });
            ui.painter().hline(rect.x_range(), rect.bottom(), Stroke::new(1.0, p.line.gamma_multiply(0.45)));
            let c = cols(rect.shrink2(vec2(8.0, 0.0)), &[20.0, 330.0, 0.0, 92.0, 92.0]);
            let on = cur == Some(i);

            if s.is_some() {
                cell(ui, c[0], (place + 1).to_string(), num(22.0), if place == 0 { p.ink } else { p.muted }, Align::Max);
            }
            two_lines(ui, c[1], &r.server.name, dns::join(&r.server.addrs, ", "), p.ink);
            let w = ui.painter().layout_no_wrap(r.server.name.clone(), bold(16.0), p.ink).size().x;
            let mut x = pos2(c[1].left() + w + 8.0, rect.center().y - 9.0);
            if on {
                x.x = mark(ui, x, "Сейчас", p.line, p.ink) + 6.0;
            }
            if best == Some(i) {
                mark(ui, x, "Быстрее всех", p.signal, p.on_signal);
            }

            // Описание сверху, под ним полоса: чем короче, тем быстрее.
            let at = |dy: f32, h: f32| Rect::from_center_size(c[2].center() + vec2(0.0, dy), vec2(c[2].width(), h));
            cell(ui, at(-9.0, 20.0), &r.server.about, text(14.0), p.muted, Align::Min);
            let bar = at(10.0, 6.0);
            let k = ui.ctx().animate_value_with_time(id.with("bar"), s.map_or(0.0, |s| (s.median / worst).max(0.03)), self.ease(0.4));
            ui.painter().rect_filled(bar, 3.0, p.line.gamma_multiply(0.45));
            if k > 0.0 {
                let color = if best == Some(i) { p.signal } else { p.ink.gamma_multiply(0.55) };
                ui.painter().rect_filled(bar.with_max_x(lerp(bar.x_range(), k)), 3.0, color);
            }

            match s {
                Some(s) => {
                    let at = |dy: f32| Rect::from_center_size(c[3].center() + vec2(0.0, dy), vec2(c[3].width(), 22.0));
                    cell(ui, at(-8.0), format!("{} мс", ms(s.median)), num(22.0), p.ink, Align::Max);
                    let color = if s.loss > 0.0 { p.hot } else { p.muted };
                    let note = if s.loss > 0.0 { format!("потери {:.0}%", s.loss) } else { "без потерь".into() };
                    cell(ui, at(11.0), note, text(14.0), color, Align::Max);
                }
                None if r.done => cell(ui, c[3], "Не отвечает", text(15.0), p.muted, Align::Max),
                None if running => cell(ui, c[3], "Измеряю", text(15.0), p.muted, Align::Max),
                None => {}
            }
            if !on {
                let free = !running && !self.act.busy();
                tail(ui, c[4], c[4].width(), id, |ui| {
                    if ui.add_enabled(free, Button::new("Включить")).clicked() {
                        go = Some(i);
                    }
                });
            }
        }
        if let Some(i) = go {
            self.dns_switch(ui.ctx(), &rows[i].server, net);
        }
    }
}

/// Кривая через все точки без выбросов за них: касательные ограничены, как в монотонном сплайне.
fn smooth(p: &[Pos2]) -> Vec<Pos2> {
    if p.len() < 3 {
        return p.to_vec();
    }
    let slope = |i: usize| (p[i + 1].y - p[i].y) / (p[i + 1].x - p[i].x).max(0.01);
    let tan = |i: usize| {
        if i == 0 || i + 1 == p.len() {
            return 0.0;
        }
        let (a, b) = (slope(i - 1), slope(i));
        if a * b <= 0.0 { 0.0 } else { 2.0 * a * b / (a + b) }
    };
    let mut out = vec![];
    for i in 0..p.len() - 1 {
        let (h, ta, tb) = (p[i + 1].x - p[i].x, tan(i), tan(i + 1));
        for s in 0..6 {
            let t = s as f32 / 6.0;
            let (t2, t3) = (t * t, t * t * t);
            let y = (2.0 * t3 - 3.0 * t2 + 1.0) * p[i].y + (t3 - 2.0 * t2 + t) * h * ta + (3.0 * t2 - 2.0 * t3) * p[i + 1].y + (t3 - t2) * h * tb;
            out.push(pos2(p[i].x + h * t, y));
        }
    }
    out.push(p[p.len() - 1]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smooth_never_overshoots() {
        let p: Vec<Pos2> = [5.0, 5.0, 40.0, 6.0, 7.0].iter().enumerate().map(|(i, y)| pos2(i as f32 * 4.0, *y)).collect();
        let v = smooth(&p);
        assert!(v.iter().all(|q| (5.0..=40.0).contains(&q.y)));
        assert!(p.iter().all(|a| v.iter().any(|b| a.distance(*b) < 0.01)));
    }
}
