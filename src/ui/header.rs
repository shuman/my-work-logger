use crate::app::{ActiveView, WorkLoggerApp};
use crate::model::format_hms;
use crate::ui::theme::{bold, mix_color, ButtonFx, Palette};
use chrono::Utc;
use eframe::egui::{self, CornerRadius, FontId, RichText, Stroke, Vec2};

pub fn render_header(ctx: &egui::Context, app: &mut WorkLoggerApp, pal: Palette) {
    let now = Utc::now();
    let running_count = app.engine.running_count();
    let today_secs = app.engine.global_today_secs(now);

    egui::TopBottomPanel::top("top_header")
        .exact_height(crate::titlebar::HEADER_HEIGHT)
        .show_separator_line(false)
        .frame(
            egui::Frame::new()
                .fill(pal.bg_surface)
                .inner_margin(egui::Margin::symmetric(16, 0)),
        )
        .show(ctx, |ui| {
            let panel_rect = ui.max_rect();

            // The header is the window's title bar: drag empty space to move the
            // window, double-click to zoom. Registered first so controls stay on top.
            let bar = ui.interact(
                panel_rect.expand2(Vec2::new(16.0, 0.0)),
                egui::Id::new("header_window_drag"),
                egui::Sense::click_and_drag(),
            );
            if bar.drag_started_by(egui::PointerButton::Primary) {
                ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
            }
            if bar.double_clicked() {
                let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(!maximized));
            }
            let fullscreen = ctx.input(|i| i.viewport().fullscreen.unwrap_or(false));
            // A narrow window drops what matters least, so nothing overlaps:
            // first the app name, then the "Today" caption and some tab padding
            let window_w = ctx.screen_rect().width();
            let show_name = window_w >= 1110.0;
            let compact = window_w < 990.0;
            // Hairline bottom divider
            ui.painter().hline(
                ctx.screen_rect().x_range(),
                panel_rect.max.y - 0.5,
                Stroke::new(1.0_f32, pal.border),
            );

            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 10.0;

                // Leave room for the window buttons (hidden in full screen)
                if cfg!(target_os = "macos") && !fullscreen {
                    ui.add_space(crate::titlebar::TRAFFIC_LIGHTS_WIDTH + 2.0);
                }

                // ---- Brand ----
                let (icon_rect, _) =
                    ui.allocate_exact_size(Vec2::splat(28.0), egui::Sense::hover());
                paint_brand_mark(ui.painter(), icon_rect, pal);
                if show_name {
                    ui.label(
                        RichText::new("My Work Logger")
                            .size(15.0)
                            .family(bold())
                            .color(pal.text_primary),
                    );
                    ui.add_space(6.0);
                }

                // ---- Live status pill (+ Pause all) ----
                let status_color = if running_count > 0 {
                    pal.running_green
                } else {
                    pal.text_muted
                };
                egui::Frame::new()
                    .fill(if running_count > 0 {
                        mix_color(pal.bg_surface, pal.running_green, 0.12)
                    } else {
                        pal.bg_elevated
                    })
                    .corner_radius(CornerRadius::same(99))
                    .inner_margin(egui::Margin {
                        left: 10,
                        right: if running_count > 0 { 4 } else { 12 },
                        top: 4,
                        bottom: 4,
                    })
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 7.0;
                        let (dot_rect, _) =
                            ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                        ui.painter()
                            .circle_filled(dot_rect.center(), 3.5, status_color);
                        let status = if running_count > 0 {
                            format!("{running_count} running")
                        } else {
                            "Idle".to_string()
                        };
                        ui.label(RichText::new(status).size(12.5).color(if running_count > 0 {
                            pal.text_primary
                        } else {
                            pal.text_secondary
                        }));
                        if running_count > 0 {
                            let pause_btn = egui::Button::new(
                                RichText::new("Pause all")
                                    .size(12.0)
                                    .family(bold())
                                    .color(pal.text_primary),
                            )
                            .fill(pal.bg_surface)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(99))
                            .min_size(Vec2::new(0.0, 22.0))
                            .fx(99);
                            if ui.add(pause_btn).clicked() {
                                app.pause_all_timers();
                            }
                        }
                        });
                    });

                let left_end = ui.cursor().min.x;

                // ---- Center segmented switcher (truly centered in the window) ----
                let tab_w = if compact { 70.0 } else { 81.0 };
                let seg_size = Vec2::new(tab_w * 4.0 + 12.0, 34.0);
                let mut seg_center = panel_rect.center();
                let min_center_x = left_end + if compact { 8.0 } else { 16.0 } + seg_size.x * 0.5;
                if seg_center.x < min_center_x {
                    seg_center.x = min_center_x;
                }
                let seg_rect = egui::Rect::from_center_size(seg_center, seg_size);
                ui.scope_builder(egui::UiBuilder::new().max_rect(seg_rect), |ui| {
                    egui::Frame::new()
                        .fill(pal.bg_canvas)
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(egui::Margin::same(3))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                tab_button(
                                    ui,
                                    "Canvas",
                                    app.active_view == ActiveView::Canvas,
                                    tab_w,
                                    pal,
                                    || app.active_view = ActiveView::Canvas,
                                );
                                tab_button(
                                    ui,
                                    "Notes",
                                    app.active_view == ActiveView::Notes,
                                    tab_w,
                                    pal,
                                    || app.active_view = ActiveView::Notes,
                                );
                                tab_button(
                                    ui,
                                    "Report",
                                    app.active_view == ActiveView::Report,
                                    tab_w,
                                    pal,
                                    || app.active_view = ActiveView::Report,
                                );
                                tab_button(
                                    ui,
                                    "Invoices",
                                    app.active_view == ActiveView::Invoices,
                                    tab_w,
                                    pal,
                                    || app.active_view = ActiveView::Invoices,
                                );
                            });
                        });
                });

                // ---- Right: Today total, New client, Settings ----
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if gear_button(ui, pal).on_hover_text("Settings").clicked() {
                        app.open_settings_modal();
                    }

                    let on_notes = app.active_view == ActiveView::Notes;
                    let on_invoices = app.active_view == ActiveView::Invoices;
                    let add_btn = egui::Button::new(
                        RichText::new(if on_notes {
                            "+  New note"
                        } else if on_invoices {
                            "+  New invoice"
                        } else {
                            "+  New client"
                        })
                            .size(13.0)
                            .family(bold())
                            .color(pal.primary_text),
                    )
                    .fill(pal.primary)
                    .stroke(Stroke::NONE)
                    .corner_radius(CornerRadius::same(8))
                    .min_size(Vec2::new(0.0, 32.0))
                    .fx(8);
                    let add_resp = ui.add(add_btn);
                    if on_notes {
                        if add_resp.on_hover_text("Add a sticky note (N)").clicked() {
                            app.quick_add_note();
                        }
                    } else if on_invoices {
                        if add_resp.clicked() {
                            app.open_new_invoice(None, None);
                        }
                    } else if add_resp.clicked() {
                        app.open_new_client_modal();
                    }

                    ui.add_space(if compact { 4.0 } else { 12.0 });
                    let total = ui.label(
                        RichText::new(format_hms(today_secs))
                            .font(FontId::monospace(17.0))
                            .color(pal.text_primary),
                    );
                    if compact {
                        total.on_hover_text("Tracked today");
                    } else {
                        ui.label(RichText::new("Today").size(12.5).color(pal.text_muted));
                    }
                });
            });
        });
}

/// Small version of the app icon: green tile with a white stopwatch and play mark.
fn paint_brand_mark(painter: &egui::Painter, rect: egui::Rect, _pal: Palette) {
    use egui::{epaint::Vertex, Color32, Mesh, Pos2, Shape};
    // Same green gradient as the Dock icon (top lighter, bottom deeper)
    let top = Color32::from_rgb(0x3d, 0xdc, 0x8a);
    let bottom = Color32::from_rgb(0x14, 0xa1, 0x5e);
    let radius = 7.0;
    let shape = egui::epaint::RectShape::filled(rect, CornerRadius::same(radius as u8), bottom);
    painter.add(shape);
    // Gradient overlay clipped to the rounded tile: vertical strips of the tile's interior
    let inner = rect.shrink2(Vec2::new(0.0, radius));
    let mut mesh = Mesh::default();
    let v = |pos: Pos2, color: Color32| Vertex { pos, uv: egui::epaint::WHITE_UV, color };
    let mid_top = egui::lerp(egui::Rgba::from(top)..=egui::Rgba::from(bottom), radius / rect.height());
    let mid_bot = egui::lerp(
        egui::Rgba::from(top)..=egui::Rgba::from(bottom),
        1.0 - radius / rect.height(),
    );
    mesh.vertices.extend([
        v(inner.left_top(), mid_top.into()),
        v(inner.right_top(), mid_top.into()),
        v(inner.right_bottom(), mid_bot.into()),
        v(inner.left_bottom(), mid_bot.into()),
    ]);
    mesh.indices.extend([0, 1, 2, 0, 2, 3]);
    painter.add(Shape::mesh(mesh));
    // Top cap in the lighter shade
    painter.rect_filled(
        egui::Rect::from_min_max(rect.min, Pos2::new(rect.max.x, rect.min.y + radius)),
        CornerRadius { nw: radius as u8, ne: radius as u8, sw: 0, se: 0 },
        mid_top,
    );

    let s = rect.width() / 28.0;
    let c = rect.center() + Vec2::new(0.0, 1.6 * s);
    let fg = Color32::WHITE;
    let ring_r = 7.6 * s;
    painter.circle_stroke(c, ring_r, Stroke::new(1.9 * s, fg));
    // Crown and side button
    painter.line_segment(
        [c + Vec2::new(0.0, -ring_r - 0.8 * s), c + Vec2::new(0.0, -ring_r - 2.6 * s)],
        Stroke::new(1.8 * s, fg),
    );
    painter.line_segment(
        [c + Vec2::new(-2.4 * s, -ring_r - 3.2 * s), c + Vec2::new(2.4 * s, -ring_r - 3.2 * s)],
        Stroke::new(2.0 * s, fg),
    );
    let d = Vec2::new(0.7071, -0.7071);
    painter.line_segment(
        [c + d * (ring_r + 0.9 * s), c + d * (ring_r + 2.6 * s)],
        Stroke::new(1.8 * s, fg),
    );
    // Play mark
    let p = c + Vec2::new(0.6 * s, 0.0);
    painter.add(Shape::convex_polygon(
        vec![
            p + Vec2::new(-2.4 * s, -3.3 * s),
            p + Vec2::new(3.4 * s, 0.0),
            p + Vec2::new(-2.4 * s, 3.3 * s),
        ],
        fg,
        Stroke::NONE,
    ));
}

/// 32x32 ghost icon button with a vector-painted gear.
fn gear_button(ui: &mut egui::Ui, pal: Palette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::splat(32.0), egui::Sense::click());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), pal.hover_fill());
    }
    let color = if resp.hovered() {
        pal.text_primary
    } else {
        pal.text_secondary
    };
    let c = rect.center();
    let stroke = Stroke::new(1.6_f32, color);
    for i in 0..8 {
        let a = i as f32 * std::f32::consts::TAU / 8.0;
        let dir = Vec2::new(a.cos(), a.sin());
        ui.painter()
            .line_segment([c + dir * 5.5, c + dir * 8.0], Stroke::new(2.4_f32, color));
    }
    ui.painter().circle_stroke(c, 5.5, stroke);
    ui.painter().circle_stroke(c, 2.2, stroke);
    resp
}

fn tab_button(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    min_width: f32,
    pal: Palette,
    on_click: impl FnOnce(),
) {
    let fill = if selected {
        pal.bg_elevated
    } else {
        egui::Color32::TRANSPARENT
    };
    let text_color = if selected {
        pal.text_primary
    } else {
        pal.text_muted
    };
    let btn = egui::Button::new(
        RichText::new(label)
            .size(13.0)
            .family(bold())
            .color(text_color),
    )
    .fill(fill)
    .stroke(Stroke::NONE)
    .corner_radius(CornerRadius::same(7))
    .min_size(Vec2::new(min_width, 28.0))
    .fx(7);
    let resp = ui.add(btn);
    if resp.hovered() && !selected {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if resp.clicked() {
        on_click();
    }
}
