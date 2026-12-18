use crate::model::ThemeMode;
use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Pos2, Sense,
    Shadow, Stroke, TextStyle, Vec2, Visuals,
};
use std::sync::Arc;

#[derive(Debug, Clone, Copy)]
pub struct Palette {
    pub bg_canvas: Color32,
    pub bg_surface: Color32,
    pub bg_elevated: Color32,
    pub bg_input: Color32,
    pub dot_grid: Color32,
    pub border: Color32,
    pub border_strong: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub primary: Color32,
    pub primary_text: Color32,
    pub running_green: Color32,
    pub danger: Color32,
    pub warning: Color32,
    pub scrim: Color32,
    pub is_dark: bool,
}

impl Palette {
    pub fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            // Neutral graphite dark theme: low-saturation surfaces, hierarchy through
            // luminance steps instead of heavy outlines.
            ThemeMode::Dark => Self {
                bg_canvas: Color32::from_rgb(14, 15, 19),
                bg_surface: Color32::from_rgb(22, 24, 30),
                bg_elevated: Color32::from_rgb(31, 33, 41),
                bg_input: Color32::from_rgb(17, 18, 23),
                dot_grid: Color32::from_rgba_unmultiplied(255, 255, 255, 13),
                border: Color32::from_rgb(38, 41, 51),
                border_strong: Color32::from_rgb(54, 58, 71),
                text_primary: Color32::from_rgb(237, 239, 244),
                text_secondary: Color32::from_rgb(170, 176, 191),
                text_muted: Color32::from_rgb(118, 125, 142),
                primary: Color32::from_rgb(92, 112, 255),
                primary_text: Color32::WHITE,
                running_green: Color32::from_rgb(48, 196, 120),
                danger: Color32::from_rgb(240, 82, 82),
                warning: Color32::from_rgb(245, 166, 35),
                scrim: Color32::from_rgba_unmultiplied(6, 7, 10, 170),
                is_dark: true,
            },
            ThemeMode::Light => Self {
                bg_canvas: Color32::from_rgb(244, 245, 248),
                bg_surface: Color32::from_rgb(255, 255, 255),
                bg_elevated: Color32::from_rgb(241, 242, 246),
                bg_input: Color32::from_rgb(250, 250, 252),
                dot_grid: Color32::from_rgba_unmultiplied(20, 24, 40, 30),
                border: Color32::from_rgb(227, 229, 235),
                border_strong: Color32::from_rgb(207, 211, 221),
                text_primary: Color32::from_rgb(18, 20, 28),
                text_secondary: Color32::from_rgb(74, 79, 95),
                text_muted: Color32::from_rgb(120, 126, 142),
                primary: Color32::from_rgb(76, 94, 240),
                primary_text: Color32::WHITE,
                running_green: Color32::from_rgb(22, 163, 90),
                danger: Color32::from_rgb(220, 50, 50),
                warning: Color32::from_rgb(217, 119, 6),
                scrim: Color32::from_rgba_unmultiplied(18, 20, 28, 90),
                is_dark: false,
            },
        }
    }

    pub fn card_fill(&self, accent: Color32) -> Color32 {
        // A whisper of the note color: enough to tell boards apart, never loud.
        let ratio = if self.is_dark { 0.075 } else { 0.045 };
        mix_color(self.bg_surface, accent, ratio)
    }

    pub fn card_border(&self, accent: Color32, running: bool, hovered: bool) -> Color32 {
        if running {
            return self.running_green;
        }
        let ratio = if hovered { 0.55 } else { 0.22 };
        mix_color(self.border, accent, ratio)
    }

    pub fn desc_fill(&self) -> Color32 {
        if self.is_dark {
            overlay(Color32::WHITE, 0.035)
        } else {
            overlay(Color32::from_rgb(20, 24, 40), 0.035)
        }
    }

    /// Quiet fill used for ghost buttons on hover.
    pub fn hover_fill(&self) -> Color32 {
        if self.is_dark {
            overlay(Color32::WHITE, 0.06)
        } else {
            overlay(Color32::from_rgb(20, 24, 40), 0.055)
        }
    }
}

/// Translucent overlay blended in gamma space (what designers expect from "white at 6%").
/// egui's `from_rgba_unmultiplied` blends in linear space, which makes light overlays
/// look several times brighter than intended.
pub fn overlay(color: Color32, opacity: f32) -> Color32 {
    let a = opacity.clamp(0.0, 1.0);
    let ch = |c: u8| (c as f32 * a).round() as u8;
    Color32::from_rgba_premultiplied(ch(color.r()), ch(color.g()), ch(color.b()), (a * 255.0).round() as u8)
}

/// Name of the semibold font family registered by [`install_fonts`].
pub const BOLD_FAMILY: &str = "bold";

/// Semibold UI font family (falls back to the regular face when unavailable).
pub fn bold() -> FontFamily {
    FontFamily::Name(BOLD_FAMILY.into())
}

/// Loads native macOS fonts from the system at runtime (zero binary-size cost) and
/// wires up a real semibold family. Falls back to egui's embedded fonts elsewhere.
pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    let default_prop = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let default_mono = fonts
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();

    // Leak each file once so multiple faces of the same collection share one buffer.
    let load = |path: &str| -> Option<&'static [u8]> {
        std::fs::read(path)
            .ok()
            .map(|bytes| &*Box::leak(bytes.into_boxed_slice()))
    };
    let mut add = |name: &str, bytes: &'static [u8], index: u32| {
        let mut data = FontData::from_static(bytes);
        data.index = index;
        fonts.font_data.insert(name.to_owned(), Arc::new(data));
        name.to_owned()
    };

    let mut regular = Vec::new();
    let mut semibold = Vec::new();
    let mut mono = Vec::new();
    let mut fallback = Vec::new();

    if let Some(avenir) = load("/System/Library/Fonts/Avenir Next.ttc") {
        regular.push(add("avenir-next-regular", avenir, 7));
        semibold.push(add("avenir-next-demibold", avenir, 2));
    }
    if let Some(sf_mono) = load("/System/Library/Fonts/SFNSMono.ttf") {
        mono.push(add("sf-mono", sf_mono, 0));
    }
    // Covers the Bangladeshi Taka (৳) and other Bengali glyphs.
    if let Some(bangla) = load("/System/Library/Fonts/KohinoorBangla.ttc") {
        let name = add("kohinoor-bangla", bangla, 0);
        if let Some(data) = fonts.font_data.get_mut(&name) {
            Arc::make_mut(data).tweak.scale = 1.25;
        }
        fallback.push(name);
    }

    let chain = |primary: &[String], base: &[String]| -> Vec<String> {
        primary
            .iter()
            .chain(base.iter())
            .chain(fallback.iter())
            .cloned()
            .collect()
    };
    let prop_chain = chain(&regular, &default_prop);
    let bold_chain = if semibold.is_empty() {
        prop_chain.clone()
    } else {
        chain(&semibold, &default_prop)
    };
    let mono_chain = chain(&mono, &default_mono);

    fonts.families.insert(FontFamily::Proportional, prop_chain);
    fonts.families.insert(bold(), bold_chain);
    fonts.families.insert(FontFamily::Monospace, mono_chain);
    ctx.set_fonts(fonts);
}

pub fn apply_egui_theme(ctx: &egui::Context, mode: ThemeMode) {
    let pal = Palette::for_mode(mode);
    let mut style = (*ctx.style()).clone();

    style.text_styles = [
        (TextStyle::Small, FontId::new(12.0, FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(14.0, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(13.5, FontFamily::Proportional)),
        (TextStyle::Heading, FontId::new(20.0, bold())),
        (TextStyle::Monospace, FontId::new(14.0, FontFamily::Monospace)),
    ]
    .into();

    style.spacing.button_padding = Vec2::new(12.0, 6.0);
    style.spacing.interact_size = Vec2::new(40.0, 30.0);
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.window_margin = egui::Margin::same(24);
    style.spacing.menu_margin = egui::Margin::same(6);
    style.spacing.combo_height = 240.0;
    style.spacing.icon_width = 16.0;
    style.spacing.icon_width_inner = 9.0;
    // Native-style overlay scrollbar: a thin rounded thumb with no track,
    // hidden until the pointer is over the scroll area.
    let mut scroll = egui::style::ScrollStyle::floating();
    scroll.bar_width = 8.0;
    scroll.floating_width = 4.0;
    scroll.bar_inner_margin = 0.0;
    scroll.bar_outer_margin = 3.0;
    scroll.dormant_background_opacity = 0.0;
    scroll.active_background_opacity = 0.0;
    scroll.interact_background_opacity = 0.0;
    scroll.dormant_handle_opacity = 0.0;
    scroll.active_handle_opacity = 0.45;
    scroll.interact_handle_opacity = 0.7;
    style.spacing.scroll = scroll;

    let mut visuals = if pal.is_dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    visuals.panel_fill = pal.bg_canvas;
    visuals.window_fill = pal.bg_surface;
    visuals.extreme_bg_color = pal.bg_input;
    visuals.faint_bg_color = pal.bg_elevated;
    visuals.code_bg_color = pal.bg_elevated;
    visuals.hyperlink_color = pal.primary;
    visuals.window_stroke = Stroke::new(1.0_f32, pal.border_strong);
    visuals.window_corner_radius = CornerRadius::same(14);
    visuals.menu_corner_radius = CornerRadius::same(10);
    visuals.window_shadow = Shadow {
        offset: [0, 18],
        blur: 48,
        spread: 0,
        color: Color32::from_rgba_unmultiplied(0, 0, 0, if pal.is_dark { 140 } else { 40 }),
    };
    visuals.popup_shadow = Shadow {
        offset: [0, 8],
        blur: 24,
        spread: 0,
        color: Color32::from_rgba_unmultiplied(0, 0, 0, if pal.is_dark { 110 } else { 30 }),
    };

    visuals.selection.bg_fill = mix_color(pal.bg_surface, pal.primary, 0.55);
    visuals.selection.stroke = Stroke::new(1.5_f32, pal.primary);
    visuals.text_cursor.stroke = Stroke::new(2.0_f32, pal.primary);

    let radius = CornerRadius::same(8);

    visuals.widgets.noninteractive.bg_fill = pal.bg_surface;
    visuals.widgets.noninteractive.weak_bg_fill = pal.bg_surface;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, pal.border);
    visuals.widgets.noninteractive.corner_radius = radius;

    visuals.widgets.inactive.bg_fill = pal.bg_elevated;
    visuals.widgets.inactive.weak_bg_fill = pal.bg_elevated;
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, pal.text_secondary);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, pal.border);
    visuals.widgets.inactive.corner_radius = radius;

    let hover_fill = mix_color(pal.bg_elevated, pal.text_primary, 0.06);
    visuals.widgets.hovered.bg_fill = hover_fill;
    visuals.widgets.hovered.weak_bg_fill = hover_fill;
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, pal.border_strong);
    visuals.widgets.hovered.corner_radius = radius;
    visuals.widgets.hovered.expansion = 0.0;

    let active_fill = mix_color(pal.bg_elevated, pal.text_primary, 0.10);
    visuals.widgets.active.bg_fill = active_fill;
    visuals.widgets.active.weak_bg_fill = active_fill;
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, pal.primary);
    visuals.widgets.active.corner_radius = radius;
    visuals.widgets.active.expansion = 0.0;

    visuals.widgets.open.bg_fill = pal.bg_elevated;
    visuals.widgets.open.weak_bg_fill = pal.bg_elevated;
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, pal.text_primary);
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, pal.primary);
    visuals.widgets.open.corner_radius = radius;

    // Every button shows the hand, so it reads as something to click
    visuals.interact_cursor = Some(egui::CursorIcon::PointingHand);

    style.visuals = visuals;
    ctx.set_style(style);
}

/// Paints a crisp vector "X" icon (avoids missing Unicode glyphs in embedded fonts).
/// Feedback for something clickable that has its own fill colour. egui only
/// restyles buttons that use the theme's fill, so these get a light veil while
/// pointed at and a different one while pressed.
pub trait HoverFx: Sized {
    fn hover_fx(self, ui: &egui::Ui, radius: u8) -> Self;
}

impl HoverFx for egui::Response {
    fn hover_fx(self, ui: &egui::Ui, radius: u8) -> Self {
        if self.enabled() && self.hovered() && ui.is_rect_visible(self.rect) {
            let pressed = self.is_pointer_button_down_on();
            let veil = if ui.visuals().dark_mode {
                // Not `from_white_alpha`: that takes a linear alpha and comes out
                // several times brighter than the same number does for black
                Color32::WHITE.gamma_multiply(if pressed { 0.05 } else { 0.11 })
            } else {
                Color32::from_black_alpha(if pressed { 42 } else { 22 })
            };
            ui.painter()
                .rect_filled(self.rect, CornerRadius::same(radius), veil);
        }
        self
    }
}

/// A button with [`HoverFx`] built in. Made with [`ButtonFx::fx`].
pub struct FxButton<'a> {
    button: egui::Button<'a>,
    radius: u8,
}

impl FxButton<'_> {
    pub fn fill(mut self, fill: Color32) -> Self {
        self.button = self.button.fill(fill);
        self
    }
}

impl egui::Widget for FxButton<'_> {
    fn ui(self, ui: &mut egui::Ui) -> egui::Response {
        let radius = self.radius;
        ui.add(self.button).hover_fx(ui, radius)
    }
}

pub trait ButtonFx<'a> {
    /// Ends a button's builder chain: `radius` is its corner radius.
    fn fx(self, radius: u8) -> FxButton<'a>;
}

impl<'a> ButtonFx<'a> for egui::Button<'a> {
    fn fx(self, radius: u8) -> FxButton<'a> {
        FxButton {
            button: self,
            radius,
        }
    }
}

pub fn paint_x_icon(painter: &egui::Painter, center: Pos2, half_size: f32, stroke: Stroke) {
    painter.line_segment(
        [
            center + Vec2::new(-half_size, -half_size),
            center + Vec2::new(half_size, half_size),
        ],
        stroke,
    );
    painter.line_segment(
        [
            center + Vec2::new(half_size, -half_size),
            center + Vec2::new(-half_size, half_size),
        ],
        stroke,
    );
}

/// Paints a crisp vector edit-pencil icon (avoids missing Unicode glyphs).
pub fn paint_pencil_icon(painter: &egui::Painter, center: Pos2, size: f32, color: Color32) {
    let s = size * 0.5;
    let stroke = Stroke::new((size * 0.14).clamp(1.2, 2.2), color);
    // Diagonal pencil shaft
    painter.line_segment(
        [
            center + Vec2::new(-s * 0.7, s * 0.7),
            center + Vec2::new(s * 0.7, -s * 0.7),
        ],
        stroke,
    );
    // Nib tip dot
    painter.circle_filled(center + Vec2::new(-s * 0.85, s * 0.85), (size * 0.11).clamp(1.0, 1.8), color);
    // Small underline
    painter.line_segment(
        [
            center + Vec2::new(-s * 0.1, s * 0.85),
            center + Vec2::new(s * 0.9, s * 0.85),
        ],
        Stroke::new((size * 0.11).clamp(1.0, 1.8), color),
    );
}

/// Reusable 32x32 vector Close button (never renders a missing glyph square).
pub fn close_icon_button(ui: &mut egui::Ui, pal: Palette, tooltip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(32.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let fill = if resp.hovered() {
        pal.bg_elevated
    } else {
        Color32::TRANSPARENT
    };
    let border = if resp.hovered() {
        Stroke::new(1.0_f32, pal.border_strong)
    } else {
        Stroke::new(1.0_f32, pal.border)
    };
    ui.painter().rect_filled(rect, CornerRadius::same(8), fill);
    ui.painter()
        .rect_stroke(rect, CornerRadius::same(8), border, egui::StrokeKind::Inside);
    paint_x_icon(
        ui.painter(),
        rect.center(),
        5.5,
        Stroke::new(
            1.8_f32,
            if resp.hovered() {
                pal.text_primary
            } else {
                pal.text_muted
            },
        ),
    );
    resp.on_hover_text(tooltip)
}

/// Reusable 30x30 vector Delete button with subtle danger hover state.
pub fn delete_icon_button(ui: &mut egui::Ui, pal: Palette, tooltip: &str) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(30.0), Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let fill = if resp.hovered() {
        mix_color(pal.bg_elevated, pal.danger, 0.25)
    } else {
        pal.bg_surface
    };
    let border_col = if resp.hovered() {
        pal.danger
    } else {
        pal.border_strong
    };
    ui.painter().rect_filled(rect, CornerRadius::same(7), fill);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(7),
        Stroke::new(1.0_f32, border_col),
        egui::StrokeKind::Inside,
    );
    paint_x_icon(
        ui.painter(),
        rect.center(),
        4.8,
        Stroke::new(1.8_f32, pal.danger),
    );
    resp.on_hover_text(tooltip)
}

/// Paints a dimmed full-screen backdrop behind modal dialogs.
pub fn render_modal_scrim(ctx: &egui::Context, id_salt: &str, pal: Palette) -> bool {
    let screen = ctx.screen_rect();
    let mut clicked_outside = false;

    // Remember when this modal appeared (a gap in rendered passes = freshly opened),
    // so the 2nd click of a double-click that opened it doesn't instantly dismiss it.
    let state_id = egui::Id::new(id_salt).with("scrim_state");
    let pass = ctx.cumulative_pass_nr();
    let now_t = ctx.input(|i| i.time);
    let (last_pass, opened_at) = ctx
        .data(|d| d.get_temp::<(u64, f64)>(state_id))
        .unwrap_or((0, now_t));
    let opened_at = if pass > last_pass + 1 { now_t } else { opened_at };
    ctx.data_mut(|d| d.insert_temp(state_id, (pass, opened_at)));
    let in_grace = now_t - opened_at < 0.5;
    egui::Area::new(egui::Id::new(id_salt))
        .fixed_pos(screen.min)
        .order(egui::Order::Middle)
        .show(ctx, |ui| {
            let (rect, resp) = ui.allocate_exact_size(screen.size(), Sense::click());
            ui.painter().rect_filled(rect, CornerRadius::ZERO, pal.scrim);
            if resp.clicked() && !in_grace {
                clicked_outside = true;
            }
        });
    clicked_outside
}

pub fn parse_hex_color(hex: &str) -> Color32 {
    let trimmed = hex.trim().trim_start_matches('#');
    if trimmed.len() == 6 {
        if let (Ok(r), Ok(g), Ok(b)) = (
            u8::from_str_radix(&trimmed[0..2], 16),
            u8::from_str_radix(&trimmed[2..4], 16),
            u8::from_str_radix(&trimmed[4..6], 16),
        ) {
            return Color32::from_rgb(r, g, b);
        }
    }
    Color32::from_rgb(34, 197, 94)
}

pub fn mix_color(base: Color32, overlay: Color32, weight: f32) -> Color32 {
    let w = weight.clamp(0.0, 1.0);
    let inv = 1.0 - w;
    let r = (base.r() as f32 * inv + overlay.r() as f32 * w).round() as u8;
    let g = (base.g() as f32 * inv + overlay.g() as f32 * w).round() as u8;
    let b = (base.b() as f32 * inv + overlay.b() as f32 * w).round() as u8;
    Color32::from_rgb(r, g, b)
}

/// Text box for a duration ("90", "2h", "1h 30m", "120m"), with how it was read
/// shown beside it. Returns the minutes when the text makes sense.
pub fn duration_field(ui: &mut egui::Ui, text: &mut String, width: f32, pal: Palette) -> Option<u64> {
    ui.add_sized(
        egui::Vec2::new(width, 32.0),
        egui::TextEdit::singleline(text)
            .hint_text("90, 2h, 1h 30m")
            .margin(egui::Vec2::new(8.0, 7.0))
            .font(egui::FontId::proportional(13.5)),
    )
    .on_hover_text("Minutes by default. Also: 2h, 2 hrs, 120m, 1.5h, 1h 30m, 1:30");
    let mins = crate::model::parse_duration_mins(text);
    match mins {
        Some(m) => ui.label(
            egui::RichText::new(format!("= {}", crate::model::format_duration_mins(m)))
                .size(12.5)
                .color(pal.text_secondary),
        ),
        None => ui.label(
            egui::RichText::new(if text.trim().is_empty() { "" } else { "?" })
                .size(12.5)
                .color(pal.danger),
        ),
    };
    mins
}

/// Text box for a day ("3 Dec", "Dec 3", "2026-12-03"), with how it was read shown
/// beside it. `Ok(None)` when left empty (shown as `empty_hint`), `Err` when the
/// text isn't a date.
pub fn date_field(
    ui: &mut egui::Ui,
    text: &mut String,
    width: f32,
    today: chrono::NaiveDate,
    empty_hint: &str,
    pal: Palette,
) -> Result<Option<chrono::NaiveDate>, ()> {
    ui.add_sized(
        egui::Vec2::new(width, 32.0),
        egui::TextEdit::singleline(text)
            .hint_text(empty_hint)
            .margin(egui::Vec2::new(8.0, 7.0))
            .font(egui::FontId::proportional(13.5)),
    )
    .on_hover_text("A day, typed any way: 3 Dec, Dec 3, 2026-12-03, 3/12/2026");
    if text.trim().is_empty() {
        return Ok(None);
    }
    match crate::model::parse_date_loose(text, today) {
        Some(d) => {
            ui.label(
                egui::RichText::new(format!("= {}", d.format("%a, %b %-d")))
                    .size(12.5)
                    .color(pal.text_secondary),
            );
            Ok(Some(d))
        }
        None => {
            ui.label(egui::RichText::new("?").size(12.5).color(pal.danger));
            Err(())
        }
    }
}
