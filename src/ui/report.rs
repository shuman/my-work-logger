use crate::app::WorkLoggerApp;
use crate::engine::WorkEngine;
use crate::engine::{memo_summary, normalize_memo};
use crate::export::{export_memo_summary_csv, export_report_csv};
use crate::model::MemoGroup;
use crate::ui::modals::segmented_option;
use crate::model::{format_hms, format_short_hm, time_span_label, BillableFilter, DateRangePreset, RoundingRule};
use crate::ui::theme::{bold, ButtonFx, date_field, duration_field, delete_icon_button, mix_color, parse_hex_color, Palette};
use chrono::{Datelike, NaiveDate, Utc};
use eframe::egui::{self, CornerRadius, FontId, Pos2, Rect, RichText, Stroke, Vec2};

pub fn render_report_view(ctx: &egui::Context, app: &mut WorkLoggerApp, pal: Palette) {
    let now = Utc::now();
    let today_local = app.engine.day_of(now);
    let month_end = crate::engine::last_day_of_month(today_local);
    let in_second_half = today_local.day() >= 16;
    // The second-half pill only exists from the 16th on; if the month rolled over
    // while it was selected, fall back to the first half.
    if app.report_range == DateRangePreset::SecondHalf && !in_second_half {
        app.report_range = DateRangePreset::FirstHalf;
    }
    let (start_date, end_date) = WorkEngine::date_bounds(
        app.report_range,
        app.report_custom_start,
        app.report_custom_end,
        today_local,
    );
    let rows = app.engine.build_report_rows(
        start_date,
        end_date,
        app.report_client_filter.as_deref(),
        app.report_billable_filter,
        app.report_rounding,
        now,
    );
    let rollups = WorkEngine::client_rollups(&rows);
    let memo_groups = memo_summary(&rows);
    let rhythm = app.engine.daily_rhythm(now);

    let total_secs: u64 = rows.iter().map(|r| r.rounded_secs).sum();
    let billable_secs: u64 = rows
        .iter()
        .filter(|r| r.billable)
        .map(|r| r.rounded_secs)
        .sum();
    let non_billable_secs = total_secs.saturating_sub(billable_secs);
    let total_amount: f64 = rows.iter().map(|r| r.amount).sum();
    let util_pct = if total_secs > 0 {
        ((billable_secs as f64 / total_secs as f64) * 100.0).round() as u32
    } else {
        0
    };

    let mut delete_session_id: Option<String> = None;
    let mut save_edited_session: Option<(String, String, u64, Option<NaiveDate>)> = None;
    let mut create_invoice = false;
    let mut trigger_csv_export = false;
    let mut open_manual_modal = false;

    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(pal.bg_canvas)
                .inner_margin(egui::Margin::ZERO),
        )
        .show(ctx, |ui| {
            // The scroll area spans the whole panel so the overlay scrollbar sits on
            // the window edge; page padding lives inside the scrolled content.
            const PAD_X: f32 = 28.0;
            const PAD_Y: f32 = 22.0;
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                let full_w = (ui.available_width() - PAD_X * 2.0).max(0.0);
                let content_w = full_w.min(1180.0);
                ui.add_space(PAD_Y);
                ui.horizontal_top(|ui| {
                ui.add_space(PAD_X + ((full_w - content_w) * 0.5).max(0.0));
                ui.vertical(|ui| {
                ui.set_width(content_w);

                // ---- Header + Export CSV ----
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 4.0;
                        ui.label(
                            RichText::new("Time Report & Billing")
                                .size(24.0)
                                .family(bold())
                                .color(pal.text_primary),
                        );
                        ui.label(
                            RichText::new(format!(
                                "{} – {}  ·  Review sessions, client rollups and rounding, then export or invoice.",
                                start_date.format("%b %d, %Y"),
                                end_date.format("%b %d, %Y")
                            ))
                            .size(13.5)
                            .color(pal.text_secondary),
                        );
                    });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let csv_btn = egui::Button::new(
                            RichText::new("Export CSV")
                                .size(14.0)
                                .family(bold())
                                .color(pal.primary_text),
                        )
                        .fill(pal.primary)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(0.0, 34.0))
                        .fx(8);
                        if ui.add(csv_btn).clicked() {
                            trigger_csv_export = true;
                        }

                        let invoice_btn = egui::Button::new(
                            RichText::new("Create invoice")
                                .size(14.0)
                                .family(bold())
                                .color(pal.text_primary),
                        )
                        .fill(pal.bg_elevated)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(0.0, 34.0))
                        .fx(8);
                        if ui
                            .add(invoice_btn)
                            .on_hover_text("An invoice for this period: one row per day and task")
                            .clicked()
                        {
                            create_invoice = true;
                        }

                        let manual_btn = egui::Button::new(
                            RichText::new("+ Manual Entry")
                                .size(14.0)
                                .family(bold())
                                .color(pal.text_primary),
                        )
                        .fill(pal.bg_elevated)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(0.0, 34.0))
                        .fx(8);
                        if ui.add(manual_btn).clicked() {
                            open_manual_modal = true;
                        }
                    });
                });

                ui.add_space(16.0);

                // ---- Filters Bar ----
                egui::Frame::new()
                    .fill(pal.bg_surface)
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(egui::Margin::symmetric(12, 10))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = Vec2::new(10.0, 8.0);
                            egui::Frame::new()
                                .fill(pal.bg_canvas)
                                .corner_radius(CornerRadius::same(9))
                                .inner_margin(egui::Margin::same(3))
                                .show(ui, |ui| {
                            ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            range_pill(
                                ui,
                                "Today",
                                app.report_range == DateRangePreset::Today,
                                pal,
                                || app.report_range = DateRangePreset::Today,
                            );
                            range_pill(
                                ui,
                                "This Week",
                                app.report_range == DateRangePreset::ThisWeek,
                                pal,
                                || app.report_range = DateRangePreset::ThisWeek,
                            );
                            range_pill(
                                ui,
                                "This Month",
                                app.report_range == DateRangePreset::ThisMonth,
                                pal,
                                || app.report_range = DateRangePreset::ThisMonth,
                            );
                            range_pill(
                                ui,
                                &format!("{} 1–15", today_local.format("%b")),
                                app.report_range == DateRangePreset::FirstHalf,
                                pal,
                                || app.report_range = DateRangePreset::FirstHalf,
                            );
                            if in_second_half {
                                range_pill(
                                    ui,
                                    &format!(
                                        "{} 16–{}",
                                        today_local.format("%b"),
                                        month_end.day()
                                    ),
                                    app.report_range == DateRangePreset::SecondHalf,
                                    pal,
                                    || app.report_range = DateRangePreset::SecondHalf,
                                );
                            }
                            range_pill(
                                ui,
                                "Custom",
                                app.report_range == DateRangePreset::Custom,
                                pal,
                                || app.report_range = DateRangePreset::Custom,
                            );
                            });
                                });

                            if app.report_range == DateRangePreset::Custom {
                                ui.label(
                                    RichText::new("From:").size(13.0).color(pal.text_secondary),
                                );
                                if ui
                                    .add(
                                        egui::TextEdit::singleline(
                                            &mut app.report_custom_start_str,
                                        )
                                        .desired_width(104.0)
                                        .margin(Vec2::new(8.0, 6.0)),
                                    )
                                    .changed()
                                {
                                    if let Ok(d) = NaiveDate::parse_from_str(
                                        &app.report_custom_start_str,
                                        "%Y-%m-%d",
                                    ) {
                                        app.report_custom_start = d;
                                    }
                                }
                                ui.label(
                                    RichText::new("To:").size(13.0).color(pal.text_secondary),
                                );
                                if ui
                                    .add(
                                        egui::TextEdit::singleline(&mut app.report_custom_end_str)
                                            .desired_width(104.0)
                                            .margin(Vec2::new(8.0, 6.0)),
                                    )
                                    .changed()
                                {
                                    if let Ok(d) = NaiveDate::parse_from_str(
                                        &app.report_custom_end_str,
                                        "%Y-%m-%d",
                                    ) {
                                        app.report_custom_end = d;
                                    }
                                }
                            }

                            ui.separator();

                            let clients = app.engine.unique_clients();
                            let selected_client = app
                                .report_client_filter
                                .as_deref()
                                .unwrap_or("All Clients");
                            egui::ComboBox::from_id_salt("report_client_combo")
                                .selected_text(RichText::new(selected_client).size(13.5))
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut app.report_client_filter,
                                        None,
                                        "All Clients",
                                    );
                                    for cl in clients {
                                        ui.selectable_value(
                                            &mut app.report_client_filter,
                                            Some(cl.clone()),
                                            cl,
                                        );
                                    }
                                });

                            let type_label = match app.report_billable_filter {
                                BillableFilter::All => "All Work",
                                BillableFilter::BillableOnly => "Billable Only",
                                BillableFilter::NonBillableOnly => "Non-Billable / Learning",
                            };
                            egui::ComboBox::from_id_salt("report_type_combo")
                                .selected_text(RichText::new(type_label).size(13.5))
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut app.report_billable_filter,
                                        BillableFilter::All,
                                        "All Work",
                                    );
                                    ui.selectable_value(
                                        &mut app.report_billable_filter,
                                        BillableFilter::BillableOnly,
                                        "Billable Only",
                                    );
                                    ui.selectable_value(
                                        &mut app.report_billable_filter,
                                        BillableFilter::NonBillableOnly,
                                        "Non-Billable / Learning",
                                    );
                                });

                            ui.label(
                                RichText::new("Rounding:")
                                    .size(13.0)
                                    .color(pal.text_secondary),
                            );
                            egui::ComboBox::from_id_salt("report_rounding_combo")
                                .selected_text(RichText::new(app.report_rounding.label()).size(13.5))
                                .show_ui(ui, |ui| {
                                    ui.selectable_value(
                                        &mut app.report_rounding,
                                        RoundingRule::Exact,
                                        RoundingRule::Exact.label(),
                                    );
                                    ui.selectable_value(
                                        &mut app.report_rounding,
                                        RoundingRule::Min15,
                                        RoundingRule::Min15.label(),
                                    );
                                    ui.selectable_value(
                                        &mut app.report_rounding,
                                        RoundingRule::Min30,
                                        RoundingRule::Min30.label(),
                                    );
                                });
                        });
                    });

                ui.add_space(16.0);

                // ---- 4 KPI Cards ----
                let curr = &app.config.currency_symbol;
                ui.columns(4, |cols| {
                    kpi_card(
                        &mut cols[0],
                        "Total Tracked",
                        &format_hms(total_secs),
                        &format!("{:.2} hrs", total_secs as f64 / 3600.0),
                        pal.primary,
                        pal,
                    );
                    kpi_card(
                        &mut cols[1],
                        "Billable Hours",
                        &format!("{:.2}h", billable_secs as f64 / 3600.0),
                        &format!("{util_pct}% utilization"),
                        pal.running_green,
                        pal,
                    );
                    kpi_card(
                        &mut cols[2],
                        "Estimated Billing",
                        &format!("{curr}{total_amount:.2}"),
                        &format!("Rounding: {}", app.report_rounding.label()),
                        pal.warning,
                        pal,
                    );
                    kpi_card(
                        &mut cols[3],
                        "Learning / Internal",
                        &format_short_hm(non_billable_secs),
                        "Excluded from invoices",
                        egui::Color32::from_rgb(168, 85, 247),
                        pal,
                    );
                });

                ui.add_space(16.0);

                // ---- Client Group Rollup Bars + 5-Day Focus Rhythm ----
                ui.columns(2, |cols| {
                    egui::Frame::new()
                        .fill(pal.bg_surface)
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(egui::Margin::same(18))
                        .show(&mut cols[0], |ui| {
                            ui.label(
                                RichText::new("Breakdown by Client Group")
                                    .size(16.0)
                                    .family(bold())
                                    .color(pal.text_primary),
                            );
                            ui.label(
                                RichText::new("Multiple sticky notes under one client combine automatically.")
                                    .size(12.5)
                                    .color(pal.text_muted),
                            );
                            ui.add_space(12.0);

                            if rollups.is_empty() {
                                ui.label(
                                    RichText::new("No tracked time for this filter.")
                                        .size(13.5)
                                        .color(pal.text_muted),
                                );
                            } else {
                                let max_secs = rollups
                                    .iter()
                                    .map(|r| r.total_secs)
                                    .max()
                                    .unwrap_or(1)
                                    .max(1);
                                for item in &rollups {
                                    let accent = parse_hex_color(&item.color_hex);
                                    ui.horizontal(|ui| {
                                        let (d, _) = ui.allocate_exact_size(
                                            Vec2::splat(10.0),
                                            egui::Sense::hover(),
                                        );
                                        ui.painter().circle_filled(d.center(), 5.0, accent);
                                        ui.label(
                                            RichText::new(&item.client)
                                                .size(14.0)
                                                .family(bold())
                                                .color(pal.text_primary),
                                        );
                                        ui.label(
                                            RichText::new(format!(
                                                "({} {})",
                                                item.board_count,
                                                if item.board_count == 1 {
                                                    "board"
                                                } else {
                                                    "boards"
                                                }
                                            ))
                                            .size(12.5)
                                            .color(pal.text_muted),
                                        );
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                let amt = if item.billable {
                                                    format!("{curr}{:.0}", item.total_amount)
                                                } else {
                                                    "Internal".to_string()
                                                };
                                                ui.label(
                                                    RichText::new(amt)
                                                        .font(FontId::monospace(13.5))
                                                        .color(pal.text_secondary),
                                                );
                                                ui.label(
                                                    RichText::new(format_short_hm(item.total_secs))
                                                        .font(FontId::monospace(14.0))
                                                        .color(pal.text_primary),
                                                );
                                            },
                                        );
                                    });
                                    let pct =
                                        (item.total_secs as f32 / max_secs as f32).clamp(0.03, 1.0);
                                    let (bar_rect, _) = ui.allocate_exact_size(
                                        Vec2::new(ui.available_width(), 6.0),
                                        egui::Sense::hover(),
                                    );
                                    ui.painter().rect_filled(
                                        bar_rect,
                                        CornerRadius::same(99),
                                        pal.bg_elevated,
                                    );
                                    let fill_rect = Rect::from_min_size(
                                        bar_rect.min,
                                        Vec2::new(bar_rect.width() * pct, bar_rect.height()),
                                    );
                                    ui.painter().rect_filled(
                                        fill_rect,
                                        CornerRadius::same(99),
                                        accent,
                                    );
                                    ui.add_space(14.0);
                                }
                            }
                        });

                    egui::Frame::new()
                        .fill(pal.bg_surface)
                        .stroke(Stroke::new(1.0_f32, pal.border))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(egui::Margin::same(18))
                        .show(&mut cols[1], |ui| {
                            ui.label(
                                RichText::new("Daily Focus Rhythm")
                                    .size(16.0)
                                    .family(bold())
                                    .color(pal.text_primary),
                            );
                            ui.label(
                                RichText::new("Last 5 days total hours tracked")
                                    .size(12.5)
                                    .color(pal.text_muted),
                            );
                            ui.add_space(14.0);

                            let (chart_rect, _) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), 150.0),
                                egui::Sense::hover(),
                            );
                            let painter = ui.painter_at(chart_rect.expand(2.0));
                            let max_data = rhythm
                                .iter()
                                .map(|(_, h, _)| *h)
                                .fold(0.0_f32, f32::max);
                            // Round the scale up to a friendly whole number of hours
                            let scale_max = if max_data <= 1.0 {
                                1.0
                            } else if max_data <= 4.0 {
                                max_data.ceil()
                            } else {
                                (max_data / 2.0).ceil() * 2.0
                            };
                            let label_h = 22.0;
                            let value_h = 18.0;
                            let plot_top = chart_rect.min.y + value_h;
                            let plot_bottom = chart_rect.max.y - label_h;
                            let plot_h = plot_bottom - plot_top;

                            // Gridlines at 0, 50%, 100%
                            for frac in [0.0_f32, 0.5, 1.0] {
                                let y = plot_bottom - plot_h * frac;
                                painter.hline(
                                    chart_rect.x_range(),
                                    y,
                                    Stroke::new(1.0_f32, if frac == 0.0 { pal.border_strong } else { pal.border }),
                                );
                            }

                            let col_w = chart_rect.width() / rhythm.len().max(1) as f32;
                            for (idx, (day_label, hrs, is_today)) in rhythm.iter().enumerate() {
                                let cx = chart_rect.min.x + col_w * (idx as f32 + 0.5);
                                let bar_w = (col_w * 0.42).clamp(18.0, 40.0);
                                let frac = (*hrs / scale_max).clamp(0.0, 1.0);
                                let bar_h = if *hrs > 0.0 { (plot_h * frac).max(4.0) } else { 0.0 };
                                let bar_rect = Rect::from_min_max(
                                    Pos2::new(cx - bar_w * 0.5, plot_bottom - bar_h),
                                    Pos2::new(cx + bar_w * 0.5, plot_bottom),
                                );
                                if bar_h > 0.0 {
                                    let fill = if *is_today {
                                        pal.primary
                                    } else {
                                        mix_color(pal.bg_surface, pal.primary, 0.45)
                                    };
                                    painter.rect_filled(
                                        bar_rect,
                                        CornerRadius {
                                            nw: 5,
                                            ne: 5,
                                            sw: 0,
                                            se: 0,
                                        },
                                        fill,
                                    );
                                }
                                let value_text = if *hrs <= 0.0 {
                                    "–".to_string()
                                } else {
                                    format_short_hm((*hrs * 3600.0).round() as u64)
                                };
                                painter.text(
                                    Pos2::new(cx, bar_rect.min.y - 9.0),
                                    egui::Align2::CENTER_CENTER,
                                    value_text,
                                    FontId::proportional(12.0),
                                    if *is_today { pal.text_primary } else { pal.text_muted },
                                );
                                painter.text(
                                    Pos2::new(cx, chart_rect.max.y - 8.0),
                                    egui::Align2::CENTER_CENTER,
                                    day_label,
                                    if *is_today {
                                        FontId::new(12.5, bold())
                                    } else {
                                        FontId::proportional(12.5)
                                    },
                                    if *is_today {
                                        pal.text_primary
                                    } else {
                                        pal.text_muted
                                    },
                                );
                            }
                        });
                });

                ui.add_space(16.0);

                // ---- Detailed Session Log Table with Inline Edit ----
                egui::Frame::new()
                    .fill(pal.bg_surface)
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(egui::Margin::same(18))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(if app.report_by_memo {
                                    "Memo Summary"
                                } else {
                                    "Session Log"
                                })
                                .size(16.0)
                                .family(bold())
                                .color(pal.text_primary),
                            );
                            ui.label(
                                RichText::new(if app.report_by_memo {
                                    format!("{} memos from {} sessions", memo_groups.len(), rows.len())
                                } else {
                                    format!("{} sessions", rows.len())
                                })
                                .size(13.0)
                                .color(pal.text_muted),
                            );
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                if segmented_option(ui, "Memo summary", app.report_by_memo, pal, 120.0) {
                                    app.report_by_memo = true;
                                }
                                if segmented_option(ui, "Sessions", !app.report_by_memo, pal, 90.0) {
                                    app.report_by_memo = false;
                                }
                            });
                        });
                        ui.add_space(12.0);

                        if rows.is_empty() {
                            ui.add_space(12.0);
                            ui.label(
                                RichText::new("No sessions match your current filter.")
                                    .size(14.0)
                                    .color(pal.text_muted),
                            );
                        } else if app.report_by_memo {
                            render_memo_summary(ui, &memo_groups, curr, pal);
                        } else {
                            for row in &rows {
                                let accent = parse_hex_color(&row.color_hex);
                                let is_editing = row.session_id.as_deref().is_some()
                                    && app.editing_session_id == row.session_id;

                                egui::Frame::new()
                                    .fill(if is_editing { pal.bg_elevated } else { pal.desc_fill() })
                                    .stroke(if is_editing {
                                        Stroke::new(1.0_f32, pal.primary)
                                    } else {
                                        Stroke::NONE
                                    })
                                    .corner_radius(CornerRadius::same(10))
                                    .inner_margin(egui::Margin::symmetric(14, 11))
                                    .show(ui, |ui| {
                                        if is_editing {
                                            ui.set_width(ui.available_width());
                                            if let Some(sid) = row.session_id.as_ref() {
                                                ui.label(
                                                    RichText::new(format!(
                                                        "Editing: {} ({})",
                                                        row.card_title, row.client
                                                    ))
                                                    .size(13.5)
                                                    .family(bold())
                                                    .color(pal.primary),
                                                );
                                                ui.add_space(6.0);
                                                ui.horizontal_wrapped(|ui| {
                                                    ui.add(
                                                        egui::TextEdit::singleline(
                                                            &mut app.editing_session_desc,
                                                        )
                                                        .desired_width(380.0)
                                                        .margin(Vec2::new(10.0, 8.0))
                                                        .font(FontId::proportional(14.0)),
                                                    );
                                                    let mins = duration_field(
                                                        ui,
                                                        &mut app.editing_session_dur,
                                                        96.0,
                                                        pal,
                                                    );
                                                    ui.label(
                                                        RichText::new("on")
                                                            .size(13.0)
                                                            .color(pal.text_secondary),
                                                    );
                                                    let date = date_field(
                                                        ui,
                                                        &mut app.editing_session_date,
                                                        104.0,
                                                        today_local,
                                                        "Same day",
                                                        pal,
                                                    );
                                                    let save = egui::Button::new(
                                                        RichText::new("Save")
                                                            .family(bold())
                                                            .color(pal.primary_text),
                                                    )
                                                    .fill(pal.primary)
                                                    .min_size(Vec2::new(76.0, 34.0))
                                                    .fx(8);
                                                    if let (true, Some(m), Ok(day)) = (
                                                        ui.add_enabled(mins.is_some() && date.is_ok(), save).clicked(),
                                                        mins,
                                                        date,
                                                    ) {
                                                        save_edited_session = Some((
                                                            sid.clone(),
                                                            app.editing_session_desc.clone(),
                                                            m * 60,
                                                            day,
                                                        ));
                                                    }
                                                    if ui
                                                        .add(
                                                            egui::Button::new("Cancel")
                                                                .min_size(Vec2::new(76.0, 34.0))
                                                                .fx(8),
                                                        )
                                                        .clicked()
                                                    {
                                                        app.editing_session_id = None;
                                                    }
                                                });
                                            }
                                        } else {
                                            ui.horizontal(|ui| {
                                                let (dot, _) = ui.allocate_exact_size(
                                                    Vec2::splat(10.0),
                                                    egui::Sense::hover(),
                                                );
                                                ui.painter().circle_filled(dot.center(), 5.0, accent);

                                                ui.vertical(|ui| {
                                                    ui.spacing_mut().item_spacing.y = 3.0;
                                                    ui.horizontal(|ui| {
                                                        ui.label(
                                                            RichText::new(&row.card_title)
                                                                .size(14.0)
                                                                .family(bold())
                                                                .color(pal.text_primary),
                                                        );
                                                        ui.label(
                                                            RichText::new(format!(
                                                                "·  {}",
                                                                row.client
                                                            ))
                                                            .size(13.0)
                                                            .color(pal.text_secondary),
                                                        );
                                                    });
                                                    ui.label(
                                                        RichText::new(&row.description)
                                                            .size(13.5)
                                                            .color(pal.text_secondary),
                                                    );
                                                });

                                                ui.with_layout(
                                                    egui::Layout::right_to_left(egui::Align::Center),
                                                    |ui| {
                                                        if let Some(dev) = &row.remote_device {
                                                            ui.label(
                                                                RichText::new(format!("In progress on {dev}"))
                                                                    .size(12.5)
                                                                    .color(pal.running_green),
                                                            );
                                                        } else if let Some(sid) = &row.session_id {
                                                            if delete_icon_button(
                                                                ui,
                                                                pal,
                                                                "Delete session",
                                                            )
                                                            .clicked()
                                                            {
                                                                delete_session_id =
                                                                    Some(sid.clone());
                                                            }
                                                            let edit_btn = egui::Button::new(
                                                                RichText::new("Edit")
                                                                    .size(12.5)
                                                                    .color(pal.text_primary),
                                                            )
                                                            .fill(pal.bg_elevated)
                                                            .stroke(Stroke::NONE)
                                                            .corner_radius(CornerRadius::same(7))
                                                            .min_size(Vec2::new(54.0, 30.0))
                                                            .fx(7);
                                                            if ui.add(edit_btn).clicked() {
                                                                app.editing_session_id =
                                                                    Some(sid.clone());
                                                                app.editing_session_desc =
                                                                    row.description.clone();
                                                                app.editing_session_dur =
                                                                    (row.raw_secs / 60).max(1).to_string();
                                                                app.editing_session_date =
                                                                    row.day.format("%Y-%m-%d").to_string();
                                                            }
                                                        }

                                                        ui.add_space(6.0);
                                                        let bill_str = if row.billable {
                                                            format!("{curr}{:.2}", row.amount)
                                                        } else {
                                                            "—".to_string()
                                                        };
                                                        ui.label(
                                                            RichText::new(bill_str)
                                                                .font(FontId::monospace(14.0))
                                                                .color(if row.billable {
                                                                    pal.running_green
                                                                } else {
                                                                    pal.text_muted
                                                                }),
                                                        );

                                                        ui.add_space(12.0);
                                                        ui.label(
                                                            RichText::new(format_hms(
                                                                row.rounded_secs,
                                                            ))
                                                            .font(FontId::monospace(14.0))
                                                            .color(pal.text_primary),
                                                        );

                                                        ui.add_space(12.0);
                                                        let win = if row.is_live {
                                                            if row.is_running {
                                                                "Active now".to_string()
                                                            } else {
                                                                "Paused".to_string()
                                                            }
                                                        } else if row.manual {
                                                            format!("{} • Manual", row.day.format("%b %d"))
                                                        } else {
                                                            format!(
                                                                "{} {}",
                                                                row.day.format("%b %d"),
                                                                time_span_label(row.started_at, row.ended_at)
                                                            )
                                                        };
                                                        ui.label(
                                                            RichText::new(win)
                                                                .size(13.0)
                                                                .color(if row.is_running {
                                                                    pal.running_green
                                                                } else {
                                                                    pal.text_secondary
                                                                }),
                                                        );
                                                    },
                                                );
                                            });
                                        }
                                    });
                                ui.add_space(6.0);
                            }
                        }
                    });
                ui.add_space(24.0);
                });
                });
                ui.add_space(PAD_Y);
            });
        });

    if let Some(sid) = delete_session_id {
        app.delete_session(&sid);
    }
    if let Some((sid, desc, secs, day)) = save_edited_session {
        app.update_session(&sid, desc, secs, day);
        app.editing_session_id = None;
    }
    if open_manual_modal {
        app.open_manual_entry_modal();
    }
    if create_invoice {
        app.open_new_invoice(app.report_client_filter.clone(), Some((start_date, end_date)));
    }
    if trigger_csv_export {
        let default_name = format!(
            "work-{}-{}-to-{}.csv",
            if app.report_by_memo { "memo-summary" } else { "log" },
            start_date.format("%Y-%m-%d"),
            end_date.format("%Y-%m-%d")
        );
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name(&default_name)
            .add_filter("CSV", &["csv"])
            .save_file()
        {
            let result = if app.report_by_memo {
                export_memo_summary_csv(&path, &memo_groups, &app.config.currency_symbol)
            } else {
                export_report_csv(&path, &rows, &app.config.currency_symbol)
            };
            match result {
                Ok(()) => app.show_toast(format!(
                    "Exported {} sessions to {}",
                    rows.len(),
                    path.file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("CSV")
                )),
                Err(err) => app.show_toast(format!("CSV export failed: {err}")),
            }
        }
    }
}

fn range_pill(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    pal: Palette,
    on_click: impl FnOnce(),
) {
    let btn = egui::Button::new(
        RichText::new(label)
            .size(13.0)
            .family(bold())
            .color(if selected {
                pal.text_primary
            } else {
                pal.text_muted
            }),
    )
    .fill(if selected {
        pal.bg_elevated
    } else {
        egui::Color32::TRANSPARENT
    })
    .stroke(Stroke::NONE)
    .corner_radius(CornerRadius::same(7))
    .min_size(Vec2::new(84.0, 28.0))
    .fx(7);
    if ui.add(btn).clicked() {
        on_click();
    }
}

pub(crate) fn kpi_card(
    ui: &mut egui::Ui,
    title: &str,
    value: &str,
    sub: &str,
    value_color: egui::Color32,
    pal: Palette,
) {
    egui::Frame::new()
        .fill(pal.bg_surface)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(18, 16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 7.0;
                let (d, _) = ui.allocate_exact_size(Vec2::splat(7.0), egui::Sense::hover());
                ui.painter().circle_filled(d.center(), 3.0, value_color);
                ui.label(RichText::new(title).size(12.5).color(pal.text_secondary));
            });
            ui.add_space(4.0);
            ui.label(
                RichText::new(value)
                    .font(FontId::monospace(26.0))
                    .color(pal.text_primary),
            );
            ui.label(RichText::new(sub).size(12.0).color(pal.text_muted));
        });
}

/// Memos added up per client and box: a header per box with its total, then one
/// line per memo ("Review PR  ×30  12:30:00  $312.50"), ready to copy into an invoice.
fn render_memo_summary(ui: &mut egui::Ui, groups: &[MemoGroup], curr: &str, pal: Palette) {
    let mut i = 0;
    while i < groups.len() {
        let head = &groups[i];
        let end = groups[i..]
            .iter()
            .position(|g| {
                normalize_memo(&g.client) != normalize_memo(&head.client)
                    || normalize_memo(&g.card_title) != normalize_memo(&head.card_title)
            })
            .map_or(groups.len(), |n| i + n);
        let block = &groups[i..end];
        let secs: u64 = block.iter().map(|g| g.rounded_secs).sum();
        let amount: f64 = block.iter().map(|g| g.amount).sum();
        let accent = parse_hex_color(&head.color_hex);

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
            ui.painter().circle_filled(dot.center(), 5.0, accent);
            ui.label(RichText::new(&head.client).size(14.0).family(bold()).color(pal.text_primary));
            ui.label(RichText::new(format!("·  {}", head.card_title)).size(13.5).color(pal.text_secondary));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.label(
                    RichText::new(if head.billable { format!("{curr}{amount:.2}") } else { "—".into() })
                        .font(FontId::monospace(14.0))
                        .color(if head.billable { pal.running_green } else { pal.text_muted }),
                );
                ui.add_space(12.0);
                ui.label(RichText::new(format_hms(secs)).font(FontId::monospace(14.0)).color(pal.text_primary));
            });
        });
        ui.add_space(4.0);

        for g in block {
            egui::Frame::new()
                .fill(pal.desc_fill())
                .corner_radius(CornerRadius::same(10))
                .inner_margin(egui::Margin::symmetric(14, 9))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add_space(16.0);
                        ui.label(RichText::new(&g.memo).size(13.5).color(pal.text_primary));
                        ui.label(
                            RichText::new(format!("×{}", g.count))
                                .size(12.5)
                                .family(bold())
                                .color(pal.text_muted),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(if g.billable { format!("{curr}{:.2}", g.amount) } else { "—".into() })
                                    .font(FontId::monospace(13.5))
                                    .color(if g.billable { pal.running_green } else { pal.text_muted }),
                            );
                            ui.add_space(12.0);
                            ui.label(
                                RichText::new(format_hms(g.rounded_secs))
                                    .font(FontId::monospace(13.5))
                                    .color(pal.text_primary),
                            );
                            ui.add_space(12.0);
                            let span = if g.first == g.last {
                                g.last.format("%b %d").to_string()
                            } else {
                                format!("{} – {}", g.first.format("%b %d"), g.last.format("%b %d"))
                            };
                            ui.label(RichText::new(span).size(12.5).color(pal.text_secondary));
                        });
                    });
                });
            ui.add_space(4.0);
        }
        ui.add_space(8.0);
        i = end;
    }
}
