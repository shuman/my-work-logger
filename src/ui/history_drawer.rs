use crate::app::WorkLoggerApp;
use crate::model::format_hms;
use crate::model::time_span_label;
use crate::ui::theme::{bold, ButtonFx, date_field, duration_field, close_icon_button, delete_icon_button, mix_color, parse_hex_color, Palette};
use chrono::{NaiveDate, Utc};
use eframe::egui::{self, CornerRadius, FontId, RichText, Stroke, Vec2};

pub fn render_history_drawer(ctx: &egui::Context, app: &mut WorkLoggerApp, pal: Palette) {
    // While closing, keep drawing the last card so the panel can slide out
    let open = app.history_drawer_card_id.is_some();
    if open {
        app.history_drawer_last_id = app.history_drawer_card_id.clone();
    }
    let Some(card_id) = app.history_drawer_last_id.clone() else {
        return;
    };
    let Some(card) = app.engine.cards.iter().find(|c| c.id == card_id).cloned() else {
        app.history_drawer_card_id = None;
        app.history_drawer_last_id = None;
        return;
    };

    let now = Utc::now();
    let accent = parse_hex_color(&card.color_hex);
    let is_running = app.engine.is_card_running(&card.id);
    let current_secs = app.engine.current_session_secs(&card.id, now);
    let today_secs = app.engine.card_today_secs(&card.id, now);
    let today = app.engine.day_of(now);

    let mut close_drawer = false;
    let mut commit_current = false;
    let mut add_manual = false;
    let mut delete_session_id: Option<String> = None;
    let mut save_edited_session: Option<(String, String, u64, Option<NaiveDate>)> = None;
    let mut manual_date: Option<NaiveDate> = None;
    let mut toggle_timer = false;
    let mut continue_desc: Option<String> = None;

    egui::SidePanel::right("session_history_drawer")
        .exact_width(430.0)
        .resizable(true)
        .frame(
            egui::Frame::new()
                .fill(pal.bg_surface)
                .stroke(Stroke::new(1.0_f32, pal.border))
                .inner_margin(egui::Margin::same(20)),
        )
        .show_animated(ctx, open, |ui| {
            // Drawer Header
            ui.horizontal(|ui| {
                let (dot, _) = ui.allocate_exact_size(Vec2::splat(12.0), egui::Sense::hover());
                ui.painter().circle_filled(dot.center(), 6.0, accent);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(
                        RichText::new(&card.title)
                            .size(17.5)
                            .family(bold())
                            .color(pal.text_primary),
                    );
                    let sub = if card.billable {
                        format!(
                            "{}  •  {}{:.0}/hr",
                            card.client, app.config.currency_symbol, card.hourly_rate
                        )
                    } else {
                        format!("{}  •  Non-billable", card.client)
                    };
                    ui.label(RichText::new(sub).size(13.0).color(pal.text_secondary));
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    if close_icon_button(ui, pal, "Close drawer").clicked() {
                        close_drawer = true;
                    }
                });
            });

            ui.add_space(12.0);
            ui.separator();
            ui.add_space(12.0);

            // Quick Manual Session Entry
            egui::Frame::new()
                .fill(pal.bg_elevated)
                .stroke(Stroke::new(1.0_f32, pal.border))
                .corner_radius(CornerRadius::same(12))
                .inner_margin(egui::Margin::same(14))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 10.0;
                    ui.label(
                        RichText::new("Add Manual Session (forgot to start?)")
                            .size(14.0)
                            .family(bold())
                            .color(pal.text_primary),
                    );
                    ui.add(
                        egui::TextEdit::singleline(&mut app.manual_desc_draft)
                            .desired_width(f32::INFINITY)
                            .margin(Vec2::new(12.0, 9.0))
                            .font(FontId::proportional(14.0))
                            .hint_text("What did you work on?"),
                    );
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Duration:")
                                .size(13.5)
                                .color(pal.text_secondary),
                        );
                        duration_field(ui, &mut app.manual_dur_draft, 110.0, pal);
                    });
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new("Date:       ")
                                .size(13.5)
                                .color(pal.text_secondary),
                        );
                        let mins = crate::model::parse_duration_mins(&app.manual_dur_draft);
                        let date =
                            date_field(ui, &mut app.manual_date_draft, 110.0, today, "Today", pal);
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let add_btn = egui::Button::new(
                                RichText::new("+ Add")
                                    .size(13.5)
                                    .family(bold())
                                    .color(pal.primary_text),
                            )
                            .fill(pal.primary)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(8))
                            .min_size(Vec2::new(88.0, 34.0))
                            .fx(8);
                            if let (true, Ok(day)) = (
                                ui.add_enabled(mins.is_some() && date.is_ok(), add_btn).clicked(),
                                date,
                            ) {
                                add_manual = true;
                                manual_date = day;
                            }
                        });
                    });
                });

            ui.add_space(14.0);

            // Scrollable Sessions List
            let footer_reserve = 52.0;
            let scroll_h = (ui.available_height() - footer_reserve).max(140.0);
            egui::ScrollArea::vertical()
                .max_height(scroll_h)
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // Current session: always visible so you can start / resume / pause here
                    let has_current = current_secs > 0 || is_running;
                    egui::Frame::new()
                        .fill(if is_running {
                            mix_color(pal.bg_elevated, pal.running_green, 0.10)
                        } else {
                            pal.bg_elevated
                        })
                        .stroke(Stroke::new(
                            1.0_f32,
                            if is_running {
                                mix_color(pal.border, pal.running_green, 0.6)
                            } else {
                                pal.border
                            },
                        ))
                        .corner_radius(CornerRadius::same(12))
                        .inner_margin(egui::Margin::same(14))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.spacing_mut().item_spacing.y = 8.0;
                            ui.horizontal(|ui| {
                                let (status, color) = if is_running {
                                    ("Recording", pal.running_green)
                                } else if has_current {
                                    ("Paused", pal.warning)
                                } else {
                                    ("No active session", pal.text_secondary)
                                };
                                let (d, _) =
                                    ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                                ui.painter().circle_filled(d.center(), 3.5, color);
                                ui.label(
                                    RichText::new(status)
                                        .size(13.5)
                                        .family(bold())
                                        .color(color),
                                );
                                if has_current {
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                RichText::new(format_hms(current_secs))
                                                    .font(FontId::monospace(18.0))
                                                    .color(pal.text_primary),
                                            );
                                        },
                                    );
                                }
                            });
                            let desc_text = if card.current_desc.trim().is_empty() {
                                "No memo yet".to_string()
                            } else {
                                card.current_desc.clone()
                            };
                            ui.label(RichText::new(desc_text).size(13.5).color(
                                if has_current {
                                    pal.text_primary
                                } else {
                                    pal.text_muted
                                },
                            ));
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 8.0;
                                let (icon, label, fill, fg) = if is_running {
                                    (
                                        Icon::Pause,
                                        "Pause",
                                        mix_color(pal.bg_elevated, pal.text_primary, 0.10),
                                        pal.text_primary,
                                    )
                                } else if has_current {
                                    (Icon::Play, "Resume", pal.running_green, egui::Color32::WHITE)
                                } else {
                                    (Icon::Play, "Start session", pal.running_green, egui::Color32::WHITE)
                                };
                                let resp = icon_button(ui, icon, label, fill, fg, 32.0);
                                if resp.clicked() && !resp.double_clicked() {
                                    toggle_timer = true;
                                }
                                if current_secs > 0 {
                                    if icon_button(
                                        ui,
                                        Icon::Check,
                                        "Finish & log",
                                        pal.bg_surface,
                                        pal.text_primary,
                                        32.0,
                                    )
                                    .on_hover_text("Stop and save this session to history")
                                    .clicked()
                                    {
                                        commit_current = true;
                                    }
                                }
                            });
                        });
                    ui.add_space(14.0);
                    ui.label(
                        RichText::new("HISTORY")
                            .size(11.5)
                            .family(bold())
                            .color(pal.text_muted),
                    );
                    ui.add_space(4.0);

                    let sessions: Vec<_> = app
                        .engine
                        .sessions_for_card(&card.id)
                        .into_iter()
                        .cloned()
                        .collect();

                    if sessions.is_empty() {
                        ui.add_space(24.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new("No past sessions yet. Finished sessions appear here.")
                                    .size(14.0)
                                    .color(pal.text_muted),
                            );
                        });
                    } else {
                        for s in sessions {
                            let is_editing =
                                app.editing_session_id.as_deref() == Some(s.id.as_str());
                            let day = app.engine.session_day(&s);
                            let window = if s.manual {
                                format!("{}  •  Manual", day.format("%b %d"))
                            } else {
                                format!(
                                    "{}  •  {}",
                                    day.format("%b %d"),
                                    time_span_label(s.started_at, s.ended_at)
                                )
                            };

                            egui::Frame::new()
                                .fill(if is_editing { pal.bg_elevated } else { pal.desc_fill() })
                                .stroke(if is_editing {
                                    Stroke::new(1.0_f32, pal.primary)
                                } else {
                                    Stroke::NONE
                                })
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(egui::Margin::symmetric(14, 12))
                                .show(ui, |ui| {
                                    ui.spacing_mut().item_spacing.y = 8.0;
                                    if is_editing {
                                        ui.label(
                                            RichText::new("Edit Session")
                                                .size(13.5)
                                                .family(bold())
                                                .color(pal.primary),
                                        );
                                        ui.add(
                                            egui::TextEdit::multiline(
                                                &mut app.editing_session_desc,
                                            )
                                            .desired_rows(2)
                                            .desired_width(f32::INFINITY)
                                            .margin(Vec2::new(10.0, 8.0))
                                            .font(FontId::proportional(14.0)),
                                        );
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new("Duration:")
                                                    .size(13.0)
                                                    .color(pal.text_secondary),
                                            );
                                            duration_field(
                                                ui,
                                                &mut app.editing_session_dur,
                                                96.0,
                                                pal,
                                            );
                                        });
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new("Date:       ")
                                                    .size(13.0)
                                                    .color(pal.text_secondary),
                                            );
                                            let mins = crate::model::parse_duration_mins(
                                                &app.editing_session_dur,
                                            );
                                            let date = date_field(
                                                ui,
                                                &mut app.editing_session_date,
                                                96.0,
                                                today,
                                                "Same day",
                                                pal,
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    let save_btn = egui::Button::new(
                                                        RichText::new("Save")
                                                            .size(13.0)
                                                            .family(bold())
                                                            .color(pal.primary_text),
                                                    )
                                                    .fill(pal.primary)
                                                    .min_size(Vec2::new(72.0, 32.0))
                                                    .fx(8);
                                                    if let (true, Some(m), Ok(day)) = (
                                                        ui.add_enabled(mins.is_some() && date.is_ok(), save_btn).clicked(),
                                                        mins,
                                                        date,
                                                    ) {
                                                        save_edited_session = Some((
                                                            s.id.clone(),
                                                            app.editing_session_desc.clone(),
                                                            m * 60,
                                                            day,
                                                        ));
                                                    }
                                                    if ui
                                                        .add(
                                                            egui::Button::new("Cancel")
                                                                .min_size(Vec2::new(72.0, 32.0))
                                                                .fx(8),
                                                        )
                                                        .clicked()
                                                    {
                                                        app.editing_session_id = None;
                                                    }
                                                },
                                            );
                                        });
                                    } else {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(window)
                                                    .size(13.0)
                                                    .color(pal.text_secondary),
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if delete_icon_button(
                                                        ui,
                                                        pal,
                                                        "Delete session",
                                                    )
                                                    .clicked()
                                                    {
                                                        delete_session_id = Some(s.id.clone());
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
                                                    if ui
                                                        .add(edit_btn)
                                                        .on_hover_text(
                                                            "Edit memo, duration or day",
                                                        )
                                                        .clicked()
                                                    {
                                                        app.editing_session_id = Some(s.id.clone());
                                                        app.editing_session_desc =
                                                            s.description.clone();
                                                        app.editing_session_dur =
                                                            (s.duration_secs / 60).max(1).to_string();
                                                        app.editing_session_date =
                                                            day.format("%Y-%m-%d").to_string();
                                                    }
                                                    ui.add_space(4.0);
                                                    ui.label(
                                                        RichText::new(format_hms(s.duration_secs))
                                                            .font(FontId::monospace(14.5))
                                                            .color(pal.text_primary),
                                                    );
                                                },
                                            );
                                        });
                                        ui.label(
                                            RichText::new(&s.description)
                                                .size(14.0)
                                                .color(pal.text_primary),
                                        );
                                        if icon_button(
                                            ui,
                                            Icon::Play,
                                            "Continue",
                                            pal.bg_elevated,
                                            pal.running_green,
                                            28.0,
                                        )
                                        .on_hover_text(
                                            "Start a new session on this card with this memo",
                                        )
                                        .clicked()
                                        {
                                            continue_desc = Some(s.description.clone());
                                        }
                                    }
                                });
                            ui.add_space(8.0);
                        }
                    }
                });

            // Footer Total
            ui.add_space(8.0);
            ui.separator();
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Total tracked today")
                        .size(13.5)
                        .color(pal.text_secondary),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new(format_hms(today_secs))
                            .font(FontId::monospace(17.0))
                            .color(pal.text_primary),
                    );
                });
            });
        });

    if close_drawer {
        app.history_drawer_card_id = None;
        app.editing_session_id = None;
    }
    if toggle_timer {
        app.toggle_card_timer(&card_id);
    }
    if let Some(desc) = continue_desc {
        app.continue_with_description(&card_id, desc);
    }
    if commit_current {
        app.commit_card_active_session(&card_id);
    }
    if add_manual {
        let desc = app.manual_desc_draft.trim().to_string();
        if let Some(mins) = crate::model::parse_duration_mins(&app.manual_dur_draft) {
            app.add_manual_session(&card_id, desc, mins, manual_date);
            app.manual_desc_draft.clear();
        }
    }
    if let Some(sid) = delete_session_id {
        app.delete_session(&sid);
    }
    if let Some((sid, desc, secs, day)) = save_edited_session {
        app.update_session(&sid, desc, secs, day);
        app.editing_session_id = None;
    }
}

#[derive(Clone, Copy)]
enum Icon {
    Play,
    Pause,
    Check,
}

/// Compact button with a vector icon (no font glyph dependency) and a label.
fn icon_button(
    ui: &mut egui::Ui,
    icon: Icon,
    label: &str,
    fill: egui::Color32,
    fg: egui::Color32,
    height: f32,
) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(
        label.to_owned(),
        FontId::new(13.0, bold()),
        fg,
    );
    let icon_w = 12.0;
    let size = Vec2::new(12.0 + icon_w + 7.0 + galley.size().x + 14.0, height);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
    let hovered = resp.hovered();
    if hovered {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    let bg = if hovered {
        mix_color(fill, egui::Color32::WHITE, 0.08)
    } else {
        fill
    };
    ui.painter().rect_filled(rect, CornerRadius::same(8), bg);

    let c = egui::pos2(rect.min.x + 12.0 + icon_w * 0.5, rect.center().y);
    let p = ui.painter();
    match icon {
        Icon::Play => {
            let s = 5.0;
            p.add(egui::Shape::convex_polygon(
                vec![
                    c + Vec2::new(-s * 0.7, -s),
                    c + Vec2::new(s * 1.0, 0.0),
                    c + Vec2::new(-s * 0.7, s),
                ],
                fg,
                Stroke::NONE,
            ));
        }
        Icon::Pause => {
            for dx in [-2.6_f32, 2.6] {
                p.rect_filled(
                    egui::Rect::from_center_size(c + Vec2::new(dx, 0.0), Vec2::new(3.0, 10.0)),
                    CornerRadius::same(1),
                    fg,
                );
            }
        }
        Icon::Check => {
            let st = Stroke::new(1.8_f32, fg);
            p.line_segment([c + Vec2::new(-4.5, 0.5), c + Vec2::new(-1.5, 3.5)], st);
            p.line_segment([c + Vec2::new(-1.5, 3.5), c + Vec2::new(4.5, -3.5)], st);
        }
    }
    p.galley(
        egui::pos2(rect.min.x + 12.0 + icon_w + 7.0, rect.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );
    resp
}
