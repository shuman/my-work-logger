use crate::app::WorkLoggerApp;
use crate::model::{
    day_start_label, format_hms, format_short_hm, DayZone, RecoveryAction, RoundingRule,
    ThemeMode, COLOR_PALETTE, COLOR_PRESETS, MAX_DAY_START_HOUR,
};
use crate::ui::theme::{bold, duration_field, ButtonFx, FxButton,
    apply_egui_theme, close_icon_button, mix_color, parse_hex_color, render_modal_scrim, Palette,
};
use eframe::egui::{self, Color32, CornerRadius, CursorIcon, FontId, Key, RichText, Stroke, Vec2};
use std::process::Command;

pub fn render_modals(ctx: &egui::Context, app: &mut WorkLoggerApp, pal: Palette) {
    render_client_modal(ctx, app, pal);
    render_manual_entry_modal(ctx, app, pal);
    render_settings_modal(ctx, app, pal);
    render_archived_modal(ctx, app, pal);
    render_archived_notes_modal(ctx, app, pal);
    crate::ui::invoices::render_invoice_dialogs(ctx, app, pal);
    render_recovery_modal(ctx, app, pal);
}

fn styled_text_field(
    ui: &mut egui::Ui,
    value: &mut String,
    hint: &str,
    width: f32,
) -> egui::Response {
    ui.add(
        egui::TextEdit::singleline(value)
            .desired_width(width)
            .margin(Vec2::new(12.0, 9.0))
            .font(FontId::proportional(14.5))
            .hint_text(hint),
    )
}

fn section_card(ui: &mut egui::Ui, pal: Palette, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(mix_color(pal.bg_surface, pal.bg_elevated, 0.6))
        .stroke(Stroke::new(1.0_f32, pal.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(16))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            add_contents(ui);
        });
}

pub(crate) fn segmented_option(
    ui: &mut egui::Ui,
    label: &str,
    selected: bool,
    pal: Palette,
    min_w: f32,
) -> bool {
    let btn = egui::Button::new(
        RichText::new(label)
            .size(13.0)
            .family(bold())
            .color(if selected {
                pal.primary_text
            } else {
                pal.text_secondary
            }),
    )
    .fill(if selected {
        pal.primary
    } else {
        pal.bg_input
    })
    .stroke(Stroke::new(
        1.0_f32,
        if selected {
            pal.primary
        } else {
            pal.border
        },
    ))
    .corner_radius(CornerRadius::same(8))
    .min_size(Vec2::new(min_w, 34.0))
    .fx(8);
    ui.add(btn).clicked()
}

pub(crate) fn primary_btn(label: &str, pal: Palette, min_w: f32) -> FxButton<'_> {
    egui::Button::new(
        RichText::new(label)
            .size(13.5)
            .family(bold())
            .color(pal.primary_text),
    )
    .fill(pal.primary)
    .stroke(Stroke::NONE)
    .corner_radius(CornerRadius::same(8))
    .min_size(Vec2::new(min_w, 36.0))
    .fx(8)
}

pub(crate) fn secondary_btn(label: &str, pal: Palette, min_w: f32) -> FxButton<'_> {
    egui::Button::new(
        RichText::new(label)
            .size(13.5)
            .color(pal.text_primary),
    )
    .fill(pal.bg_elevated)
    .stroke(Stroke::NONE)
    .corner_radius(CornerRadius::same(8))
    .min_size(Vec2::new(min_w, 36.0))
    .fx(8)
}

fn render_client_modal(ctx: &egui::Context, app: &mut WorkLoggerApp, pal: Palette) {
    if !app.client_modal_open {
        return;
    }

    let clicked_scrim = render_modal_scrim(ctx, "client_modal_scrim", pal);
    let esc_pressed = ctx.input(|i| i.key_pressed(Key::Escape));

    let is_edit = app.client_modal_edit_id.is_some();
    let heading = if is_edit {
        "Edit Project / Client Box"
    } else {
        "New Project / Client Box"
    };

    let mut save = false;
    let mut close = clicked_scrim || esc_pressed;
    let mut choose_icon = false;

    egui::Window::new("client_modal_window")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .default_width(500.0)
        .min_width(500.0)
        .max_width(500.0)
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(10.0, 12.0);

            // Header
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(
                        RichText::new(heading)
                            .size(19.0)
                            .family(bold())
                            .color(pal.text_primary),
                    );
                    ui.label(
                        RichText::new("Configure client grouping, billing rate, and box color.")
                            .size(13.0)
                            .color(pal.text_muted),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    if close_icon_button(ui, pal, "Close (Esc)").clicked() {
                        close = true;
                    }
                });
            });

            ui.separator();

            // Box Title
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.label(
                    RichText::new("Box Title (Project or Task Stream)")
                        .size(13.5)
                        .family(bold())
                        .color(pal.text_secondary),
                );
                styled_text_field(
                    ui,
                    &mut app.modal_title,
                    "e.g., Greenway API Migration",
                    f32::INFINITY,
                );
            });

            // Client Group + Hourly Rate (2 crisp columns)
            ui.columns(2, |cols| {
                cols[0].vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.label(
                        RichText::new("Client Group (optional)")
                            .size(13.5)
                            .family(bold())
                            .color(pal.text_secondary),
                    );
                    styled_text_field(ui, &mut app.modal_client, "e.g., Greenway", f32::INFINITY);
                });

                cols[1].vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.label(
                        RichText::new(format!("Hourly Rate ({})", app.config.currency_symbol))
                            .size(13.5)
                            .family(bold())
                            .color(if app.modal_billable {
                                pal.text_secondary
                            } else {
                                pal.text_muted
                            }),
                    );
                    ui.add_enabled_ui(app.modal_billable, |ui| {
                        egui::Frame::new()
                            .fill(pal.bg_input)
                            .stroke(Stroke::new(1.2_f32, pal.border_strong))
                            .corner_radius(CornerRadius::same(9))
                            .inner_margin(egui::Margin::symmetric(10, 5))
                            .show(ui, |ui| {
                                ui.set_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new(&app.config.currency_symbol)
                                            .size(15.0)
                                            .family(bold())
                                            .color(pal.text_muted),
                                    );
                                    ui.add_sized(
                                        Vec2::new(ui.available_width() - 62.0, 26.0),
                                        egui::DragValue::new(&mut app.modal_rate)
                                            .range(0.0..=5000.0)
                                            .speed(1.0)
                                            .fixed_decimals(0),
                                    );
                                    ui.label(
                                        RichText::new("/ hr")
                                            .size(13.0)
                                            .color(pal.text_muted),
                                    );
                                });
                            });
                    });
                });
            });

            // Billable Toggle Card
            section_card(ui, pal, |ui| {
                ui.horizontal(|ui| {
                    ui.checkbox(&mut app.modal_billable, "");
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(
                            RichText::new("Billable work")
                                .size(14.0)
                                .family(bold())
                                .color(pal.text_primary),
                        );
                        ui.label(
                            RichText::new("Uncheck for personal learning, research, or internal tasks.")
                                .size(12.5)
                                .color(pal.text_muted),
                        );
                    });
                });
            });

            // Work Description (2-line spacious input)
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.label(
                    RichText::new("Memo (what you are working on)")
                        .size(13.5)
                        .family(bold())
                        .color(pal.text_secondary),
                );
                ui.add(
                    egui::TextEdit::multiline(&mut app.modal_desc)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY)
                        .margin(Vec2::new(12.0, 9.0))
                        .font(FontId::proportional(14.0))
                        .hint_text("What are you working on?"),
                );
            });

            // Color Picker Row
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                let selected_name = COLOR_PRESETS
                    .iter()
                    .find(|(_, hex)| *hex == app.modal_color)
                    .or_else(|| {
                        COLOR_PALETTE
                            .iter()
                            .find(|(_, hex)| hex.eq_ignore_ascii_case(&app.modal_color))
                    })
                    .map(|(n, _)| *n)
                    .unwrap_or("Custom");
                let is_preset = COLOR_PRESETS.iter().any(|(_, hex)| *hex == app.modal_color);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Box Color")
                            .size(13.5)
                            .family(bold())
                            .color(pal.text_secondary),
                    );
                    ui.label(
                        RichText::new(format!("•  {selected_name}"))
                            .size(13.0)
                            .color(pal.text_muted),
                    );
                });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 12.0;
                    for (name, hex) in COLOR_PRESETS {
                        let col = parse_hex_color(hex);
                        let selected = app.modal_color == hex;
                        let (rect, resp) =
                            ui.allocate_exact_size(Vec2::splat(34.0), egui::Sense::click());
                        if resp.hovered() {
                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                        }
                        let painter = ui.painter();
                        if selected {
                            painter.circle_stroke(
                                rect.center(),
                                16.5,
                                Stroke::new(2.4_f32, pal.text_primary),
                            );
                        } else if resp.hovered() {
                            painter.circle_stroke(
                                rect.center(),
                                16.0,
                                Stroke::new(1.5_f32, pal.text_muted),
                            );
                        }
                        painter.circle_filled(rect.center(), 13.0, col);
                        if selected {
                            painter.circle_filled(rect.center(), 4.2, Color32::WHITE);
                        }
                        if resp.on_hover_text(name).clicked() {
                            app.modal_color = hex.to_string();
                        }
                    }

                    // "+" swatch: opens the extended palette. When the current color
                    // is not one of the quick presets, it shows that color as selected.
                    let popup_id = ui.make_persistent_id("box_color_palette_popup");
                    let (rect, resp) =
                        ui.allocate_exact_size(Vec2::splat(34.0), egui::Sense::click());
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    let painter = ui.painter();
                    let c = rect.center();
                    if is_preset {
                        painter.circle_filled(c, 13.0, pal.bg_input);
                        painter.circle_stroke(
                            c,
                            13.0,
                            Stroke::new(
                                1.2_f32,
                                if resp.hovered() {
                                    pal.text_muted
                                } else {
                                    pal.border_strong
                                },
                            ),
                        );
                    } else {
                        painter.circle_stroke(c, 16.5, Stroke::new(2.4_f32, pal.text_primary));
                        painter.circle_filled(c, 13.0, parse_hex_color(&app.modal_color));
                    }
                    let plus = Stroke::new(
                        1.8_f32,
                        if is_preset {
                            pal.text_secondary
                        } else {
                            Color32::WHITE
                        },
                    );
                    painter.line_segment([c - Vec2::new(5.0, 0.0), c + Vec2::new(5.0, 0.0)], plus);
                    painter.line_segment([c - Vec2::new(0.0, 5.0), c + Vec2::new(0.0, 5.0)], plus);
                    let resp = resp.on_hover_text("More colors");
                    if resp.clicked() {
                        ui.memory_mut(|m| m.toggle_popup(popup_id));
                    }
                    egui::popup_below_widget(
                        ui,
                        popup_id,
                        &resp,
                        egui::PopupCloseBehavior::CloseOnClickOutside,
                        |ui| {
                            ui.spacing_mut().item_spacing = Vec2::splat(6.0);
                            let mut picked = false;
                            for row in COLOR_PALETTE.chunks(8) {
                                ui.horizontal(|ui| {
                                    for (name, hex) in row {
                                        let selected =
                                            hex.eq_ignore_ascii_case(&app.modal_color);
                                        let (rect, resp) = ui.allocate_exact_size(
                                            Vec2::splat(28.0),
                                            egui::Sense::click(),
                                        );
                                        if resp.hovered() {
                                            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                        }
                                        let painter = ui.painter();
                                        if selected || resp.hovered() {
                                            painter.circle_stroke(
                                                rect.center(),
                                                13.5,
                                                Stroke::new(
                                                    2.0_f32,
                                                    if selected {
                                                        pal.text_primary
                                                    } else {
                                                        pal.text_muted
                                                    },
                                                ),
                                            );
                                        }
                                        painter.circle_filled(
                                            rect.center(),
                                            10.5,
                                            parse_hex_color(hex),
                                        );
                                        if resp.on_hover_text(*name).clicked() {
                                            app.modal_color = hex.to_string();
                                            picked = true;
                                        }
                                    }
                                });
                            }
                            if picked {
                                ui.memory_mut(|m| m.close_popup());
                            }
                        },
                    );
                });
            });

            // Icon Row
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Icon")
                            .size(13.5)
                            .family(bold())
                            .color(pal.text_secondary),
                    );
                    ui.label(
                        RichText::new("•  optional, shown before the title")
                            .size(13.0)
                            .color(pal.text_muted),
                    );
                });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let (slot, _) =
                        ui.allocate_exact_size(Vec2::splat(36.0), egui::Sense::hover());
                    ui.painter()
                        .rect_filled(slot, CornerRadius::same(8), pal.bg_input);
                    ui.painter().rect_stroke(
                        slot,
                        CornerRadius::same(8),
                        Stroke::new(1.0_f32, pal.border),
                        egui::StrokeKind::Inside,
                    );
                    let drawn = app.modal_icon.as_deref().is_some_and(|b64| {
                        crate::icon::paint_icon(ui, b64, slot.shrink(6.0), Color32::WHITE)
                    });
                    if !drawn {
                        // No icon: preview the accent dot the box shows instead
                        ui.painter().circle_filled(
                            slot.center(),
                            5.0,
                            parse_hex_color(&app.modal_color),
                        );
                    }
                    let label = if app.modal_icon.is_some() {
                        "Change Image…"
                    } else {
                        "Choose Image…"
                    };
                    if ui
                        .add(secondary_btn(label, pal, 0.0))
                        .on_hover_text("PNG, JPG, ICO, SVG, GIF, WebP or BMP")
                        .clicked()
                    {
                        choose_icon = true;
                    }
                    if app.modal_icon.is_some()
                        && ui.add(secondary_btn("Remove", pal, 0.0)).clicked()
                    {
                        app.modal_icon = None;
                    }
                });
            });

            ui.add_space(4.0);
            ui.separator();

            // Footer Buttons
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let can_save = !app.modal_title.trim().is_empty();
                    if ui
                        .add_enabled(can_save, primary_btn("Save Box", pal, 124.0))
                        .clicked()
                    {
                        save = true;
                    }
                    if ui.add(secondary_btn("Cancel", pal, 100.0)).clicked() {
                        close = true;
                    }
                });
            });
        });

    if choose_icon {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("Images", &crate::icon::ICON_EXTENSIONS)
            .pick_file()
        {
            match crate::icon::load_icon_file(&path) {
                Ok(icon) => app.modal_icon = Some(icon),
                Err(msg) => app.show_toast(msg),
            }
        }
        // Don't let the click that dismissed the file dialog also dismiss the modal
        return;
    }

    if save {
        app.submit_client_modal();
    } else if close {
        app.client_modal_open = false;
    }
}

fn render_manual_entry_modal(ctx: &egui::Context, app: &mut WorkLoggerApp, pal: Palette) {
    if !app.manual_modal_open {
        return;
    }

    let clicked_scrim = render_modal_scrim(ctx, "manual_modal_scrim", pal);
    let esc_pressed = ctx.input(|i| i.key_pressed(Key::Escape));

    let client_label = |c: &str| -> String {
        if c.trim().is_empty() {
            "No client".to_string()
        } else {
            c.to_string()
        }
    };

    // Clients that have at least one active project box
    let mut clients: Vec<String> = Vec::new();
    for c in app.engine.cards.iter().filter(|c| !c.archived) {
        if !clients.contains(&c.client) {
            clients.push(c.client.clone());
        }
    }
    clients.sort();
    if let Some(sel) = &app.manual_modal_client {
        if !clients.contains(sel) {
            app.manual_modal_client = None;
        }
    }

    // Project boxes, narrowed to the selected client
    let cards: Vec<(String, String)> = app
        .engine
        .cards
        .iter()
        .filter(|c| !c.archived)
        .filter(|c| {
            app.manual_modal_client
                .as_ref()
                .is_none_or(|sel| *sel == c.client)
        })
        .map(|c| {
            let label = if app.manual_modal_client.is_some() {
                c.title.clone()
            } else {
                format!("{}  ({})", c.title, client_label(&c.client))
            };
            (c.id.clone(), label)
        })
        .collect();

    let selection_valid = app
        .manual_modal_card_id
        .as_ref()
        .is_some_and(|id| cards.iter().any(|(cid, _)| cid == id));
    if !selection_valid {
        app.manual_modal_card_id = cards.first().map(|(id, _)| id.clone());
    }

    let mut add = false;
    let mut close = clicked_scrim || esc_pressed;

    egui::Window::new("manual_entry_window")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .default_width(460.0)
        .min_width(460.0)
        .max_width(460.0)
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(10.0, 12.0);

            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(
                        RichText::new("Add Manual Session")
                            .size(18.5)
                            .family(bold())
                            .color(pal.text_primary),
                    );
                    ui.label(
                        RichText::new("Log time you worked away from the timer.")
                            .size(13.0)
                            .color(pal.text_muted),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    if close_icon_button(ui, pal, "Close (Esc)").clicked() {
                        close = true;
                    }
                });
            });

            ui.separator();

            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.label(
                    RichText::new("Select Client")
                        .size(13.5)
                        .family(bold())
                        .color(pal.text_secondary),
                );
                let selected_client = app
                    .manual_modal_client
                    .as_deref()
                    .map(client_label)
                    .unwrap_or_else(|| "All Clients".to_string());
                egui::ComboBox::from_id_salt("manual_entry_client_combo")
                    .width(ui.available_width())
                    .selected_text(RichText::new(selected_client).size(14.0))
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut app.manual_modal_client, None, "All Clients");
                        for cl in &clients {
                            ui.selectable_value(
                                &mut app.manual_modal_client,
                                Some(cl.clone()),
                                client_label(cl),
                            );
                        }
                    });
            });

            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.label(
                    RichText::new("Project Box")
                        .size(13.5)
                        .family(bold())
                        .color(pal.text_secondary),
                );
                let selected_label = app
                    .manual_modal_card_id
                    .as_deref()
                    .and_then(|id| cards.iter().find(|(cid, _)| cid == id))
                    .map(|(_, label)| label.as_str())
                    .unwrap_or("Select project");
                egui::ComboBox::from_id_salt("manual_entry_card_combo")
                    .width(ui.available_width())
                    .selected_text(RichText::new(selected_label).size(14.0))
                    .show_ui(ui, |ui| {
                        for (cid, label) in &cards {
                            ui.selectable_value(
                                &mut app.manual_modal_card_id,
                                Some(cid.clone()),
                                label,
                            );
                        }
                    });
            });

            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.label(
                    RichText::new("Memo")
                        .size(13.5)
                        .family(bold())
                        .color(pal.text_secondary),
                );
                styled_text_field(
                    ui,
                    &mut app.manual_desc_draft,
                    "What did you work on?",
                    f32::INFINITY,
                );
            });

            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.label(
                    RichText::new("Duration")
                        .size(13.5)
                        .family(bold())
                        .color(pal.text_secondary),
                );
                ui.horizontal(|ui| {
                    let current = crate::model::parse_duration_mins(&app.manual_dur_draft);
                    for preset in [15_u64, 30, 45, 60] {
                        if segmented_option(
                            ui,
                            &format!("{preset}m"),
                            current == Some(preset),
                            pal,
                            56.0,
                        ) {
                            app.manual_dur_draft = preset.to_string();
                        }
                    }
                    ui.add_space(6.0);
                    duration_field(ui, &mut app.manual_dur_draft, 110.0, pal);
                });
            });

            let today = app.today();
            let mut date = Ok(None);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.label(
                    RichText::new("Date")
                        .size(13.5)
                        .family(bold())
                        .color(pal.text_secondary),
                );
                ui.horizontal(|ui| {
                    if segmented_option(ui, "Today", app.manual_date_draft.trim().is_empty(), pal, 70.0) {
                        app.manual_date_draft.clear();
                    }
                    let yesterday = today - chrono::Duration::days(1);
                    let is_yesterday =
                        crate::model::parse_date_loose(&app.manual_date_draft, today) == Some(yesterday);
                    if segmented_option(ui, "Yesterday", is_yesterday, pal, 92.0) {
                        app.manual_date_draft = yesterday.format("%Y-%m-%d").to_string();
                    }
                    ui.add_space(6.0);
                    date = crate::ui::theme::date_field(
                        ui,
                        &mut app.manual_date_draft,
                        110.0,
                        today,
                        "Other day",
                        pal,
                    );
                });
            });

            ui.add_space(4.0);
            ui.separator();

            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .add_enabled(
                            app.manual_modal_card_id.is_some()
                                && date.is_ok()
                                && crate::model::parse_duration_mins(&app.manual_dur_draft).is_some(),
                            primary_btn("Add Session", pal, 128.0),
                        )
                        .clicked()
                    {
                        add = true;
                    }
                    if ui.add(secondary_btn("Cancel", pal, 100.0)).clicked() {
                        close = true;
                    }
                });
            });
        });

    if add {
        if let Some(cid) = app.manual_modal_card_id.clone() {
            let desc = app.manual_desc_draft.trim().to_string();
            if let Some(mins) = crate::model::parse_duration_mins(&app.manual_dur_draft) {
                let day = app.typed_date(&app.manual_date_draft).ok().flatten();
                app.add_manual_session(&cid, desc, mins, day);
                app.manual_desc_draft.clear();
            }
        }
        app.manual_modal_open = false;
    } else if close {
        app.manual_modal_open = false;
    }
}

fn render_archived_modal(ctx: &egui::Context, app: &mut WorkLoggerApp, pal: Palette) {
    if !app.archived_modal_open {
        return;
    }

    let clicked_scrim = render_modal_scrim(ctx, "archived_modal_scrim", pal);
    let esc_pressed = ctx.input(|i| i.key_pressed(Key::Escape));
    let mut close = clicked_scrim || esc_pressed;
    let mut restore_id: Option<String> = None;

    let archived: Vec<_> = app
        .engine
        .archived_cards()
        .into_iter()
        .map(|c| {
            let logged: u64 = app
                .engine
                .sessions_for_card(&c.id)
                .iter()
                .map(|s| s.duration_secs)
                .sum();
            (c.clone(), logged)
        })
        .collect();
    let currency = app.config.currency_symbol.clone();

    egui::Window::new("archived_modal_window")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .default_width(480.0)
        .min_width(480.0)
        .max_width(480.0)
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(10.0, 12.0);

            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(
                        RichText::new("Archived Boxes")
                            .size(18.5)
                            .family(bold())
                            .color(pal.text_primary),
                    );
                    ui.label(
                        RichText::new("Restore a box to put it back on the canvas with its full history.")
                            .size(13.0)
                            .color(pal.text_muted),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    if close_icon_button(ui, pal, "Close (Esc)").clicked() {
                        close = true;
                    }
                });
            });

            ui.separator();

            if archived.is_empty() {
                ui.add_space(18.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new("No archived boxes")
                            .size(14.5)
                            .family(bold())
                            .color(pal.text_secondary),
                    );
                    ui.label(
                        RichText::new("Archive a box from its … menu and it will show up here.")
                            .size(13.0)
                            .color(pal.text_muted),
                    );
                });
                ui.add_space(18.0);
            } else {
                egui::ScrollArea::vertical()
                    .max_height(380.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 6.0;
                        for (card, logged) in &archived {
                            let accent = parse_hex_color(&card.color_hex);
                            egui::Frame::new()
                                .fill(pal.desc_fill())
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(egui::Margin::symmetric(14, 11))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        let (d, _) = ui.allocate_exact_size(
                                            Vec2::splat(10.0),
                                            egui::Sense::hover(),
                                        );
                                        ui.painter().circle_filled(d.center(), 4.5, accent);
                                        ui.vertical(|ui| {
                                            ui.spacing_mut().item_spacing.y = 2.0;
                                            ui.label(
                                                RichText::new(&card.title)
                                                    .size(14.0)
                                                    .family(bold())
                                                    .color(pal.text_primary),
                                            );
                                            let rate = if card.billable {
                                                format!("{currency}{:.0}/h", card.hourly_rate)
                                            } else {
                                                "Non-billable".to_string()
                                            };
                                            ui.label(
                                                RichText::new(format!(
                                                    "{}  ·  {}  ·  {} logged",
                                                    card.client,
                                                    rate,
                                                    format_short_hm(*logged)
                                                ))
                                                .size(12.5)
                                                .color(pal.text_muted),
                                            );
                                        });
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui
                                                    .add(primary_btn("Restore", pal, 84.0))
                                                    .on_hover_text("Put this box back on the canvas")
                                                    .clicked()
                                                {
                                                    restore_id = Some(card.id.clone());
                                                }
                                            },
                                        );
                                    });
                                });
                        }
                    });
            }

            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(secondary_btn("Done", pal, 100.0)).clicked() {
                        close = true;
                    }
                });
            });
        });

    if let Some(id) = restore_id {
        app.restore_card(&id);
        if app.engine.archived_cards().is_empty() {
            app.archived_modal_open = false;
        }
    } else if close {
        app.archived_modal_open = false;
    }
}

fn render_archived_notes_modal(ctx: &egui::Context, app: &mut WorkLoggerApp, pal: Palette) {
    use crate::ui::notes_board::note_paper;
    if !app.archived_notes_modal_open {
        return;
    }

    let clicked_scrim = render_modal_scrim(ctx, "archived_notes_scrim", pal);
    let esc_pressed = ctx.input(|i| i.key_pressed(Key::Escape));
    let mut close = clicked_scrim || esc_pressed;
    let mut restore_id: Option<String> = None;
    let mut delete_id: Option<String> = None;
    // Permanent delete takes two clicks: the first arms it, the second confirms
    let confirm_key = egui::Id::new("archived_notes_confirm_delete");
    let mut confirm: Option<String> = ctx.data(|d| d.get_temp(confirm_key));

    let archived: Vec<_> = app.notes.archived().into_iter().cloned().collect();

    egui::Window::new("archived_notes_window")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .default_width(520.0)
        .min_width(520.0)
        .max_width(520.0)
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(10.0, 12.0);
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(
                        RichText::new("Archived Notes")
                            .size(18.5)
                            .family(bold())
                            .color(pal.text_primary),
                    );
                    ui.label(
                        RichText::new("Restore a note to the board, or delete it for good.")
                            .size(13.0)
                            .color(pal.text_muted),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    if close_icon_button(ui, pal, "Close (Esc)").clicked() {
                        close = true;
                    }
                });
            });
            ui.separator();

            if archived.is_empty() {
                ui.add_space(18.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new("No archived notes")
                            .size(14.5)
                            .family(bold())
                            .color(pal.text_secondary),
                    );
                });
                ui.add_space(18.0);
            } else {
                egui::ScrollArea::vertical()
                    .max_height(420.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing.y = 6.0;
                        for note in &archived {
                            egui::Frame::new()
                                .fill(pal.desc_fill())
                                .corner_radius(CornerRadius::same(10))
                                .inner_margin(egui::Margin::symmetric(12, 10))
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.horizontal(|ui| {
                                        let (sw, _) = ui.allocate_exact_size(
                                            Vec2::new(30.0, 30.0),
                                            egui::Sense::hover(),
                                        );
                                        ui.painter().rect_filled(
                                            sw,
                                            CornerRadius::same(2),
                                            note_paper(&note.color),
                                        );
                                        let armed = confirm.as_deref() == Some(note.id.as_str());
                                        let btns_w = if armed { 196.0 } else { 172.0 };
                                        ui.vertical(|ui| {
                                            ui.set_width(ui.available_width() - btns_w);
                                            ui.spacing_mut().item_spacing.y = 2.0;
                                            let preview = if note.text.trim().is_empty() {
                                                "Empty note".to_string()
                                            } else {
                                                note.text.lines().take(2).collect::<Vec<_>>().join("  ·  ")
                                            };
                                            ui.add(
                                                egui::Label::new(
                                                    RichText::new(preview)
                                                        .size(13.5)
                                                        .color(pal.text_primary),
                                                )
                                                .truncate(),
                                            );
                                            ui.label(
                                                RichText::new(format!(
                                                    "Archived {}",
                                                    note.updated_at
                                                        .with_timezone(&chrono::Local)
                                                        .format("%b %-d, %H:%M")
                                                ))
                                                .size(12.0)
                                                .color(pal.text_muted),
                                            );
                                        });
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui.add(primary_btn("Restore", pal, 80.0)).clicked() {
                                                    restore_id = Some(note.id.clone());
                                                }
                                                let del = egui::Button::new(
                                                    RichText::new(if armed {
                                                        "Confirm delete"
                                                    } else {
                                                        "Delete"
                                                    })
                                                    .size(13.0)
                                                    .color(if armed {
                                                        Color32::WHITE
                                                    } else {
                                                        pal.danger
                                                    }),
                                                )
                                                .fill(if armed {
                                                    pal.danger
                                                } else {
                                                    Color32::TRANSPARENT
                                                })
                                                .stroke(Stroke::NONE)
                                                .corner_radius(CornerRadius::same(8))
                                                .min_size(Vec2::new(0.0, 32.0))
                                                .fx(8);
                                                let resp = ui.add(del).on_hover_text(
                                                    "Permanently delete. This can't be undone",
                                                );
                                                if resp.clicked() {
                                                    if armed {
                                                        delete_id = Some(note.id.clone());
                                                    } else {
                                                        confirm = Some(note.id.clone());
                                                    }
                                                }
                                            },
                                        );
                                    });
                                });
                        }
                    });
            }

            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(secondary_btn("Done", pal, 100.0)).clicked() {
                        close = true;
                    }
                });
            });
        });

    if let Some(id) = restore_id {
        app.restore_note(&id);
        confirm = None;
    } else if let Some(id) = delete_id {
        app.delete_note_forever(&id);
        confirm = None;
    }
    if close || app.notes.archived().is_empty() {
        app.archived_notes_modal_open = false;
        confirm = None;
    }
    ctx.data_mut(|d| match confirm {
        Some(c) => d.insert_temp(confirm_key, c),
        None => d.remove::<String>(confirm_key),
    });
}

fn render_settings_modal(ctx: &egui::Context, app: &mut WorkLoggerApp, pal: Palette) {
    if !app.settings_modal_open {
        return;
    }

    let clicked_scrim = render_modal_scrim(ctx, "settings_modal_scrim", pal);
    let esc_pressed = ctx.input(|i| i.key_pressed(Key::Escape));

    let mut close = clicked_scrim || esc_pressed;
    let mut pick_folder = false;
    let mut open_finder = false;
    let mut sync_now = false;
    let mut stop_sync = false;
    let mut export_backup = false;
    let mut restore_backup = false;
    let mut open_backups = false;
    let mut config_changed = false;
    let mut rules_changed = false;

    egui::Window::new("settings_modal_window")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .default_width(570.0)
        .min_width(570.0)
        .max_width(570.0)
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(10.0, 14.0);

            // Header
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(
                        RichText::new("Settings & Cloud Sync")
                            .size(19.5)
                            .family(bold())
                            .color(pal.text_primary),
                    );
                    ui.label(
                        RichText::new("Your data is stored on this Mac and shared through a folder you choose.")
                            .size(13.0)
                            .color(pal.text_muted),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::TOP), |ui| {
                    if close_icon_button(ui, pal, "Close (Esc)").clicked() {
                        close = true;
                    }
                });
            });

            ui.separator();

            // Everything between the header and the footer scrolls on small windows
            let body_h = (ctx.screen_rect().height() - 210.0).max(240.0);
            egui::ScrollArea::vertical()
                .max_height(body_h)
                .auto_shrink([false, true])
                .show(ui, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(10.0, 14.0);

            // Section 1: Cloud Sync Folder
            section_card(ui, pal, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.label(
                    RichText::new("Sync Folder (Google Drive / Dropbox / iCloud Drive)")
                        .size(14.5)
                        .family(bold())
                        .color(pal.text_primary),
                );
                ui.label(
                    RichText::new("Your data is stored on this Mac. To share it with another Mac, pick a folder inside a cloud drive: each Mac adds its own log files there and picks up the others'. The app keeps working when the drive is offline or closed.")
                        .size(13.0)
                        .color(pal.text_secondary),
                );

                // Recessed Path Box
                let syncing = app.config.sync_dir.is_some();
                egui::Frame::new()
                    .fill(pal.bg_input)
                    .stroke(Stroke::new(1.0_f32, pal.border_strong))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(egui::Margin::symmetric(12, 9))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let path = match &app.config.sync_dir {
                            Some(dir) => dir.display().to_string(),
                            None => "No folder chosen".to_string(),
                        };
                        ui.label(
                            RichText::new(path)
                                .font(FontId::monospace(13.0))
                                .color(if syncing { pal.text_primary } else { pal.text_muted }),
                        );
                    });
                ui.label(
                    RichText::new(app.sync_status_text())
                        .size(12.5)
                        .color(pal.text_muted),
                );

                ui.horizontal(|ui| {
                    if ui
                        .add(primary_btn("Choose Folder…", pal, 132.0))
                        .clicked()
                    {
                        pick_folder = true;
                    }
                    if syncing {
                        if ui.add(secondary_btn("Sync Now", pal, 92.0)).clicked() {
                            sync_now = true;
                        }
                        if ui
                            .add(secondary_btn("Open in Finder", pal, 122.0))
                            .clicked()
                        {
                            open_finder = true;
                        }
                        if ui.add(secondary_btn("Stop Syncing", pal, 108.0)).clicked() {
                            stop_sync = true;
                        }
                    }
                });
            });

            // Section: how days and sessions are counted
            section_card(ui, pal, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.label(
                    RichText::new("Days & Sessions")
                        .size(14.5)
                        .family(bold())
                        .color(pal.text_primary),
                );
                ui.label(
                    RichText::new("Decides which day your time counts on, in reports, \"Today\" and invoices. A session belongs to the day it started; a timer still running when the day ends is split there, so each day keeps its own hours.")
                        .size(13.0)
                        .color(pal.text_secondary),
                );
                ui.add_space(2.0);

                ui.horizontal(|ui| {
                    ui.add_sized(
                        Vec2::new(145.0, 34.0),
                        egui::Label::new(
                            RichText::new("Count days in")
                                .size(14.0)
                                .family(bold())
                                .color(pal.text_secondary),
                        ),
                    );
                    for zone in [DayZone::Local, DayZone::Utc] {
                        if segmented_option(ui, zone.label(), app.config.day_zone == zone, pal, 104.0) {
                            app.config.day_zone = zone;
                            rules_changed = true;
                        }
                    }
                });

                ui.horizontal(|ui| {
                    ui.add_sized(
                        Vec2::new(145.0, 34.0),
                        egui::Label::new(
                            RichText::new("A day starts at")
                                .size(14.0)
                                .family(bold())
                                .color(pal.text_secondary),
                        ),
                    );
                    let mut hour = app.config.day_start_hour.min(MAX_DAY_START_HOUR);
                    egui::ComboBox::from_id_salt("settings_day_start_hour")
                        .width(112.0)
                        .selected_text(RichText::new(day_start_label(hour)).size(13.5))
                        .show_ui(ui, |ui| {
                            for h in 0..=MAX_DAY_START_HOUR {
                                ui.selectable_value(&mut hour, h, day_start_label(h));
                            }
                        });
                    if hour != app.config.day_start_hour {
                        app.config.day_start_hour = hour;
                        rules_changed = true;
                    }
                    ui.label(
                        RichText::new(format!("{} clock", app.config.day_zone.label()))
                            .size(12.5)
                            .color(pal.text_muted),
                    );
                });
                ui.label(
                    RichText::new(format!(
                        "On this Mac's clock a day now runs {}.",
                        app.config.day_rule().local_span(app.today())
                    ))
                    .size(12.5)
                    .color(pal.text_muted),
                );
                ui.add_space(2.0);

                ui.horizontal(|ui| {
                    ui.add_sized(
                        Vec2::new(145.0, 34.0),
                        egui::Label::new(
                            RichText::new("Shortest session")
                                .size(14.0)
                                .family(bold())
                                .color(pal.text_secondary),
                        ),
                    );
                    const STEPS: [u64; 8] = [0, 1, 2, 5, 10, 15, 20, 30];
                    let at = STEPS
                        .iter()
                        .position(|m| *m >= app.config.min_session_mins)
                        .unwrap_or(STEPS.len() - 1);
                    if ui.add(secondary_btn("−", pal, 38.0)).clicked() && at > 0 {
                        app.config.min_session_mins = STEPS[at - 1];
                        rules_changed = true;
                    }
                    egui::Frame::new()
                        .fill(pal.bg_input)
                        .stroke(Stroke::new(1.2_f32, pal.border_strong))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(egui::Margin::symmetric(14, 8))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(match app.config.min_session_mins {
                                    0 => "Off".to_string(),
                                    m => format!("{m} min"),
                                })
                                .font(FontId::monospace(14.0))
                                .color(pal.text_primary),
                            );
                        });
                    if ui.add(secondary_btn("+", pal, 38.0)).clicked() && at + 1 < STEPS.len() {
                        app.config.min_session_mins = STEPS[at + 1];
                        rules_changed = true;
                    }
                });
                ui.label(
                    RichText::new("Tracked sessions shorter than this (a timer started by accident) aren't counted anywhere. They stay in the log, so lowering this brings them back. Manual entries always count.")
                        .size(12.5)
                        .color(pal.text_muted),
                );
            });

            // Section: Backup
            section_card(ui, pal, |ui| {
                ui.spacing_mut().item_spacing.y = 8.0;
                ui.label(
                    RichText::new("Backup")
                        .size(14.5)
                        .family(bold())
                        .color(pal.text_primary),
                );
                ui.label(
                    RichText::new("Export saves one file with every box, note and time entry from all your Macs. Restore adds whatever is missing from a backup and never removes or replaces what's here. A backup is also kept automatically each day for 30 days.")
                        .size(13.0)
                        .color(pal.text_secondary),
                );
                ui.horizontal(|ui| {
                    if ui.add(primary_btn("Export Backup…", pal, 152.0)).clicked() {
                        export_backup = true;
                    }
                    if ui.add(secondary_btn("Restore…", pal, 110.0)).clicked() {
                        restore_backup = true;
                    }
                    if ui.add(secondary_btn("Daily Backups", pal, 130.0)).clicked() {
                        open_backups = true;
                    }
                });
            });

            // Section 2: Appearance & Billing Defaults
            section_card(ui, pal, |ui| {
                ui.spacing_mut().item_spacing.y = 12.0;

                // Theme Row
                ui.horizontal(|ui| {
                    ui.add_sized(
                        Vec2::new(145.0, 34.0),
                        egui::Label::new(
                            RichText::new("Appearance")
                                .size(14.0)
                                .family(bold())
                                .color(pal.text_secondary),
                        ),
                    );
                    if segmented_option(
                        ui,
                        "Dark",
                        app.config.theme == ThemeMode::Dark,
                        pal,
                        92.0,
                    ) {
                        app.config.theme = ThemeMode::Dark;
                        apply_egui_theme(ctx, app.config.theme);
                        config_changed = true;
                    }
                    if segmented_option(
                        ui,
                        "Light",
                        app.config.theme == ThemeMode::Light,
                        pal,
                        92.0,
                    ) {
                        app.config.theme = ThemeMode::Light;
                        apply_egui_theme(ctx, app.config.theme);
                        config_changed = true;
                    }
                });

                // Default Billing Rounding Row
                ui.horizontal(|ui| {
                    ui.add_sized(
                        Vec2::new(145.0, 34.0),
                        egui::Label::new(
                            RichText::new("Default Rounding")
                                .size(14.0)
                                .family(bold())
                                .color(pal.text_secondary),
                        ),
                    );
                    for (rule, short) in [
                        (RoundingRule::Exact, "Exact"),
                        (RoundingRule::Min15, "15 min"),
                        (RoundingRule::Min30, "30 min"),
                    ] {
                        if segmented_option(ui, short, app.config.default_rounding == rule, pal, 86.0)
                        {
                            app.config.default_rounding = rule;
                            app.report_rounding = rule;
                            config_changed = true;
                        }
                    }
                });

                // Currency Row
                ui.horizontal(|ui| {
                    ui.add_sized(
                        Vec2::new(145.0, 34.0),
                        egui::Label::new(
                            RichText::new("Currency")
                                .size(14.0)
                                .family(bold())
                                .color(pal.text_secondary),
                        ),
                    );
                    for sym in ["$", "€", "£", "৳"] {
                        if segmented_option(
                            ui,
                            sym,
                            app.config.currency_symbol == sym,
                            pal,
                            46.0,
                        ) {
                            app.config.currency_symbol = sym.to_string();
                            config_changed = true;
                        }
                    }
                    ui.add_space(6.0);
                    if styled_text_field(ui, &mut app.config.currency_symbol, "$", 58.0).changed() {
                        config_changed = true;
                    }
                });
            });

            // Section 3: Crash Recovery & Machine Label
            section_card(ui, pal, |ui| {
                ui.spacing_mut().item_spacing.y = 12.0;

                // Recovery Gap Stepper
                ui.horizontal(|ui| {
                    ui.add_sized(
                        Vec2::new(195.0, 34.0),
                        egui::Label::new(
                            RichText::new("Sleep / Crash Prompt")
                                .size(14.0)
                                .family(bold())
                                .color(pal.text_secondary),
                        ),
                    );
                    if ui
                        .add(secondary_btn("−", pal, 38.0))
                        .clicked()
                        && app.config.recovery_gap_mins > 1
                    {
                        app.config.recovery_gap_mins =
                            app.config.recovery_gap_mins.saturating_sub(5).max(1);
                        config_changed = true;
                    }
                    egui::Frame::new()
                        .fill(pal.bg_input)
                        .stroke(Stroke::new(1.2_f32, pal.border_strong))
                        .corner_radius(CornerRadius::same(9))
                        .inner_margin(egui::Margin::symmetric(14, 8))
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{} min gap",
                                    app.config.recovery_gap_mins
                                ))
                                .font(FontId::monospace(14.0))
                                .color(pal.text_primary),
                            );
                        });
                    if ui.add(secondary_btn("+", pal, 38.0)).clicked()
                        && app.config.recovery_gap_mins < 120
                    {
                        app.config.recovery_gap_mins =
                            (app.config.recovery_gap_mins + 5).min(120);
                        config_changed = true;
                    }
                });

                // Machine Name
                ui.horizontal(|ui| {
                    ui.add_sized(
                        Vec2::new(195.0, 34.0),
                        egui::Label::new(
                            RichText::new("This Computer's Label")
                                .size(14.0)
                                .family(bold())
                                .color(pal.text_secondary),
                        ),
                    );
                    if styled_text_field(
                        ui,
                        &mut app.config.device_name,
                        "MacBook Pro",
                        ui.available_width(),
                    )
                    .changed()
                    {
                        app.storage.device_name = app.config.device_name.clone();
                        config_changed = true;
                    }
                });

                // Dock badge toggle
                ui.horizontal(|ui| {
                    ui.add_sized(
                        Vec2::new(195.0, 34.0),
                        egui::Label::new(
                            RichText::new("Dock Running Badge")
                                .size(14.0)
                                .family(bold())
                                .color(pal.text_secondary),
                        ),
                    )
                    .on_hover_text("Show how many timers are running on the Dock icon");
                    for (label, on) in [("On", true), ("Off", false)] {
                        if segmented_option(ui, label, app.config.dock_badge == on, pal, 58.0) {
                            app.config.dock_badge = on;
                            config_changed = true;
                        }
                    }
                });
            });
                });

            // Footer
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!(
                        "Config: {}",
                        crate::storage::local_config_path().display()
                    ))
                    .size(11.5)
                    .color(pal.text_muted),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.add(primary_btn("Done", pal, 112.0)).clicked() {
                        close = true;
                    }
                });
            });
        });

    if rules_changed {
        app.apply_time_rules();
        config_changed = true;
    }
    if config_changed {
        app.save_config();
    }
    if open_finder {
        if let Some(dir) = &app.config.sync_dir {
            let _ = Command::new("open").arg(dir).spawn();
        }
    }
    if sync_now {
        app.sync_now();
    }
    if stop_sync {
        app.stop_syncing();
    }
    if open_backups {
        let _ = Command::new("open")
            .arg(crate::storage::local_config_dir().join("backups"))
            .spawn();
    }
    if export_backup {
        let name = format!(
            "my-work-logger-backup-{}.json",
            chrono::Local::now().format("%Y-%m-%d")
        );
        if let Some(path) = rfd::FileDialog::new()
            .set_file_name(name)
            .add_filter("My Work Logger backup", &["json"])
            .save_file()
        {
            app.export_backup(&path);
        }
    }
    if restore_backup {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("My Work Logger backup", &["json"])
            .pick_file()
        {
            app.restore_backup(&path);
        }
    }
    if pick_folder {
        let mut dialog = rfd::FileDialog::new();
        if let Some(dir) = &app.config.sync_dir {
            dialog = dialog.set_directory(dir);
        }
        if let Some(dir) = dialog.pick_folder() {
            app.set_sync_folder(ctx, dir);
        }
    }
    if close {
        app.settings_modal_open = false;
    }
}

fn render_recovery_modal(ctx: &egui::Context, app: &mut WorkLoggerApp, pal: Palette) {
    if app.pending_recoveries.is_empty() {
        return;
    }

    let _ = render_modal_scrim(ctx, "recovery_modal_scrim", pal);

    let items = app.pending_recoveries.clone();
    let mut resolved: Vec<(String, RecoveryAction)> = Vec::new();
    let mut bulk_action: Option<RecoveryAction> = None;

    egui::Window::new("recovery_modal_window")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .default_width(540.0)
        .min_width(540.0)
        .max_width(540.0)
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(10.0, 12.0);

            ui.label(
                RichText::new("Welcome Back — Interrupted Timers Detected")
                    .size(18.5)
                    .family(bold())
                    .color(pal.text_primary),
            );
            ui.label(
                RichText::new("Your Mac slept or restarted while timers were running. Choose how to handle the away time:")
                    .size(13.5)
                    .color(pal.text_secondary),
            );

            for item in &items {
                egui::Frame::new()
                    .fill(mix_color(pal.bg_elevated, pal.warning, 0.08))
                    .stroke(Stroke::new(1.2_f32, pal.warning))
                    .corner_radius(CornerRadius::same(12))
                    .inner_margin(egui::Margin::same(14))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(&item.card_title)
                                    .size(15.0)
                                    .family(bold())
                                    .color(pal.text_primary),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.label(
                                        RichText::new(format!(
                                            "Away {}",
                                            format_short_hm(item.gap_secs)
                                        ))
                                        .size(13.0)
                                        .family(bold())
                                        .color(pal.warning),
                                    );
                                },
                            );
                        });
                        if !item.description.trim().is_empty() {
                            let hb_local = item.last_heartbeat.with_timezone(&chrono::Local);
                            ui.label(
                                RichText::new(format!(
                                    "{}  •  Last active {}",
                                    item.description,
                                    hb_local.format("%H:%M")
                                ))
                                .size(13.0)
                                .color(pal.text_secondary),
                            );
                        }
                        ui.add_space(6.0);
                        ui.horizontal(|ui| {
                            if ui
                                .add(secondary_btn(
                                    &format!("Keep ({})", format_hms(item.total_if_kept)),
                                    pal,
                                    135.0,
                                ))
                                .clicked()
                            {
                                resolved.push((item.card_id.clone(), RecoveryAction::KeepAll));
                            }
                            if ui
                                .add(primary_btn(
                                    &format!("Trim & Run ({})", format_hms(item.total_if_trimmed)),
                                    pal,
                                    158.0,
                                ))
                                .clicked()
                            {
                                resolved
                                    .push((item.card_id.clone(), RecoveryAction::TrimAndContinue));
                            }
                            if ui
                                .add(secondary_btn("Trim & Pause", pal, 120.0))
                                .clicked()
                            {
                                resolved
                                    .push((item.card_id.clone(), RecoveryAction::TrimAndPause));
                            }
                        });
                    });
            }

            if items.len() > 1 {
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Apply to all:")
                            .size(13.5)
                            .color(pal.text_secondary),
                    );
                    if ui.add(secondary_btn("Keep All", pal, 96.0)).clicked() {
                        bulk_action = Some(RecoveryAction::KeepAll);
                    }
                    if ui.add(primary_btn("Trim & Run All", pal, 134.0)).clicked() {
                        bulk_action = Some(RecoveryAction::TrimAndContinue);
                    }
                    if ui.add(secondary_btn("Trim & Pause All", pal, 136.0)).clicked() {
                        bulk_action = Some(RecoveryAction::TrimAndPause);
                    }
                });
            }
        });

    if let Some(action) = bulk_action {
        for item in items {
            app.resolve_recovery_item(&item.card_id, action);
        }
    } else {
        for (cid, action) in resolved {
            app.resolve_recovery_item(&cid, action);
        }
    }
}
