//! Path of Building's (PoB's) visual style for egui: colours, layout sizes, fonts and theme.
//!
//! PoB draws every control the same way: a 1 px border (grey 0.5; white when hovered or
//! "locked"/selected; grey 0.33 when disabled) around a fill (black; 0.33 when hovered; 0.5 while
//! pressed), white text in Bitstream Vera Sans at 16 px, controls 20 px tall, square corners.
//! We use DejaVu Sans, a free superset of Bitstream Vera with the same metrics.
//!
//! The constants are used by `widgets`; `install` applies the fonts and theme to egui once.

use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle,
};

/// Turns a PoB grey level (0.0 to 1.0, as in its `SetDrawColor(v, v, v)`) into an egui colour.
///
/// It's a `const fn`, so the colour constants below are computed at compile time.
pub const fn grey(v: f32) -> Color32 {
    let c = (v * 255.0 + 0.5) as u8;
    Color32::from_rgb(c, c, c)
}

/// Top bar background (PoB uses grey 0.2).
pub const TOP_BAR: Color32 = grey(0.2);
/// Sidebar background (PoB uses grey 0.1).
pub const SIDE_BAR: Color32 = grey(0.1);
/// Separator lines between top bar, sidebar and main area (PoB: grey 0.85, 4 px wide).
pub const RULE: Color32 = grey(0.85);
/// Main area background.
pub const MAIN: Color32 = Color32::BLACK;
/// Control border, normal / hovered or selected / disabled.
pub const BORDER: Color32 = grey(0.5);
pub const BORDER_HOT: Color32 = Color32::WHITE;
pub const BORDER_OFF: Color32 = grey(0.33);
/// Control fill, normal / hovered / pressed.
pub const FILL: Color32 = Color32::BLACK;
pub const FILL_HOT: Color32 = grey(0.33);
pub const FILL_PRESSED: Color32 = grey(0.5);
/// PoB's colour for negative values (`colorCodes.NEGATIVE` in the Lua code).
pub const NEGATIVE: Color32 = Color32::from_rgb(0xdd, 0x00, 0x22);

/// Layout sizes in pixels, the same as PoB's build screen.
pub const TOP_BAR_HEIGHT: f32 = 28.0;
pub const RULE_WIDTH: f32 = 4.0;
pub const SIDE_BAR_WIDTH: f32 = 312.0;
pub const CONTROL_HEIGHT: f32 = 20.0;
/// PoB draws 16 px text (its "VAR" font); this size in DejaVu Sans looks the same on screen.
pub const TEXT_SIZE: f32 = 13.0;

/// Installs PoB's fonts and widget style into egui.
///
/// `include_bytes!` embeds the font files in the binary at compile time, so they work on the
/// web too.
pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "vera".into(),
        Arc::new(FontData::from_static(include_bytes!("../../../../assets/fonts/DejaVuSans.ttf"))),
    );
    fonts.font_data.insert(
        "vera-bold".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../../../assets/fonts/DejaVuSans-Bold.ttf"
        ))),
    );
    fonts.font_data.insert(
        "vera-mono".into(),
        Arc::new(FontData::from_static(include_bytes!(
            "../../../../assets/fonts/DejaVuSansMono.ttf"
        ))),
    );
    // Vera first; egui's default fonts stay as fallbacks (emoji and other symbols).
    fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "vera".into());
    fonts.families.entry(FontFamily::Monospace).or_default().insert(0, "vera-mono".into());
    fonts.families.insert(FontFamily::Name("bold".into()), vec!["vera-bold".into(), "vera".into()]);
    ctx.set_fonts(fonts);

    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Small, FontId::proportional(TEXT_SIZE - 2.0)),
            (TextStyle::Body, FontId::proportional(TEXT_SIZE)),
            (TextStyle::Button, FontId::proportional(TEXT_SIZE)),
            (TextStyle::Monospace, FontId::monospace(TEXT_SIZE)),
            (TextStyle::Heading, FontId::new(TEXT_SIZE + 4.0, FontFamily::Name("bold".into()))),
        ]
        .into();
        let s = &mut style.spacing;
        s.interact_size.y = CONTROL_HEIGHT;
        s.button_padding = egui::vec2(6.0, 1.0);
        s.item_spacing = egui::vec2(4.0, 4.0);
        s.combo_height = 300.0;

        let v = &mut style.visuals;
        *v = egui::Visuals::dark();
        v.panel_fill = MAIN;
        v.window_fill = Color32::BLACK;
        v.window_stroke = Stroke::new(1.0, BORDER);
        v.window_corner_radius = CornerRadius::ZERO;
        v.menu_corner_radius = CornerRadius::ZERO;
        v.extreme_bg_color = FILL; // text edit background
        v.faint_bg_color = grey(0.08); // striped rows
        v.override_text_color = None;
        v.selection.bg_fill = FILL_HOT;
        v.selection.stroke = Stroke::new(1.0, BORDER_HOT);
        v.text_edit_bg_color = Some(FILL);
        let w = &mut v.widgets;
        // egui styles widgets by state (idle, hovered, pressed, open). This closure builds
        // one state's look from PoB's fill, border and text colours.
        let control = |fill: Color32, border: Color32, text: Color32| egui::style::WidgetVisuals {
            bg_fill: fill,
            weak_bg_fill: fill,
            bg_stroke: Stroke::new(1.0, border),
            corner_radius: CornerRadius::ZERO,
            fg_stroke: Stroke::new(1.0, text),
            expansion: 0.0,
        };
        w.noninteractive = control(Color32::TRANSPARENT, BORDER, Color32::WHITE);
        w.inactive = control(FILL, BORDER, Color32::WHITE);
        w.hovered = control(FILL_HOT, BORDER_HOT, Color32::WHITE);
        w.active = control(FILL_PRESSED, BORDER_HOT, Color32::WHITE);
        w.open = control(FILL_HOT, BORDER_HOT, Color32::WHITE);
        style.interaction.tooltip_delay = 0.0;
    });
}
