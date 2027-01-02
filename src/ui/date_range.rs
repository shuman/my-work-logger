//! A period picked from a calendar: a button showing the range, and a popup with
//! two months side by side. Click the first day, then the last.

use crate::ui::theme::{bold, mix_color, ButtonFx, Palette};
use chrono::{Datelike, Duration, NaiveDate};
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Id, Key, RichText, Stroke, Vec2,
};

/// The open popup: the month on the left, and the first day clicked while the
/// last is still to come.
#[derive(Clone)]
struct Picker {
    month: NaiveDate,
    first: Option<NaiveDate>,
}

fn first_of_month(day: NaiveDate) -> NaiveDate {
    day.with_day(1).unwrap_or(day)
}

fn shift_month(month: NaiveDate, by: i32) -> NaiveDate {
    let index = month.year() * 12 + month.month0() as i32 + by;
    NaiveDate::from_ymd_opt(index.div_euclid(12), index.rem_euclid(12) as u32 + 1, 1).unwrap_or(month)
}

/// "28 Dec 2026 – 02 Jan 2027"; the year shows once when both days share it.
pub fn range_label(start: NaiveDate, end: NaiveDate) -> String {
    if start == end {
        start.format("%d %b %Y").to_string()
    } else if start.year() == end.year() {
        format!("{} – {}", start.format("%d %b"), end.format("%d %b %Y"))
    } else {
        format!("{} – {}", start.format("%d %b %Y"), end.format("%d %b %Y"))
    }
}

/// Ready-made periods offered beside the calendar, counted back from today.
pub fn quick_ranges(today: NaiveDate) -> Vec<(&'static str, NaiveDate, NaiveDate)> {
    let this_month = first_of_month(today);
    let last_month_end = this_month - Duration::days(1);
    vec![
        ("Last 7 days", today - Duration::days(6), today),
        ("Last 14 days", today - Duration::days(13), today),
        ("Last 30 days", today - Duration::days(29), today),
        ("Last month", first_of_month(last_month_end), last_month_end),
        ("Last 3 months", shift_month(this_month, -3), last_month_end),
        (
            "This year",
            NaiveDate::from_ymd_opt(today.year(), 1, 1).unwrap_or(today),
            today,
        ),
    ]
}

/// The month on the left when the popup opens: the one before the period's
/// last day, so that day's month is on the right and the past is in view.
fn opening_month(end: NaiveDate) -> NaiveDate {
    shift_month(first_of_month(end), -1)
}

/// Opens the popup of the picker with this id on its next frame.
pub fn open_range_picker(ctx: &egui::Context, id: Id, end: NaiveDate) {
    ctx.data_mut(|d| {
        d.insert_temp(
            id,
            Picker {
                month: opening_month(end),
                first: None,
            },
        )
    });
}

/// The button and, while open, its popup. Returns true when the period changed.
pub fn date_range_picker(
    ui: &mut egui::Ui,
    id: Id,
    start: &mut NaiveDate,
    end: &mut NaiveDate,
    today: NaiveDate,
    pal: Palette,
) -> bool {
    let mut picker = ui.data(|d| d.get_temp::<Picker>(id));
    let open = picker.is_some();

    let button = egui::Button::new(
        // Room on the right for the arrow drawn below
        RichText::new(format!("{}      ", range_label(*start, *end)))
            .size(13.5)
            .color(pal.text_primary),
    )
    .fill(pal.bg_elevated)
    .stroke(Stroke::new(
        1.0_f32,
        if open { pal.primary } else { pal.border },
    ))
    .corner_radius(CornerRadius::same(8))
    .min_size(Vec2::new(0.0, 32.0))
    .fx(8);
    let resp = ui.add(button).on_hover_text("Pick the period from a calendar");
    let tip = egui::pos2(resp.rect.right() - 15.0, resp.rect.center().y + 2.5);
    ui.painter().add(egui::Shape::convex_polygon(
        vec![tip + Vec2::new(-4.5, -5.0), tip + Vec2::new(4.5, -5.0), tip],
        pal.text_secondary,
        Stroke::NONE,
    ));
    if resp.clicked() {
        picker = if open {
            None
        } else {
            Some(Picker {
                month: opening_month(*end),
                first: None,
            })
        };
    }

    let mut changed = false;
    if let Some(mut state) = picker.take() {
        let (picked, rect) = popup(ui, id, &mut state, resp.rect, (*start, *end), today, pal);
        let pressed_outside = ui.input(|i| {
            i.pointer.any_pressed()
                && i.pointer
                    .interact_pos()
                    .is_some_and(|pos| !rect.contains(pos) && !resp.rect.contains(pos))
        });
        let escaped = ui.input(|i| i.key_pressed(Key::Escape));
        if let Some((a, b)) = picked {
            changed = (*start, *end) != (a, b);
            *start = a;
            *end = b;
        } else if escaped && state.first.is_some() {
            // The first Escape only takes back the first day
            state.first = None;
            picker = Some(state);
        } else if !(pressed_outside || escaped) {
            picker = Some(state);
        }
    }
    ui.data_mut(|d| match picker {
        Some(state) => d.insert_temp(id, state),
        None => {
            d.remove::<Picker>(id);
        }
    });
    changed
}

const DAY: Vec2 = Vec2::new(34.0, 30.0);
const PAD: f32 = 12.0;
const QUICK_W: f32 = 124.0;

/// Draws the popup. Returns the period once it is complete, and where the popup sits.
fn popup(
    ui: &egui::Ui,
    id: Id,
    state: &mut Picker,
    anchor: egui::Rect,
    current: (NaiveDate, NaiveDate),
    today: NaiveDate,
    pal: Palette,
) -> (Option<(NaiveDate, NaiveDate)>, egui::Rect) {
    let month_w = DAY.x * 7.0;
    let mut picked = None;
    let area = egui::Area::new(id.with("popup"))
        .order(egui::Order::Foreground)
        .pivot(egui::Align2::LEFT_TOP)
        .fixed_pos(egui::pos2(anchor.left(), anchor.bottom() + 6.0))
        .constrain(true)
        .sense(egui::Sense::CLICK)
        .show(ui.ctx(), |ui| {
            egui::Frame::new()
                .fill(pal.bg_elevated)
                .stroke(Stroke::new(1.0_f32, pal.border_strong))
                .corner_radius(CornerRadius::same(12))
                .shadow(egui::Shadow {
                    offset: [0, 8],
                    blur: 22,
                    spread: 0,
                    color: Color32::from_black_alpha(70),
                })
                .inner_margin(egui::Margin::same(PAD as i8))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(0.0, 0.0);
                    ui.horizontal_top(|ui| {
                        // ---- Ready-made periods ----
                        ui.vertical(|ui| {
                            ui.set_width(QUICK_W);
                            ui.spacing_mut().item_spacing.y = 2.0;
                            for (label, a, b) in quick_ranges(today) {
                                let selected = state.first.is_none() && current == (a, b);
                                let button = egui::Button::new(RichText::new(label).size(13.0).color(
                                    if selected { pal.text_primary } else { pal.text_secondary },
                                ))
                                .fill(if selected { pal.hover_fill() } else { Color32::TRANSPARENT })
                                .stroke(Stroke::NONE)
                                .corner_radius(CornerRadius::same(7))
                                .min_size(Vec2::new(QUICK_W, 30.0))
                                .sense(egui::Sense::CLICK)
                                .fx(7);
                                let left = egui::Layout::top_down_justified(Align::LEFT);
                                let clicked = ui
                                    .allocate_ui_with_layout(Vec2::new(QUICK_W, 30.0), left, |ui| {
                                        ui.style_mut().spacing.button_padding = Vec2::new(10.0, 4.0);
                                        ui.add(button).clicked()
                                    })
                                    .inner;
                                if clicked {
                                    picked = Some((a, b));
                                }
                            }
                        });
                        ui.add_space(PAD);
                        let (line, _) = ui.allocate_exact_size(
                            Vec2::new(1.0, DAY.y * 8.0 + 26.0),
                            egui::Sense::hover(),
                        );
                        ui.painter().vline(line.center().x, line.y_range(), Stroke::new(1.0_f32, pal.border));
                        ui.add_space(PAD);

                        // ---- Two months ----
                        ui.vertical(|ui| {
                            ui.set_width(month_w * 2.0 + PAD * 2.0);
                            // The day under the pointer, to show the range it would make
                            let hover_id = id.with("hover");
                            let hovered: Option<NaiveDate> = ui.data(|d| d.get_temp(hover_id));
                            let mut now_hovered = None;
                            let shown = match (state.first, hovered) {
                                (Some(first), Some(h)) => Some((first.min(h), first.max(h))),
                                (Some(first), None) => Some((first, first)),
                                (None, _) => Some(current),
                            };
                            ui.horizontal_top(|ui| {
                                for side in 0..2 {
                                    if side == 1 {
                                        ui.add_space(PAD * 2.0);
                                    }
                                    let month = shift_month(state.month, side);
                                    ui.vertical(|ui| {
                                        ui.set_width(month_w);
                                        let step = month_header(ui, month, side == 0, side == 1, pal);
                                        if step != 0 {
                                            state.month = shift_month(state.month, step);
                                        }
                                        let (clicked, hot) = month_grid(ui, month, shown, today, pal);
                                        if hot.is_some() {
                                            now_hovered = hot;
                                        }
                                        if let Some(day) = clicked {
                                            match state.first.take() {
                                                None => state.first = Some(day),
                                                Some(first) => picked = Some((first.min(day), first.max(day))),
                                            }
                                        }
                                    });
                                }
                            });
                            ui.data_mut(|d| match now_hovered {
                                Some(day) => d.insert_temp(hover_id, day),
                                None => {
                                    d.remove::<NaiveDate>(hover_id);
                                }
                            });

                            ui.add_space(6.0);
                            let hint = match (state.first, shown) {
                                (Some(_), Some((a, b))) if a != b => {
                                    format!("{}  ·  {} days. Click the last day.", range_label(a, b), (b - a).num_days() + 1)
                                }
                                (Some(first), _) => format!(
                                    "From {}. Now click the last day (the same day again for one day).",
                                    first.format("%d %b %Y")
                                ),
                                _ => "Click the first day, then the last.".to_string(),
                            };
                            ui.label(RichText::new(hint).size(12.5).color(pal.text_muted));
                        });
                    });
                });
        });
    (picked, area.response.rect)
}

/// The month's name with a step to the earlier month (on the left calendar) or
/// the later one (on the right). Returns -1, 0 or 1.
fn month_header(ui: &mut egui::Ui, month: NaiveDate, earlier: bool, later: bool, pal: Palette) -> i32 {
    let mut step = 0;
    let (row, _) = ui.allocate_exact_size(Vec2::new(DAY.x * 7.0, DAY.y), egui::Sense::hover());
    ui.painter().text(
        row.center(),
        egui::Align2::CENTER_CENTER,
        month.format("%B %Y").to_string(),
        FontId::new(13.5, bold()),
        pal.text_primary,
    );
    let nav = |label: &str, left: bool, tip: &str| {
        let rect = egui::Rect::from_min_size(
            egui::pos2(if left { row.left() } else { row.right() - DAY.y }, row.top()),
            Vec2::splat(DAY.y),
        );
        let resp = ui
            .interact(rect, ui.id().with((label, month)), egui::Sense::CLICK)
            .on_hover_text(tip);
        if resp.hovered() {
            ui.painter().rect_filled(rect, CornerRadius::same(7), pal.hover_fill());
            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
        }
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            label,
            FontId::proportional(16.0),
            pal.text_primary,
        );
        resp.clicked()
    };
    if earlier && nav("‹", true, "Earlier months") {
        step = -1;
    }
    if later && nav("›", false, "Later months") {
        step = 1;
    }
    step
}

/// One month's days, with the range `shown` marked. Returns the day clicked and
/// the day under the pointer.
fn month_grid(
    ui: &mut egui::Ui,
    month: NaiveDate,
    shown: Option<(NaiveDate, NaiveDate)>,
    today: NaiveDate,
    pal: Palette,
) -> (Option<NaiveDate>, Option<NaiveDate>) {
    let mut clicked = None;
    let mut hot = None;
    ui.horizontal(|ui| {
        for name in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"] {
            let (cell, _) = ui.allocate_exact_size(Vec2::new(DAY.x, 22.0), egui::Sense::hover());
            ui.painter().text(
                cell.center(),
                egui::Align2::CENTER_CENTER,
                name,
                FontId::new(10.5, bold()),
                pal.text_muted,
            );
        }
    });
    let band = mix_color(pal.bg_elevated, pal.primary, 0.26);
    let lead = month.weekday().num_days_from_monday() as i64;
    let first = month - Duration::days(lead);
    // Six weeks, so the popup never changes height
    for week in 0..6 {
        ui.horizontal(|ui| {
            for weekday in 0..7 {
                let day = first + Duration::days(week * 7 + weekday);
                if day.month() != month.month() {
                    // Days of the neighbouring months show in their own calendar
                    ui.allocate_exact_size(DAY, egui::Sense::hover());
                    continue;
                }
                let (cell, resp) = ui.allocate_exact_size(DAY, egui::Sense::CLICK);
                let inner = cell.shrink2(Vec2::new(0.0, 2.0));
                let (is_start, is_end, inside) = match shown {
                    Some((a, b)) => (day == a, day == b, day >= a && day <= b),
                    None => (false, false, false),
                };
                if inside && !(is_start && is_end) {
                    // The band runs edge to edge between the two ends
                    let mut strip = inner;
                    if is_start {
                        strip.set_left(cell.center().x);
                    }
                    if is_end {
                        strip.set_right(cell.center().x);
                    }
                    ui.painter().rect_filled(strip, CornerRadius::ZERO, band);
                }
                let round = CornerRadius::same(8);
                let end_cell = is_start || is_end;
                if end_cell {
                    ui.painter().rect_filled(inner.shrink2(Vec2::new(1.0, 0.0)), round, pal.primary);
                } else if resp.hovered() {
                    ui.painter().rect_filled(inner.shrink2(Vec2::new(1.0, 0.0)), round, pal.hover_fill());
                }
                if day == today && !end_cell {
                    ui.painter().rect_stroke(
                        inner.shrink2(Vec2::new(1.5, 0.5)),
                        round,
                        Stroke::new(1.0_f32, pal.primary),
                        egui::StrokeKind::Inside,
                    );
                }
                ui.painter().text(
                    cell.center(),
                    egui::Align2::CENTER_CENTER,
                    day.day().to_string(),
                    FontId::proportional(13.0),
                    if end_cell { pal.primary_text } else { pal.text_primary },
                );
                if resp.hovered() {
                    hot = Some(day);
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if resp.clicked() {
                    clicked = Some(day);
                }
            }
        });
    }
    (clicked, hot)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(y: i32, m: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, day).unwrap()
    }

    #[test]
    fn the_range_reads_without_repeating_the_year() {
        assert_eq!(range_label(d(2027, 1, 2), d(2027, 1, 2)), "02 Jan 2027");
        assert_eq!(range_label(d(2027, 1, 2), d(2027, 1, 15)), "02 Jan – 15 Jan 2027");
        assert_eq!(range_label(d(2026, 12, 28), d(2027, 1, 2)), "28 Dec 2026 – 02 Jan 2027");
    }

    #[test]
    fn quick_ranges_count_back_from_today() {
        let today = d(2027, 1, 2);
        let of = |name: &str| {
            let (_, a, b) = quick_ranges(today).into_iter().find(|r| r.0 == name).unwrap();
            (a, b)
        };
        assert_eq!(of("Last 7 days"), (d(2026, 12, 27), today));
        assert_eq!(of("Last 30 days"), (d(2026, 12, 4), today));
        assert_eq!(of("Last month"), (d(2026, 12, 1), d(2026, 12, 31)));
        assert_eq!(of("Last 3 months"), (d(2026, 10, 1), d(2026, 12, 31)));
        assert_eq!(of("This year"), (d(2027, 1, 1), today));
        assert_eq!(shift_month(d(2027, 1, 1), -1), d(2026, 12, 1));
        assert_eq!(shift_month(d(2026, 12, 1), 1), d(2027, 1, 1));
    }

    /// Runs one frame with the pointer at `at`, pressed or released there.
    fn frame(
        ctx: &egui::Context,
        time: f64,
        events: Vec<egui::Event>,
        range: &mut (NaiveDate, NaiveDate),
    ) -> bool {
        let mut changed = false;
        let input = egui::RawInput {
            time: Some(time),
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, Vec2::new(1200.0, 800.0))),
            events,
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let (mut a, mut b) = *range;
                changed = date_range_picker(ui, Id::new("t"), &mut a, &mut b, d(2027, 1, 2), Palette::for_mode(crate::model::ThemeMode::Dark));
                *range = (a, b);
            });
        });
        changed
    }

    fn click(ctx: &egui::Context, time: &mut f64, pos: egui::Pos2, range: &mut (NaiveDate, NaiveDate)) -> bool {
        let button = |pressed| egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        };
        let mut changed = false;
        for events in [vec![egui::Event::PointerMoved(pos)], vec![button(true)], vec![button(false)], vec![]] {
            *time += 0.05;
            changed |= frame(ctx, *time, events, range);
        }
        changed
    }

    #[test]
    fn two_clicks_in_any_order_make_the_period() {
        let ctx = egui::Context::default();
        crate::ui::theme::install_fonts(&ctx);
        let mut range = (d(2027, 1, 2), d(2027, 1, 2));
        let mut time = 0.0;
        frame(&ctx, time, vec![], &mut range);
        let id = Id::new("t");
        open_range_picker(&ctx, id, range.1);
        frame(&ctx, 0.01, vec![], &mut range);
        frame(&ctx, 0.02, vec![], &mut range);
        let popup = ctx
            .memory(|m| m.area_rect(id.with("popup")))
            .expect("the popup is open");
        // January 2027 is the right-hand month. It starts on a Friday: the 20th
        // is in week 3, column 2
        let days = popup.min
            + Vec2::new(PAD + QUICK_W + PAD + 1.0 + PAD + DAY.x * 7.0 + PAD * 2.0, PAD + DAY.y + 22.0);
        let cell = |week: f32, col: f32| days + Vec2::new(DAY.x * (col + 0.5), DAY.y * (week + 0.5));
        // The later day first, then the earlier one
        assert!(!click(&ctx, &mut time, cell(3.0, 2.0), &mut range));
        assert_eq!(range, (d(2027, 1, 2), d(2027, 1, 2)), "one click changes nothing yet");
        assert!(click(&ctx, &mut time, cell(1.0, 0.0), &mut range));
        assert_eq!(range, (d(2027, 1, 4), d(2027, 1, 20)));
        // The popup closed once the period was complete
        assert!(ctx.data(|d| d.get_temp::<Picker>(id)).is_none());
    }
}
