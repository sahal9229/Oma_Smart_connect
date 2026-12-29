use std::fs;
use std::path::PathBuf;

use eframe::egui::{self, Color32, CornerRadius, Stroke, Visuals};

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub bg: Color32,
    pub sidebar: Color32,
    pub card: Color32,
    pub card_alt: Color32,
    pub border: Color32,
    pub accent: Color32,
    pub accent_soft: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub danger: Color32,
    pub text: Color32,
    pub muted: Color32,
}

impl Default for Palette {
    fn default() -> Self {
        Self {
            bg: Color32::from_rgb(15, 17, 23),
            sidebar: Color32::from_rgb(19, 22, 31),
            card: Color32::from_rgb(24, 28, 40),
            card_alt: Color32::from_rgb(31, 36, 51),
            border: Color32::from_rgb(44, 51, 71),
            accent: Color32::from_rgb(122, 162, 247),
            accent_soft: Color32::from_rgba_unmultiplied(122, 162, 247, 36),
            success: Color32::from_rgb(158, 206, 106),
            warning: Color32::from_rgb(224, 175, 104),
            danger: Color32::from_rgb(247, 118, 142),
            text: Color32::from_rgb(208, 215, 242),
            muted: Color32::from_rgb(126, 136, 168),
        }
    }
}

impl Palette {
    /// Load dark matte defaults, optionally overriding accent/background from
    /// `~/.config/omarchy/current/theme/colors.toml` when present.
    pub fn load_with_omarchy_override(follow_omarchy: bool) -> Self {
        let mut palette = Self::default();
        if !follow_omarchy {
            return palette;
        }
        let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
            return palette;
        };
        let path = home.join(".config/omarchy/current/theme/colors.toml");
        let Ok(raw) = fs::read_to_string(path) else {
            return palette;
        };
        let Ok(table) = raw.parse::<toml::Table>() else {
            return palette;
        };
        if let Some(bg) = lookup_hex_color(&table, &["background"]) {
            palette.bg = bg;
            palette.sidebar = shift_color(bg, 6);
            palette.card = shift_color(bg, 12);
            palette.card_alt = shift_color(bg, 20);
            palette.border = shift_color(bg, 34);
        }
        if let Some(fg) = lookup_hex_color(&table, &["foreground"]) {
            palette.text = fg;
        }
        if let Some(acc) = lookup_hex_color(&table, &["accent", "color4", "color6"]) {
            palette.accent = acc;
            palette.accent_soft = Color32::from_rgba_unmultiplied(acc.r(), acc.g(), acc.b(), 40);
        }
        if let Some(ok) = lookup_hex_color(&table, &["color2"]) {
            palette.success = ok;
        }
        if let Some(warn) = lookup_hex_color(&table, &["color3"]) {
            palette.warning = warn;
        }
        if let Some(err) = lookup_hex_color(&table, &["color1"]) {
            palette.danger = err;
        }
        palette
    }
}

fn lookup_hex_color(table: &toml::Table, keys: &[&str]) -> Option<Color32> {
    for key in keys {
        if let Some(val) = table.get(*key).and_then(|v| v.as_str()) {
            if let Some(c) = parse_hex_color(val) {
                return Some(c);
            }
        }
    }
    None
}

fn parse_hex_color(raw: &str) -> Option<Color32> {
    let hex = raw.trim().trim_start_matches('#');
    if hex.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some(Color32::from_rgb(r, g, b))
}

fn shift_color(c: Color32, delta: u8) -> Color32 {
    Color32::from_rgb(
        c.r().saturating_add(delta),
        c.g().saturating_add(delta),
        c.b().saturating_add(delta),
    )
}

pub fn apply_theme(ctx: &egui::Context, p: Palette) {
    let mut visuals = Visuals::dark();
    visuals.panel_fill = p.bg;
    visuals.window_fill = p.card;
    visuals.faint_bg_color = p.card_alt;
    visuals.extreme_bg_color = p.sidebar;
    visuals.override_text_color = Some(p.text);

    visuals.selection.bg_fill = p.accent_soft;
    visuals.selection.stroke = Stroke::new(1.0, p.accent);

    visuals.widgets.noninteractive.bg_fill = p.card;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text);

    visuals.widgets.inactive.bg_fill = p.card_alt;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(7);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text);

    visuals.widgets.hovered.bg_fill = shift_color(p.card_alt, 10);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, p.accent);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(7);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, p.text);

    visuals.widgets.active.bg_fill = p.accent_soft;
    visuals.widgets.active.bg_stroke = Stroke::new(1.5, p.accent);
    visuals.widgets.active.corner_radius = CornerRadius::same(7);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, p.text);

    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(10.0, 8.0);
    style.spacing.button_padding = egui::vec2(12.0, 6.0);
    style.spacing.window_margin = egui::Margin::same(12);
    ctx.set_style(style);
}

pub fn card_frame(p: Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(p.card)
        .stroke(Stroke::new(1.0, p.border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::same(14))
}
