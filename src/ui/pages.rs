use super::*;
use crate::config::{AppRule, Limits, Theme};
use crate::engine::Proc;
use crate::sys::clean::{self, Entry};
use crate::sys::{Dns, Plan, PowerAction, Priority, Program, Service, Start, Startup, TWEAKS};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

#[derive(Clone, Copy, PartialEq)]
enum Sort {
    Cpu,
    Mem,
    Disk,
    Name,
}

pub struct State {
    query: String,
    query_page: Option<Page>,
    sort: Sort,
    plans: Job<Vec<Plan>>,
    startup: Job<Vec<Startup>>,
    services: Job<Res<Vec<Service>>>,
    ms_services: bool,
    programs: Job<Vec<Program>>,
    by_size: bool,
    /// Размеры категорий, последней идёт корзина.
    sizes: Job<Vec<u64>>,
    marked: Vec<bool>,
    dir: Option<PathBuf>,
    entries: Job<Vec<Entry>>,
    scan_stop: Arc<AtomicBool>,
    ping: Job<Option<u32>>,
    tweaks: Job<Vec<bool>>,
    rates: Job<(u32, Vec<u32>)>,
    autostart: Job<bool>,
    delay: u32,
    new_rule: String,
}

impl Default for State {
    fn default() -> Self {
        Self {
            query: String::new(),
            query_page: None,
            sort: Sort::Cpu,
            plans: Job::default(),
            startup: Job::default(),
            services: Job::default(),
            ms_services: false,
            programs: Job::default(),
            by_size: false,
            sizes: Job::default(),
            marked: vec![],
            dir: None,
            entries: Job::default(),
            scan_stop: Arc::default(),
            ping: Job::default(),
            tweaks: Job::default(),
            rates: Job::default(),
            autostart: Job::default(),
            delay: 0,
            new_rule: String::new(),
        }
    }
}

impl State {
    /// После действия перечитываем то, что оно могло изменить. Старые данные видны, пока грузятся новые.
    pub fn reload(&mut self) {
        self.plans = Job::default();
        self.startup = Job::default();
        self.services = Job::default();
        self.programs = Job::default();
        self.sizes = Job::default();
        self.tweaks = Job::default();
        self.rates = Job::default();
        self.autostart = Job::default();
    }
    pub fn plans(&mut self, ctx: &Context) -> Vec<Plan> {
        load(&mut self.plans, ctx, sys::plans);
        self.plans.value.clone().unwrap_or_default()
    }
}

pub(super) fn load<T: Send + 'static>(j: &mut Job<T>, ctx: &Context, f: impl FnOnce() -> T + Send + 'static) {
    if j.untouched() {
        j.start(ctx, f);
    }
    j.poll();
}

fn cols(rect: Rect, widths: &[f32]) -> Vec<Rect> {
    // Ноль значит «всё, что осталось».
    let fixed: f32 = widths.iter().sum::<f32>() + 14.0 * (widths.len() - 1) as f32;
    let mut x = rect.left();
    widths
        .iter()
        .map(|w| {
            let w = if *w == 0.0 { (rect.width() - fixed).max(40.0) } else { *w };
            let r = Rect::from_min_size(pos2(x, rect.top()), vec2(w, rect.height()));
            x += w + 14.0;
            r
        })
        .collect()
}

impl App {
    pub(super) fn other_page(&mut self, ui: &mut Ui) {
        if self.pages.query_page != Some(self.page) {
            self.pages.query.clear();
            self.pages.query_page = Some(self.page);
        }
        match self.page {
            Page::Cooling => {}
            Page::Sensors => self.sensors(ui),
            Page::Energy => self.scroll(ui, Self::energy),
            Page::Processes => self.processes(ui),
            Page::Startup => self.startup(ui),
            Page::Services => self.services(ui),
            Page::Programs => self.programs(ui),
            Page::Disks => self.scroll(ui, Self::disks),
            Page::Network => self.scroll(ui, Self::network),
            Page::Windows => self.scroll(ui, Self::windows),
            Page::Rules => self.scroll(ui, Self::rules),
            Page::Settings => self.scroll(ui, Self::settings),
        }
    }

    fn scroll(&mut self, ui: &mut Ui, f: fn(&mut Self, &mut Ui)) {
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.set_max_width(820.0);
            f(self, ui);
            ui.add_space(30.0);
        });
    }

    // ---- Датчики

    fn sensors(&mut self, ui: &mut Ui) {
        heading(ui, "Датчики");
        let l = &self.live;
        let i = &l.info;
        let mut about = format!("{}, ядер: {}, потоков: {}", if i.cpu.is_empty() { "Процессор" } else { &i.cpu }, i.cores, i.threads);
        if let Some(g) = l.frame.sensors.iter().find(|s| s.hw_type.starts_with("Gpu")) {
            about += &format!("\n{}", g.hw);
        }
        about += &format!("\n{} памяти\n{}\nРаботает {}", bytes(l.mem.1), i.os, duration(l.uptime));
        let logging = l.logging;
        ui.horizontal(|ui| {
            ui.vertical(|ui| {
                ui.set_width(ui.available_width() - 330.0);
                ui.label(&about);
            });
            ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
                if ui.button("Скопировать").on_hover_text("Характеристики ПК в буфер обмена").clicked() {
                    ui.ctx().copy_text(about.clone());
                    self.say("Характеристики скопированы", false);
                }
                if ui.button(if logging { "Остановить запись" } else { "Записывать в CSV" }).clicked() {
                    self.engine.send(Cmd::Log(!logging));
                    let dir = Config::dir().join("logs").display().to_string();
                    self.say(if logging { format!("Запись сохранена в {dir}") } else { "Пишу температуры и обороты раз в секунду".into() }, false);
                }
            });
        });
        let p = pal(ui);
        ui.add_space(6.0);

        // Каждый поток отдельным столбиком.
        let l = &self.live;
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 84.0), Sense::hover());
        let bars = Rect::from_min_max(rect.min + vec2(0.0, 24.0), rect.max);
        cell(ui, Rect::from_min_size(rect.min, vec2(rect.width(), 20.0)),
            format!("Процессор {:.0}%, до {:.1} ГГц", l.inputs.cpu_load, l.mhz as f32 / 1000.0).replace('.', ","), bold(16.0), p.ink, Align::Min);
        cell(ui, Rect::from_min_size(rect.min, vec2(rect.width(), 20.0)),
            format!("Память {} из {}", bytes(l.mem.0), bytes(l.mem.1)), bold(16.0), p.ink, Align::Max);
        let n = l.cores.len().max(1) as f32;
        let w = (bars.width() / n).min(56.0);
        for (i, v) in l.cores.iter().enumerate() {
            let x = bars.left() + w * i as f32;
            let r = Rect::from_min_max(pos2(x, bars.top()), pos2(x + (w - 3.0).max(1.0), bars.bottom()));
            ui.painter().rect_filled(r, 2.0, p.line.gamma_multiply(0.5));
            ui.painter().rect_filled(Rect::from_min_max(pos2(r.left(), r.bottom() - r.height() * (v / 100.0).clamp(0.02, 1.0)), r.max), 2.0, p.ink);
        }
        ui.add_space(6.0);
        search(ui, &mut self.pages.query, "Найти датчик");
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            let mut hw = "";
            for s in &self.live.frame.sensors {
                if !matches(&self.pages.query, &[&s.name, &s.hw]) {
                    continue;
                }
                if s.hw != hw {
                    hw = &s.hw;
                    section(ui, hw);
                    ui.add_space(4.0);
                }
                let v = s.value.unwrap_or(0.0);
                let (unit, kind) = match s.kind.as_str() {
                    "Temperature" => (format!("{v:.0}°"), "температура"),
                    "Load" => (format!("{v:.0}%"), "загрузка"),
                    "Fan" => (format!("{v:.0} об/мин"), "обороты"),
                    "Clock" => (format!("{v:.0} МГц"), "частота"),
                    "Power" => (format!("{v:.1} Вт"), "мощность"),
                    "Voltage" => (format!("{v:.3} В"), "напряжение"),
                    k => (format!("{v:.1}"), k),
                };
                let (r, _) = row(ui, 28.0);
                let c = cols(r, &[260.0, 120.0, 0.0, 110.0]);
                cell(ui, c[0], &s.name, text(16.0), p.ink, Align::Min);
                cell(ui, c[1], kind, text(15.0), p.muted, Align::Min);
                let k = match s.kind.as_str() {
                    "Temperature" => Some((v / 100.0, p.heat(v))),
                    "Load" => Some((v / 100.0, p.ink)),
                    _ => None,
                };
                if let Some((k, color)) = k {
                    meter(ui, Rect::from_center_size(c[2].center(), vec2(c[2].width(), 5.0)), k, color);
                }
                cell(ui, c[3], unit.replace('.', ","), bold(16.0), p.ink, Align::Max);
            }
            if self.live.frame.sensors.is_empty() {
                hint(ui, "Датчики ещё не ответили.");
            }
        });
    }

    // ---- Процессы

    fn processes(&mut self, ui: &mut Ui) {
        heading(ui, "Процессы");
        ui.horizontal(|ui| {
            search(ui, &mut self.pages.query, "Найти процесс");
            segmented(ui, "sort", &mut self.pages.sort,
                &[(Sort::Cpu, "Процессор"), (Sort::Mem, "Память"), (Sort::Disk, "Диск"), (Sort::Name, "Имя")], 15.0);
        });
        let mut list: Vec<Proc> = self.live.procs.iter().filter(|p| matches(&self.pages.query, &[&p.name, &p.pid.to_string()])).cloned().collect();
        let name = |a: &Proc, b: &Proc| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then(a.pid.cmp(&b.pid));
        match self.pages.sort {
            Sort::Cpu => list.sort_by(|a, b| b.cpu.total_cmp(&a.cpu).then_with(|| name(a, b))),
            Sort::Mem => list.sort_by(|a, b| b.mem.cmp(&a.mem).then_with(|| name(a, b))),
            Sort::Disk => list.sort_by(|a, b| b.disk.cmp(&a.disk).then_with(|| name(a, b))),
            Sort::Name => list.sort_by(name),
        }
        if self.live.procs.is_empty() {
            hint(ui, "Собираю список…");
            return;
        }
        let p = pal(ui);
        let w = [0.0, 80.0, 90.0, 100.0, 90.0, 210.0];
        let (head, _) = ui.allocate_exact_size(vec2(ui.available_width(), 22.0), Sense::hover());
        let c = cols(head.shrink2(vec2(8.0, 0.0)), &w);
        for (i, s) in ["Имя", "PID", "Процессор", "Память", "Диск"].iter().enumerate() {
            cell(ui, c[i], *s, text(14.0), p.muted, if i == 0 { Align::Min } else { Align::Max });
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut kill = None;
        let mut prio = None;
        ScrollArea::vertical().auto_shrink(false).show_rows(ui, 34.0, list.len(), |ui, range| {
            for pr in &list[range] {
                let (r, _) = row(ui, 34.0);
                let c = cols(r, &w);
                cell(ui, c[0], &pr.name, text(16.0), p.ink, Align::Min);
                cell(ui, c[1], pr.pid.to_string(), text(15.0), p.muted, Align::Max);
                let hot = if pr.cpu > 15.0 { p.hot } else { p.ink };
                cell(ui, c[2], format!("{:.1}%", pr.cpu).replace('.', ","), bold(15.0), hot, Align::Max);
                cell(ui, c[3], bytes(pr.mem), text(15.0), p.ink, Align::Max);
                cell(ui, c[4], if pr.disk < 1000 { String::new() } else { format!("{}/с", bytes(pr.disk)) }, text(15.0), p.ink, Align::Max);
                if !sys::process_is_vital(&pr.name) && ui.rect_contains_pointer(r) {
                    tail(ui, r, 214.0, ("proc", pr.pid), |ui| {
                        if ui.button("Завершить").clicked() {
                            kill = Some(pr.clone());
                        }
                        ui.menu_button("Приоритет", |ui| {
                            for (v, s) in [(Priority::High, "Высокий"), (Priority::Normal, "Обычный"), (Priority::Low, "Низкий")] {
                                if ui.button(s).clicked() {
                                    prio = Some((pr.clone(), v, s));
                                    ui.close();
                                }
                            }
                        });
                    });
                }
            }
        });
        if let Some(pr) = kill {
            self.ask(format!("Завершить {}?", pr.name), "Несохранённое в этой программе пропадёт.", "Завершить", move |app, _| {
                app.engine.send(Cmd::Kill { pid: pr.pid, started: pr.started });
            });
        }
        if let Some((pr, v, s)) = prio {
            let r = sys::set_priority(pr.pid, v);
            self.result(r, &format!("{}: приоритет «{}» до перезапуска программы", pr.name, s.to_lowercase()));
        }
    }

    // ---- Автозапуск

    fn startup(&mut self, ui: &mut Ui) {
        heading(ui, "Автозапуск");
        hint(ui, "Что стартует вместе с Windows. Выключенное не удаляется, его можно вернуть в любой момент.");
        load(&mut self.pages.startup, ui.ctx(), sys::startup);
        let Some(list) = &self.pages.startup.value else { return };
        let p = pal(ui);
        let mut flip = None;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, s) in list.iter().enumerate() {
                let (r, _) = row(ui, 50.0);
                let c = cols(r, &[0.0, 150.0, 44.0]);
                two_lines(ui, c[0], s.name.trim_end_matches(".lnk"), &s.command, if s.enabled { p.ink } else { p.muted });
                cell(ui, c[1], if s.all_users { "для всех" } else { "только для вас" }, text(15.0), p.muted, Align::Max);
                tail(ui, r, 44.0, ("startup", i), |ui| {
                    let mut on = s.enabled;
                    if toggle(ui, &mut on, &s.name).changed() {
                        flip = Some((s.clone(), on));
                    }
                });
            }
            if list.is_empty() {
                hint(ui, "Ничего лишнего: в автозапуске пусто.");
            }
        });
        if let Some((s, on)) = flip {
            let msg = if on { format!("{} будет стартовать с Windows", s.name) } else { format!("{} больше не стартует с Windows", s.name) };
            self.act(ui.ctx(), msg, move || sys::set_startup(&s, on));
        }
    }

    // ---- Службы

    fn services(&mut self, ui: &mut Ui) {
        heading(ui, "Службы");
        hint(ui, "Фоновые части программ и Windows. Если не уверены в службе, поставьте «Вручную»: она включится, когда понадобится.");
        load(&mut self.pages.services, ui.ctx(), sys::services);
        ui.horizontal(|ui| {
            search(ui, &mut self.pages.query, "Найти службу");
            toggle(ui, &mut self.pages.ms_services, "Показывать службы Windows");
            ui.label("Показывать службы Windows");
        });
        let list: Vec<Service> = match &self.pages.services.value {
            None => return drop(hint(ui, "Читаю список…")),
            Some(Err(e)) => return drop(hint(ui, format!("Список не открылся: {e}"))),
            Some(Ok(l)) => l
                .iter()
                .filter(|s| (self.pages.ms_services || !s.microsoft) && matches(&self.pages.query, &[&s.title, &s.name]))
                .cloned()
                .collect(),
        };
        let p = pal(ui);
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut todo: Option<(Service, Option<Start>)> = None;
        ScrollArea::vertical().auto_shrink(false).show_rows(ui, 48.0, list.len(), |ui, range| {
            for s in &list[range] {
                let (r, _) = row(ui, 48.0);
                let c = cols(r, &[0.0, 90.0, 290.0]);
                two_lines(ui, c[0], &s.title, &s.name, p.ink);
                cell(ui, c[1], if s.running { "работает" } else { "стоит" }, text(15.0), if s.running { p.ink } else { p.muted }, Align::Min);
                if sys::service_is_vital(&s.name) {
                    cell(ui, c[2], "нужна самой Windows", text(15.0), p.muted, Align::Max);
                    continue;
                }
                tail(ui, r, 290.0, ("svc", &s.name), |ui| {
                    let can = s.running || s.start != Start::Disabled;
                    if ui.add_enabled(can, Button::new(if s.running { "Остановить" } else { "Запустить" }).min_size(vec2(106.0, 0.0))).clicked() {
                        todo = Some((s.clone(), None));
                    }
                    let mut st = s.start;
                    ComboBox::from_id_salt("start").width(140.0).selected_text(st.name()).show_ui(ui, |ui| {
                        for v in [Start::Auto, Start::Manual, Start::Disabled] {
                            ui.selectable_value(&mut st, v, v.name());
                        }
                    });
                    if st != s.start {
                        todo = Some((s.clone(), Some(st)));
                    }
                });
            }
        });
        match todo {
            Some((s, None)) => {
                let msg = format!("{}: {}", s.title, if s.running { "остановлена" } else { "запущена" });
                self.act(ui.ctx(), msg, move || sys::run_service(&s.name, !s.running));
            }
            Some((s, Some(Start::Disabled))) if s.microsoft => {
                self.ask(format!("Отключить «{}»?", s.title), "Это служба Windows. Без неё может перестать работать то, что от неё зависит. Вернуть можно здесь же.", "Отключить",
                    move |app, ctx| app.act(ctx, "Служба отключена", move || sys::set_service_start(&s.name, Start::Disabled)));
            }
            Some((s, Some(st))) => {
                self.act(ui.ctx(), format!("{}: {}", s.title, st.name().to_lowercase()), move || sys::set_service_start(&s.name, st));
            }
            None => {}
        }
    }

    // ---- Программы

    fn programs(&mut self, ui: &mut Ui) {
        heading(ui, "Программы");
        load(&mut self.pages.programs, ui.ctx(), sys::programs);
        ui.horizontal(|ui| {
            search(ui, &mut self.pages.query, "Найти программу");
            segmented(ui, "psort", &mut self.pages.by_size, &[(false, "По имени"), (true, "По размеру")], 15.0);
            if ui.button("Обновить список").clicked() {
                self.pages.programs = Job::default();
            }
        });
        let Some(all) = &self.pages.programs.value else { return };
        let mut list: Vec<&Program> = all.iter().filter(|p| matches(&self.pages.query, &[&p.name, &p.publisher])).collect();
        if self.pages.by_size {
            list.sort_by_key(|p| std::cmp::Reverse(p.bytes));
        }
        let p = pal(ui);
        ui.spacing_mut().item_spacing.y = 0.0;
        let mut del = None;
        ScrollArea::vertical().auto_shrink(false).show_rows(ui, 48.0, list.len(), |ui, range| {
            for (i, pr) in range.clone().zip(&list[range]) {
                let (r, _) = row(ui, 48.0);
                let c = cols(r, &[0.0, 150.0, 90.0, 100.0]);
                two_lines(ui, c[0], &pr.name, &pr.publisher, p.ink);
                cell(ui, c[1], &pr.version, text(15.0), p.muted, Align::Max);
                cell(ui, c[2], if pr.bytes > 0 { bytes(pr.bytes) } else { String::new() }, text(15.0), p.ink, Align::Max);
                tail(ui, r, 100.0, ("prog", i), |ui| {
                    if ui.button("Удалить").clicked() {
                        del = Some((*pr).clone());
                    }
                });
            }
        });
        if let Some(pr) = del {
            self.ask(format!("Удалить {}?", pr.name), "Откроется её собственный установщик и проведёт дальше.", "Удалить", move |app, _| {
                let r = sys::uninstall(&pr);
                app.result(r, "Установщик запущен. Потом обновите список.");
            });
        }
    }

    // ---- Диски

    fn disks(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        heading(ui, "Диски");
        let mut go = None;
        for v in &self.live.volumes {
            let used = 1.0 - v.free as f32 / v.total as f32;
            let (r, _) = row(ui, 44.0);
            let c = cols(r, &[170.0, 0.0, 210.0, 110.0]);
            cell(ui, c[0], if v.name.is_empty() { v.mount.clone() } else { format!("{} {}", v.mount, v.name) }, bold(17.0), p.ink, Align::Min);
            meter(ui, Rect::from_center_size(c[1].center(), vec2(c[1].width(), 10.0)), used, if used > 0.9 { p.hot } else { p.ink });
            cell(ui, c[2], format!("свободно {} из {}", bytes(v.free), bytes(v.total)), text(15.0), p.muted, Align::Max);
            tail(ui, r, 110.0, ("vol", &v.mount), |ui| {
                if ui.button("Что занято").clicked() {
                    go = Some(PathBuf::from(&v.mount));
                }
            });
        }

        section(ui, "Очистка");
        let cats = clean::categories();
        load(&mut self.pages.sizes, ui.ctx(), || {
            let mut v: Vec<u64> = clean::categories().iter().map(|c| clean::measure(&c.dirs, c.min_age)).collect();
            v.push(sys::recycle_bin_bytes());
            v
        });
        if self.pages.marked.len() != cats.len() + 1 {
            self.pages.marked = cats.iter().map(|c| c.safe).chain([false]).collect();
        }
        let sizes = self.pages.sizes.value.clone();
        let names = cats.iter().map(|c| (c.name, c.hint)).chain([("Корзина", "Удалённые файлы исчезнут насовсем")]);
        let mut total = 0;
        for (i, (name, about)) in names.enumerate() {
            let size = sizes.as_ref().map(|s| s[i]);
            if self.pages.marked[i] {
                total += size.unwrap_or(0);
            }
            setting(ui, name, about, |ui| {
                toggle(ui, &mut self.pages.marked[i], name);
                ui.add_space(8.0);
                ui.label(RichText::new(size.map_or("считаю…".into(), bytes)).font(bold(16.0)));
            });
        }
        ui.add_space(4.0);
        let label = if self.act.busy() { "Очищаю…".into() } else { format!("Очистить {}", bytes(total)) };
        if ui.add_enabled_ui(total > 0 && !self.act.busy(), |ui| primary(ui, &label)).inner.clicked() {
            let marked = self.pages.marked.clone();
            let bin = *marked.last().unwrap();
            let run = move |app: &mut App, ctx: &Context| {
                if app.demo {
                    return app.say("В демо-режиме ничего не удаляется", false);
                }
                if app.act.busy() {
                    return;
                }
                app.act.start(ctx, move || {
                    let mut freed = 0;
                    for (c, _) in clean::categories().iter().zip(&marked).filter(|(_, m)| **m) {
                        freed += clean::clean(&c.dirs, c.min_age);
                    }
                    if bin {
                        let b = sys::recycle_bin_bytes();
                        sys::empty_recycle_bin()?;
                        freed += b;
                    }
                    Ok(format!("Освобождено {}. Занятые файлы пропущены.", bytes(freed)))
                });
            };
            if bin {
                self.ask("Очистить вместе с корзиной?", "Файлы из корзины уже не вернуть.", "Очистить", run);
            } else {
                run(self, ui.ctx());
            }
        }

        section(ui, "Что занимает место");
        if let Some(d) = self.pages.dir.clone() {
            ui.horizontal(|ui| {
                if let Some(up) = d.parent()
                    && ui.button("Назад").clicked()
                {
                    go = Some(up.to_path_buf());
                }
                ui.label(RichText::new(d.display().to_string()).font(bold(16.0)));
                if ui.button("Открыть в Проводнике").clicked() {
                    sys::open(&d.display().to_string());
                }
            });
            self.pages.entries.poll();
            if self.pages.entries.busy() {
                hint(ui, "Считаю размеры. Большой диск займёт пару минут.");
            } else if let Some(list) = &self.pages.entries.value {
                let max = list.first().map_or(1, |e| e.bytes.max(1));
                for e in list.iter().take(40) {
                    let (r, _) = row(ui, 32.0);
                    let c = cols(r, &[300.0, 0.0, 90.0]);
                    cell(ui, c[0], &e.name, if e.dir { bold(16.0) } else { text(16.0) }, p.ink, Align::Min);
                    meter(ui, Rect::from_center_size(c[1].center(), vec2(c[1].width(), 6.0)), e.bytes as f32 / max as f32, p.ink);
                    cell(ui, c[2], bytes(e.bytes), text(15.0), p.ink, Align::Max);
                    if e.dir && ui.interact(r, ui.scope_id().with(&e.path), Sense::click()).on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        go = Some(e.path.clone());
                    }
                }
                if list.is_empty() {
                    hint(ui, "Здесь пусто или Windows не пускает внутрь.");
                }
            }
        } else {
            hint(ui, "Нажмите «Что занято» у диска выше.");
        }
        if let Some(d) = go {
            self.pages.scan_stop.store(true, Relaxed);
            self.pages.scan_stop = Arc::default();
            let (dir, stop) = (d.clone(), self.pages.scan_stop.clone());
            self.pages.dir = Some(d);
            self.pages.entries.value = None;
            self.pages.entries.start(ui.ctx(), move || clean::children(&dir, stop));
        }
    }

    // ---- Сеть

    fn network(&mut self, ui: &mut Ui) {
        let p = pal(ui);
        heading(ui, "Сеть");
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
        section(ui, "Соединение");
        self.pages.ping.poll();
        let note = match &self.pages.ping.value {
            None => "Время ответа сервера 1.1.1.1".to_string(),
            Some(None) => "Сервер не ответил: интернета нет или соединение закрыто файрволом".into(),
            Some(Some(ms)) => format!("Ответ за {ms} мс"),
        };
        setting(ui, "Задержка", &note, |ui| {
            if ui.add_enabled(!self.pages.ping.busy(), Button::new("Измерить")).clicked() {
                self.pages.ping.start(ui.ctx(), || {
                    (0..4).filter_map(|_| sys::ping("1.1.1.1:443")).min()
                });
            }
        });
        setting(ui, "Кэш DNS", "Сбросьте, если сайт переехал или не открывается", |ui| {
            if ui.button("Сбросить").clicked() {
                self.act(ui.ctx(), "Кэш DNS сброшен", sys::flush_dns);
            }
        });
        section(ui, "DNS-сервер");
        hint(ui, "Применится ко всем подключённым сетевым картам. «От провайдера» возвращает как было до ручных настроек.");
        ui.horizontal_wrapped(|ui| {
            for d in Dns::ALL {
                if ui.button(d.name()).on_hover_text(if d == Dns::Auto { "Адрес выдаёт роутер" } else { d.servers() }.replace(',', ", ")).clicked() {
                    self.act(ui.ctx(), format!("DNS: {}", d.name()), move || sys::set_dns(d));
                }
            }
        });
    }

    // ---- Windows

    fn windows(&mut self, ui: &mut Ui) {
        heading(ui, "Windows");
        section(ui, "Питание");
        let plans = self.pages.plans(ui.ctx());
        setting(ui, "План питания", "", |ui| {
            let mut cur = plans.iter().find(|p| p.active).map(|p| p.guid.clone()).unwrap_or_default();
            let was = cur.clone();
            let name = plans.iter().find(|p| p.active).map_or("Не определён", |p| &p.name);
            ComboBox::from_id_salt("plan-now").width(240.0).selected_text(name).show_ui(ui, |ui| {
                for p in &plans {
                    ui.selectable_value(&mut cur, p.guid.clone(), &p.name);
                }
            });
            if cur != was {
                self.act(ui.ctx(), "План питания включён", move || sys::set_plan(&cur));
            }
        });
        load(&mut self.pages.rates, ui.ctx(), sys::refresh_rates);
        if let Some((now, all)) = self.pages.rates.value.clone()
            && all.len() > 1
        {
            setting(ui, "Частота экрана", "Главный монитор, при текущем разрешении", |ui| {
                let mut hz = now;
                ComboBox::from_id_salt("hz").width(240.0).selected_text(format!("{now} Гц")).show_ui(ui, |ui| {
                    for h in &all {
                        ui.selectable_value(&mut hz, *h, format!("{h} Гц"));
                    }
                });
                if hz != now {
                    self.act(ui.ctx(), format!("Экран работает на {hz} Гц"), move || sys::set_refresh_rate(hz));
                }
            });
        }
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            segmented(ui, "delay", &mut self.pages.delay, &[(0, "Сейчас"), (30, "Через 30 мин"), (60, "Через час"), (120, "Через 2 часа")], 15.0);
        });
        ui.horizontal_wrapped(|ui| {
            let d = self.pages.delay;
            for (a, s, done) in [(PowerAction::Shutdown, "Выключить", "ПК выключится"), (PowerAction::Restart, "Перезагрузить", "ПК перезагрузится")] {
                if ui.button(s).clicked() {
                    if d == 0 {
                        self.ask(format!("{s} компьютер?"), "Сохраните открытые файлы.", s, move |app, ctx| app.act(ctx, done, move || sys::power(a, 5)));
                    } else {
                        self.act(ui.ctx(), format!("{done} через {d} мин"), move || sys::power(a, d * 60));
                    }
                }
            }
            if d == 0 {
                for (a, s) in [(PowerAction::Sleep, "Сон"), (PowerAction::Lock, "Заблокировать")] {
                    if ui.button(s).clicked() {
                        let r = sys::power(a, 0);
                        self.result(r, s);
                    }
                }
            } else if ui.button("Отменить таймер").clicked() {
                self.act(ui.ctx(), "Таймер отменён", sys::cancel_power);
            }
        });

        load(&mut self.pages.tweaks, ui.ctx(), || (0..TWEAKS.len()).map(sys::tweak_state).collect());
        let Some(state) = self.pages.tweaks.value.clone() else { return };
        let mut group = "";
        for (i, t) in TWEAKS.iter().enumerate() {
            if t.group != group {
                group = t.group;
                section(ui, group);
            }
            setting(ui, t.name, t.hint, |ui| {
                let mut on = state[i];
                if toggle(ui, &mut on, t.name).changed() {
                    self.act(ui.ctx(), format!("{}: {}", t.name, if on { "включено" } else { "выключено" }), move || sys::set_tweak(i, on));
                }
            });
        }
    }

    // ---- Правила

    fn rules(&mut self, ui: &mut Ui) {
        heading(ui, "Правила");
        hint(ui, "Пресеты переключаются сами. Запущенная программа важнее ночного времени, ночное время важнее ручного выбора.");
        let names: Vec<(String, String)> = self.cfg.presets.iter().map(|p| (p.id.clone(), p.name.clone())).collect();
        let combo = |ui: &mut Ui, salt: &str, v: &mut String| {
            let cur = names.iter().find(|n| n.0 == *v).map_or("Выберите", |n| &n.1);
            ComboBox::from_id_salt(salt).width(150.0).selected_text(cur).show_ui(ui, |ui| {
                for (id, n) in &names {
                    ui.selectable_value(v, id.clone(), n);
                }
            });
        };
        section(ui, "Пока запущена программа");
        let mut del = None;
        for (i, r) in self.cfg.app_rules.iter_mut().enumerate() {
            setting(ui, &r.exe, "", |ui| {
                if ui.button("Убрать").clicked() {
                    del = Some(i);
                }
                combo(ui, &format!("rule{i}"), &mut r.preset);
            });
        }
        if let Some(i) = del {
            self.cfg.app_rules.remove(i);
        }
        ui.horizontal(|ui| {
            let r = ui.add(TextEdit::singleline(&mut self.pages.new_rule).hint_text("cs2.exe").desired_width(220.0).margin(Margin::symmetric(10, 7)));
            let enter = r.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let mut add = ui.button("Добавить").clicked() || enter;
            ui.menu_button("Выбрать из запущенных", |ui| {
                let mut v: Vec<&str> = self.live.procs.iter().map(|p| p.name.as_str()).filter(|n| !sys::process_is_vital(n)).collect();
                v.sort_by_key(|s| s.to_lowercase());
                v.dedup();
                ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
                    for n in v {
                        if ui.button(n).clicked() {
                            self.pages.new_rule = n.to_string();
                            add = true;
                            ui.close();
                        }
                    }
                });
            });
            let exe = self.pages.new_rule.trim().to_string();
            if add && !exe.is_empty() {
                if self.cfg.app_rules.iter().any(|r| r.exe.eq_ignore_ascii_case(&exe)) {
                    self.say(format!("Для {exe} правило уже есть"), true);
                } else {
                    self.cfg.app_rules.push(AppRule { exe, preset: "game".into() });
                    self.pages.new_rule.clear();
                }
            }
        });
        section(ui, "Ночью");
        let n = &mut self.cfg.night;
        setting(ui, "Включать пресет по часам", "", |ui| {
            toggle(ui, &mut n.on, "Включать пресет по часам");
        });
        if n.on {
            ui.horizontal(|ui| {
                for (s, v) in [("С", &mut n.from), ("до", &mut n.to)] {
                    ui.label(s);
                    ComboBox::from_id_salt(s).width(80.0).selected_text(format!("{:02}:{:02}", *v / 60, *v % 60)).show_ui(ui, |ui| {
                        for m in (0..1440u16).step_by(30) {
                            ui.selectable_value(v, m, format!("{:02}:{:02}", m / 60, m % 60));
                        }
                    });
                }
                combo(ui, "night", &mut n.preset);
            });
        }
    }

    // ---- Настройки

    fn settings(&mut self, ui: &mut Ui) {
        heading(ui, "Настройки");
        setting(ui, "Тема", "", |ui| {
            segmented(ui, "theme", &mut self.cfg.theme, &[(Theme::System, "Как в Windows"), (Theme::Light, "Светлая"), (Theme::Dark, "Тёмная")], 15.0);
        });
        load(&mut self.pages.autostart, ui.ctx(), sys::autostart);
        setting(ui, "Запускать вместе с Windows", "Сразу в трей и без вопроса о правах. Без этого после перезагрузки вентиляторами снова управляет BIOS", |ui| {
            if let Some(mut on) = self.pages.autostart.value
                && toggle(ui, &mut on, "Запускать вместе с Windows").changed()
            {
                self.act(ui.ctx(), if on { "Автозапуск включён" } else { "Автозапуск выключен" }, move || sys::set_autostart(on));
            }
        });
        setting(ui, "Крестик прячет в трей", "Если выключить, крестик закроет программу и вернёт вентиляторы BIOS", |ui| {
            toggle(ui, &mut self.cfg.close_to_tray, "Крестик прячет в трей");
        });
        setting(ui, "Движение на схеме", "Крутящиеся вентиляторы и воздух. Выключите, чтобы программа совсем не тратила ресурсы", |ui| {
            toggle(ui, &mut self.cfg.animate, "Движение на схеме");
        });
        let auto = Limits::for_cpu(&self.live.info.cpu);
        setting(ui, "Пределы температуры выбрать самому", &format!("Сейчас по модели процессора: полный ход с {:.0}°, для видеокарты с {:.0}°.", auto.cpu, auto.gpu), |ui| {
            let mut on = self.cfg.limits.is_some();
            if toggle(ui, &mut on, "Пределы температуры выбрать самому").changed() {
                self.cfg.limits = on.then_some(auto);
            }
        });
        if let Some(l) = &mut self.cfg.limits {
            ui.allocate_ui(vec2(420.0, 100.0), |ui| {
                slide(ui, "Процессор: полный ход с", &mut l.cpu, 70.0..=100.0, "°");
                slide(ui, "Видеокарта: полный ход с", &mut l.gpu, 70.0..=95.0, "°");
            });
        }
        section(ui, "Если что-то не так");
        setting(ui, "Датчики", "Заново найти вентиляторы и датчики", |ui| {
            if ui.button("Найти заново").clicked() {
                self.engine.send(Cmd::RestartSensors);
                self.say("Ищу датчики заново", false);
            }
        });
        setting(ui, "Файлы программы", &Config::dir().display().to_string(), |ui| {
            if ui.button("Открыть папку").clicked() {
                sys::open(&Config::dir().display().to_string());
            }
        });
        ui.add_space(10.0);
        hint(ui, format!("Тяга {}. Датчики: LibreHardwareMonitor (MPL-2.0), драйвер: PawnIO.", env!("CARGO_PKG_VERSION")));
    }
}
