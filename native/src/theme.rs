//! The web UI's dark scheme (wwwroot/style.css) and the brand's fonts (packaging/brand/README.md).
use eframe::egui::{self, Color32, FontFamily, FontId};
use std::sync::Arc;

pub const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub const BG: Color32 = rgb(0x0b0e14);
pub const BG2: Color32 = rgb(0x0f131b);
pub const PANEL: Color32 = rgb(0x131822);
pub const PANEL2: Color32 = rgb(0x1a2130);
pub const LINE: Color32 = rgb(0x232c3b);
pub const LINE2: Color32 = rgb(0x2e3a4d);
pub const TEXT: Color32 = rgb(0xe8ecf3);
pub const MUTED: Color32 = rgb(0x8592a6);
pub const DIM: Color32 = rgb(0x5b667a);
pub const ACCENT: Color32 = rgb(0xf5b544);
pub const ACCENT_INK: Color32 = rgb(0x1a1200);
pub const CYAN: Color32 = rgb(0x4cc9f0);
pub const BRAND: Color32 = rgb(0xe81420);
pub const HOVER: Color32 = rgb(0x222b3c);
pub const OK: Color32 = rgb(0x4ade80);
pub const DANGER: Color32 = rgb(0xff6b6b);
pub const TRACK1: Color32 = rgb(0x1f2a3d);
pub const TRACK2: Color32 = rgb(0x172033);

pub fn marker(kind: &str) -> Color32 {
    rgb(match kind {
        "manual" => 0xf5c542,
        "save" | "export" => 0x4cc9f0,
        "kill" => 0xff5c5c,
        "multikill" => 0xff2d95,
        "headshot" => 0xff8c42,
        "death" => 0x8d99ae,
        "round_win" => 0x43d17a,
        "round_loss" => 0xc1121f,
        "mvp" => 0xc77dff,
        "map_start" | "map_end" => 0x6c757d,
        _ => 0x9aa4b2,
    })
}

pub fn body(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}
pub fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}
pub fn mono(size: f32) -> FontId {
    FontId::new(size, FontFamily::Monospace)
}
pub fn slab(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("slab".into()))
}

pub fn apply(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    let mut add = |name: &str, bytes: &'static [u8]| {
        fonts.font_data.insert(name.to_owned(), Arc::new(egui::FontData::from_static(bytes)));
    };
    add("inter", include_bytes!("../assets/fonts/Inter-Regular.ttf"));
    add("inter-semibold", include_bytes!("../assets/fonts/Inter-SemiBold.ttf"));
    add("plex-mono", include_bytes!("../assets/fonts/IBMPlexMono-Regular.ttf"));
    add("zilla-slab", include_bytes!("../assets/fonts/ZillaSlab-Bold.ttf"));
    // egui's own fonts stay behind ours, for the symbols ours do not have.
    let fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let with = |first: &str| std::iter::once(first.to_owned()).chain(fallback.iter().cloned()).collect::<Vec<_>>();
    fonts.families.insert(FontFamily::Proportional, with("inter"));
    fonts.families.insert(FontFamily::Name("semibold".into()), with("inter-semibold"));
    fonts.families.insert(FontFamily::Name("slab".into()), with("zilla-slab"));
    fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "plex-mono".to_owned());
    ctx.set_fonts(fonts);

    let mut style = (*ctx.global_style()).clone();
    style.text_styles.insert(egui::TextStyle::Body, body(14.0));
    style.text_styles.insert(egui::TextStyle::Button, body(13.5));
    style.text_styles.insert(egui::TextStyle::Small, body(11.5));
    style.text_styles.insert(egui::TextStyle::Monospace, mono(12.5));
    style.text_styles.insert(egui::TextStyle::Heading, strong(18.0));
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(11.0, 6.0);
    style.spacing.interact_size.y = 30.0;
    style.spacing.scroll.bar_width = 8.0;

    let v = &mut style.visuals;
    *v = egui::Visuals::dark();
    v.panel_fill = BG2;
    v.window_fill = PANEL;
    v.extreme_bg_color = BG;
    v.faint_bg_color = PANEL;
    v.override_text_color = Some(TEXT);
    v.hyperlink_color = CYAN;
    v.selection.bg_fill = rgb(0x1c4a5e);
    v.selection.stroke = egui::Stroke::new(1.0, rgb(0xd9f3ff));
    v.window_stroke = egui::Stroke::new(1.0, LINE2);
    v.handle_shape = egui::style::HandleShape::Circle;
    v.slider_trailing_fill = true;
    let radius = egui::CornerRadius::same(8);
    for (w, fill, line) in [
        (&mut v.widgets.noninteractive, PANEL, LINE),
        (&mut v.widgets.inactive, PANEL2, LINE2),
        (&mut v.widgets.hovered, HOVER, rgb(0x3a475d)),
        (&mut v.widgets.active, rgb(0x27334a), rgb(0x3a475d)),
        (&mut v.widgets.open, PANEL2, LINE2),
    ] {
        w.corner_radius = radius;
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = egui::Stroke::new(1.0, line);
        w.fg_stroke = egui::Stroke::new(1.0, TEXT);
    }
    v.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, MUTED);
    ctx.set_global_style(style);
}
