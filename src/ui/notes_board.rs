//! Sticky Notes tab: a Miro-style board of paper notes with auto-fitting text.

use crate::app::WorkLoggerApp;
use crate::engine::ArrangeOp;
use crate::model::{StickyNote, NOTE_COLORS};
use crate::ui::canvas::{arrange_button, ghost_button, hud_button, hud_separator, paint_dot_grid};
use crate::ui::theme::{bold, mix_color, overlay, parse_hex_color, Palette};
use chrono::Local;
use eframe::egui::{
    self, epaint::Vertex, Color32, CornerRadius, CursorIcon, FontId, Id, Key, Mesh, PointerButton,
    Pos2, Rect, RichText, Sense, Shadow, Shape, Stroke, StrokeKind, Vec2,
};

/// Inner padding and the date line, in world units.
const PAD: f32 = 18.0;
const FOOTER: f32 = 20.0;
/// Text sizes tried from largest to smallest when fitting a note's text.
const FONT_STEPS: [f32; 9] = [30.0, 26.0, 22.0, 19.0, 17.0, 15.5, 14.0, 13.0, 12.0];
const MIN_ZOOM: f32 = 0.25;
const MAX_ZOOM: f32 = 2.5;
const INK: Color32 = Color32::from_rgb(0x2b, 0x28, 0x22);

pub fn note_paper(color_key: &str) -> Color32 {
    let hex = NOTE_COLORS
        .iter()
        .find(|(k, _, _)| *k == color_key)
        .map(|(_, _, hex)| *hex)
        .unwrap_or(NOTE_COLORS[0].2);
    parse_hex_color(hex)
}

/// Largest font (world units) at which `text` fits a `w` x `h` note, and the height the
/// note must be drawn at. If even the smallest size overflows, the note grows instead,
/// so text is never cut off and never scrolls.
pub fn fit_text(ctx: &egui::Context, text: &str, w: f32, h: f32) -> (f32, f32) {
    let inner_w = (w - PAD * 2.0).max(20.0);
    let avail_h = h - PAD * 2.0 - FOOTER;
    let sample = if text.is_empty() { "Mg" } else { text };
    let height_at = |size: f32| {
        ctx.fonts(|f| {
            f.layout(sample.to_owned(), FontId::proportional(size), INK, inner_w)
                .size()
                .y
        })
    };
    for size in FONT_STEPS {
        // A little slack: glyph metrics shift slightly when rendered at other zoom levels
        if height_at(size) * 1.06 <= avail_h {
            return (size, h);
        }
    }
    let size = FONT_STEPS[FONT_STEPS.len() - 1];
    let needed = height_at(size) * 1.06 + PAD * 2.0 + FOOTER;
    (size, needed.max(h))
}

fn drawn_size(ctx: &egui::Context, n: &StickyNote) -> (f32, f32) {
    let (_, h) = fit_text(ctx, &n.text, n.w, n.h);
    (n.w, h)
}

enum NoteAction {
    Select(String, bool),
    Edit(String),
}

struct NoteDrag {
    id: String,
    delta: Vec2,
    started: bool,
    stopped: bool,
}

pub fn render_notes_view(ctx: &egui::Context, app: &mut WorkLoggerApp, pal: Palette) {
    render_utility_strip(ctx, app, pal);

    egui::CentralPanel::default()
        .frame(egui::Frame::new().fill(pal.bg_canvas))
        .show(ctx, |ui| {
            let board = ui.available_rect_before_wrap();
            app.last_notes_rect = board;
            let zoom = app.config.notes_zoom;
            let pan = Vec2::new(app.config.notes_pan_x, app.config.notes_pan_y);

            paint_dot_grid(ui.painter_at(board), board, pan, zoom, pal);

            let bg = ui.interact(board, Id::new("notes_board_bg"), Sense::click_and_drag());
            let typing = ctx.wants_keyboard_input();
            let space_held = !typing && ctx.input(|i| i.key_down(Key::Space));
            let middle_drag = ctx.input(|i| i.pointer.button_down(PointerButton::Middle));
            let pointer = ctx.input(|i| i.pointer.hover_pos());
            let pointer_in = pointer.is_some_and(|p| board.contains(p));
            let pointer_on_board = ui.rect_contains_pointer(board);
            let additive_mod = ctx.input(|i| i.modifiers.shift || i.modifiers.command);

            // ---- Viewport: scroll pans, pinch / Cmd+scroll zooms, Space/middle drag pans ----
            if pointer_on_board {
                let (pinch, scroll) = ctx.input(|i| (i.zoom_delta(), i.smooth_scroll_delta));
                if (pinch - 1.0).abs() > 0.001 {
                    zoom_notes_around(app, zoom * pinch, pointer.unwrap_or(board.center()), board);
                } else if scroll.length_sq() > 0.01 {
                    app.config.notes_pan_x += scroll.x;
                    app.config.notes_pan_y += scroll.y;
                    app.viewport_dirty = true;
                }
            }
            if pointer_in && (middle_drag || (space_held && ctx.input(|i| i.pointer.primary_down())))
            {
                let d = ctx.input(|i| i.pointer.delta());
                app.config.notes_pan_x += d.x;
                app.config.notes_pan_y += d.y;
                app.viewport_dirty = true;
                ctx.set_cursor_icon(CursorIcon::Grabbing);
            } else if space_held && pointer_in {
                ctx.set_cursor_icon(CursorIcon::Grab);
            }
            // Re-read after viewport changes this frame
            let zoom = app.config.notes_zoom;
            let pan = Vec2::new(app.config.notes_pan_x, app.config.notes_pan_y);
            let to_screen = |x: f32, y: f32| board.min + pan + Vec2::new(x, y) * zoom;
            let to_world = |p: Pos2| ((p - board.min - pan) / zoom).to_pos2();

            // ---- Keyboard ----
            let modal_open = app.archived_notes_modal_open;
            if !typing && !modal_open && app.editing_note_id.is_none() {
                let (new_note, del, undo, esc, all, enter, zin, zout, fit) = ctx.input(|i| {
                    let cmd = i.modifiers.command;
                    (
                        i.key_pressed(Key::N) && !cmd,
                        i.key_pressed(Key::Delete) || i.key_pressed(Key::Backspace),
                        cmd && i.key_pressed(Key::Z),
                        i.key_pressed(Key::Escape),
                        cmd && i.key_pressed(Key::A),
                        i.key_pressed(Key::Enter),
                        i.key_pressed(Key::Plus) || i.key_pressed(Key::Equals),
                        i.key_pressed(Key::Minus),
                        i.key_pressed(Key::Num0),
                    )
                });
                // Copy / cut / paste arrive as clipboard events, not key presses
                let (dup, cmd_v, clip_events) = ctx.input(|i| {
                    let events: Vec<egui::Event> = i
                        .events
                        .iter()
                        .filter(|e| matches!(e, egui::Event::Copy | egui::Event::Cut | egui::Event::Paste(_)))
                        .cloned()
                        .collect();
                    (
                        i.modifiers.command && i.key_pressed(Key::D),
                        i.modifiers.command && i.key_pressed(Key::V),
                        events,
                    )
                });
                // An empty system clipboard sends no Paste event; still paste our copy
                if cmd_v && !clip_events.iter().any(|e| matches!(e, egui::Event::Paste(_))) {
                    app.paste_notes(None);
                }
                for event in clip_events {
                    match event {
                        egui::Event::Copy | egui::Event::Cut => {
                            if let Some(text) = app.copy_selected_notes() {
                                ctx.copy_text(text);
                                if matches!(event, egui::Event::Cut) {
                                    app.delete_selected_notes();
                                } else {
                                    let n = app.notes_clipboard.len();
                                    app.show_toast(if n == 1 {
                                        "Copied 1 note".to_string()
                                    } else {
                                        format!("Copied {n} notes")
                                    });
                                }
                            }
                        }
                        egui::Event::Paste(text) => app.paste_notes(Some(&text)),
                        _ => {}
                    }
                }
                if dup && !app.notes_selected.is_empty() {
                    app.duplicate_selected_notes();
                }
                if new_note {
                    app.quick_add_note();
                    // The "n" that triggered this must not land in the new note
                    ctx.input_mut(|i| i.events.retain(|e| !matches!(e, egui::Event::Text(_))));
                }
                if del && !app.notes_selected.is_empty() {
                    app.delete_selected_notes();
                }
                if undo {
                    app.undo_delete_notes();
                }
                if esc {
                    app.notes_selected.clear();
                    app.notes_marquee = None;
                }
                if all {
                    let filter = app.notes_filter.clone();
                    app.notes_selected = app
                        .notes
                        .active()
                        .filter(|n| filter.as_deref().is_none_or(|f| n.color == f))
                        .map(|n| n.id.clone())
                        .collect();
                }
                if enter && app.notes_selected.len() == 1 {
                    let id = app.notes_selected.iter().next().cloned().unwrap();
                    app.start_note_edit(&id);
                }
                if zin {
                    zoom_notes_around(app, zoom * 1.15, board.center(), board);
                } else if zout {
                    zoom_notes_around(app, zoom / 1.15, board.center(), board);
                } else if fit {
                    fit_notes(ctx, app);
                }
            }

            // ---- Background: double-click adds, click clears, drag draws a selection box ----
            if bg.double_clicked() {
                if let Some(p) = pointer {
                    let w = to_world(p);
                    let half = crate::notes::NOTE_DEFAULT_SIZE * 0.5;
                    app.add_note_at(Pos2::new(w.x - half, w.y - half));
                }
            } else if bg.clicked() {
                app.commit_note_edit();
                if !additive_mod {
                    app.notes_selected.clear();
                }
            }
            if bg.drag_started_by(PointerButton::Primary) && !space_held && !middle_drag {
                if let Some(origin) = ctx.input(|i| i.pointer.press_origin()) {
                    app.commit_note_edit();
                    app.notes_marquee = Some((origin, additive_mod));
                }
            }
            let marquee_rect = app.notes_marquee.map(|(origin, _)| {
                let cur = ctx
                    .input(|i| i.pointer.interact_pos())
                    .unwrap_or(origin)
                    .clamp(board.min, board.max);
                Rect::from_two_pos(origin, cur)
            });
            let marquee_done = app.notes_marquee.is_some()
                && (bg.drag_stopped() || !ctx.input(|i| i.pointer.primary_down()));

            // ---- Notes, back to front ----
            let filter = app.notes_filter.clone();
            let mut order: Vec<(String, u32)> = app
                .notes
                .active()
                .filter(|n| filter.as_deref().is_none_or(|f| n.color == f))
                .map(|n| (n.id.clone(), n.z_index))
                .collect();
            order.sort_by_key(|(_, z)| *z);
            app.notes_selected
                .retain(|id| order.iter().any(|(v, _)| v == id));

            if order.is_empty() {
                let painter = ui.painter_at(board);
                painter.text(
                    board.center() - Vec2::new(0.0, 12.0),
                    egui::Align2::CENTER_CENTER,
                    if filter.is_some() {
                        "No notes in this colour"
                    } else {
                        "Your board is empty"
                    },
                    FontId::new(17.0, bold()),
                    pal.text_primary,
                );
                painter.text(
                    board.center() + Vec2::new(0.0, 14.0),
                    egui::Align2::CENTER_CENTER,
                    "Double-click anywhere or press N to add a sticky note",
                    FontId::proportional(13.5),
                    pal.text_muted,
                );
            }

            let mut actions: Vec<NoteAction> = Vec::new();
            let mut drag: Option<NoteDrag> = None;
            let mut resize: Option<(String, Vec2, bool)> = None;
            let mut marquee_hits: Vec<String> = Vec::new();
            let mut commit_edit = false;
            let multi = app.notes_selected.len() > 1;

            for (id, _) in &order {
                let Some(note) = app.notes.get(id).cloned() else {
                    continue;
                };
                let editing = app.editing_note_id.as_deref() == Some(id.as_str());
                let text = if editing { app.note_draft.clone() } else { note.text.clone() };
                let (font, h) = fit_text(ctx, &text, note.w, note.h);
                let rect = Rect::from_min_size(to_screen(note.x, note.y), Vec2::new(note.w, h) * zoom);
                if !rect.intersects(board.expand(40.0)) && !editing {
                    continue;
                }
                let in_marquee = marquee_rect.is_some_and(|m| m.intersects(rect));
                if in_marquee {
                    marquee_hits.push(id.clone());
                }
                let selected = in_marquee || app.notes_selected.contains(id);

                paint_note(ui, board, rect, &note, zoom, selected, multi, pal);

                // Whole note: click selects, double-click edits, drag moves
                let body = ui.interact(rect, Id::new(("note_body", id)), Sense::click_and_drag());
                // Clicking around the text of the note being edited keeps editing it
                let refocus = editing && (body.clicked() || body.double_clicked());
                if refocus {
                    app.note_focus_pending = true;
                }
                if !space_held && !refocus {
                    if body.double_clicked() {
                        actions.push(NoteAction::Edit(id.clone()));
                    } else if body.clicked() {
                        actions.push(NoteAction::Select(id.clone(), additive_mod));
                    }
                    let d = ctx.input(|i| i.pointer.delta());
                    if body.drag_started_by(PointerButton::Primary) {
                        drag = Some(NoteDrag { id: id.clone(), delta: d, started: true, stopped: false });
                    } else if body.dragged_by(PointerButton::Primary) {
                        ctx.set_cursor_icon(CursorIcon::Grabbing);
                        drag = Some(NoteDrag { id: id.clone(), delta: d, started: false, stopped: false });
                    } else if body.drag_stopped_by(PointerButton::Primary) {
                        drag = Some(NoteDrag { id: id.clone(), delta: Vec2::ZERO, started: false, stopped: true });
                    }
                }

                // Folded corner doubles as the resize grip
                let grip = Rect::from_min_max(rect.max - Vec2::splat((28.0 * zoom).clamp(18.0, 40.0)), rect.max);
                let grip_resp = ui.interact(grip, Id::new(("note_resize", id)), Sense::drag());
                if grip_resp.hovered() || grip_resp.dragged() {
                    ctx.set_cursor_icon(CursorIcon::ResizeNwSe);
                }
                if !space_held {
                    if let Some(p) = ctx.input(|i| i.pointer.interact_pos()) {
                        if grip_resp.dragged_by(PointerButton::Primary) {
                            resize = Some((id.clone(), (p - rect.min) / zoom, false));
                        } else if grip_resp.drag_stopped() {
                            resize = Some((id.clone(), (p - rect.min) / zoom, true));
                        }
                    }
                }

                if editing {
                    let text_rect = Rect::from_min_size(
                        rect.min + Vec2::splat(PAD * zoom),
                        Vec2::new(
                            ((note.w - PAD * 2.0) * zoom).max(10.0),
                            ((h - PAD * 2.0 - FOOTER) * zoom).max(10.0),
                        ),
                    );
                    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(text_rect));
                    child.set_clip_rect(rect.intersect(board));
                    {
                        let v = child.visuals_mut();
                        v.text_cursor.stroke = Stroke::new(2.0_f32, INK);
                        v.selection.bg_fill = Color32::from_rgba_unmultiplied(43, 40, 34, 46);
                        v.selection.stroke = Stroke::new(1.0_f32, INK);
                        v.extreme_bg_color = Color32::TRANSPARENT;
                    }
                    let edit_id = Id::new(("note_edit", id));
                    let focusing = app.note_focus_pending;
                    if focusing {
                        // Focus before the field reads this frame's keys, so nothing typed is lost
                        ctx.memory_mut(|m| m.request_focus(edit_id));
                        app.note_focus_pending = false;
                    }
                    let edit = child.add(
                        egui::TextEdit::multiline(&mut app.note_draft)
                            .id(edit_id)
                            .frame(false)
                            .margin(Vec2::ZERO)
                            .font(FontId::proportional(font * zoom))
                            .text_color(INK)
                            .hint_text(
                                RichText::new("Type a note…")
                                    .size(font.min(20.0) * zoom)
                                    .color(Color32::from_rgba_unmultiplied(43, 40, 34, 90)),
                            )
                            .desired_width(text_rect.width())
                            .min_size(text_rect.size()),
                    );
                    if edit.changed() {
                        app.note_draft_changed();
                    }
                    if !focusing && edit.lost_focus()
                        || ctx.input(|i| i.modifiers.command && i.key_pressed(Key::Enter))
                    {
                        commit_edit = true;
                    }
                } else {
                    paint_note_text(ui, board, rect, &note, font, zoom);
                }
            }

            if commit_edit {
                app.commit_note_edit();
            }

            // ---- Selection box ----
            if let Some(m) = marquee_rect {
                let painter = ui.painter_at(board);
                painter.rect_filled(m, CornerRadius::same(3), overlay(pal.primary, 0.10));
                painter.rect_stroke(
                    m,
                    CornerRadius::same(3),
                    Stroke::new(1.0_f32, overlay(pal.primary, 0.85)),
                    StrokeKind::Inside,
                );
            }
            if marquee_done {
                let additive = app.notes_marquee.map(|(_, a)| a).unwrap_or(false);
                if !additive {
                    app.notes_selected.clear();
                }
                app.notes_selected.extend(marquee_hits);
                app.notes_marquee = None;
            }

            // ---- Apply resize ----
            if let Some((id, size, done)) = resize {
                app.notes.resize(&id, size.x, size.y);
                if done {
                    app.save_notes();
                }
            }

            // ---- Apply drag (moves the whole selection when the note is part of it) ----
            if let Some(d) = drag {
                if d.started {
                    if app.editing_note_id.as_deref() != Some(d.id.as_str()) {
                        app.commit_note_edit();
                    }
                    if !app.notes_selected.contains(&d.id) {
                        if !additive_mod {
                            app.notes_selected.clear();
                        }
                        app.notes_selected.insert(d.id.clone());
                    }
                }
                let group: Vec<String> = if app.notes_selected.contains(&d.id) {
                    app.notes_selected.iter().cloned().collect()
                } else {
                    vec![d.id.clone()]
                };
                if d.started {
                    app.notes.bring_group_to_front(&group);
                }
                if d.delta != Vec2::ZERO {
                    app.notes.move_by(&group, d.delta.x / zoom, d.delta.y / zoom);
                }
                if d.stopped {
                    app.save_notes();
                }
            }

            for act in actions {
                match act {
                    NoteAction::Select(id, additive) => {
                        if app.editing_note_id.as_deref() != Some(id.as_str()) {
                            app.commit_note_edit();
                        }
                        if additive {
                            if !app.notes_selected.remove(&id) {
                                app.notes_selected.insert(id.clone());
                            }
                        } else {
                            app.notes_selected.clear();
                            app.notes_selected.insert(id.clone());
                        }
                        app.notes.bring_to_front(&id);
                    }
                    NoteAction::Edit(id) => {
                        app.notes_selected.clear();
                        app.notes_selected.insert(id.clone());
                        app.start_note_edit(&id);
                    }
                }
            }

            render_hud(ctx, board, app, pal);
        });
}

fn zoom_notes_around(app: &mut WorkLoggerApp, target: f32, focus: Pos2, board: Rect) {
    let next = target.clamp(MIN_ZOOM, MAX_ZOOM);
    let rel = focus - board.min;
    let wx = (rel.x - app.config.notes_pan_x) / app.config.notes_zoom;
    let wy = (rel.y - app.config.notes_pan_y) / app.config.notes_zoom;
    app.config.notes_zoom = next;
    app.config.notes_pan_x = rel.x - wx * next;
    app.config.notes_pan_y = rel.y - wy * next;
    app.viewport_dirty = true;
}

fn fit_notes(ctx: &egui::Context, app: &mut WorkLoggerApp) {
    let board = app.last_notes_rect;
    let filter = app.notes_filter.clone();
    let rects: Vec<Rect> = app
        .notes
        .active()
        .filter(|n| filter.as_deref().is_none_or(|f| n.color == f))
        .map(|n| {
            let (w, h) = drawn_size(ctx, n);
            Rect::from_min_size(Pos2::new(n.x, n.y), Vec2::new(w, h))
        })
        .collect();
    let Some(bounds) = rects.iter().copied().reduce(|a, b| a.union(b)) else {
        app.config.notes_zoom = 1.0;
        app.config.notes_pan_x = 0.0;
        app.config.notes_pan_y = 0.0;
        app.viewport_dirty = true;
        return;
    };
    let pad = 56.0;
    let zoom = ((board.width() - pad * 2.0) / bounds.width())
        .min((board.height() - pad * 2.0) / bounds.height())
        .clamp(MIN_ZOOM, 1.2);
    app.config.notes_zoom = zoom;
    app.config.notes_pan_x = board.width() * 0.5 - bounds.center().x * zoom;
    app.config.notes_pan_y = board.height() * 0.5 - bounds.center().y * zoom;
    app.viewport_dirty = true;
}

/// Paper, shadow, adhesive band, peeled corner and selection ring.
#[allow(clippy::too_many_arguments)]
fn paint_note(
    ui: &egui::Ui,
    board: Rect,
    rect: Rect,
    note: &StickyNote,
    z: f32,
    selected: bool,
    multi: bool,
    pal: Palette,
) {
    let painter = ui.painter_at(board);
    let paper = note_paper(&note.color);
    let shadow_a = if pal.is_dark { 1.0 } else { 0.55 };

    // Soft contact shadow, plus a deeper one under the lower edge: the paper lifts there
    painter.add(
        Shadow {
            offset: [0, (2.0 * z).round() as i8],
            blur: (6.0 * z).clamp(2.0, 16.0) as u8,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(0, 0, 0, (70.0 * shadow_a) as u8),
        }
        .as_shape(rect, CornerRadius::same(2)),
    );
    let lift = Rect::from_min_max(
        Pos2::new(rect.min.x + 8.0 * z, rect.max.y - (rect.height() * 0.3)),
        Pos2::new(rect.max.x - 8.0 * z, rect.max.y),
    );
    painter.add(
        Shadow {
            offset: [0, (9.0 * z).clamp(2.0, 24.0) as i8],
            blur: (16.0 * z).clamp(4.0, 40.0) as u8,
            spread: 0,
            color: Color32::from_rgba_unmultiplied(0, 0, 0, (110.0 * shadow_a) as u8),
        }
        .as_shape(lift, CornerRadius::same(4)),
    );

    // Paper with a gentle top-to-bottom sheen
    let top = mix_color(paper, Color32::BLACK, 0.035);
    let bottom = mix_color(paper, Color32::WHITE, 0.10);
    let mut mesh = Mesh::default();
    let v = |pos: Pos2, color: Color32| Vertex {
        pos,
        uv: egui::epaint::WHITE_UV,
        color,
    };
    mesh.vertices.extend([
        v(rect.left_top(), top),
        v(rect.right_top(), top),
        v(rect.right_bottom(), bottom),
        v(rect.left_bottom(), bottom),
    ]);
    mesh.indices.extend([0, 1, 2, 0, 2, 3]);
    painter.add(Shape::mesh(mesh));

    // Adhesive strip along the top
    let band = Rect::from_min_max(rect.min, Pos2::new(rect.max.x, rect.min.y + (14.0 * z).max(4.0)));
    painter.rect_filled(band, CornerRadius::ZERO, Color32::from_rgba_unmultiplied(0, 0, 0, 10));

    // Peeled bottom-right corner (also the resize grip)
    let c = (16.0 * z).clamp(8.0, 30.0);
    let (br, a, b) = (
        rect.right_bottom(),
        Pos2::new(rect.max.x - c, rect.max.y),
        Pos2::new(rect.max.x, rect.max.y - c),
    );
    painter.add(Shape::convex_polygon(vec![a, b, br], pal.bg_canvas, Stroke::NONE));
    painter.add(Shape::convex_polygon(
        vec![a, b, Pos2::new(rect.max.x - c, rect.max.y - c)],
        mix_color(paper, Color32::BLACK, 0.16),
        Stroke::NONE,
    ));
    painter.line_segment(
        [a, b],
        Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(0, 0, 0, 30)),
    );

    if selected {
        let gap = (4.0 * z).clamp(3.0, 6.0);
        painter.rect_stroke(
            rect.expand(gap),
            CornerRadius::same(4),
            Stroke::new(2.0_f32, pal.primary),
            StrokeKind::Outside,
        );
        if multi {
            painter.rect_filled(rect, CornerRadius::ZERO, overlay(pal.primary, 0.06));
        }
    }
}

fn paint_note_text(ui: &egui::Ui, board: Rect, rect: Rect, note: &StickyNote, font: f32, z: f32) {
    let painter = ui.painter_at(rect.intersect(board));
    let inner_w = ((note.w - PAD * 2.0) * z).max(10.0);
    let origin = rect.min + Vec2::splat(PAD * z);
    if note.text.is_empty() {
        painter.text(
            origin,
            egui::Align2::LEFT_TOP,
            "Empty note",
            FontId::proportional(font * z),
            Color32::from_rgba_unmultiplied(43, 40, 34, 80),
        );
    } else {
        let galley = ui.fonts(|f| {
            f.layout(note.text.clone(), FontId::proportional(font * z), INK, inner_w)
        });
        painter.galley(origin, galley, INK);
    }
    if z >= 0.5 {
        let stamp = note
            .updated_at
            .with_timezone(&Local)
            .format("%b %-d · %H:%M")
            .to_string();
        painter.text(
            Pos2::new(origin.x, rect.max.y - PAD * z * 0.75),
            egui::Align2::LEFT_BOTTOM,
            stamp,
            FontId::proportional(11.0 * z),
            Color32::from_rgba_unmultiplied(43, 40, 34, 110),
        );
    }
}

fn render_utility_strip(ctx: &egui::Context, app: &mut WorkLoggerApp, pal: Palette) {
    egui::TopBottomPanel::top("notes_utility_strip")
        .exact_height(46.0)
        .show_separator_line(false)
        .frame(
            egui::Frame::new()
                .fill(pal.bg_canvas)
                .inner_margin(egui::Margin::symmetric(16, 0)),
        )
        .show(ctx, |ui| {
            let strip = ui.max_rect();
            ui.painter().hline(
                ctx.screen_rect().x_range(),
                strip.max.y - 0.5,
                Stroke::new(1.0_f32, pal.border),
            );
            ui.horizontal_centered(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                let total = app.notes.active().count();
                if color_pill(ui, None, "All", total, app.notes_filter.is_none(), pal).clicked() {
                    app.notes_filter = None;
                }
                for (key, name, _) in NOTE_COLORS {
                    let n = app.notes.count_by_color(key);
                    let active = app.notes_filter.as_deref() == Some(key);
                    if n == 0 && !active {
                        continue;
                    }
                    if color_pill(ui, Some(key), name, n, active, pal)
                        .on_hover_text(format!("Show only {name} notes"))
                        .clicked()
                    {
                        app.notes_filter = if active { None } else { Some(key.to_string()) };
                        app.notes_selected.clear();
                    }
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    let archived_n = app.notes.archived().len();
                    if archived_n > 0
                        && ghost_button(ui, &format!("Archived ({archived_n})"), None, pal)
                            .on_hover_text("View, restore or delete archived notes")
                            .clicked()
                    {
                        app.archived_notes_modal_open = true;
                    }
                });
            });
        });
}

/// Filter chip with a paper-colour swatch and a count badge.
fn color_pill(
    ui: &mut egui::Ui,
    color_key: Option<&str>,
    label: &str,
    count: usize,
    active: bool,
    pal: Palette,
) -> egui::Response {
    let label_col = if active { pal.text_primary } else { pal.text_secondary };
    let lg = ui
        .painter()
        .layout_no_wrap(label.to_owned(), FontId::new(13.0, bold()), label_col);
    let cg = ui
        .painter()
        .layout_no_wrap(count.to_string(), FontId::proportional(12.0), pal.text_muted);
    let sw = if color_key.is_some() { 16.0 } else { 0.0 };
    let badge_w = cg.size().x + 10.0;
    let size = Vec2::new(12.0 + sw + lg.size().x + 6.0 + badge_w + 8.0, 30.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if active {
        ui.painter().rect_filled(rect, CornerRadius::same(8), pal.bg_elevated);
    } else if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(8), pal.hover_fill());
    }
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let mut x = rect.min.x + 12.0;
    if let Some(k) = color_key {
        let sq = Rect::from_center_size(Pos2::new(x + 5.0, rect.center().y), Vec2::splat(10.0));
        ui.painter().rect_filled(sq, CornerRadius::same(2), note_paper(k));
        x += sw;
    }
    let lw = lg.size().x;
    ui.painter()
        .galley(Pos2::new(x, rect.center().y - lg.size().y * 0.5), lg, label_col);
    let badge = Rect::from_center_size(
        Pos2::new(x + lw + 6.0 + badge_w * 0.5, rect.center().y),
        Vec2::new(badge_w, 18.0),
    );
    ui.painter().rect_filled(
        badge,
        CornerRadius::same(99),
        if active {
            mix_color(pal.bg_elevated, pal.primary, 0.35)
        } else {
            pal.hover_fill()
        },
    );
    ui.painter().galley(
        badge.center() - cg.size() * 0.5,
        cg,
        if active { pal.text_primary } else { pal.text_muted },
    );
    resp
}

fn swatch_button(ui: &mut egui::Ui, key: &str, name: &str, current: bool, pal: Palette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(26.0, 28.0), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(rect, CornerRadius::same(7), pal.hover_fill());
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    let sq = Rect::from_center_size(rect.center(), Vec2::splat(16.0));
    ui.painter().rect_filled(sq, CornerRadius::same(3), note_paper(key));
    if current {
        ui.painter().rect_stroke(
            sq.expand(2.5),
            CornerRadius::same(5),
            Stroke::new(1.6_f32, pal.text_primary),
            StrokeKind::Outside,
        );
    }
    resp.on_hover_text(name)
}

fn render_hud(ctx: &egui::Context, board: Rect, app: &mut WorkLoggerApp, pal: Palette) {
    let hud_frame = || {
        egui::Frame::new()
            .fill(pal.bg_surface)
            .stroke(Stroke::new(1.0_f32, pal.border))
            .corner_radius(CornerRadius::same(10))
            .shadow(ctx.style().visuals.popup_shadow)
            .inner_margin(egui::Margin::same(3))
    };

    // Selection toolbar
    let n = app.notes_selected.len();
    if n >= 1 && app.notes_marquee.is_none() && app.editing_note_id.is_none() {
        let mut op: Option<ArrangeOp> = None;
        let mut recolor: Option<&str> = None;
        let (mut duplicate, mut archive, mut delete) = (false, false, false);
        let selected_colors: std::collections::HashSet<String> = app
            .notes_selected
            .iter()
            .filter_map(|id| app.notes.get(id).map(|n| n.color.clone()))
            .collect();
        egui::Area::new(Id::new("notes_selection_hud"))
            .pivot(egui::Align2::CENTER_TOP)
            .fixed_pos(Pos2::new(board.center().x, board.min.y + 14.0))
            .order(egui::Order::Foreground)
            .show(ctx, |ui| {
                hud_frame().show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        ui.add_space(8.0);
                        ui.label(
                            RichText::new(if n == 1 { "1 note".to_string() } else { format!("{n} notes") })
                                .size(12.5)
                                .family(bold())
                                .color(pal.text_primary),
                        );
                        ui.add_space(6.0);
                        hud_separator(ui, pal);
                        for (key, name, _) in NOTE_COLORS {
                            let current = selected_colors.len() == 1 && selected_colors.contains(key);
                            if swatch_button(ui, key, name, current, pal).clicked() {
                                recolor = Some(key);
                            }
                        }
                        if n >= 2 {
                            hud_separator(ui, pal);
                            for (o, tip) in [
                                (ArrangeOp::Left, "Align left edges"),
                                (ArrangeOp::CenterH, "Align horizontal centres"),
                                (ArrangeOp::Right, "Align right edges"),
                                (ArrangeOp::Top, "Align top edges"),
                                (ArrangeOp::CenterV, "Align vertical centres"),
                                (ArrangeOp::Bottom, "Align bottom edges"),
                            ] {
                                if arrange_button(ui, o, true, pal).on_hover_text(tip).clicked() {
                                    op = Some(o);
                                }
                            }
                            for (o, tip) in [
                                (ArrangeOp::DistributeH, "Distribute horizontally"),
                                (ArrangeOp::DistributeV, "Distribute vertically"),
                            ] {
                                let ok = n >= 3;
                                let r = arrange_button(ui, o, ok, pal).on_hover_text(if ok {
                                    tip.to_string()
                                } else {
                                    format!("{tip} (select 3 or more)")
                                });
                                if ok && r.clicked() {
                                    op = Some(o);
                                }
                            }
                        }
                        hud_separator(ui, pal);
                        if hud_button(ui, "Duplicate", 76.0, pal)
                            .on_hover_text("Duplicate with content (Cmd+D). Cmd+C / Cmd+V also work")
                            .clicked()
                        {
                            duplicate = true;
                        }
                        if hud_button(ui, "Archive", 62.0, pal)
                            .on_hover_text("Move to archive (restore any time)")
                            .clicked()
                        {
                            archive = true;
                        }
                        if danger_button(ui, "Delete", pal)
                            .on_hover_text("Delete (Backspace). Cmd+Z to undo")
                            .clicked()
                        {
                            delete = true;
                        }
                    });
                });
            });
        if let Some(c) = recolor {
            app.recolor_selected_notes(c);
        }
        if let Some(o) = op {
            let ids: Vec<String> = app.notes_selected.iter().cloned().collect();
            let size_of = |n: &StickyNote| drawn_size(ctx, n);
            if app.notes.arrange(&ids, o, &size_of, 24.0) {
                app.save_notes();
            }
        }
        if duplicate {
            app.duplicate_selected_notes();
        } else if archive {
            app.archive_selected_notes();
        } else if delete {
            app.delete_selected_notes();
        }
    }

    // Zoom controls
    egui::Area::new(Id::new("notes_zoom_hud"))
        .pivot(egui::Align2::LEFT_BOTTOM)
        .fixed_pos(Pos2::new(board.min.x + 16.0, board.max.y - 16.0))
        .order(egui::Order::Foreground)
        .show(ctx, |ui| {
            hud_frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    let z = app.config.notes_zoom;
                    if hud_button(ui, "−", 30.0, pal).on_hover_text("Zoom out (−)").clicked() {
                        zoom_notes_around(app, z / 1.18, board.center(), board);
                    }
                    let pct = format!("{}%", (z * 100.0).round() as i32);
                    if hud_button(ui, &pct, 52.0, pal).on_hover_text("Reset to 100%").clicked() {
                        zoom_notes_around(app, 1.0, board.center(), board);
                    }
                    if hud_button(ui, "+", 30.0, pal).on_hover_text("Zoom in (+)").clicked() {
                        zoom_notes_around(app, z * 1.18, board.center(), board);
                    }
                    hud_separator(ui, pal);
                    if hud_button(ui, "Fit", 40.0, pal).on_hover_text("Fit all notes (0)").clicked() {
                        fit_notes(ctx, app);
                    }
                });
            });
        });

    // Shortcut hints
    if board.width() > 900.0 {
        egui::Area::new(Id::new("notes_hint_hud"))
            .pivot(egui::Align2::RIGHT_BOTTOM)
            .fixed_pos(Pos2::new(board.max.x - 16.0, board.max.y - 18.0))
            .order(egui::Order::Foreground)
            .interactable(false)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    for (i, (key, what)) in [
                        ("Double-click", "add"),
                        ("Drag", "select"),
                        ("Corner", "resize"),
                        ("Backspace", "delete"),
                    ]
                    .iter()
                    .enumerate()
                    {
                        if i > 0 {
                            ui.add_space(8.0);
                        }
                        egui::Frame::new()
                            .fill(pal.bg_elevated)
                            .corner_radius(CornerRadius::same(5))
                            .inner_margin(egui::Margin::symmetric(6, 2))
                            .show(ui, |ui| {
                                ui.label(RichText::new(*key).size(11.5).color(pal.text_secondary));
                            });
                        ui.label(RichText::new(*what).size(11.5).color(pal.text_muted));
                    }
                });
            });
    }
}

fn danger_button(ui: &mut egui::Ui, label: &str, pal: Palette) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(58.0, 28.0), Sense::click());
    if resp.hovered() {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(7), overlay(pal.danger, 0.16));
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    ui.painter().text(
        rect.center(),
        egui::Align2::CENTER_CENTER,
        label,
        FontId::proportional(12.5),
        pal.danger,
    );
    resp
}
