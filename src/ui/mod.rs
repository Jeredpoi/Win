mod case;
mod charts;
mod checkup;
mod cooling;
mod energy;
mod lap;
mod network;
mod pages;
mod places;
pub mod theme;
mod widgets;

use crate::config::Config;
use crate::engine::{Cmd, Engine, Live};
use crate::sys::{self, Job, Res};
use eframe::egui::*;
use std::sync::atomic::Ordering::Relaxed;
use std::time::{Duration, Instant};
use theme::*;
use widgets::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Cooling,
    Sensors,
    Energy,
    Checkup,
    Processes,
    Startup,
    Services,
    Programs,
    Disks,
    Network,
    Windows,
    Rules,
    Settings,
}

/// Группы в меню: железо, программы, система, сама «Тяга».
const NAV: [&[(Page, &str)]; 4] = [
    &[(Page::Cooling, "Охлаждение"), (Page::Sensors, "Датчики"), (Page::Energy, "Энергия"), (Page::Checkup, "Осмотр")],
    &[
        (Page::Processes, "Процессы"),
        (Page::Startup, "Автозапуск"),
        (Page::Services, "Службы"),
        (Page::Programs, "Программы"),
    ],
    &[(Page::Disks, "Диски"), (Page::Network, "Сеть"), (Page::Windows, "Windows")],
    &[(Page::Rules, "Правила"), (Page::Settings, "Настройки")],
];

/// Раз в столько приходят новые показания: чаще рисовать неподвижное незачем.
const REST: Duration = Duration::from_secs(1);

/// Промежуток между шагами движения. Активное окно идёт за экраном, но не чаще 75 раз в секунду:
/// на 144 Гц разницы не видно, а видеокарта греется вдвое сильнее. Без фокуса ровные 18 кадров.
fn rhythm(moving: bool, seen: bool, focused: bool) -> Duration {
    match (moving && seen, focused) {
        (false, _) => REST,
        (true, true) => Duration::from_millis(13),
        (true, false) => Duration::from_millis(55),
    }
}

/// Окно не спрятано в трей. Спрятанному анимация ни к чему.
fn on_screen() -> bool {
    #[cfg(windows)]
    return crate::tray::visible();
    #[cfg(not(windows))]
    true
}

type Action = Box<dyn FnOnce(&mut App, &Context)>;

struct Confirm {
    title: String,
    text: String,
    button: String,
    action: Action,
}

pub struct App {
    pub engine: Engine,
    pub page: Page,
    demo: bool,
    cfg: Config,
    live: Live,
    live_at: Instant,
    /// Последний шаг движения на схеме и сколько секунд он занял. `None`: движение выключено.
    beat: Instant,
    step: Option<f32>,
    toast: Option<(String, bool, Instant)>,
    confirm: Option<Confirm>,
    /// Одно действие с системой за раз; потом перечитываем списки.
    act: Job<Res<String>>,
    cooling: cooling::State,
    pages: pages::State,
    energy: energy::State,
    network: network::State,
    #[cfg(windows)]
    tray: Option<crate::tray::Tray>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, engine: Engine, demo: bool, page: Page) -> Self {
        install(&cc.egui_ctx);
        let (cfg, live) = {
            let g = engine.lock();
            (g.cfg.clone(), g.live.clone())
        };
        apply(&cc.egui_ctx, cfg.theme);
        Self {
            #[cfg(windows)]
            tray: crate::tray::Tray::new(cc, engine.clone(), &cfg),
            engine,
            page,
            demo,
            cfg,
            live,
            live_at: Instant::now(),
            beat: Instant::now(),
            step: None,
            toast: None,
            confirm: None,
            act: Job::default(),
            cooling: Default::default(),
            pages: Default::default(),
            energy: Default::default(),
            network: Default::default(),
        }
    }

    fn say(&mut self, text: impl Into<String>, error: bool) {
        self.toast = Some((text.into(), error, Instant::now()));
    }
    fn result(&mut self, r: Res<()>, ok: &str) {
        match r {
            Ok(()) => self.say(ok, false),
            Err(e) => self.say(e, true),
        }
    }
    fn ask(&mut self, title: impl Into<String>, text: impl Into<String>, button: impl Into<String>, action: impl FnOnce(&mut App, &Context) + 'static) {
        self.confirm = Some(Confirm { title: title.into(), text: text.into(), button: button.into(), action: Box::new(action) });
    }
    /// Выполнить в фоне и показать итог.
    fn act(&mut self, ctx: &Context, ok: impl Into<String>, f: impl FnOnce() -> Res<()> + Send + 'static) {
        if self.act.busy() {
            return self.say("Подождите, предыдущее действие ещё идёт", false);
        }
        let ok = ok.into();
        self.act.start(ctx, move || f().map(|_| ok));
    }

    /// Решает, двигать ли схему в этом кадре. Мышь над окном без фокуса вызывает лишние кадры:
    /// подсветка в них отвечает сразу, а вентиляторы ждут своего шага, иначе они то летят, то замирают.
    fn pace(&mut self, ctx: &Context) -> Duration {
        let (focused, seen) = ctx.input(|i| (i.viewport().focused.unwrap_or(true), !i.viewport().minimized.unwrap_or(false) && !i.viewport().occluded.unwrap_or(false)));
        #[cfg(windows)]
        let seen = seen && crate::tray::visible();
        let period = rhythm(self.page == Page::Cooling && self.cfg.animate, seen, focused);
        let passed = self.beat.elapsed();
        // Таймер будит с точностью около миллисекунды.
        let due = period == REST || passed + Duration::from_millis(1) >= period;
        // Настоящее время, а не `stable_dt`: тот при редких кадрах всегда отвечает «1/60».
        self.step = self.cfg.animate.then(|| if due && period != REST { passed.as_secs_f32().min(0.25) } else { 0.0 });
        if due {
            self.beat = Instant::now();
        }
        set_calm(ctx, period == REST);
        period
    }

    fn nav(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        ui.spacing_mut().item_spacing.y = 0.0;
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            ui.add_space(16.0);
            ui.label(RichText::new("Тяга").font(num(34.0)));
        });
        ui.add_space(12.0);
        // Место под вырез занимаем заранее: он едет под надписями.
        let slot = ui.painter().add(Shape::Noop);
        for group in NAV {
            for (page, name) in group {
                let (rect, r) = ui.allocate_exact_size(vec2(ui.available_width(), 34.0), Sense::click());
                let r = r.on_hover_cursor(CursorIcon::PointingHand);
                let on = self.page == *page;
                r.widget_info(|| WidgetInfo::selected(Role::Tab, true, on, *name));
                let body = rect.shrink2(vec2(8.0, 1.0));
                if on {
                    // Вырез в меню: выбранный пункт того же цвета, что и страница, и сливается с ней.
                    let tab = Rect::from_min_max(body.min, pos2(rect.right(), body.bottom()));
                    let top = ui.ctx().animate_value_with_time(Id::unique("nav-tab"), tab.top(), 0.15);
                    let tab = tab.translate(vec2(0.0, top - tab.top()));
                    ui.painter().set(slot, epaint::RectShape::filled(tab, CornerRadius { nw: 5, sw: 5, ne: 0, se: 0 }, p.panel));
                } else if r.hovered() {
                    ui.painter().rect_filled(body, 4.0, p.panel.gamma_multiply(0.45));
                }
                if r.has_focus() {
                    ui.painter().rect_stroke(body, 4.0, Stroke::new(2.0, p.ink), StrokeKind::Inside);
                }
                let font = if on { bold(16.5) } else { text(16.5) };
                ui.painter().text(body.left_center() + vec2(9.0, 0.0), Align2::LEFT_CENTER, name, font, p.ink);
                if r.clicked() {
                    self.page = *page;
                }
            }
            ui.add_space(14.0);
        }
        // Внизу всегда видно главное, на какой бы странице человек ни был.
        ui.with_layout(Layout::bottom_up(Align::Min), |ui| {
            ui.add_space(14.0);
            for (name, t) in [("Видео", self.live.inputs.gpu), ("Процессор", self.live.inputs.cpu)] {
                let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
                let r = rect.shrink2(vec2(17.0, 0.0));
                cell(ui, r, name, text(15.0), p.ink, Align::Min);
                cell(ui, r, t.map_or("–".into(), |t| format!("{t:.0}°")), num(23.0), p.ink, Align::Max);
            }
        });
    }

    /// Полоса с проблемой и кнопкой, которая её решает.
    fn banner(&mut self, ui: &mut Ui) {
        use crate::hw::Link;
        let (msg, driver) = match &self.live.link {
            Link::Failed(e) => (e.clone(), false),
            Link::Starting => ("Ищу датчики и вентиляторы. Первый раз это занимает до минуты.".into(), false),
            Link::Ok if !self.live.frame.driver => {
                ((if self.live.frame.laptop.is_some() { "Нужен драйвер PawnIO 2.1 или новее. Без него не видно температуру процессора." } else { "Нужен драйвер PawnIO 2.1 или новее. Без него видна только видеокарта, а кулером и корпусными вентиляторами управлять нельзя." }).into(), true)
            }
            Link::Ok if self.live.critical => {
                ("Перегрев. Вентиляторы на полном ходу, пока железо не остынет.".into(), false)
            }
            _ => return,
        };
        let p = pal(ui);
        Frame::new().fill(p.signal).inner_margin(Margin::symmetric(20, 9)).show(ui, |ui| {
            ui.visuals_mut().override_text_color = Some(p.on_signal);
            ui.horizontal_wrapped(|ui| {
                ui.set_min_width(ui.available_width());
                ui.label(msg);
                let dark = |s: &str| Button::new(RichText::new(s).font(bold(15.0)).color(p.signal)).fill(p.on_signal).stroke(Stroke::NONE);
                if driver {
                    if self.act.busy() {
                        ui.label(RichText::new("Устанавливаю…").font(bold(15.0)));
                    } else if ui.add(dark("Установить драйвер")).clicked() {
                        let e = self.engine.clone();
                        self.act(ui.ctx(), "Драйвер установлен, ищу вентиляторы", move || {
                            sys::install_driver()?;
                            e.send(Cmd::RestartSensors);
                            Ok(())
                        });
                    }
                    if ui.add(dark("Сайт драйвера")).clicked() {
                        sys::open("https://pawnio.eu");
                    }
                } else if matches!(self.live.link, Link::Failed(_)) && ui.add(dark("Запустить снова")).clicked() {
                    self.engine.send(Cmd::RestartSensors);
                }
            });
        });
    }

    fn overlays(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let p = pal(ui);
        if let Some((s, error, at)) = &self.toast {
            let life = Duration::from_secs(if *error { 9 } else { 5 });
            if at.elapsed() > life {
                self.toast = None;
            } else {
                let (fill, ink) = if *error { (p.hot, if ui.visuals().dark_mode { p.bg } else { p.raised }) } else { (p.ink, p.raised) };
                Area::new(Id::unique("toast")).anchor(Align2::CENTER_BOTTOM, vec2(0.0, -20.0)).order(Order::Foreground).show(&ctx, |ui| {
                    Frame::new().fill(fill).corner_radius(4.0).inner_margin(Margin::symmetric(16, 10)).show(ui, |ui| {
                        ui.set_max_width(620.0);
                        ui.label(RichText::new(s).color(ink));
                    });
                });
                ctx.request_repaint_after(life);
            }
        }
        if let Some(c) = &self.confirm {
            let mut answer = None;
            let m = Modal::new(Id::unique("confirm")).frame(Frame::popup(ui.style()).inner_margin(20.0)).show(&ctx, |ui| {
                ui.set_width(400.0);
                ui.label(RichText::new(&c.title).font(bold(20.0)));
                ui.add_space(4.0);
                ui.label(&c.text);
                ui.add_space(12.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if primary(ui, &c.button).clicked() {
                        answer = Some(true);
                    }
                    if ui.button("Отмена").clicked() {
                        answer = Some(false);
                    }
                });
            });
            if m.should_close() {
                answer = answer.or(Some(false));
            }
            if let Some(yes) = answer {
                let c = self.confirm.take().unwrap();
                if yes {
                    (c.action)(self, &ctx);
                }
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let note = {
            let mut g = self.engine.lock();
            self.cfg = g.cfg.clone();
            // Показания приходят раз в секунду, копировать всю историю на каждый кадр незачем.
            if g.live.seq != self.live.seq || self.live_at.elapsed() > Duration::from_millis(250) {
                self.live = g.live.clone();
                self.live_at = Instant::now();
            }
            g.note.take()
        };
        if let Some((s, e)) = note {
            self.say(s, e);
        }
        if self.act.poll() {
            match self.act.value.take().unwrap() {
                Ok(s) => self.say(s, false),
                Err(e) => self.say(e, true),
            }
            self.pages.reload();
            self.energy.reload();
        }
        let before = self.cfg.clone();
        let period = self.pace(&ctx);
        self.engine.want_procs.store(matches!(self.page, Page::Processes | Page::Rules | Page::Energy), Relaxed);

        let p = pal(ui);
        Panel::left("nav").exact_size(172.0).resizable(false).show_separator_line(false).frame(Frame::new().fill(p.bg)).show(ui, |ui| self.nav(ui));
        CentralPanel::default().frame(Frame::new().fill(p.panel)).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            self.banner(ui);
            ui.spacing_mut().item_spacing.y = 8.0;
            if self.page == Page::Cooling {
                self.cooling_page(ui);
            } else {
                Frame::new().inner_margin(Margin { left: 26, right: 22, top: 20, bottom: 12 }).show(ui, |ui| self.other_page(ui));
            }
        });
        self.overlays(ui);

        if self.cfg != before {
            // Движок мог за это время найти новый вентилятор или закончить настройку: его поля не теряем.
            let mut g = self.engine.lock();
            for (id, f) in &g.cfg.fans {
                if self.cfg.fans.get(id) == before.fans.get(id) {
                    self.cfg.fans.insert(id.clone(), f.clone());
                }
            }
            if g.cfg.active != before.active && self.cfg.active == before.active {
                self.cfg.active = g.cfg.active.clone();
            }
            g.cfg = self.cfg.clone();
            drop(g);
            if self.cfg.theme != before.theme {
                apply(&ctx, self.cfg.theme);
            }
            #[cfg(windows)]
            if let Some(t) = &mut self.tray {
                t.sync();
            }
            ctx.request_repaint();
        }

        if ctx.input(|i| i.viewport().close_requested()) {
            #[cfg(windows)]
            if self.cfg.close_to_tray && self.tray.is_some() {
                ctx.send_viewport_cmd(ViewportCommand::CancelClose);
                crate::tray::hide_window();
            }
        }
        if !on_screen() {
            // Спрятанное окно eframe всё равно рисует, если его об этом просят. Не просим: покажут окно, тогда и нарисуем.
            return;
        }
        ctx.request_repaint_after(if period == REST { REST } else { period.saturating_sub(self.beat.elapsed()) });
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        #[cfg(windows)]
        crate::tray::leave();
        self.engine.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_are_steady_without_focus_and_rare_when_nobody_looks() {
        let fps = |moving, seen, focused| 1.0 / rhythm(moving, seen, focused).as_secs_f32();
        assert!((15.0..=20.0).contains(&fps(true, true, false)));
        assert!((60.0..=80.0).contains(&fps(true, true, true)));
        for (moving, seen, focused) in [(true, false, false), (true, false, true), (false, true, true), (false, true, false)] {
            assert_eq!(fps(moving, seen, focused), 1.0);
        }
    }
}
