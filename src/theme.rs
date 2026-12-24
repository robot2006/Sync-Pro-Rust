//! Cyborg téma — a ttkbootstrap "cyborg" megjelenés reprodukálása egui-ban.
//!
//! A cyborg paletta pontosabb értékei (a ttkbootstrap cyborg.css alapján):
//!   - háttér      #222222  (jellegzetes cyborg sötétszürke)
//!   - frame/panel #2d2d2d / #303030
//!   - primary     #2a9fd6  (kék-cián)
//!   - success     #00ff66  (neon zöld)
//!   - info        #00ffff  (neon cián)
//!   - warning     #ff9900
//!   - danger      #cc0000
//!   - szöveg      #c8ced3
//!
//! Plusz a beágyazott Orbitron Bold font a címhez, és globálisan nagyobb
//! alap betűméretek (text_styles), hogy olvashatóbb legyen a UI.

use std::sync::Arc;

use egui::{
    Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Style, TextStyle, Vec2,
};

/// A ttkbootstrap cyborg téma fő színei.
pub const BG: Color32 = Color32::from_rgb(15, 15, 15); // #0f0f0f — logháttér (már a Python is ezt)
pub const PANEL: Color32 = Color32::from_rgb(0x22, 0x22, 0x22); // #222222 cyborg háttér
pub const PANEL_LIGHT: Color32 = Color32::from_rgb(0x30, 0x30, 0x30); // #303030 frame
pub const PRIMARY: Color32 = Color32::from_rgb(0x2a, 0x9f, 0xd6); // #2a9fd6 kék-cián
pub const SUCCESS: Color32 = Color32::from_rgb(0x00, 0xff, 0x66); // #00ff66 neon zöld
pub const DANGER: Color32 = Color32::from_rgb(0xcc, 0x00, 0x00); // #cc0000
pub const WARNING: Color32 = Color32::from_rgb(0xff, 0x99, 0x00); // #ff9900
pub const INFO: Color32 = Color32::from_rgb(0x00, 0xff, 0xff); // #00ffff neon cián
pub const TEXT: Color32 = Color32::from_rgb(0xc8, 0xce, 0xd3); // #c8ced3
pub const TEXT_DIM: Color32 = Color32::from_rgb(0x8a, 0x93, 0x99); // halvány szöveg

/// Beállítja a cyborg téma visuals-t és általános stílust.
pub fn install(ctx: &egui::Context) {
    let mut style: Style = Style::default();
    style.visuals = egui::Visuals::dark();
    style.visuals.dark_mode = true;

    // Panel háttér = cyborg #222222.
    style.visuals.panel_fill = PANEL;
    style.visuals.window_fill = PANEL_LIGHT;
    style.visuals.extreme_bg_color = BG; // szövegmezők belső háttere
    style.visuals.faint_bg_color = PANEL_LIGHT;
    style.visuals.code_bg_color = Color32::from_rgb(0x1a, 0x1a, 0x1a);

    // Widget háttér — cyborg stílusban, KERET NÉLKÜL.
    // A gomboknak sem inaktív, sem hover, sem lenyomott állapotban nincs
    // kék (vagy bármilyen) körvonala: csak a töltet + szövegszín változik.
    // A Stroke::NONE 0px minden állapotban, így az egui gombméret-képlete
    // (button_padding + expansion − keretwidth) állapotfüggetlen — hoverre
    // sem változik a gomb foglalási mérete, nem ugrál a UI. (A módb-választó
    // `Button::selectable` gomboknál ez kritikus: a nem kijelölt gombnak
    // inaktív állapotban nincs is kerete, hoverre meg hirtelen megjelent.)
    style.visuals.widgets.noninteractive.bg_fill = PANEL;
    style.visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, TEXT);
    style.visuals.widgets.inactive.bg_fill = Color32::from_rgb(0x2d, 0x2d, 0x2d);
    style.visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, TEXT);
    style.visuals.widgets.inactive.bg_stroke = egui::Stroke::NONE;
    style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(0x3a, 0x3a, 0x3a);
    style.visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0_f32, Color32::WHITE);
    style.visuals.widgets.hovered.bg_stroke = egui::Stroke::NONE;
    style.visuals.widgets.active.bg_fill = PRIMARY.linear_multiply(0.55);
    style.visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0_f32, Color32::WHITE);
    style.visuals.widgets.active.bg_stroke = egui::Stroke::NONE;
    style.visuals.widgets.open.bg_fill = PRIMARY.linear_multiply(0.35);

    // Kijelölés szín: neon zöld (cyborg success).
    style.visuals.selection.bg_fill = SUCCESS.linear_multiply(0.30);
    style.visuals.selection.stroke = egui::Stroke::new(1.0_f32, SUCCESS);

    // Hyperlink / strong szín: neon cián.
    style.visuals.hyperlink_color = INFO;

    // Kerekített sarkok a gombokhoz (hasonló a ttkbootstrap round-toggle-höz).
    style.visuals.window_corner_radius = CornerRadius::same(6);
    style.visuals.widgets.noninteractive.corner_radius = CornerRadius::same(5);
    style.visuals.widgets.inactive.corner_radius = CornerRadius::same(5);
    style.visuals.widgets.hovered.corner_radius = CornerRadius::same(5);
    style.visuals.widgets.active.corner_radius = CornerRadius::same(5);
    style.visuals.widgets.open.corner_radius = CornerRadius::same(5);

    style.spacing.item_spacing = Vec2::new(8.0, 7.0);
    style.spacing.button_padding = Vec2::new(12.0, 6.0);

    // ---- Nagyobb alap betűméretek (text_styles) ----
    // A cyborg UI olvashatóbbá tétele: minden szintet felfelé skálázzuk.
    style.text_styles = [
        (TextStyle::Small, FontId::new(13.0, FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(16.0, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(15.0, FontFamily::Proportional)),
        (TextStyle::Heading, FontId::new(20.0, FontFamily::Proportional)),
        (TextStyle::Name("Monospace".into()), FontId::new(14.0, FontFamily::Monospace)),
        (TextStyle::Name("Title".into()), FontId::new(34.0, FontFamily::Name("Orbitron".into()))),
    ]
    .into();

    ctx.set_global_style(style);

    install_fonts(ctx);
}

/// Beágyazott fontok: Orbitron Bold (cím) + Inter (UI) +
/// Chivo Mono (log / elérési utak). Minden offline, a binary-ba fordítva.
/// A Chivo Mono tiszta, pont és perjel nélküli 0-t használ, és tudja a magyar
/// őű áéíóú betűket. A → nyilat a beépített fallback font rajzolja.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();

    // Orbitron Bold a címhez (csak ebből a fontból). egui 0.34: Arc<FontData>.
    fonts.font_data.insert(
        "Orbitron".to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../assets/Orbitron-Bold.ttf"
        ))),
    );

    // Inter — elsődleges UI font (Proportional).
    fonts.font_data.insert(
        "Inter".to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../assets/Inter.ttf"
        ))),
    );

    // Chivo Mono — log, elérési út, számok (Monospace).
    // Tiszta ovális 0 (nincs benne pont/perjel), mint a régi UI-ban.
    fonts.font_data.insert(
        "ChivoMono".to_owned(),
        Arc::new(FontData::from_static(include_bytes!(
            "../assets/ChivoMono.ttf"
        ))),
    );

    // 'Orbitron' család normál verziója = ez a font.
    fonts
        .families
        .entry(FontFamily::Name("Orbitron".into()))
        .or_default()
        .push("Orbitron".to_owned());

    // Inter legyen az első a Proportional láncban, Chivo Mono az első
    // a Monospace láncban — a többi (emoji, fallback) marad mögöttük.
    if let Some(prop) = fonts.families.get_mut(&FontFamily::Proportional) {
        prop.insert(0, "Inter".to_owned());
    }
    if let Some(mono) = fonts.families.get_mut(&FontFamily::Monospace) {
        mono.insert(0, "ChivoMono".to_owned());
    }

    ctx.set_fonts(fonts);
}
