//! Осмотр: что в ПК работает не в полную силу или ломается, и что с этим делать.
use super::pages::load;
use super::*;
use crate::sys::checkup::{Act, Around, Level, examine};

impl App {
    pub(super) fn checkup(&mut self, ui: &mut Ui) {
        load(&mut self.pages.facts, ui.ctx(), sys::checkup);
        load(&mut self.pages.rates, ui.ctx(), sys::refresh_rates);
        let busy = self.pages.facts.busy();
        ui.horizontal(|ui| {
            heading(ui, "Осмотр");
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if ui.add_enabled(!busy, Button::new("Осмотреть снова")).clicked() {
                    self.pages.facts.refresh();
                    self.pages.rates.refresh();
                }
            });
        });
        let facts = match &self.pages.facts.value {
            Some(Ok(f)) => f,
            Some(Err(e)) => {
                hint(ui, e.as_str());
                return;
            }
            None => {
                hint(ui, "Спрашиваю Windows про память, накопители, драйверы и сбои. Это до полминуты.");
                return;
            }
        };
        let around = Around {
            laptop: self.live.frame.laptop.is_some(),
            hz: self.pages.rates.value.clone(),
            volumes: self.live.volumes.iter().map(|v| (v.mount.trim_end_matches('\\'), v.free, v.total)).collect(),
        };
        let list = examine(facts, &around);
        let bad = list.iter().filter(|f| f.level != Level::Fine).count();
        hint(ui, if busy { "Осматриваю…" } else if bad == 0 { "Всё в порядке, делать ничего не нужно." } else { "«Тяга» сама ничего не меняет. Начните с верхнего." });
        let mut act = None;
        for (level, title) in [(Level::Bad, "Стоит исправить"), (Level::Better, "Можно лучше"), (Level::Fine, "В порядке")] {
            let mut part = list.iter().filter(|f| f.level == level).peekable();
            if part.peek().is_none() {
                continue;
            }
            section(ui, title);
            for f in part {
                if level == Level::Fine {
                    let p = pal(ui);
                    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::hover());
                    let half = r.left() + r.width() * 0.42;
                    cell(ui, r.with_max_x(half - 10.0), f.title.as_str(), text(16.0), p.ink, Align::Min);
                    cell(ui, r.with_min_x(half), f.text.as_str(), text(16.0), p.muted, Align::Min);
                    continue;
                }
                setting(ui, &f.title, &f.text, |ui| {
                    let name = match &f.act {
                        Some(Act::Rate(_, hz)) => format!("Включить {hz} Гц"),
                        Some(Act::Disks) => "Освободить место".into(),
                        Some(Act::Open(name, _)) => name.to_string(),
                        None => return,
                    };
                    if ui.button(name).clicked() {
                        act = f.act.clone();
                    }
                });
            }
        }
        match act {
            Some(Act::Rate(was, hz)) => self.try_rate(ui.ctx(), was, hz),
            Some(Act::Disks) => self.page = Page::Disks,
            Some(Act::Open(_, what)) => sys::tool(what),
            None => {}
        }
        self.rate_question(ui.ctx());
    }
}
