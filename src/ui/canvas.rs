use crate::app::{CanvasFilter, SyncStatus, WorkLoggerApp};
use crate::engine::ArrangeOp;
use crate::model::{format_hms, ProjectCard};
use crate::ui::theme::{bold, mix_color, ButtonFx, overlay, paint_pencil_icon, parse_hex_color, Palette};
use chrono::Utc;
use eframe::egui::{
    self,
    text::{LayoutJob, TextFormat, TextWrapping},
    Color32, CornerRadius, CursorIcon, FontId, Id, Key, PointerButton, Pos2, Rect, RichText, Sense,
    Shadow, Stroke, StrokeKind, Vec2,
};

pub const CARD_WORLD_WIDTH: f32 = 316.0;
pub const CARD_WORLD_HEIGHT_NORMAL: f32 = 250.0;
const CARD_WORLD_HEIGHT_EDITING: f32 = 300.0;
const MEMO_PICKED: &str = "memo_suggestion_picked";
const GRID_WORLD_STEP: f32 = 28.0;
const SNAP_WORLD_STEP: f32 = 20.0;
const MIN_ZOOM: f32 = 0.35;
const MAX_ZOOM: f32 = 2.20;

enum CardAction {
    ToggleTimer(String),
    StopTimer(String),
    /// Plain click selects only this box; Shift/Cmd-click toggles it in the selection.
    SelectCard(String, bool),
    StartEditDesc(String, String),
    CancelEditDesc,
    SaveDescTypo(String, String),
    SaveDescSplit(String, String),
    OpenHistory(String),
    EditCardModal(String),
    DuplicateCard(String),
    ArchiveCard(String),
}

struct CardDrag {
    id: String,
    delta: Vec2,
    started: bool,
    stopped: bool,
}

pub fn render_canvas_view(ctx: &egui::Context, app: &mut WorkLoggerApp, pal: Palette) {
    // 1. Utility bar: quiet filter chips + canvas tools
    egui::TopBottomPanel::top("canvas_utility_strip")
        .exact_height(46.0)
        .show_separator_line(false)
        .frame(
            egui::Frame::new()
                .fill(pal.bg_canvas)
                .inner_margin(egui::Margin::symmetric(16, 0)),
        )
        .show(ctx, |ui| {
            let strip_rect = ui.max_rect();
            ui.painter().hline(
                ctx.screen_rect().x_range(),
                strip_rect.max.y - 0.5,
                Stroke::new(1.0_f32, pal.border),
            );

            let active_cards: Vec<&ProjectCard> =
                app.engine.cards.iter().filter(|c| !c.archived).collect();
            let all_n = active_cards.len();
            let running_n = active_cards
                .iter()
                .filter(|c| app.engine.is_card_running(&c.id))
                .count();
            let billable_n = active_cards.iter().filter(|c| c.billable).count();
            let nonbillable_n = active_cards.iter().filter(|c| !c.billable).count();

            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                filter_pill(ui, "All", all_n, app.canvas_filter == CanvasFilter::All, pal, || {
                    app.canvas_filter = CanvasFilter::All
                });
                filter_pill(
                    ui,
                    "Running",
                    running_n,
                    app.canvas_filter == CanvasFilter::Running,
                    pal,
                    || app.canvas_filter = CanvasFilter::Running,
                );
                filter_pill(
                    ui,
                    "Billable",
                    billable_n,
                    app.canvas_filter == CanvasFilter::Billable,
                    pal,
                    || app.canvas_filter = CanvasFilter::Billable,
                );
                filter_pill(
                    ui,
                    "Learning / Internal",
                    nonbillable_n,
                    app.canvas_filter == CanvasFilter::NonBillable,
                    pal,
                    || app.canvas_filter = CanvasFilter::NonBillable,
                );

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    // Sync state at a glance; click to publish and fetch right now
                    let status = app.sync_status();
                    let (label, dot) = match &status {
                        SyncStatus::Off => ("Sync: off".to_string(), pal.text_muted),
                        SyncStatus::Syncing => ("Syncing…".to_string(), pal.warning),
                        SyncStatus::NotResponding => ("Sync: waiting".to_string(), pal.warning),
                        SyncStatus::Problem(_) => ("Sync: problem".to_string(), pal.danger),
                        SyncStatus::Synced(_) => {
                            let folder = app
                                .config
                                .sync_dir
                                .as_deref()
                                .and_then(|d| d.file_name())
                                .and_then(|s| s.to_str())
                                .unwrap_or("on");
                            (format!("Sync: {folder}"), pal.running_green)
                        }
                    };
                    let hint = if status == SyncStatus::Off {
                        "Click to choose a sync folder in Settings"
                    } else {
                        "Click to sync now"
                    };
                    if ghost_button(ui, &label, Some(dot), pal)
                        .on_hover_text(format!("{}\n{hint}", app.sync_status_text()))
                        .clicked()
                    {
                        if status == SyncStatus::Off {
                            app.open_settings_modal();
                        } else {
                            app.sync_now();
                        }
                    }

                    let (sep_rect, _) = ui.allocate_exact_size(Vec2::new(9.0, 18.0), Sense::hover());
                    ui.painter().vline(
                        sep_rect.center().x,
                        sep_rect.y_range(),
                        Stroke::new(1.0_f32, pal.border),
                    );

                    let archived_n = app.engine.cards.iter().filter(|c| c.archived).count();
                    if archived_n > 0
                        && ghost_button(ui, &format!("Archived ({archived_n})"), None, pal)
                            .on_hover_text("View and restore archived boxes")
                            .clicked()
                    {
                        app.archived_modal_open = true;
                    }

                    if ghost_button(ui, "Tidy up", None, pal)
                        .on_hover_text("Arrange all cards in a clean grid and fit view")
                        .clicked()
                    {
                        app.tidy_canvas_layout();
                    }

                    if ui
                        .checkbox(
                            &mut app.config.snap_to_grid,
                            RichText::new("Snap to grid")
                                .size(12.5)
                                .color(pal.text_secondary),
                        )
                        .changed()
                    {
                        app.save_config();
                    }
                });
            });
        });

    // 2. Main Infinite Spatial Canvas
    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(pal.bg_canvas))
        .show(ctx, |ui| {
            let canvas_rect = ui.available_rect_before_wrap();
            app.last_canvas_rect = canvas_rect;

            // Handle keyboard zoom shortcuts when no text field is focused
            if !ctx.wants_keyboard_input() {
                let (zoom_in, zoom_out, fit) = ctx.input(|i| {
                    (
                        i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals),
                        i.key_pressed(Key::Minus),
                        i.key_pressed(Key::Num0),
                    )
                });
                if zoom_in {
                    app.zoom_around_point(
                        app.config.zoom * 1.15,
                        canvas_rect.center(),
                        canvas_rect,
                    );
                } else if zoom_out {
                    app.zoom_around_point(
                        app.config.zoom / 1.15,
                        canvas_rect.center(),
                        canvas_rect,
                    );
                } else if fit {
                    app.fit_canvas_to_cards();
                }
            }

            // Paint subtle refined dot-grid synced smoothly to pan & zoom
            paint_dot_grid(
                ui.painter_at(canvas_rect),
                canvas_rect,
                app.pan(),
                app.config.zoom,
                pal,
            );

            // Background interaction (allocated BEFORE cards so cards take priority on top)
            let bg_resp = ui.interact(
                canvas_rect,
                Id::new("spatial_canvas_bg"),
                Sense::click_and_drag(),
            );

            let space_held = !ctx.wants_keyboard_input() && ctx.input(|i| i.key_down(Key::Space));
            let middle_drag = ctx.input(|i| i.pointer.button_down(PointerButton::Middle));
            let pointer_pos = ctx.input(|i| i.pointer.hover_pos());
            let pointer_in_canvas = pointer_pos.is_some_and(|p| canvas_rect.contains(p));
            // Pointer over the canvas layer itself (not over a menu, HUD or modal)
            let pointer_on_canvas = ui.rect_contains_pointer(canvas_rect);
            let additive_mod = ctx.input(|i| i.modifiers.shift || i.modifiers.command);

            // Scroll pans (two-finger trackpad / wheel); pinch or Cmd+scroll zooms at the cursor
            if pointer_on_canvas {
                let (pinch_delta, scroll) = ctx.input(|i| (i.zoom_delta(), i.smooth_scroll_delta));
                let focus = pointer_pos.unwrap_or(canvas_rect.center());
                if (pinch_delta - 1.0).abs() > 0.001 {
                    if app.editing_desc_card_id.is_none() {
                        app.zoom_around_point(app.config.zoom * pinch_delta, focus, canvas_rect);
                    }
                } else if scroll.length_sq() > 0.01 {
                    app.config.pan_x += scroll.x;
                    app.config.pan_y += scroll.y;
                    app.viewport_dirty = true;
                }
            }

            // Hand-panning: middle-mouse drag or Space+drag anywhere on the canvas
            let panning_by_override = pointer_in_canvas
                && (middle_drag || (space_held && ctx.input(|i| i.pointer.primary_down())));
            if panning_by_override {
                let delta = ctx.input(|i| i.pointer.delta());
                app.config.pan_x += delta.x;
                app.config.pan_y += delta.y;
                app.viewport_dirty = true;
                ctx.set_cursor_icon(CursorIcon::Grabbing);
            } else if space_held && pointer_in_canvas {
                ctx.set_cursor_icon(CursorIcon::Grab);
            }

            // Selection box: primary-drag on empty canvas
            if bg_resp.drag_started_by(PointerButton::Primary) && !space_held && !middle_drag {
                if let Some(origin) = ctx.input(|i| i.pointer.press_origin()) {
                    app.marquee = Some((origin, additive_mod));
                    app.editing_desc_card_id = None;
                }
            }
            let marquee_rect = app.marquee.map(|(origin, _)| {
                let cur = ctx
                    .input(|i| i.pointer.interact_pos())
                    .unwrap_or(origin)
                    .clamp(canvas_rect.min, canvas_rect.max);
                Rect::from_two_pos(origin, cur)
            });
            let marquee_finished = app.marquee.is_some()
                && (bg_resp.drag_stopped() || !ctx.input(|i| i.pointer.primary_down()));

            if bg_resp.clicked() {
                app.editing_desc_card_id = None;
                // A click on empty canvas slides the session drawer closed
                if app.history_drawer_card_id.take().is_some() {
                    app.editing_session_id = None;
                }
                if !additive_mod {
                    app.selected_cards.clear();
                }
            }

            // Keyboard: Esc clears the selection, Cmd+A selects every visible box
            let (esc, select_all) = if ctx.wants_keyboard_input() {
                (false, false)
            } else {
                ctx.input(|i| {
                    (
                        i.key_pressed(Key::Escape),
                        i.modifiers.command && i.key_pressed(Key::A),
                    )
                })
            };
            if esc {
                app.selected_cards.clear();
                app.marquee = None;
            }

            // Prepare visible cards sorted by z_index ascending
            let mut visible_ids: Vec<(String, u32)> = app
                .engine
                .cards
                .iter()
                .filter(|c| !c.archived)
                .filter(|c| match app.canvas_filter {
                    CanvasFilter::All => true,
                    CanvasFilter::Running => app.engine.is_card_running(&c.id),
                    CanvasFilter::Billable => c.billable,
                    CanvasFilter::NonBillable => !c.billable,
                })
                .map(|c| (c.id.clone(), c.z_index))
                .collect();
            visible_ids.sort_by_key(|(_, z)| *z);
            if select_all {
                app.selected_cards = visible_ids.iter().map(|(id, _)| id.clone()).collect();
            }
            // Never act on selected boxes that are archived or hidden by the filter
            app.selected_cards
                .retain(|id| visible_ids.iter().any(|(v, _)| v == id));

            if visible_ids.is_empty() {
                let painter = ui.painter_at(canvas_rect);
                painter.text(
                    canvas_rect.center() - Vec2::new(0.0, 12.0),
                    egui::Align2::CENTER_CENTER,
                    "Nothing here yet",
                    FontId::new(17.0, bold()),
                    pal.text_primary,
                );
                painter.text(
                    canvas_rect.center() + Vec2::new(0.0, 14.0),
                    egui::Align2::CENTER_CENTER,
                    "No boxes match this filter. Use \"+ New client\" to add one.",
                    FontId::proportional(13.5),
                    pal.text_muted,
                );
            }

            let now = Utc::now();
            let zoom = app.config.zoom;
            let pan = app.pan();
            let mut actions: Vec<CardAction> = Vec::new();
            let mut card_drag: Option<CardDrag> = None;
            let mut marquee_hits: Vec<String> = Vec::new();
            let selection_n = app.selected_cards.len();

            for (card_id, _) in visible_ids {
                let Some(card) = app.engine.cards.iter().find(|c| c.id == card_id).cloned() else {
                    continue;
                };
                let is_editing = app.editing_desc_card_id.as_deref() == Some(card.id.as_str());
                let is_running = app.engine.is_card_running(&card.id);
                let has_session = app.engine.active_timers.contains_key(&card.id);
                let current_secs = app.engine.current_session_secs(&card.id, now);
                let today_secs = app.engine.card_today_secs(&card.id, now);
                let session_count = app.engine.card_today_session_count(&card.id, now);
                let remote_device = app.engine.remote_active.get(&card.id).cloned();

                let world_h = if is_editing {
                    CARD_WORLD_HEIGHT_EDITING
                } else {
                    CARD_WORLD_HEIGHT_NORMAL
                };
                let top_left = Pos2::new(
                    canvas_rect.min.x + card.x * zoom + pan.x,
                    canvas_rect.min.y + card.y * zoom + pan.y,
                );
                let card_rect = Rect::from_min_size(
                    top_left,
                    Vec2::new(CARD_WORLD_WIDTH * zoom, world_h * zoom),
                );

                if !card_rect.intersects(canvas_rect.expand(40.0)) {
                    continue;
                }

                let in_marquee = marquee_rect.is_some_and(|m| m.intersects(card_rect));
                if in_marquee {
                    marquee_hits.push(card.id.clone());
                }
                let is_selected = in_marquee || app.selected_cards.contains(&card.id);

                render_sticky_card(
                    ui,
                    canvas_rect,
                    card_rect,
                    zoom,
                    &card,
                    is_running,
                    has_session,
                    current_secs,
                    today_secs,
                    session_count,
                    remote_device.as_deref(),
                    is_editing,
                    &mut app.editing_desc_draft,
                    &app.config.currency_symbol,
                    pal,
                    &mut actions,
                    &mut card_drag,
                    space_held,
                    is_selected,
                    selection_n,
                );
                if is_editing {
                    memo_suggestions(ui.ctx(), app, &card, card_rect, zoom, pal);
                }
            }

            // Selection box: paint on top of the cards, commit when released
            if let Some(m) = marquee_rect {
                let painter = ui.painter_at(canvas_rect);
                painter.rect_filled(m, CornerRadius::same(3), overlay(pal.primary, 0.10));
                painter.rect_stroke(
                    m,
                    CornerRadius::same(3),
                    Stroke::new(1.0_f32, overlay(pal.primary, 0.85)),
                    StrokeKind::Inside,
                );
            }
            if marquee_finished {
                let additive = app.marquee.map(|(_, a)| a).unwrap_or(false);
                if !additive {
                    app.selected_cards.clear();
                }
                app.selected_cards.extend(marquee_hits);
                app.marquee = None;
            }

            // Apply card drag motion in world coordinates. Dragging a selected box moves
            // the whole selection; dragging any other box selects and moves just that one.
            if let Some(drag) = card_drag {
                if drag.started && !app.selected_cards.contains(&drag.id) {
                    if !additive_mod {
                        app.selected_cards.clear();
                    }
                    app.selected_cards.insert(drag.id.clone());
                }
                let group: Vec<String> = if app.selected_cards.contains(&drag.id) {
                    app.selected_cards.iter().cloned().collect()
                } else {
                    vec![drag.id.clone()]
                };

                if drag.started {
                    // Lift the group above its neighbours, keeping its internal stacking order
                    let mut order: Vec<(String, u32)> = app
                        .engine
                        .cards
                        .iter()
                        .filter(|c| group.contains(&c.id))
                        .map(|c| (c.id.clone(), c.z_index))
                        .collect();
                    order.sort_by_key(|(_, z)| *z);
                    for (id, _) in order {
                        app.engine.bring_to_front(&id);
                    }
                }

                let mut delta_world = drag.delta / zoom;
                if drag.stopped && app.config.snap_to_grid {
                    // Snap the grabbed box and shift the rest by the same amount,
                    // so the group keeps its exact arrangement.
                    if let Some(c) = app.engine.cards.iter().find(|c| c.id == drag.id) {
                        let (x, y) = (c.x + delta_world.x, c.y + delta_world.y);
                        delta_world += Vec2::new(
                            (x / SNAP_WORLD_STEP).round() * SNAP_WORLD_STEP - x,
                            (y / SNAP_WORLD_STEP).round() * SNAP_WORLD_STEP - y,
                        );
                    }
                }
                if delta_world != Vec2::ZERO || drag.stopped {
                    let now = Utc::now();
                    for card in app.engine.cards.iter_mut().filter(|c| group.contains(&c.id)) {
                        card.x += delta_world.x;
                        card.y += delta_world.y;
                        card.updated_at = now;
                    }
                }
                if drag.stopped {
                    app.save_workspace();
                }
            }

            // Execute deferred card actions
            for act in actions {
                match act {
                    CardAction::ToggleTimer(id) => app.toggle_card_timer(&id),
                    CardAction::StopTimer(id) => app.stop_card_timer(&id),
                    CardAction::SelectCard(id, additive) => {
                        if additive {
                            if !app.selected_cards.remove(&id) {
                                app.selected_cards.insert(id.clone());
                            }
                        } else {
                            app.selected_cards.clear();
                            app.selected_cards.insert(id.clone());
                        }
                        app.engine.bring_to_front(&id);
                    }
                    CardAction::StartEditDesc(id, current) => {
                        // The editor makes the card taller: lift it above neighbours
                        app.engine.bring_to_front(&id);
                        app.editing_desc_card_id = Some(id);
                        app.editing_desc_draft = current;
                    }
                    CardAction::CancelEditDesc => {
                        app.editing_desc_card_id = None;
                    }
                    CardAction::SaveDescTypo(id, new_text) => {
                        app.fix_card_typo(&id, new_text);
                        app.editing_desc_card_id = None;
                    }
                    CardAction::SaveDescSplit(id, new_text) => {
                        app.switch_card_task(&id, new_text);
                        app.editing_desc_card_id = None;
                    }
                    CardAction::OpenHistory(id) => {
                        app.history_drawer_card_id = Some(id);
                        app.manual_desc_draft.clear();
                        app.manual_dur_draft = "30".to_string();
                    }
                    CardAction::EditCardModal(id) => {
                        app.open_edit_client_modal(&id);
                    }
                    CardAction::DuplicateCard(id) => {
                        app.duplicate_card(&id);
                    }
                    CardAction::ArchiveCard(id) => {
                        app.archive_card(&id);
                    }
                }
            }

            render_canvas_hud(ctx, canvas_rect, app, pal);
        });
}

pub(crate) fn paint_dot_grid(painter: egui::Painter, rect: Rect, pan: Vec2, zoom: f32, pal: Palette) {
    // Keep dots whisper-quiet and airy; gently double stride when zoomed far out
    let mut step = GRID_WORLD_STEP * zoom;
    let mut fade = 1.0_f32;
    if step < 16.0 {
        step *= 2.0;
        fade = 0.7;
    }
    let dot_alpha = ((pal.dot_grid.a() as f32) * fade).round() as u8;
    let dot_color = Color32::from_rgba_unmultiplied(
        pal.dot_grid.r(),
        pal.dot_grid.g(),
        pal.dot_grid.b(),
        dot_alpha,
    );

    let offset_x = pan.x.rem_euclid(step);
    let offset_y = pan.y.rem_euclid(step);
    let radius = (1.05 * zoom).clamp(0.75, 1.45);

    let mut x = rect.min.x + offset_x;
    while x <= rect.max.x {
        let mut y = rect.min.y + offset_y;
        while y <= rect.max.y {
            painter.circle_filled(Pos2::new(x, y), radius, dot_color);
            y += step;
        }
        x += step;
    }
}

/// Lays out `text` clamped to `max_rows` lines with a trailing ellipsis.
fn clamped_galley(
    painter: &egui::Painter,
    text: &str,
    font_id: FontId,
    color: Color32,
    max_width: f32,
    max_rows: usize,
) -> std::sync::Arc<egui::Galley> {
    let mut job = LayoutJob::single_section(
        text.to_owned(),
        TextFormat {
            font_id,
            color,
            ..Default::default()
        },
    );
    job.wrap = TextWrapping {
        max_width,
        max_rows,
        break_anywhere: false,
        overflow_character: Some('…'),
    };
    painter.layout_job(job)
}

#[allow(clippy::too_many_arguments)]
fn render_sticky_card(
    ui: &mut egui::Ui,
    canvas_rect: Rect,
    card_rect: Rect,
    zoom: f32,
    card: &ProjectCard,
    is_running: bool,
    has_session: bool,
    current_secs: u64,
    today_secs: u64,
    session_count: usize,
    remote_device: Option<&str>,
    is_editing: bool,
    desc_draft: &mut String,
    currency: &str,
    pal: Palette,
    actions: &mut Vec<CardAction>,
    card_drag: &mut Option<CardDrag>,
    space_held: bool,
    is_selected: bool,
    selection_n: usize,
) {
    let z = zoom;
    // Running on another Mac: read-only here, so the box is drawn grey and
    // doesn't light up under the pointer.
    let locked = remote_device.is_some() && !is_running;
    let accent = if locked {
        pal.border_strong
    } else {
        parse_hex_color(&card.color_hex)
    };
    let title_color = if locked { pal.text_muted } else { pal.text_primary };
    let hovered_card = !locked
        && ui
            .ctx()
            .input(|i| i.pointer.hover_pos().is_some_and(|p| card_rect.contains(p)));

    let card_radius = CornerRadius::same((14.0 * z).clamp(6.0, 24.0) as u8);
    let painter = ui.painter_at(canvas_rect);

    // ---- Elevation: soft ambient shadow, plus a green glow while running ----
    painter.add(
        Shadow {
            offset: [0, (8.0 * z).clamp(2.0, 16.0) as i8],
            blur: (28.0 * z).clamp(8.0, 60.0) as u8,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(0, 0, 0, if pal.is_dark { 90 } else { 22 }),
        }
        .as_shape(card_rect, card_radius),
    );
    if is_running {
        let g = pal.running_green;
        painter.add(
            Shadow {
                offset: [0, 0],
                blur: (26.0 * z).clamp(8.0, 56.0) as u8,
                spread: 0,
                color: overlay(g, 0.28),
            }
            .as_shape(card_rect, card_radius),
        );
    }

    painter.rect_filled(card_rect, card_radius, pal.card_fill(accent));
    painter.rect_stroke(
        card_rect,
        card_radius,
        Stroke::new(
            if is_running {
                (1.6 * z).clamp(1.0, 2.6)
            } else {
                (1.0 * z).clamp(0.8, 1.6)
            },
            pal.card_border(accent, is_running, hovered_card),
        ),
        StrokeKind::Inside,
    );

    // Selection ring: a crisp primary outline floating just outside the card
    if is_selected {
        let gap = (4.0 * z).clamp(3.0, 6.0);
        painter.rect_stroke(
            card_rect.expand(gap),
            CornerRadius::same(card_radius.nw.saturating_add(gap as u8)),
            Stroke::new(2.0_f32, pal.primary),
            StrokeKind::Outside,
        );
        if selection_n > 1 {
            // Tinted wash so a multi-selection reads as one group
            painter.rect_filled(card_rect, card_radius, overlay(pal.primary, 0.05));
        }
    }

    let pad = 16.0 * z;
    let inner_rect = card_rect.shrink(pad);

    let mut child = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(inner_rect)
            .layout(egui::Layout::top_down(egui::Align::LEFT)),
    );
    child.set_clip_rect(card_rect.intersect(canvas_rect));
    child.spacing_mut().item_spacing = Vec2::new(6.0 * z, 10.0 * z);

    // Whole-card move surface, registered before the card's own widgets so buttons,
    // the timer and the description editor stay on top and keep their clicks.
    let drag_resp = child.interact(
        card_rect,
        Id::new(("card_drag", &card.id)),
        Sense::click_and_drag(),
    );

    // ---- 1. HEADER: accent dot + title + client/rate, overflow menu ----
    let header_h = 38.0 * z;
    let (header_rect, _) =
        child.allocate_exact_size(Vec2::new(inner_rect.width(), header_h), Sense::hover());

    let menu_size = 28.0 * z;
    let grab_rect = Rect::from_min_max(
        card_rect.min,
        Pos2::new(header_rect.max.x - menu_size - 2.0 * z, header_rect.max.y),
    );
    let over_grab = drag_resp
        .hover_pos()
        .is_some_and(|p| grab_rect.contains(p));

    if !space_held {
        if drag_resp.drag_started_by(PointerButton::Primary) {
            *card_drag = Some(CardDrag {
                id: card.id.clone(),
                delta: child.ctx().input(|i| i.pointer.delta()),
                started: true,
                stopped: false,
            });
        } else if drag_resp.dragged_by(PointerButton::Primary) {
            child.ctx().set_cursor_icon(CursorIcon::Grabbing);
            *card_drag = Some(CardDrag {
                id: card.id.clone(),
                delta: child.ctx().input(|i| i.pointer.delta()),
                started: false,
                stopped: false,
            });
        } else if drag_resp.drag_stopped_by(PointerButton::Primary) {
            *card_drag = Some(CardDrag {
                id: card.id.clone(),
                delta: Vec2::ZERO,
                started: false,
                stopped: true,
            });
        } else if drag_resp.clicked() {
            let additive = child
                .ctx()
                .input(|i| i.modifiers.shift || i.modifiers.command);
            actions.push(CardAction::SelectCard(card.id.clone(), additive));
        } else if over_grab {
            child.ctx().set_cursor_icon(CursorIcon::Grab);
        }
    }

    // Drag handle hint: a short row of dots on the top edge, only on hover
    if hovered_card {
        let handle_c = Pos2::new(card_rect.center().x, card_rect.min.y + 7.0 * z);
        let handle_col = if over_grab {
            pal.text_secondary
        } else {
            pal.border_strong
        };
        for i in -2..=2 {
            painter.circle_filled(
                handle_c + Vec2::new(i as f32 * 5.0 * z, 0.0),
                (1.3 * z).clamp(0.8, 2.2),
                handle_col,
            );
        }
    }

    // Before the title: the box icon when one is set, otherwise an accent dot
    // tying the card to its client color.
    let dot_c = Pos2::new(header_rect.min.x + 4.5 * z, header_rect.min.y + 10.5 * z);
    let icon_side = 20.0 * z;
    let icon_slot = Rect::from_min_size(
        Pos2::new(header_rect.min.x, dot_c.y - icon_side * 0.5),
        Vec2::splat(icon_side),
    );
    let icon_tint = if locked {
        Color32::from_white_alpha(110)
    } else {
        Color32::WHITE
    };
    let has_icon = card
        .icon
        .as_deref()
        .is_some_and(|b64| crate::icon::paint_icon(&child, b64, icon_slot, icon_tint));
    if !has_icon {
        painter.circle_filled(dot_c, 4.5 * z, accent);
    }

    let text_x = header_rect.min.x + if has_icon { 27.0 * z } else { 17.0 * z };
    let title_max_w = (grab_rect.max.x - text_x - 2.0 * z).max(20.0);
    let title_galley = clamped_galley(
        &painter,
        &card.title,
        FontId::new((15.5 * z).clamp(8.0, 30.0), bold()),
        title_color,
        title_max_w,
        1,
    );
    painter.galley(
        Pos2::new(text_x, dot_c.y - title_galley.size().y * 0.5),
        title_galley,
        title_color,
    );

    let sub_text = if card.billable {
        if card.client.trim().is_empty() {
            format!("{}{:.0}/h", currency, card.hourly_rate)
        } else {
            format!("{}  ·  {}{:.0}/h", card.client, currency, card.hourly_rate)
        }
    } else if card.client.trim().is_empty() {
        "Non-billable".to_string()
    } else {
        format!("{}  ·  Non-billable", card.client)
    };
    let sub_galley = clamped_galley(
        &painter,
        &sub_text,
        FontId::proportional((12.5 * z).clamp(7.5, 22.0)),
        pal.text_muted,
        title_max_w,
        1,
    );
    painter.galley(
        Pos2::new(text_x, header_rect.min.y + 22.0 * z),
        sub_galley,
        pal.text_muted,
    );

    // Overflow menu: painted horizontal "…" ghost button + popup
    let menu_rect = Rect::from_min_size(
        Pos2::new(header_rect.max.x - menu_size + 4.0 * z, header_rect.min.y - 4.0 * z),
        Vec2::splat(menu_size),
    );
    let menu_resp = child.interact(menu_rect, Id::new(("card_menu", &card.id)), Sense::click());
    let popup_id = Id::new(("card_menu_popup", &card.id));
    let menu_open = child.memory(|m| m.is_popup_open(popup_id));
    if (menu_resp.hovered() || menu_open) && !space_held {
        painter.rect_filled(
            menu_rect,
            CornerRadius::same((7.0 * z).clamp(3.0, 12.0) as u8),
            pal.hover_fill(),
        );
        child.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let dots_col = if menu_resp.hovered() || menu_open {
        pal.text_primary
    } else {
        pal.text_muted
    };
    for i in -1..=1 {
        painter.circle_filled(
            menu_rect.center() + Vec2::new(i as f32 * 4.6 * z, 0.0),
            (1.6 * z).clamp(0.9, 2.8),
            dots_col,
        );
    }
    // Toggle the menu, but ignore a close-click within 0.5s of opening so an
    // accidental double-click doesn't open-then-immediately-close it.
    if menu_resp.clicked() && !space_held {
        let now_t = child.input(|i| i.time);
        let opened_at_id = popup_id.with("opened_at");
        if menu_open {
            let opened_at: f64 = child.data(|d| d.get_temp(opened_at_id)).unwrap_or(0.0);
            if now_t - opened_at > 0.5 {
                child.memory_mut(|m| m.close_popup());
            }
        } else {
            child.memory_mut(|m| m.open_popup(popup_id));
            child.data_mut(|d| d.insert_temp(opened_at_id, now_t));
        }
    }

    egui::popup_below_widget(
        &child,
        popup_id,
        &menu_resp,
        egui::PopupCloseBehavior::CloseOnClick,
        |ui| {
            ui.set_min_width(200.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            let history_label = format!("Session history  ({session_count} today)");
            if menu_item(ui, &history_label, pal.text_primary, pal).clicked() {
                actions.push(CardAction::OpenHistory(card.id.clone()));
            }
            if menu_item(ui, "Edit client, rate & color", pal.text_primary, pal).clicked() {
                actions.push(CardAction::EditCardModal(card.id.clone()));
            }
            if menu_item(ui, "Duplicate", pal.text_primary, pal).clicked() {
                actions.push(CardAction::DuplicateCard(card.id.clone()));
            }
            ui.add_space(2.0);
            let (sep, _) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 5.0), Sense::hover());
            ui.painter()
                .hline(sep.x_range(), sep.center().y, Stroke::new(1.0_f32, pal.border));
            if menu_item(ui, "Archive box", pal.danger, pal).clicked() {
                actions.push(CardAction::ArchiveCard(card.id.clone()));
            }
        },
    );

    // ---- 2. TIMER PAD: the whole strip is the start/stop button ----
    let timer_h = 72.0 * z;
    let (timer_rect, timer_resp) =
        child.allocate_exact_size(Vec2::new(inner_rect.width(), timer_h), Sense::click());
    // Stop sits on top of the pad's right end, only while a session is open
    let stop_size = 30.0 * z;
    let stop_rect = Rect::from_center_size(
        Pos2::new(
            timer_rect.max.x - 12.0 * z - stop_size * 0.5,
            timer_rect.center().y,
        ),
        Vec2::splat(stop_size),
    );
    let stop_resp = has_session.then(|| {
        child
            .interact(stop_rect, Id::new(("card_stop", &card.id)), Sense::click())
            .on_hover_text("Stop: save this session to history and reset the timer")
    });
    let stop_hovered = stop_resp.as_ref().is_some_and(|r| r.hovered()) && !space_held;
    let stop_clicked = stop_resp.as_ref().is_some_and(|r| r.clicked()) && !space_held;

    let timer_hovered = timer_resp.hovered() && !space_held && !locked && !stop_hovered;
    if timer_hovered || stop_hovered {
        child.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if stop_clicked {
        actions.push(CardAction::StopTimer(card.id.clone()));
    } else if timer_resp.clicked() && !timer_resp.double_clicked() && !space_held {
        // A double-click counts once, so it can't start-then-immediately-pause.
        // A locked box still takes the click, to say why nothing happens.
        actions.push(CardAction::ToggleTimer(card.id.clone()));
    }
    if let (true, Some(dev)) = (locked, remote_device) {
        timer_resp.on_hover_text(format!(
            "Locked: this box's timer is running on {dev}. It unlocks when that timer \
             stops, or after 5 minutes without an update from that Mac."
        ));
    }

    let pad_radius = CornerRadius::same((11.0 * z).clamp(4.0, 20.0) as u8);
    let pad_fill = if is_running {
        let base = pal.card_fill(accent);
        mix_color(base, pal.running_green, if timer_hovered { 0.20 } else { 0.13 })
    } else if timer_hovered {
        mix_color(pal.card_fill(accent), pal.text_primary, if pal.is_dark { 0.07 } else { 0.05 })
    } else {
        mix_color(pal.card_fill(accent), pal.text_primary, if pal.is_dark { 0.035 } else { 0.03 })
    };
    painter.rect_filled(timer_rect, pad_radius, pad_fill);

    // Play / pause disc
    let circle_r = 21.0 * z;
    let circle_center = Pos2::new(
        timer_rect.min.x + 14.0 * z + circle_r,
        timer_rect.center().y,
    );
    let (circle_fill, icon_color) = if is_running || timer_hovered {
        (pal.running_green, Color32::WHITE)
    } else {
        (
            mix_color(pal.card_fill(accent), pal.text_primary, if pal.is_dark { 0.14 } else { 0.10 }),
            pal.text_primary,
        )
    };
    painter.circle_filled(circle_center, circle_r, circle_fill);

    if is_running {
        let bar_w = 4.5 * z;
        let bar_h = 15.0 * z;
        let gap = 3.2 * z;
        let bar_radius = CornerRadius::same((1.5 * z).clamp(1.0, 4.0) as u8);
        for dir in [-1.0_f32, 1.0] {
            let bar = Rect::from_center_size(
                circle_center + Vec2::new(dir * (gap + bar_w * 0.5), 0.0),
                Vec2::new(bar_w, bar_h),
            );
            painter.rect_filled(bar, bar_radius, icon_color);
        }
    } else {
        let s = 8.0 * z;
        let offset_x = 1.8 * z;
        let pts = vec![
            circle_center + Vec2::new(-s * 0.62 + offset_x, -s),
            circle_center + Vec2::new(s * 1.0 + offset_x, 0.0),
            circle_center + Vec2::new(-s * 0.62 + offset_x, s),
        ];
        painter.add(egui::Shape::convex_polygon(pts, icon_color, Stroke::NONE));
    }

    // Digits + state hint
    let digits_x = circle_center.x + circle_r + 14.0 * z;
    let digits_color = if locked {
        pal.text_muted
    } else if is_running || timer_hovered || current_secs > 0 {
        pal.text_primary
    } else {
        pal.text_muted
    };
    painter.text(
        Pos2::new(digits_x, timer_rect.center().y - 9.0 * z),
        egui::Align2::LEFT_CENTER,
        format_hms(current_secs),
        FontId::monospace((27.0 * z).clamp(11.0, 50.0)),
        digits_color,
    );

    let (hint_text, hint_color) = if stop_hovered {
        ("Click to stop and log".to_string(), pal.text_secondary)
    } else if is_running {
        if timer_hovered {
            ("Click to pause".to_string(), pal.text_secondary)
        } else {
            ("Recording".to_string(), pal.running_green)
        }
    } else if let Some(dev) = remote_device {
        // Its timer is running on another Mac: read-only here until that stops
        (format!("Locked · {dev}"), pal.warning)
    } else if timer_hovered {
        (
            if current_secs > 0 { "Click to resume" } else { "Click to start" }.to_string(),
            pal.running_green,
        )
    } else if current_secs > 0 {
        ("Paused".to_string(), pal.warning)
    } else {
        ("Ready".to_string(), pal.text_muted)
    };
    // Clamped so a long Mac name ends in "…" instead of running off the pad
    let hint_right = if has_session {
        stop_rect.min.x - 6.0 * z
    } else {
        timer_rect.max.x - 10.0 * z
    };
    let hint_galley = clamped_galley(
        &painter,
        &hint_text,
        FontId::proportional((12.0 * z).clamp(7.5, 22.0)),
        hint_color,
        (hint_right - digits_x - 1.0 * z).max(20.0),
        1,
    );
    painter.galley(
        Pos2::new(
            digits_x + 1.0 * z,
            timer_rect.center().y + 15.0 * z - hint_galley.size().y * 0.5,
        ),
        hint_galley,
        hint_color,
    );

    if has_session {
        let stop_radius = CornerRadius::same((8.0 * z).clamp(3.0, 14.0) as u8);
        let (stop_fill, stop_icon) = if stop_hovered {
            (pal.danger, Color32::WHITE)
        } else {
            (
                mix_color(pal.card_fill(accent), pal.text_primary, if pal.is_dark { 0.14 } else { 0.10 }),
                pal.text_secondary,
            )
        };
        painter.rect_filled(stop_rect, stop_radius, stop_fill);
        painter.rect_filled(
            Rect::from_center_size(stop_rect.center(), Vec2::splat(10.0 * z)),
            CornerRadius::same((2.0 * z).clamp(1.0, 4.0) as u8),
            stop_icon,
        );
    }

    // ---- 3. WORK DESCRIPTION (inline edit + task-switch auto-split) ----
    let small_btn_font = (12.0 * z).clamp(9.0, 16.0);
    let small_btn_h = (26.0 * z).clamp(20.0, 34.0);
    if is_editing {
        egui::Frame::new()
            .fill(pal.bg_input)
            .stroke(Stroke::new(1.2_f32, pal.primary))
            .corner_radius(CornerRadius::same((10.0 * z).clamp(4.0, 18.0) as u8))
            .inner_margin(egui::Margin::same((8.0 * z).clamp(4.0, 14.0) as i8))
            .show(&mut child, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0 * z;
                let edit_resp = ui.add(
                    egui::TextEdit::multiline(desc_draft)
                        .desired_rows(2)
                        .frame(false)
                        .desired_width(f32::INFINITY)
                        .hint_text("What are you working on now?")
                        .font(FontId::proportional((13.0 * z).clamp(9.5, 22.0))),
                );
                if !edit_resp.has_focus() && !ui.ctx().memory(|m| m.focused().is_some()) {
                    edit_resp.request_focus();
                }
                // A memo was just picked from "Recent memos": put the cursor after it
                if ui
                    .ctx()
                    .data_mut(|d| d.remove_temp::<bool>(Id::new(MEMO_PICKED)))
                    .unwrap_or(false)
                {
                    if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), edit_resp.id) {
                        let end = egui::text::CCursor::new(desc_draft.chars().count());
                        state
                            .cursor
                            .set_char_range(Some(egui::text::CCursorRange::one(end)));
                        state.store(ui.ctx(), edit_resp.id);
                    }
                    edit_resp.request_focus();
                }
                let cmd_enter = ui.input(|i| {
                    (i.modifiers.command || i.modifiers.ctrl) && i.key_pressed(Key::Enter)
                });
                let esc = ui.input(|i| i.key_pressed(Key::Escape));

                if esc {
                    actions.push(CardAction::CancelEditDesc);
                } else if cmd_enter {
                    if current_secs > 0 {
                        actions.push(CardAction::SaveDescSplit(
                            card.id.clone(),
                            desc_draft.clone(),
                        ));
                    } else {
                        actions.push(CardAction::SaveDescTypo(
                            card.id.clone(),
                            desc_draft.clone(),
                        ));
                    }
                }

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0 * z;
                    let cancel = egui::Button::new(
                        RichText::new("Cancel")
                            .size(small_btn_font)
                            .color(pal.text_secondary),
                    )
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::NONE)
                    .min_size(Vec2::new(0.0, small_btn_h))
                    .fx(8);
                    if ui.add(cancel).on_hover_text("Esc").clicked() {
                        actions.push(CardAction::CancelEditDesc);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let primary_label = if current_secs > 0 { "New session" } else { "Save" };
                        let primary = egui::Button::new(
                            RichText::new(primary_label)
                                .size(small_btn_font)
                                .family(bold())
                                .color(pal.primary_text),
                        )
                        .fill(pal.primary)
                        .stroke(Stroke::NONE)
                        .min_size(Vec2::new(0.0, small_btn_h))
                        .fx(8);
                        if current_secs > 0 {
                            if ui
                                .add(primary)
                                .on_hover_text("Log the current session and start a new one (Cmd+Enter)")
                                .clicked()
                            {
                                actions.push(CardAction::SaveDescSplit(
                                    card.id.clone(),
                                    desc_draft.clone(),
                                ));
                            }
                            let typo = egui::Button::new(
                                RichText::new("Fix typo")
                                    .size(small_btn_font)
                                    .color(pal.text_primary),
                            )
                            .fill(pal.bg_elevated)
                            .stroke(Stroke::NONE)
                            .min_size(Vec2::new(0.0, small_btn_h))
                            .fx(8);
                            if ui
                                .add(typo)
                                .on_hover_text("Update the memo without splitting the session")
                                .clicked()
                            {
                                actions.push(CardAction::SaveDescTypo(
                                    card.id.clone(),
                                    desc_draft.clone(),
                                ));
                            }
                        } else if ui.add(primary).on_hover_text("Cmd+Enter").clicked() {
                            actions.push(CardAction::SaveDescTypo(
                                card.id.clone(),
                                desc_draft.clone(),
                            ));
                        }
                    });
                });
            });
    } else {
        let desc_h = 56.0 * z;
        let (desc_rect, desc_resp) =
            child.allocate_exact_size(Vec2::new(inner_rect.width(), desc_h), Sense::click());
        let desc_hov = desc_resp.hovered() && !space_held && !locked;
        if desc_hov {
            child.ctx().set_cursor_icon(CursorIcon::Text);
        }
        if desc_resp.clicked() && !space_held {
            actions.push(CardAction::StartEditDesc(
                card.id.clone(),
                card.current_desc.clone(),
            ));
        }

        let desc_radius = CornerRadius::same((10.0 * z).clamp(4.0, 18.0) as u8);
        painter.rect_filled(desc_rect, desc_radius, pal.desc_fill());
        if desc_hov {
            painter.rect_stroke(
                desc_rect,
                desc_radius,
                Stroke::new((1.0 * z).clamp(0.8, 1.6), pal.border_strong),
                StrokeKind::Inside,
            );
        }

        let empty = card.current_desc.trim().is_empty();
        let desc_display = if empty {
            "Add a note about what you're working on…"
        } else {
            card.current_desc.as_str()
        };
        let desc_color = if empty || locked {
            pal.text_muted
        } else {
            pal.text_secondary
        };
        let desc_pad_x = 11.0 * z;
        let desc_pad_y = 9.0 * z;
        let desc_galley = clamped_galley(
            &painter,
            desc_display,
            FontId::proportional((13.0 * z).clamp(8.0, 24.0)),
            desc_color,
            (desc_rect.width() - desc_pad_x * 2.0 - 16.0 * z).max(20.0),
            2,
        );
        painter.galley(
            Pos2::new(desc_rect.min.x + desc_pad_x, desc_rect.min.y + desc_pad_y),
            desc_galley,
            desc_color,
        );

        if desc_hov {
            paint_pencil_icon(
                &painter,
                Pos2::new(desc_rect.max.x - 13.0 * z, desc_rect.min.y + 14.0 * z),
                (10.0 * z).clamp(7.0, 18.0),
                pal.text_secondary,
            );
        }
    }

    // ---- 4. FOOTER: today's total, remote device, sessions link ----
    let footer_h = 20.0 * z;
    let (footer_rect, _) =
        child.allocate_exact_size(Vec2::new(inner_rect.width(), footer_h), Sense::hover());

    let label_font = FontId::proportional((12.0 * z).clamp(7.5, 22.0));
    let label_rect = painter.text(
        Pos2::new(footer_rect.min.x, footer_rect.center().y),
        egui::Align2::LEFT_CENTER,
        "Today",
        label_font.clone(),
        pal.text_muted,
    );
    let value_rect = painter.text(
        Pos2::new(label_rect.max.x + 6.0 * z, footer_rect.center().y),
        egui::Align2::LEFT_CENTER,
        format_hms(today_secs),
        FontId::monospace((12.5 * z).clamp(7.5, 22.0)),
        pal.text_secondary,
    );
    let sess_label = if session_count == 1 {
        "1 session  ›".to_string()
    } else {
        format!("{session_count} sessions  ›")
    };
    let sess_rect = Rect::from_min_max(
        Pos2::new(footer_rect.max.x - 96.0 * z, footer_rect.min.y),
        footer_rect.max,
    );
    let sess_resp = child.interact(
        sess_rect,
        Id::new(("card_history_btn", &card.id)),
        Sense::click(),
    );
    if sess_resp.hovered() && !space_held {
        child.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    if sess_resp.clicked() && !space_held {
        actions.push(CardAction::OpenHistory(card.id.clone()));
    }
    let sess_label_rect = painter.text(
        Pos2::new(sess_rect.max.x, sess_rect.center().y),
        egui::Align2::RIGHT_CENTER,
        sess_label,
        label_font.clone(),
        if sess_resp.hovered() {
            pal.primary
        } else {
            pal.text_muted
        },
    );

    // Which Mac it's running on, in whatever room is left before the sessions
    // link. A locked box already says so in the timer pad.
    if let (false, Some(dev)) = (locked, remote_device) {
        let dev_x = value_rect.max.x + 8.0 * z;
        let room = sess_label_rect.min.x - 8.0 * z - dev_x;
        if room > 40.0 * z {
            let dev_galley = clamped_galley(
                &painter,
                &format!("· on {dev}"),
                label_font,
                pal.warning,
                room,
                1,
            );
            painter.galley(
                Pos2::new(dev_x, footer_rect.center().y - dev_galley.size().y * 0.5),
                dev_galley,
                pal.warning,
            );
        }
    }
}

/// Full-width, left-aligned popup menu row with a quiet hover fill.
fn menu_item(ui: &mut egui::Ui, label: &str, color: Color32, pal: Palette) -> egui::Response {
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width().max(200.0), 30.0), Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(6), pal.hover_fill());
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    ui.painter().text(
        Pos2::new(rect.min.x + 10.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.5),
        color,
    );
    resp
}

fn render_canvas_hud(
    ctx: &egui::Context,
    canvas_rect: Rect,
    app: &mut WorkLoggerApp,
    pal: Palette,
) {
    let hud_frame = || {
        egui::Frame::new()
            .fill(pal.bg_surface)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(10))
            .shadow(ctx.style().visuals.popup_shadow)
    };

    // Bottom-left zoom & fit control
    egui::Area::new(Id::new("canvas_zoom_hud"))
        .pivot(egui::Align2::LEFT_BOTTOM)
        .fixed_pos(Pos2::new(canvas_rect.min.x + 16.0, canvas_rect.max.y - 16.0))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            hud_frame()
                .inner_margin(egui::Margin::same(3))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        if hud_button(ui, "−", 30.0, pal).on_hover_text("Zoom out (−)").clicked() {
                            app.zoom_around_point(
                                app.config.zoom / 1.18,
                                canvas_rect.center(),
                                canvas_rect,
                            );
                        }

                        let pct = format!("{}%", (app.config.zoom * 100.0).round() as i32);
                        if hud_button(ui, &pct, 52.0, pal)
                            .on_hover_text("Reset zoom to 100%")
                            .clicked()
                        {
                            app.config.zoom = 1.0;
                            app.config.pan_x = 0.0;
                            app.config.pan_y = 0.0;
                            app.save_config();
                        }

                        if hud_button(ui, "+", 30.0, pal).on_hover_text("Zoom in (+)").clicked() {
                            app.zoom_around_point(
                                app.config.zoom * 1.18,
                                canvas_rect.center(),
                                canvas_rect,
                            );
                        }

                        let (sep, _) = ui.allocate_exact_size(Vec2::new(7.0, 18.0), Sense::hover());
                        ui.painter().vline(
                            sep.center().x,
                            sep.y_range(),
                            Stroke::new(1.0_f32, pal.border),
                        );

                        if hud_button(ui, "Fit", 40.0, pal)
                            .on_hover_text("Fit all boxes in view (0)")
                            .clicked()
                        {
                            app.fit_canvas_to_cards();
                        }
                    });
                });
        });

    // Top-centre arrange toolbar, shown while two or more boxes are selected
    let selected_n = app.selected_cards.len();
    if selected_n >= 2 && app.marquee.is_none() {
        let mut picked: Option<ArrangeOp> = None;
        let mut clear = false;
        egui::Area::new(Id::new("canvas_arrange_hud"))
            .pivot(egui::Align2::CENTER_TOP)
            .fixed_pos(Pos2::new(canvas_rect.center().x, canvas_rect.min.y + 14.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                hud_frame()
                    .inner_margin(egui::Margin::same(3))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(format!("{selected_n} selected"))
                                    .size(12.5)
                                    .family(bold())
                                    .color(pal.text_primary),
                            );
                            ui.add_space(6.0);
                            hud_separator(ui, pal);

                            let groups: [&[(ArrangeOp, &str)]; 2] = [
                                &[
                                    (ArrangeOp::Left, "Align left edges"),
                                    (ArrangeOp::CenterH, "Align horizontal centres"),
                                    (ArrangeOp::Right, "Align right edges"),
                                ],
                                &[
                                    (ArrangeOp::Top, "Align top edges"),
                                    (ArrangeOp::CenterV, "Align vertical centres"),
                                    (ArrangeOp::Bottom, "Align bottom edges"),
                                ],
                            ];
                            for group in groups {
                                for (op, tip) in group {
                                    if arrange_button(ui, *op, true, pal).on_hover_text(*tip).clicked() {
                                        picked = Some(*op);
                                    }
                                }
                                hud_separator(ui, pal);
                            }

                            let can_distribute = selected_n >= 3;
                            for (op, tip) in [
                                (ArrangeOp::DistributeH, "Distribute horizontally"),
                                (ArrangeOp::DistributeV, "Distribute vertically"),
                            ] {
                                let resp = arrange_button(ui, op, can_distribute, pal);
                                let resp = if can_distribute {
                                    resp.on_hover_text(tip)
                                } else {
                                    resp.on_hover_text(format!("{tip} (select 3 or more)"))
                                };
                                if can_distribute && resp.clicked() {
                                    picked = Some(op);
                                }
                            }
                            hud_separator(ui, pal);

                            if hud_button(ui, "Clear", 50.0, pal)
                                .on_hover_text("Clear selection (Esc)")
                                .clicked()
                            {
                                clear = true;
                            }
                        });
                    });
            });
        if let Some(op) = picked {
            app.arrange_selected(op);
        }
        if clear {
            app.selected_cards.clear();
        }
    }

    // Bottom-right shortcut hint, only when there's room
    if canvas_rect.width() > 900.0 {
        egui::Area::new(Id::new("canvas_hint_hud"))
            .pivot(egui::Align2::RIGHT_BOTTOM)
            .fixed_pos(Pos2::new(canvas_rect.max.x - 16.0, canvas_rect.max.y - 18.0))
            .order(egui::Order::Foreground)
            .interactable(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    let n = app.selected_cards.len();
                    let selected_label = format!("{n} selected");
                    let hints: Vec<(&str, &str)> = if n > 0 {
                        vec![
                            (selected_label.as_str(), ""),
                            ("Drag a box", "move all"),
                            ("Shift+click", "add / remove"),
                            ("Esc", "clear"),
                        ]
                    } else {
                        vec![
                            ("Drag", "select"),
                            ("Scroll", "pan"),
                            ("Pinch / Cmd+Scroll", "zoom"),
                            ("Space+Drag", "pan"),
                        ]
                    };
                    for (i, (key, what)) in hints.iter().enumerate()
                    {
                        if i > 0 {
                            ui.add_space(8.0);
                        }
                        egui::Frame::new()
                            .fill(pal.bg_elevated)
                            .corner_radius(CornerRadius::same(5))
                            .inner_margin(egui::Margin::symmetric(6, 2))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(*key).size(11.5).color(pal.text_secondary),
                                );
                            });
                        if !what.is_empty() {
                            ui.label(RichText::new(*what).size(11.5).color(pal.text_muted));
                        }
                    }
                });
            });
    }
}

pub(crate) fn hud_separator(ui: &mut egui::Ui, pal: Palette) {
    let (sep, _) = ui.allocate_exact_size(Vec2::new(7.0, 18.0), Sense::hover());
    ui.painter()
        .vline(sep.center().x, sep.y_range(), Stroke::new(1.0_f32, pal.border));
}

/// Square HUD button with a painted align / distribute glyph.
pub(crate) fn arrange_button(ui: &mut egui::Ui, op: ArrangeOp, enabled: bool, pal: Palette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(30.0, 28.0), Sense::click());
    let hot = enabled && resp.hovered();
    if hot {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(7), pal.hover_fill());
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let color = if !enabled {
        overlay(pal.text_muted, 0.45)
    } else if hot {
        pal.text_primary
    } else {
        pal.text_secondary
    };

    // Glyphs are drawn on a 16x16 grid for the "vertical guide" family
    // (left / centre / right / distribute-H) and transposed for the vertical family.
    let (guide, bars): (Option<f32>, [(f32, f32, f32, f32); 3]) = match op {
        ArrangeOp::Left | ArrangeOp::Top => (
            Some(1.0),
            [(2.8, 2.5, 14.0, 6.5), (2.8, 9.5, 10.0, 13.5), (0.0, 0.0, 0.0, 0.0)],
        ),
        ArrangeOp::CenterH | ArrangeOp::CenterV => (
            Some(8.0),
            [(2.0, 2.5, 14.0, 6.5), (4.0, 9.5, 12.0, 13.5), (0.0, 0.0, 0.0, 0.0)],
        ),
        ArrangeOp::Right | ArrangeOp::Bottom => (
            Some(15.0),
            [(2.0, 2.5, 13.2, 6.5), (6.0, 9.5, 13.2, 13.5), (0.0, 0.0, 0.0, 0.0)],
        ),
        ArrangeOp::DistributeH | ArrangeOp::DistributeV => (
            None,
            [(1.0, 2.0, 4.2, 14.0), (6.4, 4.5, 9.6, 11.5), (11.8, 2.0, 15.0, 14.0)],
        ),
    };
    let transposed = matches!(
        op,
        ArrangeOp::Top | ArrangeOp::CenterV | ArrangeOp::Bottom | ArrangeOp::DistributeV
    );
    let origin = rect.center() - Vec2::splat(8.0);
    let pt = |x: f32, y: f32| {
        if transposed {
            origin + Vec2::new(y, x)
        } else {
            origin + Vec2::new(x, y)
        }
    };
    let painter = ui.painter();
    if let Some(g) = guide {
        painter.line_segment([pt(g, 0.0), pt(g, 16.0)], Stroke::new(1.4_f32, color));
    }
    for (x0, y0, x1, y1) in bars {
        if x1 > x0 {
            painter.rect_filled(
                Rect::from_two_pos(pt(x0, y0), pt(x1, y1)),
                CornerRadius::same(1),
                color,
            );
        }
    }
    resp
}

pub(crate) fn hud_button(ui: &mut egui::Ui, label: &str, width: f32, pal: Palette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 28.0), Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(7), pal.hover_fill());
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let is_symbol = label == "+" || label == "−";
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        if is_symbol {
            FontId::proportional(17.0)
        } else {
            FontId::proportional(12.5)
        },
        if resp.hovered() {
            pal.text_primary
        } else {
            pal.text_secondary
        },
    );
    resp
}

/// Low-key toolbar button: transparent until hovered, optional status dot.
pub(crate) fn ghost_button(
    ui: &mut egui::Ui,
    label: &str,
    dot: Option<Color32>,
    pal: Palette,
) -> egui::Response {
    let font = FontId::proportional(12.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_owned(), font, pal.text_secondary);
    let dot_w = if dot.is_some() { 14.0 } else { 0.0 };
    let size = Vec2::new(galley.size().x + dot_w + 20.0, 28.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(7), pal.hover_fill());
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let mut x = rect.min.x + 10.0;
    if let Some(c) = dot {
        ui.painter()
            .circle_filled(Pos2::new(x + 3.5, rect.center().y), 3.5, c);
        x += dot_w;
    }
    let color = if resp.hovered() {
        pal.text_primary
    } else {
        pal.text_secondary
    };
    ui.painter().galley(
        Pos2::new(x, rect.center().y - galley.size().y * 0.5),
        galley,
        color,
    );
    resp
}

fn filter_pill(
    ui: &mut egui::Ui,
    label: &str,
    count: usize,
    active: bool,
    pal: Palette,
    on_click: impl FnOnce(),
) {
    let label_font = FontId::new(13.0, bold());
    let count_font = FontId::proportional(12.0);
    let label_col = if active {
        pal.text_primary
    } else {
        pal.text_secondary
    };
    let lg = ui
        .painter()
        .layout_no_wrap(label.to_owned(), label_font, label_col);
    let cg = ui
        .painter()
        .layout_no_wrap(count.to_string(), count_font, pal.text_muted);
    let badge_w = cg.size().x + 10.0;
    let size = Vec2::new(12.0 + lg.size().x + 6.0 + badge_w + 8.0, 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());

    if active {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), pal.bg_elevated);
    } else if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(8), pal.hover_fill());
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }

    let text_pos = Pos2::new(rect.min.x + 12.0, rect.center().y - lg.size().y * 0.5);
    let lw = lg.size().x;
    ui.painter().galley(text_pos, lg, label_col);

    let badge_rect = Rect::from_center_size(
        Pos2::new(rect.min.x + 12.0 + lw + 6.0 + badge_w * 0.5, rect.center().y),
        Vec2::new(badge_w, 18.0),
    );
    ui.painter().rect_filled(
        badge_rect,
        CornerRadius::same(99),
        if active {
            mix_color(pal.bg_elevated, pal.primary, 0.35)
        } else {
            pal.hover_fill()
        },
    );
    ui.painter().galley(
        badge_rect.center() - cg.size() * 0.5,
        cg,
        if active {
            pal.text_primary
        } else {
            pal.text_muted
        },
    );

    if resp.clicked() {
        on_click();
    }
}

pub fn clamp_zoom(z: f32) -> f32 {
    z.clamp(MIN_ZOOM, MAX_ZOOM)
}

/// Recent memos of this box under the memo editor: one click reuses the exact
/// wording, so the same task adds up in the report's memo summary.
fn memo_suggestions(
    ctx: &egui::Context,
    app: &mut WorkLoggerApp,
    card: &ProjectCard,
    card_rect: Rect,
    zoom: f32,
    pal: Palette,
) {
    use crate::engine::normalize_memo;
    let draft = normalize_memo(&app.editing_desc_draft);
    let typing = !draft.is_empty() && draft != normalize_memo(&card.current_desc);
    let picks: Vec<String> = app
        .engine
        .recent_memos(&card.id, 12)
        .into_iter()
        .filter(|m| {
            let n = normalize_memo(m);
            n != draft && (!typing || n.contains(&draft))
        })
        .take(5)
        .collect();
    if picks.is_empty() {
        return;
    }
    let font = (12.5 * zoom).clamp(10.0, 15.0);
    egui::Area::new(Id::new(("memo_suggestions", &card.id)))
        .order(egui::Order::Foreground)
        .fixed_pos(card_rect.left_bottom() + Vec2::new(0.0, 6.0))
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(pal.bg_elevated)
                .stroke(Stroke::new(1.0_f32, pal.border_strong))
                .corner_radius(CornerRadius::same(10))
                .shadow(ctx.style().visuals.popup_shadow)
                .inner_margin(egui::Margin::same(8))
                .show(ui, |ui| {
                    ui.set_width((card_rect.width() - 16.0).max(160.0));
                    ui.spacing_mut().item_spacing.y = 2.0;
                    ui.label(
                        RichText::new("RECENT MEMOS")
                            .size(10.5)
                            .family(bold())
                            .color(pal.text_muted),
                    );
                    for memo in picks {
                        let btn = egui::Button::new(
                            RichText::new(&memo).size(font).color(pal.text_primary),
                        )
                        .fill(Color32::TRANSPARENT)
                        .stroke(Stroke::NONE)
                        .wrap()
                        .min_size(Vec2::new(ui.available_width(), 0.0))
                        .fx(8);
                        if ui.add(btn).on_hover_text("Use this memo").clicked() {
                            app.editing_desc_draft = memo;
                            ctx.data_mut(|d| d.insert_temp(Id::new(MEMO_PICKED), true));
                            ctx.request_repaint();
                        }
                    }
                });
        });
}
