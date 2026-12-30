//! Палитра станочной эмали: серо-зелёный корпус, чернильные линии, один сигнальный жёлтый.
use crate::config::Theme;
use eframe::egui::*;
use std::sync::Arc;

#[derive(Clone, Copy)]
pub struct Pal {
    pub bg: Color32,
    pub panel: Color32,
    pub raised: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub line: Color32,
    pub signal: Color32,
    pub on_signal: Color32,
    pub cold: Color32,
    pub warm: Color32,
    pub hot: Color32,
}

const fn c(r: u8, g: u8, b: u8) -> Color32 {
    Color32::from_rgb(r, g, b)
}

const LIGHT: Pal = Pal {
    bg: c(0xBC, 0xC8, 0xBF),
    panel: c(0xD6, 0xDE, 0xD6),
    raised: c(0xE8, 0xED, 0xE6),
    ink: c(0x17, 0x24, 0x20),
    muted: c(0x43, 0x53, 0x4C),
    line: c(0xA6, 0xB5, 0xAB),
    signal: c(0xF6, 0xC4, 0x1C),
    on_signal: c(0x1B, 0x1A, 0x0C),
    cold: c(0x10, 0x64, 0x90),
    warm: c(0x8A, 0x52, 0x00),
    hot: c(0xAE, 0x2E, 0x1D),
};
const DARK: Pal = Pal {
    bg: c(0x1D, 0x2B, 0x29),
    panel: c(0x27, 0x38, 0x35),
    raised: c(0x31, 0x45, 0x41),
    ink: c(0xE6, 0xEE, 0xE6),
    muted: c(0x9F, 0xB3, 0xA9),
    line: c(0x47, 0x5E, 0x58),
    signal: c(0xF6, 0xC4, 0x1C),
    on_signal: c(0x1B, 0x1A, 0x0C),
    cold: c(0x3F, 0xA3, 0xC6),
    warm: c(0xF0, 0xA8, 0x4A),
    hot: c(0xF2, 0x94, 0x80),
};

// Камера корпуса тёмная в обеих темах: на ней видно, как воздух греется.
pub const CHAMBER: Color32 = c(0x15, 0x22, 0x20);
pub const BOARD: Color32 = c(0x1D, 0x2D, 0x2A);
pub const PART: Color32 = c(0x2A, 0x3D, 0x39);
pub const FAN_FRAME: Color32 = c(0x33, 0x49, 0x44);
pub const EDGE: Color32 = c(0x4A, 0x64, 0x5D);
/// Колодец вентилятора, алюминиевые рёбра и медные трубки.
pub const WELL: Color32 = c(0x17, 0x25, 0x23);
pub const FIN: Color32 = c(0x9C, 0xAE, 0xA5);
pub const COPPER: Color32 = c(0xC4, 0x86, 0x5A);
pub const BLADE: Color32 = c(0xC4, 0xD3, 0xC9);
pub const CHAMBER_INK: Color32 = c(0xE9, 0xF1, 0xE9);
pub const CHAMBER_MUTED: Color32 = c(0x9D, 0xB3, 0xA8);
pub const AIR_COLD: Color32 = c(0x5C, 0xC3, 0xEE);
pub const AIR_WARM: Color32 = c(0xF7, 0xB5, 0x4A);
pub const AIR_HOT: Color32 = c(0xFF, 0x65, 0x45);

pub fn pal(ui: &Ui) -> Pal {
    if ui.visuals().dark_mode { DARK } else { LIGHT }
}

impl Pal {
    /// Цвет температуры: до 45 холодно, около 70 тепло, к 90 горячо.
    pub fn heat(&self, t: f32) -> Color32 {
        if t < 70.0 {
            self.cold.lerp_to_gamma(self.warm, ((t - 45.0) / 25.0).clamp(0.0, 1.0))
        } else {
            self.warm.lerp_to_gamma(self.hot, ((t - 70.0) / 18.0).clamp(0.0, 1.0))
        }
    }
}

pub fn text(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}
pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}
/// Узкие цифры для показаний.
pub fn num(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("num".into()))
}

pub fn install(ctx: &Context) {
    let mut f = FontDefinitions::default();
    let fallback = f.families[&FontFamily::Proportional].clone();
    for (key, family, bytes) in [
        ("sofia", FontFamily::Proportional, &include_bytes!("../../assets/fonts/SofiaSans-Regular.ttf")[..]),
        ("sofia-bold", FontFamily::Name("bold".into()), &include_bytes!("../../assets/fonts/SofiaSans-SemiBold.ttf")[..]),
        ("sofia-num", FontFamily::Name("num".into()), &include_bytes!("../../assets/fonts/SofiaSansXCond-Bold.ttf")[..]),
    ] {
        f.font_data.insert(key.into(), Arc::new(FontData::from_static(bytes)));
        let mut list = vec![key.to_string()];
        list.extend(fallback.clone());
        f.families.insert(family, list);
    }
    ctx.set_fonts(f);

    for (theme, p) in [(eframe::egui::Theme::Light, LIGHT), (eframe::egui::Theme::Dark, DARK)] {
        ctx.style_mut_of(theme, |s| {
            s.text_styles = [
                (TextStyle::Body, text(16.0)),
                (TextStyle::Button, text(16.0)),
                (TextStyle::Small, text(14.0)),
                (TextStyle::Heading, bold(24.0)),
                (TextStyle::Monospace, text(15.0)),
            ]
            .into();
            s.spacing.item_spacing = vec2(8.0, 8.0);
            s.spacing.button_padding = vec2(12.0, 6.0);
            s.spacing.interact_size.y = 32.0;
            s.spacing.combo_height = 320.0;
            s.spacing.scroll = style::ScrollStyle {
                foreground_color: true,
                dormant_background_opacity: 0.0,
                active_background_opacity: 0.0,
                interact_background_opacity: 0.0,
                dormant_handle_opacity: 0.25,
                active_handle_opacity: 0.35,
                interact_handle_opacity: 0.6,
                ..style::ScrollStyle::thin() };
            s.interaction.selectable_labels = false;
            s.interaction.tooltip_delay = 0.35;
            let v = &mut s.visuals;
            v.override_text_color = Some(p.ink);
            v.panel_fill = p.panel;
            v.window_fill = p.raised;
            v.window_stroke = Stroke::new(1.0, p.line);
            v.window_corner_radius = CornerRadius::same(6);
            v.menu_corner_radius = CornerRadius::same(4);
            v.window_shadow = Shadow { offset: [0, 6], blur: 24, spread: 0, color: Color32::from_black_alpha(60) };
            v.popup_shadow = Shadow { offset: [0, 3], blur: 10, spread: 0, color: Color32::from_black_alpha(45) };
            v.extreme_bg_color = if theme == eframe::egui::Theme::Dark { p.bg } else { Color32::from_rgb(0xF6, 0xF8, 0xF4) };
            v.selection.bg_fill = p.signal;
            v.selection.stroke = Stroke::new(1.0, p.on_signal);
            v.hyperlink_color = p.cold;
            let w = &mut v.widgets;
            let edge = |c| Stroke::new(1.0, c);
            w.noninteractive.bg_stroke = edge(p.line);
            for (st, fill, line) in [
                (&mut w.inactive, p.raised, p.line),
                (&mut w.hovered, p.raised.lerp_to_gamma(p.ink, 0.06), p.muted),
                (&mut w.active, p.raised.lerp_to_gamma(p.ink, 0.14), p.ink),
                (&mut w.open, p.raised, p.muted),
            ] {
                st.bg_fill = fill;
                st.weak_bg_fill = fill;
                st.bg_stroke = edge(line);
                st.fg_stroke = Stroke::new(1.5, p.ink);
                st.corner_radius = CornerRadius::same(4);
                st.expansion = 0.0;
            }
        });
    }
}

pub fn apply(ctx: &Context, t: Theme) {
    ctx.set_theme(match t {
        Theme::System => ThemePreference::System,
        Theme::Light => ThemePreference::Light,
        Theme::Dark => ThemePreference::Dark,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Контраст по WCAG.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let lum = |c: Color32| {
            let [r, g, b, _] = Rgba::from(c).to_array();
            0.2126 * r + 0.7152 * g + 0.0722 * b
        };
        let (a, b) = (lum(a), lum(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn text_is_readable_in_both_themes() {
        for p in [LIGHT, DARK] {
            for back in [p.bg, p.panel, p.raised] {
                assert!(contrast(p.ink, back) >= 7.0);
                assert!(contrast(p.muted, back) >= 4.5, "{back:?}");
            }
            for back in [p.panel, p.raised] {
                assert!(contrast(p.hot, back) >= 4.5, "{back:?} {}", contrast(p.hot, back));
            }
            assert!(contrast(p.on_signal, p.signal) >= 7.0);
        }
    }
}
