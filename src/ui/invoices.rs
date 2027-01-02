//! The Invoices tab: past invoices, and one invoice as a sheet whose every text
//! is edited in place. Sent and paid invoices are locked until unlocked.

use crate::app::{InvoiceConfirm, WorkLoggerApp};
use crate::invoice::{
    allocate, blank_line, format_hours, format_money, owed, parse_hours, parse_money, period_label, reround,
};
use crate::model::{format_hms, parse_date_loose, HoursRounding, Invoice, InvoiceStatus};
use crate::ui::modals::{primary_btn, secondary_btn, segmented_option};
use crate::ui::report::kpi_card;
use crate::ui::theme::{
    bold, close_icon_button, date_field, delete_icon_button, mix_color, render_modal_scrim,
    ButtonFx, FxButton, Palette,
};
use chrono::{Datelike, Duration, NaiveDate};
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Id, Key, KeyboardShortcut, Modifiers, RichText,
    Stroke, Vec2,
};

const PAD_X: f32 = 28.0;
const PAD_Y: f32 = 22.0;

pub fn render_invoices_view(ctx: &egui::Context, app: &mut WorkLoggerApp, pal: Palette) {
    egui::CentralPanel::default()
        .frame(
            egui::Frame::new()
                .fill(pal.bg_canvas)
                .inner_margin(egui::Margin::ZERO),
        )
        .show(ctx, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    let open = app
                        .open_invoice_id
                        .clone()
                        .filter(|id| app.invoice(id).is_some());
                    let max_w = if open.is_some() { 940.0 } else { 1080.0 };
                    let full_w = (ui.available_width() - PAD_X * 2.0).max(0.0);
                    let content_w = full_w.min(max_w);
                    ui.add_space(PAD_Y);
                    ui.horizontal_top(|ui| {
                        ui.add_space(PAD_X + ((full_w - content_w) * 0.5).max(0.0));
                        ui.vertical(|ui| {
                            ui.set_width(content_w);
                            match open {
                                Some(id) => editor(ui, app, &id, pal),
                                None => list(ui, app, pal),
                            }
                            ui.add_space(24.0);
                        });
                    });
                    ui.add_space(PAD_Y);
                });
        });
}

fn money(currency: &str, amount: f64) -> String {
    format!("{}{}", currency.trim(), format_money(amount))
}

/// The colour an invoice's state is shown in. Partly paid sits between sent
/// and paid.
fn status_color(inv: &Invoice, pal: Palette) -> Color32 {
    match inv.status {
        InvoiceStatus::Draft => pal.warning,
        InvoiceStatus::Sent if inv.partly_paid() => mix_color(pal.primary, pal.running_green, 0.55),
        InvoiceStatus::Sent => pal.primary,
        InvoiceStatus::Paid => pal.running_green,
    }
}

fn status_label(inv: &Invoice) -> &'static str {
    if inv.partly_paid() {
        "Partly paid"
    } else {
        inv.status.label()
    }
}

fn status_chip(ui: &mut egui::Ui, inv: &Invoice, pal: Palette) {
    let fg = status_color(inv, pal);
    egui::Frame::new()
        .fill(mix_color(pal.bg_surface, fg, 0.16))
        .corner_radius(CornerRadius::same(99))
        .inner_margin(egui::Margin::symmetric(9, 2))
        .show(ui, |ui| {
            ui.label(
                RichText::new(status_label(inv))
                    .size(11.5)
                    .family(bold())
                    .color(if pal.is_dark { fg } else { mix_color(fg, Color32::BLACK, 0.25) }),
            );
        });
}

fn small_btn(label: &str, pal: Palette) -> FxButton<'_> {
    egui::Button::new(RichText::new(label).size(12.5).color(pal.text_primary))
        .fill(pal.bg_elevated)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .corner_radius(CornerRadius::same(7))
        .min_size(Vec2::new(54.0, 30.0))
        .fx(7)
}

// ------------------------------------------------------------------- the list

fn list(ui: &mut egui::Ui, app: &mut WorkLoggerApp, pal: Palette) {
    let mut open: Option<String> = None;
    let mut pdf: Option<String> = None;
    let mut ask_delete: Option<String> = None;
    let mut new_invoice = false;
    let mut record_payment = false;
    let any_owed = app.invoices.iter().any(|i| i.awaiting_payment());

    ui.horizontal(|ui| {
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 4.0;
            ui.label(
                RichText::new("Invoices")
                    .size(24.0)
                    .family(bold())
                    .color(pal.text_primary),
            );
            ui.label(
                RichText::new(
                    "Built from your tracked time: which day, which task, how long. \
                     Drafts stay editable; sent invoices are locked.",
                )
                .size(13.5)
                .color(pal.text_secondary),
            );
        });
        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            if ui.add(primary_btn("+  New invoice", pal, 132.0)).clicked() {
                new_invoice = true;
            }
            if any_owed
                && ui
                    .add(secondary_btn("Record payment", pal, 132.0))
                    .on_hover_text("Money came in: use it on the client's oldest unpaid invoices")
                    .clicked()
            {
                record_payment = true;
            }
        });
    });
    ui.add_space(16.0);

    // ---- Where the money stands ----
    let curr = app.config.currency_symbol.clone();
    let sum = |status: InvoiceStatus| -> (usize, f64) {
        let of: Vec<&Invoice> = app.invoices.iter().filter(|i| i.status == status).collect();
        (of.len(), of.iter().map(|i| i.total_amount()).sum())
    };
    let (drafts, draft_amt) = sum(InvoiceStatus::Draft);
    let (sent, _) = sum(InvoiceStatus::Sent);
    let (paid, _) = sum(InvoiceStatus::Paid);
    let billed = |i: &&Invoice| i.status != InvoiceStatus::Draft;
    let owed_amt: f64 = app.invoices.iter().filter(billed).map(|i| i.balance()).sum();
    let received_amt: f64 = app.invoices.iter().filter(billed).map(|i| i.received()).sum();
    let partly = app.invoices.iter().filter(|i| i.partly_paid()).count();
    let count = |n: usize| format!("{n} {}", if n == 1 { "invoice" } else { "invoices" });
    ui.columns(3, |cols| {
        kpi_card(
            &mut cols[0],
            "Drafts",
            &money(&curr, draft_amt),
            &format!("{}, not sent yet", count(drafts)),
            pal.warning,
            pal,
        );
        kpi_card(
            &mut cols[1],
            "Awaiting payment",
            &money(&curr, owed_amt),
            &if partly > 0 {
                format!("{} sent, {partly} partly paid", count(sent))
            } else {
                format!("{} sent", count(sent))
            },
            pal.primary,
            pal,
        );
        kpi_card(
            &mut cols[2],
            "Received",
            &money(&curr, received_amt),
            &format!("{} paid in full", count(paid)),
            pal.running_green,
            pal,
        );
    });
    ui.add_space(16.0);

    egui::Frame::new()
        .fill(pal.bg_surface)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .corner_radius(CornerRadius::same(12))
        .inner_margin(egui::Margin::same(18))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let mut shown: Vec<&Invoice> = app
                .invoices
                .iter()
                .filter(|i| app.invoice_filter.is_none_or(|f| i.status == f))
                .collect();
            shown.sort_by_key(|i| std::cmp::Reverse((i.created_at, i.number.clone())));

            let mut filter = app.invoice_filter;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Past invoices")
                        .size(16.0)
                        .family(bold())
                        .color(pal.text_primary),
                );
                ui.label(
                    RichText::new(count(shown.len()))
                        .size(13.0)
                        .color(pal.text_muted),
                );
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for (label, value, w) in [
                        ("Paid", Some(InvoiceStatus::Paid), 62.0),
                        ("Sent", Some(InvoiceStatus::Sent), 62.0),
                        ("Draft", Some(InvoiceStatus::Draft), 66.0),
                        ("All", None, 54.0),
                    ] {
                        if segmented_option(ui, label, filter == value, pal, w) {
                            filter = value;
                        }
                    }
                });
            });
            ui.add_space(12.0);

            if shown.is_empty() {
                ui.add_space(18.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new(if app.invoices.is_empty() {
                            "No invoices yet"
                        } else {
                            "No invoices with this status"
                        })
                        .size(15.0)
                        .family(bold())
                        .color(pal.text_secondary),
                    );
                    if app.invoices.is_empty() {
                        ui.add_space(2.0);
                        ui.label(
                            RichText::new(
                                "Pick a client and a period, and the rows are filled in from your time log.",
                            )
                            .size(13.5)
                            .color(pal.text_muted),
                        );
                        ui.add_space(8.0);
                        if ui.add(primary_btn("Create your first invoice", pal, 190.0)).clicked() {
                            new_invoice = true;
                        }
                    }
                });
                ui.add_space(18.0);
            }

            for inv in shown {
                egui::Frame::new()
                    .fill(pal.desc_fill())
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(egui::Margin::symmetric(14, 11))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            let (dot, _) =
                                ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                            ui.painter()
                                .circle_filled(dot.center(), 5.0, status_color(inv, pal));
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 3.0;
                                ui.horizontal(|ui| {
                                    let number = if inv.number.trim().is_empty() {
                                        "(no number)"
                                    } else {
                                        inv.number.trim()
                                    };
                                    let title = egui::Button::new(
                                        RichText::new(number)
                                            .size(14.5)
                                            .family(bold())
                                            .color(pal.text_primary),
                                    )
                                    .frame(false);
                                    if ui
                                        .add(title)
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        open = Some(inv.id.clone());
                                    }
                                    status_chip(ui, inv, pal);
                                });
                                ui.label(
                                    RichText::new(format!(
                                        "{}  ·  {}",
                                        if inv.client.trim().is_empty() { "No client" } else { &inv.client },
                                        period_label(inv.period_start, inv.period_end)
                                    ))
                                    .size(13.0)
                                    .color(pal.text_secondary),
                                );
                            });

                            ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                                if inv.locked() {
                                    // Keeps the columns lined up with rows that have a delete button
                                    ui.add_space(30.0 + ui.spacing().item_spacing.x);
                                } else if delete_icon_button(ui, pal, "Delete draft").clicked() {
                                    ask_delete = Some(inv.id.clone());
                                }
                                if ui.add(small_btn("PDF", pal)).on_hover_text("Export as PDF").clicked() {
                                    pdf = Some(inv.id.clone());
                                }
                                if ui
                                    .add(small_btn(if inv.locked() { "View" } else { "Edit" }, pal))
                                    .clicked()
                                {
                                    open = Some(inv.id.clone());
                                }
                                ui.add_space(6.0);
                                ui.label(
                                    RichText::new(money(&inv.currency, inv.total_amount()))
                                        .font(FontId::monospace(14.5))
                                        .color(pal.text_primary),
                                );
                                ui.add_space(12.0);
                                ui.label(
                                    RichText::new(format!("{} h", format_hours(inv.total_hours())))
                                        .font(FontId::monospace(13.5))
                                        .color(pal.text_secondary),
                                );
                                ui.add_space(12.0);
                                let when = match (inv.status, inv.sent_on, inv.paid_on) {
                                    _ if inv.partly_paid() => {
                                        format!("{} still owed", money(&inv.currency, inv.balance()))
                                    }
                                    (InvoiceStatus::Paid, _, Some(d)) => format!("Paid {}", d.format("%b %d")),
                                    (InvoiceStatus::Sent, Some(d), _) => format!("Sent {}", d.format("%b %d")),
                                    _ => format!("Issued {}", inv.issued_on.format("%b %d")),
                                };
                                ui.label(RichText::new(when).size(12.5).color(pal.text_muted));
                            });
                        });
                    });
                ui.add_space(6.0);
            }
            app.invoice_filter = filter;
        });

    if new_invoice {
        app.open_new_invoice(None, None);
    }
    if record_payment {
        app.open_record_payment(None);
    }
    if let Some(id) = open {
        app.open_invoice_id = Some(id);
    }
    if let Some(id) = pdf {
        app.export_invoice_pdf(&id);
    }
    if let Some(id) = ask_delete {
        app.invoice_confirm = Some(InvoiceConfirm::Delete(id));
    }
}

// ----------------------------------------------------------------- the editor

enum Action {
    Back,
    Pdf,
    Csv,
    Status(InvoiceStatus),
    AskDelete,
    AskRebuild,
    RecordPayment,
    AskRemovePayment(String),
}

fn editor(ui: &mut egui::Ui, app: &mut WorkLoggerApp, id: &str, pal: Palette) {
    let Some(idx) = app.invoices.iter().position(|i| i.id == id) else {
        return;
    };
    let today = app.today();
    let mut inv = app.invoices[idx].clone();
    let locked = inv.locked();
    let mut action: Option<Action> = None;

    // ---- Toolbar ----
    ui.horizontal(|ui| {
        if ui
            .add(
                egui::Button::new(
                    RichText::new("‹  Invoices")
                        .size(13.5)
                        .color(pal.text_secondary),
                )
                .fill(Color32::TRANSPARENT)
                .stroke(Stroke::new(1.0_f32, pal.border))
                .corner_radius(CornerRadius::same(8))
                .min_size(Vec2::new(0.0, 34.0))
                .fx(8),
            )
            .clicked()
        {
            action = Some(Action::Back);
        }
        ui.add_space(4.0);
        status_chip(ui, &inv, pal);

        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
            match inv.status {
                InvoiceStatus::Draft => {
                    if ui
                        .add(primary_btn("Mark as sent", pal, 118.0))
                        .on_hover_text("Flags the invoice as sent and locks it against changes")
                        .clicked()
                    {
                        action = Some(Action::Status(InvoiceStatus::Sent));
                    }
                }
                InvoiceStatus::Sent => {
                    if ui
                        .add(primary_btn("Record payment", pal, 132.0))
                        .on_hover_text("Money came in for this invoice, all of it or a part")
                        .clicked()
                    {
                        action = Some(Action::RecordPayment);
                    }
                    if ui
                        .add(secondary_btn("Mark as paid", pal, 106.0))
                        .on_hover_text("Records what is still owed as received today")
                        .clicked()
                    {
                        action = Some(Action::Status(InvoiceStatus::Paid));
                    }
                }
                InvoiceStatus::Paid => {}
            }
            if ui.add(secondary_btn("Export PDF", pal, 100.0)).clicked() {
                action = Some(Action::Pdf);
            }
            if ui.add(secondary_btn("CSV", pal, 56.0)).clicked() {
                action = Some(Action::Csv);
            }
            if locked {
                if ui
                    .add(secondary_btn("Unlock", pal, 76.0))
                    .on_hover_text("Back to draft, so it can be edited again")
                    .clicked()
                {
                    action = Some(Action::Status(InvoiceStatus::Draft));
                }
            } else {
                if ui
                    .add(secondary_btn("Rebuild from log", pal, 132.0))
                    .on_hover_text("Fill the rows again from tracked time for this period")
                    .clicked()
                {
                    action = Some(Action::AskRebuild);
                }
                if delete_icon_button(ui, pal, "Delete this draft").clicked() {
                    action = Some(Action::AskDelete);
                }
            }
        });
    });
    ui.add_space(12.0);

    if locked {
        let tint = status_color(&inv, pal);
        egui::Frame::new()
            .fill(mix_color(pal.bg_surface, tint, 0.10))
            .stroke(Stroke::new(1.0_f32, mix_color(pal.border, tint, 0.45)))
            .corner_radius(CornerRadius::same(10))
            .inner_margin(egui::Margin::symmetric(14, 9))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let when = |d: Option<NaiveDate>| {
                    d.map(|d| format!(" on {}", d.format("%d %b %Y"))).unwrap_or_default()
                };
                let text = match inv.status {
                    InvoiceStatus::Paid => format!("Paid{}. ", when(inv.paid_on)),
                    _ if inv.partly_paid() => format!(
                        "Sent{}. {} received, {} still owed. ",
                        when(inv.sent_on),
                        money(&inv.currency, inv.received()),
                        money(&inv.currency, inv.balance())
                    ),
                    _ => format!("Sent{}. ", when(inv.sent_on)),
                };
                ui.label(
                    RichText::new(format!(
                        "{text}This invoice is locked so it stays as the client received it. Unlock it to make changes."
                    ))
                    .size(13.0)
                    .color(pal.text_secondary),
                );
            });
        ui.add_space(12.0);
    }

    // ---- The sheet ----
    egui::Frame::new()
        .fill(pal.bg_surface)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(egui::Margin::symmetric(30, 28))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            sheet(ui, &mut inv, locked, today, pal);
        });

    if locked || !inv.payments.is_empty() {
        ui.add_space(12.0);
        payments_card(ui, &inv, &mut action, pal);
    }

    if !locked {
        ui.add_space(8.0);
        ui.label(
            RichText::new(
                "Click any text to change it. Hours take 1.5, 1h 30m or 1:30; dates take 3 Dec or 2026-12-03. \
                 Changes are saved as you type.",
            )
            .size(12.5)
            .color(pal.text_muted),
        );
    }

    if action.is_some() && !locked {
        // Leaving or exporting doesn't wait for the pause before rows are sorted
        crate::invoice::sort_lines(&mut inv);
    }
    if inv != app.invoices[idx] {
        app.invoices[idx] = inv;
        app.invoice_edited();
    }
    match action {
        Some(Action::Back) => {
            app.save_invoices();
            app.open_invoice_id = None;
        }
        Some(Action::Pdf) => {
            app.save_invoices();
            app.export_invoice_pdf(id);
        }
        Some(Action::Csv) => {
            app.save_invoices();
            app.export_invoice_csv(id);
        }
        Some(Action::Status(status)) => app.set_invoice_status(id, status),
        Some(Action::AskDelete) => app.invoice_confirm = Some(InvoiceConfirm::Delete(id.to_string())),
        Some(Action::AskRebuild) => app.invoice_confirm = Some(InvoiceConfirm::Rebuild(id.to_string())),
        Some(Action::RecordPayment) => app.open_record_payment(Some(id)),
        Some(Action::AskRemovePayment(payment)) => {
            app.invoice_confirm = Some(InvoiceConfirm::RemovePayment(id.to_string(), payment))
        }
        None => {}
    }
}

/// Money received for the invoice. It sits outside the sheet because it isn't
/// part of what the client was sent, so it stays editable on a locked invoice.
fn payments_card(ui: &mut egui::Ui, inv: &Invoice, action: &mut Option<Action>, pal: Palette) {
    egui::Frame::new()
        .fill(pal.bg_surface)
        .stroke(Stroke::new(1.0_f32, pal.border))
        .corner_radius(CornerRadius::same(14))
        .inner_margin(egui::Margin::symmetric(30, 20))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new("Payments received")
                        .size(15.0)
                        .family(bold())
                        .color(pal.text_primary),
                );
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    let summary = if inv.balance() > 0.0 {
                        format!(
                            "{} of {} received  ·  {} still owed",
                            money(&inv.currency, inv.received()),
                            money(&inv.currency, inv.total_amount()),
                            money(&inv.currency, inv.balance())
                        )
                    } else {
                        format!("{} received in full", money(&inv.currency, inv.received()))
                    };
                    ui.label(RichText::new(summary).size(13.0).color(pal.text_secondary));
                });
            });
            if inv.payments.is_empty() {
                ui.label(
                    RichText::new(if inv.status == InvoiceStatus::Paid {
                        "Marked as paid, with no payments listed."
                    } else {
                        "Nothing received yet. When money arrives, even a part of it, use Record payment."
                    })
                    .size(13.0)
                    .color(pal.text_muted),
                );
                return;
            }
            ui.add_space(4.0);
            for payment in &inv.payments {
                hairline(ui, pal.border);
                ui.horizontal(|ui| {
                    ui.set_min_height(30.0);
                    ui.allocate_ui_with_layout(
                        Vec2::new(110.0, 30.0),
                        egui::Layout::left_to_right(Align::Center),
                        |ui| {
                            ui.set_width(110.0);
                            ui.label(
                                RichText::new(payment.date.format("%d %b %Y").to_string())
                                    .size(13.5)
                                    .color(pal.text_primary),
                            );
                        },
                    );
                    ui.label(
                        RichText::new(if payment.note.is_empty() { "—" } else { payment.note.as_str() })
                            .size(13.5)
                            .color(pal.text_secondary),
                    );
                    ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                        if delete_icon_button(ui, pal, "Remove this payment").clicked() {
                            *action = Some(Action::AskRemovePayment(payment.id.clone()));
                        }
                        ui.label(
                            RichText::new(money(&inv.currency, payment.amount))
                                .font(FontId::monospace(14.0))
                                .color(pal.text_primary),
                        );
                    });
                });
            }
        });
}

/// A block of fixed width inside a row.
fn fixed<R>(
    ui: &mut egui::Ui,
    width: f32,
    align: Align,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    ui.allocate_ui_with_layout(
        Vec2::new(width, 0.0),
        egui::Layout::top_down(align),
        |ui| {
            ui.set_width(width);
            add(ui)
        },
    )
    .inner
}

/// How a cell's text looks.
#[derive(Clone)]
struct CellStyle {
    font: FontId,
    color: Color32,
    align: Align,
    hint: &'static str,
}

impl CellStyle {
    fn new(size: f32, color: Color32) -> Self {
        Self {
            font: FontId::proportional(size),
            color,
            align: Align::LEFT,
            hint: "",
        }
    }
    fn bold(mut self) -> Self {
        self.font = FontId::new(self.font.size, bold());
        self
    }
    fn mono(mut self) -> Self {
        self.font = FontId::monospace(self.font.size);
        self
    }
    fn right(mut self) -> Self {
        self.align = Align::RIGHT;
        self
    }
    fn hint(mut self, hint: &'static str) -> Self {
        self.hint = hint;
        self
    }
}

const CELL_MARGIN: Vec2 = Vec2::new(6.0, 5.0);

/// Draws text boxes the way cells look: plain text at rest, a thin outline when
/// pointed at, the accent outline while typing.
fn cell_visuals<R>(ui: &mut egui::Ui, pal: Palette, add: impl FnOnce(&mut egui::Ui) -> R) -> R {
    ui.scope(|ui| {
        let v = ui.visuals_mut();
        v.widgets.inactive.bg_stroke = Stroke::NONE;
        v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, pal.border_strong);
        v.widgets.inactive.corner_radius = CornerRadius::same(6);
        v.widgets.hovered.corner_radius = CornerRadius::same(6);
        v.widgets.active.corner_radius = CornerRadius::same(6);
        add(ui)
    })
    .inner
}

/// Plain text in a cell's place, for locked invoices.
/// Takes exactly the room the editable cell would, so a locked invoice lines up
/// the same way as a draft.
fn static_cell(ui: &mut egui::Ui, text: &str, width: f32, style: &CellStyle) {
    let wrap = (width - CELL_MARGIN.x * 2.0).max(10.0);
    let galley = ui
        .painter()
        .layout(text.to_owned(), style.font.clone(), style.color, wrap);
    let size = Vec2::new(width, galley.size().y + CELL_MARGIN.y * 2.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let x = if style.align == Align::RIGHT {
        rect.right() - CELL_MARGIN.x - galley.size().x
    } else {
        rect.left() + CELL_MARGIN.x
    };
    ui.painter()
        .galley(egui::pos2(x, rect.top() + CELL_MARGIN.y), galley, style.color);
}

/// How Enter behaves in a text cell.
#[derive(Clone, Copy, PartialEq)]
enum Lines {
    /// One line; Enter finishes
    One,
    /// Wraps over several lines; Enter finishes, Shift+Enter breaks the line
    Wrapping,
    /// Free text; Enter breaks the line and the box grows with it. Starts with
    /// room for this many lines.
    Free(usize),
}

/// Text edited in place. Returns true when it changed.
#[allow(clippy::too_many_arguments)]
fn text_cell(
    ui: &mut egui::Ui,
    id: Id,
    text: &mut String,
    width: f32,
    style: &CellStyle,
    lines: Lines,
    locked: bool,
    pal: Palette,
) -> bool {
    if locked {
        static_cell(ui, text, width, style);
        return false;
    }
    cell_visuals(ui, pal, |ui| {
        let edit = match lines {
            Lines::One => egui::TextEdit::singleline(text),
            Lines::Wrapping => egui::TextEdit::multiline(text)
                .desired_rows(1)
                .return_key(KeyboardShortcut::new(Modifiers::SHIFT, Key::Enter)),
            Lines::Free(rows) => egui::TextEdit::multiline(text).desired_rows(rows),
        };
        let resp = ui.add(
            edit.id(id)
                .desired_width(width - CELL_MARGIN.x * 2.0)
                .margin(CELL_MARGIN)
                .font(style.font.clone())
                .text_color(style.color)
                .hint_text(style.hint)
                .horizontal_align(style.align)
                .background_color(Color32::TRANSPARENT),
        );
        if lines == Lines::Wrapping
            && resp.has_focus()
            && ui.input(|i| i.key_pressed(Key::Enter) && !i.modifiers.shift)
        {
            resp.surrender_focus();
        }
        resp.changed()
    })
}

/// A value (hours, a date, a rate) shown formatted and edited as text. Returns
/// what was typed once editing ends, if it differs from what was shown.
fn value_cell(
    ui: &mut egui::Ui,
    id: Id,
    shown: &str,
    width: f32,
    style: &CellStyle,
    locked: bool,
    pal: Palette,
) -> Option<String> {
    if locked {
        static_cell(ui, shown, width, style);
        return None;
    }
    value_edit(ui, id, shown, width, style, pal).0
}

/// The editable form of [`value_cell`], with the text box's response.
fn value_edit(
    ui: &mut egui::Ui,
    id: Id,
    shown: &str,
    width: f32,
    style: &CellStyle,
    pal: Palette,
) -> (Option<String>, egui::Response) {
    let typed = ui.data(|d| d.get_temp::<String>(id));
    let mut buf = typed.clone().unwrap_or_else(|| shown.to_string());
    let resp = cell_visuals(ui, pal, |ui| {
        ui.add(
            egui::TextEdit::singleline(&mut buf)
                .id(id)
                .desired_width(width - CELL_MARGIN.x * 2.0)
                .margin(CELL_MARGIN)
                .font(style.font.clone())
                .text_color(style.color)
                .hint_text(style.hint)
                .horizontal_align(style.align)
                .background_color(Color32::TRANSPARENT),
        )
    });
    if resp.lost_focus() {
        ui.data_mut(|d| d.remove::<String>(id));
        return ((buf != shown).then_some(buf), resp);
    }
    if resp.has_focus() {
        ui.data_mut(|d| d.insert_temp(id, buf));
    } else if typed.is_some() {
        ui.data_mut(|d| d.remove::<String>(id));
    }
    (None, resp)
}

/// Which date cell has its calendar open, and the month it shows.
#[derive(Clone)]
struct Calendar {
    cell: Id,
    month: NaiveDate,
}

fn calendar_id() -> Id {
    Id::new("invoice_calendar")
}

/// True while a date cell's calendar is open.
fn calendar_open(ui: &egui::Ui) -> bool {
    ui.data(|d| d.get_temp::<Calendar>(calendar_id())).is_some()
}

fn first_of_month(day: NaiveDate) -> NaiveDate {
    day.with_day(1).unwrap_or(day)
}

fn shift_month(month: NaiveDate, by: i32) -> NaiveDate {
    let index = month.year() * 12 + month.month0() as i32 + by;
    NaiveDate::from_ymd_opt(index.div_euclid(12), index.rem_euclid(12) as u32 + 1, 1).unwrap_or(month)
}

/// A date edited in place: type it ("3 Dec", "2026-12-03") or pick it from the
/// calendar that opens under the cell. Returns the new value when it changed;
/// `Some(None)` means the date was cleared, which only `may_be_empty` cells allow.
#[allow(clippy::too_many_arguments)]
fn date_cell(
    ui: &mut egui::Ui,
    id: Id,
    date: Option<NaiveDate>,
    width: f32,
    style: &CellStyle,
    may_be_empty: bool,
    locked: bool,
    today: NaiveDate,
    pal: Palette,
) -> Option<Option<NaiveDate>> {
    let shown = date_text(date);
    if locked {
        static_cell(ui, &shown, width, style);
        return None;
    }
    let (typed, resp) = value_edit(ui, id, &shown, width, style, pal);
    let mut out = None;
    if let Some(typed) = typed {
        if typed.trim().is_empty() {
            if may_be_empty {
                out = Some(None);
            }
        } else if let Some(day) = parse_date_loose(&typed, today) {
            out = Some(Some(day));
        }
    }

    let mut cal = ui
        .data(|d| d.get_temp::<Calendar>(calendar_id()))
        .filter(|c| c.cell == id);
    // Opens on arriving in the cell, by click or by Tab, and on a click after
    // it was closed with Escape
    let opened = cal.is_none() && (resp.gained_focus() || resp.clicked());
    if opened {
        cal = Some(Calendar {
            cell: id,
            month: first_of_month(date.unwrap_or(today)),
        });
    }
    // Another cell's calendar, or none: nothing more to do here
    let Some(mut cal) = cal else {
        return out;
    };

    // What is being typed shows in the calendar as soon as it reads as a date
    let typing = ui
        .data(|d| d.get_temp::<String>(id))
        .and_then(|text| parse_date_loose(&text, today));
    if let (true, Some(day)) = (resp.changed(), typing) {
        cal.month = first_of_month(day);
    }
    let marked = out.flatten().or(typing).or(date);
    let (picked, popup) = calendar_popup(ui, &mut cal, resp.rect, style.align, marked, today, pal);

    let pressed_outside = ui.input(|i| {
        i.pointer.any_pressed()
            && i.pointer
                .interact_pos()
                .is_some_and(|pos| !popup.contains(pos) && !resp.rect.contains(pos))
    });
    // The Tab that brought the focus here is not a key to close on
    let key_ended = !opened
        && ui.input(|i| {
            i.key_pressed(Key::Escape) || i.key_pressed(Key::Enter) || i.key_pressed(Key::Tab)
        });
    let focus_moved = ui.memory(|m| m.focused()).is_some_and(|f| f != id);
    let close = picked.is_some()
        || pressed_outside
        || key_ended
        || focus_moved
        || !ui.is_rect_visible(resp.rect);

    if let Some(day) = picked {
        out = Some(Some(day));
        ui.data_mut(|d| d.remove::<String>(id));
        ui.memory_mut(|m| m.surrender_focus(id));
    }
    ui.data_mut(|d| {
        if close {
            d.remove::<Calendar>(calendar_id());
        } else {
            d.insert_temp(calendar_id(), cal);
        }
    });
    out
}

/// The month grid under a date cell. Returns the day clicked, if any, and where
/// the popup sits.
fn calendar_popup(
    ui: &egui::Ui,
    cal: &mut Calendar,
    anchor: egui::Rect,
    align: Align,
    marked: Option<NaiveDate>,
    today: NaiveDate,
    pal: Palette,
) -> (Option<NaiveDate>, egui::Rect) {
    const DAY: Vec2 = Vec2::new(34.0, 30.0);
    const GAP: f32 = 2.0;
    const PAD: f32 = 10.0;
    const WEEKDAYS_H: f32 = 20.0;
    const TODAY_H: f32 = 28.0;
    let grid_w = DAY.x * 7.0 + GAP * 6.0;
    // Month row, weekdays, six weeks, a little air, the Today button
    let height = PAD * 2.0 + DAY.y + WEEKDAYS_H + DAY.y * 6.0 + 4.0 + TODAY_H + GAP * 9.0;
    let mut picked = None;

    // Under the cell; above it when the window ends too soon
    let screen = ui.ctx().screen_rect();
    let below = screen.bottom() - anchor.bottom();
    let above = anchor.top() - screen.top();
    let up = below < height + 8.0 && above > below;
    let x = if align == Align::RIGHT { anchor.right() } else { anchor.left() };
    let h_align = if align == Align::RIGHT { Align::RIGHT } else { Align::LEFT };
    let (pivot, pos) = if up {
        (egui::Align2([h_align, Align::BOTTOM]), egui::pos2(x, anchor.top() - 4.0))
    } else {
        (egui::Align2([h_align, Align::TOP]), egui::pos2(x, anchor.bottom() + 4.0))
    };
    let area = egui::Area::new(Id::new("invoice_calendar_popup"))
        .order(egui::Order::Foreground)
        .pivot(pivot)
        .fixed_pos(pos)
        .constrain(true)
        // Clicks stop here, but Tab passes the popup by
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
                    ui.set_width(grid_w);
                    ui.spacing_mut().item_spacing = Vec2::splat(GAP);

                    // Everything in here takes clicks but never the keyboard
                    // focus, so Tab goes from the date straight to the next cell

                    // ---- Month, with a step either way ----
                    let nav = |label: &'static str| {
                        egui::Button::new(RichText::new(label).size(16.0).color(pal.text_primary))
                            .fill(Color32::TRANSPARENT)
                            .stroke(Stroke::NONE)
                            .corner_radius(CornerRadius::same(7))
                            .min_size(Vec2::splat(DAY.y))
                            .sense(egui::Sense::CLICK)
                            .fx(7)
                    };
                    ui.horizontal(|ui| {
                        if ui.add(nav("‹")).on_hover_text("Earlier month").clicked() {
                            cal.month = shift_month(cal.month, -1);
                        }
                        let (title, _) = ui.allocate_exact_size(
                            Vec2::new(grid_w - (DAY.y + GAP) * 2.0, DAY.y),
                            egui::Sense::hover(),
                        );
                        ui.painter().text(
                            title.center(),
                            egui::Align2::CENTER_CENTER,
                            cal.month.format("%B %Y").to_string(),
                            FontId::new(13.5, bold()),
                            pal.text_primary,
                        );
                        if ui.add(nav("›")).on_hover_text("Later month").clicked() {
                            cal.month = shift_month(cal.month, 1);
                        }
                    });

                    // ---- Weekdays ----
                    ui.horizontal(|ui| {
                        for name in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"] {
                            let (cell, _) = ui
                                .allocate_exact_size(Vec2::new(DAY.x, WEEKDAYS_H), egui::Sense::hover());
                            ui.painter().text(
                                cell.center(),
                                egui::Align2::CENTER_CENTER,
                                name,
                                FontId::new(10.5, bold()),
                                pal.text_muted,
                            );
                        }
                    });

                    // ---- Six weeks, so the popup never changes height ----
                    let lead = cal.month.weekday().num_days_from_monday() as i64;
                    let first = cal.month - Duration::days(lead);
                    for week in 0..6 {
                        ui.horizontal(|ui| {
                            for weekday in 0..7 {
                                let day = first + Duration::days(week * 7 + weekday);
                                let (cell, resp) =
                                    ui.allocate_exact_size(DAY, egui::Sense::CLICK);
                                let chosen = marked == Some(day);
                                let hot = resp.hovered();
                                let round = CornerRadius::same(8);
                                if chosen {
                                    ui.painter().rect_filled(cell, round, pal.primary);
                                } else if hot {
                                    ui.painter().rect_filled(cell, round, pal.hover_fill());
                                }
                                if day == today && !chosen {
                                    ui.painter().rect_stroke(
                                        cell.shrink(0.5),
                                        round,
                                        Stroke::new(1.0_f32, pal.primary),
                                        egui::StrokeKind::Inside,
                                    );
                                }
                                let color = if chosen {
                                    pal.primary_text
                                } else if day.month() == cal.month.month() {
                                    pal.text_primary
                                } else {
                                    pal.text_muted
                                };
                                ui.painter().text(
                                    cell.center(),
                                    egui::Align2::CENTER_CENTER,
                                    day.day().to_string(),
                                    FontId::proportional(13.0),
                                    color,
                                );
                                if hot {
                                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                                }
                                if resp.clicked() {
                                    picked = Some(day);
                                }
                            }
                        });
                    }

                    ui.add_space(4.0);
                    let today_btn = egui::Button::new(
                        RichText::new(format!("Today, {}", today.format("%-d %b")))
                            .size(12.5)
                            .color(pal.text_secondary),
                    )
                    .fill(Color32::TRANSPARENT)
                    .stroke(Stroke::new(1.0_f32, pal.border))
                    .corner_radius(CornerRadius::same(7))
                    .min_size(Vec2::new(grid_w, TODAY_H))
                    .sense(egui::Sense::CLICK)
                    .fx(7);
                    let centered = egui::Layout::centered_and_justified(egui::Direction::LeftToRight);
                    let clicked = ui
                        .allocate_ui_with_layout(Vec2::new(grid_w, TODAY_H), centered, |ui| {
                            ui.add(today_btn).clicked()
                        })
                        .inner;
                    if clicked {
                        picked = Some(today);
                    }
                });
        });
    (picked, area.response.rect)
}

fn caption(ui: &mut egui::Ui, text: &str, pal: Palette) {
    ui.label(
        RichText::new(text)
            .size(10.5)
            .family(bold())
            .color(pal.text_muted),
    );
}

/// A caption that lines up with the text of the cell under it.
fn cell_caption(ui: &mut egui::Ui, text: &str, pal: Palette) {
    egui::Frame::new()
        .inner_margin(egui::Margin::symmetric(CELL_MARGIN.x as i8, 0))
        .show(ui, |ui| caption(ui, text, pal));
}

fn date_text(date: Option<NaiveDate>) -> String {
    date.map(|d| d.format("%d %b %Y").to_string()).unwrap_or_default()
}

/// How long the sheet is left alone before rows fall into date order.
const SORT_PAUSE: f64 = 0.6;

/// Puts rows back in date order, but never under the user's hands: a row whose
/// date changed stays where it is while any field is being edited or a calendar
/// is open, and for a short pause after, so it can be seen before it moves.
fn settle_row_order(ui: &egui::Ui, inv: &mut Invoice, base: Id, locked: bool) {
    // When the rows were first seen out of order with nothing being edited, and
    // whether something was being edited on the frame before this one
    type Waiting = (f64, bool);
    let key = base.with("rows_out_of_order");
    if locked || crate::invoice::lines_sorted(inv) {
        ui.data_mut(|d| d.remove::<Waiting>(key));
        return;
    }
    let now = ui.input(|i| i.time);
    let editing = ui.memory(|m| m.focused()).is_some() || calendar_open(ui);
    let since = match ui.data(|d| d.get_temp::<Waiting>(key)) {
        Some((since, false)) if !editing => since,
        // Still editing, or only just stopped: the pause starts now
        _ => now,
    };
    let waited = now - since;
    if !editing && waited >= SORT_PAUSE {
        crate::invoice::sort_lines(inv);
        ui.data_mut(|d| d.remove::<Waiting>(key));
    } else {
        ui.data_mut(|d| d.insert_temp::<Waiting>(key, (since, editing)));
        let left = (SORT_PAUSE - waited).max(0.0) + 0.02;
        ui.ctx()
            .request_repaint_after(std::time::Duration::from_secs_f64(left));
    }
}

fn sheet(ui: &mut egui::Ui, inv: &mut Invoice, locked: bool, today: NaiveDate, pal: Palette) {
    let base = Id::new(("invoice", &inv.id));
    let full_w = ui.available_width();
    let primary = pal.text_primary;
    let secondary = pal.text_secondary;

    // ---- Title, number, issue date ----
    ui.horizontal_top(|ui| {
        ui.label(
            RichText::new("INVOICE")
                .size(26.0)
                .family(bold())
                .color(primary),
        );
        ui.with_layout(egui::Layout::right_to_left(Align::TOP), |ui| {
            {
                fixed(ui, 220.0, Align::RIGHT, |ui| {
                    ui.spacing_mut().item_spacing.y = 0.0;
                    text_cell(
                        ui,
                        base.with("number"),
                        &mut inv.number,
                        220.0,
                        &CellStyle::new(15.0, primary).bold().right().hint("Number"),
                        Lines::One,
                        locked,
                        pal,
                    );
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            if let Some(Some(day)) = date_cell(
                                ui,
                                base.with("issued"),
                                Some(inv.issued_on),
                                112.0,
                                &CellStyle::new(13.0, secondary).right(),
                                false,
                                locked,
                                today,
                                pal,
                            ) {
                                inv.issued_on = day;
                            }
                            ui.label(RichText::new("Issued").size(13.0).color(pal.text_muted));
                        });
                    });
                });
            }
        });
    });
    ui.add_space(10.0);
    hairline(ui, pal.border_strong);
    ui.add_space(16.0);

    // ---- From / Bill to ----
    let half = (full_w - 24.0) / 2.0;
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        fixed(ui, half, Align::LEFT, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            cell_caption(ui, "FROM", pal);
            text_cell(
                ui,
                base.with("from"),
                &mut inv.from,
                half,
                &CellStyle::new(14.0, primary).hint("Your name\nAddress, email, tax ID…"),
                Lines::Free(2),
                locked,
                pal,
            );
        });
        ui.add_space(24.0);
        fixed(ui, half, Align::LEFT, |ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            cell_caption(ui, "BILL TO", pal);
            text_cell(
                ui,
                base.with("bill_to"),
                &mut inv.bill_to,
                half,
                &CellStyle::new(14.0, primary).hint("Client name\nAddress, contact…"),
                Lines::Free(2),
                locked,
                pal,
            );
        });
    });
    ui.add_space(16.0);

    // ---- Period, rate, rounding, totals ----
    egui::Frame::new()
        .fill(pal.desc_fill())
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(10, 10))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    cell_caption(ui, "PERIOD", pal);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        let style = CellStyle::new(14.0, primary).bold();
                        if let Some(Some(day)) = date_cell(
                            ui,
                            base.with("period_start"),
                            Some(inv.period_start),
                            98.0,
                            &style,
                            false,
                            locked,
                            today,
                            pal,
                        ) {
                            inv.period_start = day;
                        }
                        ui.label(RichText::new("–").size(14.0).color(pal.text_muted));
                        if let Some(Some(day)) = date_cell(
                            ui,
                            base.with("period_end"),
                            Some(inv.period_end),
                            98.0,
                            &style,
                            false,
                            locked,
                            today,
                            pal,
                        ) {
                            inv.period_end = day;
                        }
                    });
                });
                ui.add_space(14.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    cell_caption(ui, "HOURLY RATE", pal);
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        text_cell(
                            ui,
                            base.with("currency"),
                            &mut inv.currency,
                            34.0,
                            &CellStyle::new(14.0, primary).bold().right().hint("$"),
                            Lines::One,
                            locked,
                            pal,
                        );
                        if let Some(typed) = value_cell(
                            ui,
                            base.with("rate"),
                            &format_money(inv.hourly_rate),
                            72.0,
                            &CellStyle::new(14.0, primary).bold(),
                            locked,
                            pal,
                        ) {
                            let digits: String = typed
                                .chars()
                                .filter(|c| c.is_ascii_digit() || *c == '.')
                                .collect();
                            if let Ok(rate) = digits.parse::<f64>() {
                                inv.hourly_rate = (rate.clamp(0.0, 100_000.0) * 100.0).round() / 100.0;
                            }
                        }
                    });
                });
                ui.add_space(14.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    cell_caption(ui, "ROUND HOURS TO", pal);
                    if locked {
                        static_cell(
                            ui,
                            inv.rounding.label(),
                            110.0,
                            &CellStyle::new(14.0, primary).bold(),
                        );
                    } else {
                        ui.add_space(1.0);
                        let mut rounding = inv.rounding;
                        egui::ComboBox::from_id_salt(base.with("rounding"))
                            .width(98.0)
                            .selected_text(RichText::new(rounding.label()).size(13.5))
                            .show_ui(ui, |ui| {
                                for r in HoursRounding::ALL {
                                    ui.selectable_value(&mut rounding, r, r.label());
                                }
                            })
                            .response
                            .on_hover_text(
                                "Applies to rows built from tracked time. Hours you typed yourself stay.",
                            );
                        if rounding != inv.rounding {
                            reround(inv, rounding);
                        }
                    }
                });

                ui.with_layout(egui::Layout::right_to_left(Align::TOP), |ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    let total = CellStyle::new(15.0, primary).mono().right();
                    fixed(ui, 150.0, Align::RIGHT, |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        // Once money has come in, what matters is what is left
                        if inv.status != InvoiceStatus::Draft && inv.received() > 0.0 {
                            cell_caption(ui, "BALANCE DUE", pal);
                            static_cell(ui, &money(&inv.currency, inv.balance()), 150.0, &total);
                        } else {
                            cell_caption(ui, "AMOUNT DUE", pal);
                            static_cell(ui, &money(&inv.currency, inv.total_amount()), 150.0, &total);
                        }
                    });
                    fixed(ui, 104.0, Align::RIGHT, |ui| {
                        ui.spacing_mut().item_spacing.y = 1.0;
                        cell_caption(ui, "TOTAL HOURS", pal);
                        static_cell(ui, &format_hours(inv.total_hours()), 104.0, &total);
                    });
                });
            });
        });
    ui.add_space(18.0);

    // ---- Rows ----
    let w = ui.available_width();
    let (date_w, ticket_w, hours_w, del_w) = (118.0, 116.0, 78.0, if locked { 0.0 } else { 34.0 });
    let desc_w = (w - date_w - ticket_w - hours_w - del_w).max(160.0);

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (label, width, align) in [
            ("DATE", date_w, Align::LEFT),
            ("TICKET", ticket_w, Align::LEFT),
            ("DESCRIPTION", desc_w, Align::LEFT),
            ("HOURS", hours_w, Align::RIGHT),
        ] {
            fixed(ui, width, align, |ui| cell_caption(ui, label, pal));
        }
    });
    ui.add_space(4.0);
    hairline(ui, pal.border_strong);

    let mut remove: Option<usize> = None;
    let mut prev_date: Option<Option<NaiveDate>> = None;
    for (i, line) in inv.lines.iter_mut().enumerate() {
        let cell = base.with(("line", &line.id));
        let new_day = prev_date != Some(line.date);
        ui.add_space(2.0);
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 0.0;
            // The date stands out on the first row of a day and steps back after
            let date_style = if new_day {
                CellStyle::new(13.5, primary).bold()
            } else {
                CellStyle::new(13.5, pal.text_muted)
            };
            if let Some(day) = date_cell(
                ui,
                cell.with("date"),
                line.date,
                date_w,
                &date_style.hint("Date"),
                true,
                locked,
                today,
                pal,
            ) {
                line.date = day;
            }
            text_cell(
                ui,
                cell.with("ticket"),
                &mut line.ticket,
                ticket_w,
                &CellStyle::new(13.5, secondary).hint("–"),
                Lines::One,
                locked,
                pal,
            );
            text_cell(
                ui,
                cell.with("desc"),
                &mut line.description,
                desc_w,
                &CellStyle::new(13.5, primary).hint("What was done"),
                Lines::Wrapping,
                locked,
                pal,
            );
            let hours = fixed(ui, hours_w, Align::RIGHT, |ui| {
                value_cell(
                    ui,
                    cell.with("hours"),
                    &format_hours(line.hours),
                    hours_w,
                    &CellStyle::new(13.5, primary).mono().right(),
                    locked,
                    pal,
                )
            });
            if let Some(h) = hours.and_then(|typed| parse_hours(&typed)) {
                line.hours = h;
            }
            if !locked {
                ui.add_space(4.0);
                let (rect, resp) = ui.allocate_exact_size(Vec2::splat(28.0), egui::Sense::click());
                let hot = resp.hovered();
                if hot {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    ui.painter().rect_filled(rect, CornerRadius::same(7), mix_color(pal.bg_surface, pal.danger, 0.16));
                }
                crate::ui::theme::paint_x_icon(
                    ui.painter(),
                    rect.center(),
                    4.5,
                    Stroke::new(1.6_f32, if hot { pal.danger } else { pal.text_muted }),
                );
                let tip = if line.tracked_secs > 0 {
                    format!(
                        "Remove row (tracked {}, from {} session{})",
                        format_hms(line.tracked_secs),
                        line.session_ids.len(),
                        if line.session_ids.len() == 1 { "" } else { "s" }
                    )
                } else {
                    "Remove row".to_string()
                };
                if resp.on_hover_text(tip).clicked() {
                    remove = Some(i);
                }
            }
        });
        ui.add_space(2.0);
        hairline(ui, pal.border);
        prev_date = Some(line.date);
    }
    if inv.lines.is_empty() {
        ui.add_space(14.0);
        ui.label(
            RichText::new("No rows yet.")
                .size(13.5)
                .color(pal.text_muted),
        );
        ui.add_space(8.0);
    }
    if let Some(i) = remove {
        inv.lines.remove(i);
    }
    settle_row_order(ui, inv, base, locked);

    ui.add_space(10.0);
    ui.horizontal_top(|ui| {
        if !locked
            && ui
                .add(
                    egui::Button::new(RichText::new("+  Add row").size(13.0).color(pal.text_primary))
                        .fill(pal.bg_elevated)
                        .stroke(Stroke::NONE)
                        .corner_radius(CornerRadius::same(8))
                        .min_size(Vec2::new(0.0, 32.0))
                        .fx(8),
                )
                .clicked()
        {
            let date = inv.lines.last().map_or(Some(inv.period_end), |l| l.date);
            let line = blank_line(date);
            // Ready to type what the new row is for
            ui.memory_mut(|m| m.request_focus(base.with(("line", &line.id)).with("desc")));
            inv.lines.push(line);
        }

        // ---- Totals ----
        ui.with_layout(egui::Layout::right_to_left(Align::TOP), |ui| {
            ui.add_space(del_w);
            fixed(ui, 250.0, Align::LEFT, |ui| {
                ui.spacing_mut().item_spacing.y = 7.0;
                let total_row = |ui: &mut egui::Ui, label: &str, value: String, strong: bool| {
                    ui.horizontal(|ui| {
                        let size = if strong { 15.5 } else { 13.5 };
                        let mut text = RichText::new(label).size(size).color(if strong { primary } else { secondary });
                        if strong {
                            text = text.family(bold());
                        }
                        ui.label(text);
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            ui.add_space(CELL_MARGIN.x);
                            ui.label(
                                RichText::new(value)
                                    .font(FontId::monospace(size))
                                    .color(primary),
                            );
                        });
                    });
                };
                total_row(ui, "Total hours", format_hours(inv.total_hours()), false);
                total_row(ui, "Hourly rate", money(&inv.currency, inv.hourly_rate), false);
                hairline(ui, pal.border_strong);
                if inv.status != InvoiceStatus::Draft && inv.received() > 0.0 {
                    total_row(ui, "Invoice total", money(&inv.currency, inv.total_amount()), false);
                    total_row(ui, "Received", money(&inv.currency, inv.received()), false);
                    hairline(ui, pal.border_strong);
                    total_row(ui, "Balance due", money(&inv.currency, inv.balance()), true);
                } else {
                    total_row(ui, "Amount due", money(&inv.currency, inv.total_amount()), true);
                }
            });
        });
    });

    // ---- Notes ----
    ui.add_space(18.0);
    cell_caption(ui, "NOTES", pal);
    ui.add_space(2.0);
    let notes_w = ui.available_width();
    text_cell(
        ui,
        base.with("notes"),
        &mut inv.notes,
        notes_w,
        &CellStyle::new(13.5, secondary).hint("Payment details, due date, a thank-you…"),
        Lines::Free(2),
        locked,
        pal,
    );
}

fn hairline(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().hline(rect.x_range(), rect.center().y, Stroke::new(1.0_f32, color));
}

// ------------------------------------------------------------------- dialogs

pub fn render_invoice_dialogs(ctx: &egui::Context, app: &mut WorkLoggerApp, pal: Palette) {
    new_invoice_dialog(ctx, app, pal);
    payment_dialog(ctx, app, pal);
    confirm_dialog(ctx, app, pal);
}

/// The half months that ended most recently, then the whole previous month.
fn recent_periods(today: NaiveDate) -> Vec<(String, NaiveDate, NaiveDate)> {
    let first = |d: NaiveDate| d.with_day(1).unwrap_or(d);
    let mut out = Vec::new();
    let mut half_start = if today.day() >= 16 {
        today.with_day(16).unwrap_or(today)
    } else {
        first(today)
    };
    for _ in 0..3 {
        let end = half_start - Duration::days(1);
        let start = if end.day() > 15 {
            end.with_day(16).unwrap_or(end)
        } else {
            first(end)
        };
        out.push((
            format!("{} {}–{}", start.format("%b"), start.day(), end.day()),
            start,
            end,
        ));
        half_start = start;
    }
    let last_month_end = first(today) - Duration::days(1);
    out.push((
        last_month_end.format("%B").to_string(),
        first(last_month_end),
        last_month_end,
    ));
    out
}

fn new_invoice_dialog(ctx: &egui::Context, app: &mut WorkLoggerApp, pal: Palette) {
    let Some(mut draft) = app.new_invoice.clone() else {
        return;
    };
    let clicked_scrim = render_modal_scrim(ctx, "new_invoice_scrim", pal);
    let esc_pressed = ctx.input(|i| i.key_pressed(Key::Escape));
    let today = app.today();
    let clients = app.engine.unique_clients();
    let curr = app.config.currency_symbol.clone();

    let mut create = false;
    let mut close = clicked_scrim || esc_pressed;

    egui::Window::new("new_invoice_window")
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

            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(
                        RichText::new("New invoice")
                            .size(18.5)
                            .family(bold())
                            .color(pal.text_primary),
                    );
                    ui.label(
                        RichText::new("Rows are filled in from your time log: one per day and task.")
                            .size(13.0)
                            .color(pal.text_muted),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(Align::TOP), |ui| {
                    if close_icon_button(ui, pal, "Close (Esc)").clicked() {
                        close = true;
                    }
                });
            });
            ui.separator();

            let heading = |ui: &mut egui::Ui, text: &str| {
                ui.label(
                    RichText::new(text)
                        .size(13.5)
                        .family(bold())
                        .color(pal.text_secondary),
                );
            };

            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                heading(ui, "Client");
                let shown = if draft.client.trim().is_empty() { "No client" } else { draft.client.as_str() };
                egui::ComboBox::from_id_salt("new_invoice_client")
                    .width(ui.available_width())
                    .selected_text(RichText::new(shown).size(14.0))
                    .show_ui(ui, |ui| {
                        for cl in &clients {
                            let label = if cl.trim().is_empty() { "No client" } else { cl.as_str() };
                            ui.selectable_value(&mut draft.client, cl.clone(), label);
                        }
                    });
            });

            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                heading(ui, "Period");
                let typed = (
                    parse_date_loose(&draft.start, today),
                    parse_date_loose(&draft.end, today),
                );
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for (label, start, end) in recent_periods(today) {
                        let selected = typed == (Some(start), Some(end));
                        if segmented_option(ui, &label, selected, pal, 96.0) {
                            draft.start = start.format("%Y-%m-%d").to_string();
                            draft.end = end.format("%Y-%m-%d").to_string();
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.label(RichText::new("From").size(13.0).color(pal.text_secondary));
                    let _ = date_field(ui, &mut draft.start, 104.0, today, "Start", pal);
                    ui.add_space(6.0);
                    ui.label(RichText::new("to").size(13.0).color(pal.text_secondary));
                    let _ = date_field(ui, &mut draft.end, 104.0, today, "End", pal);
                });
            });

            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                heading(ui, "Round each row's hours to");
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for r in HoursRounding::ALL {
                        let label = match r {
                            HoursRounding::Exact => "Exact (0.01 h)",
                            other => other.label(),
                        };
                        if segmented_option(ui, label, draft.rounding == r, pal, 84.0) {
                            draft.rounding = r;
                        }
                    }
                });
            });

            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                ui.checkbox(
                    &mut draft.include_non_billable,
                    RichText::new("Include boxes marked non-billable").size(13.5),
                );
                ui.checkbox(
                    &mut draft.include_invoiced,
                    RichText::new("Include time that is already on another invoice").size(13.5),
                );
            });

            // ---- What this will create ----
            let preview = app.preview_new_invoice(&draft);
            egui::Frame::new()
                .fill(pal.desc_fill())
                .corner_radius(CornerRadius::same(10))
                .inner_margin(egui::Margin::symmetric(14, 11))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 4.0;
                    match &preview {
                        None => {
                            ui.label(
                                RichText::new("Enter a period: a start day and an end day after it.")
                                    .size(13.5)
                                    .color(pal.danger),
                            );
                        }
                        Some((_, _, built)) if built.lines.is_empty() => {
                            ui.label(
                                RichText::new("No tracked time for this client in this period.")
                                    .size(13.5)
                                    .color(pal.text_secondary),
                            );
                            ui.label(
                                RichText::new("You can still create the invoice and type the rows yourself.")
                                    .size(12.5)
                                    .color(pal.text_muted),
                            );
                        }
                        Some((_, _, built)) => {
                            let hours = built.total_hours();
                            ui.label(
                                RichText::new(format!(
                                    "{} rows  ·  {} h  ·  {}",
                                    built.lines.len(),
                                    format_hours(hours),
                                    money(&curr, hours * built.hourly_rate)
                                ))
                                .size(15.0)
                                .family(bold())
                                .color(pal.text_primary),
                            );
                            ui.label(
                                RichText::new(format!(
                                    "at {}/h. Everything can be edited afterwards.",
                                    money(&curr, built.hourly_rate)
                                ))
                                .size(12.5)
                                .color(pal.text_muted),
                            );
                        }
                    }
                    if let Some((_, _, built)) = &preview {
                        if built.rates.len() > 1 {
                            let rates: Vec<String> =
                                built.rates.iter().map(|r| money(&curr, *r)).collect();
                            ui.label(
                                RichText::new(format!(
                                    "This client's boxes use different rates ({}). An invoice has one rate: {} is used for every row. Change it on the invoice, or adjust hours, if that isn't right.",
                                    rates.join(", "),
                                    money(&curr, built.hourly_rate)
                                ))
                                .size(12.5)
                                .color(pal.warning),
                            );
                        }
                        if built.open_secs > 0 {
                            ui.label(
                                RichText::new(format!(
                                    "{} h is on a timer that isn't finished yet and is left out. Finish it (Stop, or Finish & log) to bill it.",
                                    format_hours(built.open_secs as f64 / 3600.0)
                                ))
                                .size(12.5)
                                .color(pal.warning),
                            );
                        }
                        if built.already_invoiced_secs > 0 {
                            ui.label(
                                RichText::new(format!(
                                    "{} h in this period is already on another invoice and is left out.",
                                    format_hours(built.already_invoiced_secs as f64 / 3600.0)
                                ))
                                .size(12.5)
                                .color(pal.warning),
                            );
                        }
                    }
                });

            ui.add_space(2.0);
            ui.separator();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(preview.is_some(), primary_btn("Create invoice", pal, 132.0))
                        .clicked()
                    {
                        create = true;
                    }
                    if ui.add(secondary_btn("Cancel", pal, 100.0)).clicked() {
                        close = true;
                    }
                });
            });
        });

    if create {
        app.new_invoice = Some(draft);
        app.create_invoice();
    } else if close {
        app.new_invoice = None;
    } else {
        app.new_invoice = Some(draft);
    }
}

fn payment_dialog(ctx: &egui::Context, app: &mut WorkLoggerApp, pal: Palette) {
    let Some(mut draft) = app.payment_draft.clone() else {
        return;
    };
    let clicked_scrim = render_modal_scrim(ctx, "payment_scrim", pal);
    let esc_pressed = ctx.input(|i| i.key_pressed(Key::Escape));
    let today = app.today();
    let mut clients: Vec<String> = Vec::new();
    for inv in app.invoices.iter().filter(|i| i.awaiting_payment()) {
        if !clients.contains(&inv.client) {
            clients.push(inv.client.clone());
        }
    }
    clients.sort();

    let mut record = false;
    let mut close = clicked_scrim || esc_pressed;
    let just_opened = !ctx.data(|d| d.get_temp::<bool>(Id::new("payment_dialog_open")).unwrap_or(false));
    ctx.data_mut(|d| d.insert_temp(Id::new("payment_dialog_open"), true));

    egui::Window::new("payment_window")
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

            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 3.0;
                    ui.label(
                        RichText::new("Record payment")
                            .size(18.5)
                            .family(bold())
                            .color(pal.text_primary),
                    );
                    ui.label(
                        RichText::new("Enter what arrived. It doesn't have to cover a whole invoice.")
                            .size(13.0)
                            .color(pal.text_muted),
                    );
                });
                ui.with_layout(egui::Layout::right_to_left(Align::TOP), |ui| {
                    if close_icon_button(ui, pal, "Close (Esc)").clicked() {
                        close = true;
                    }
                });
            });
            ui.separator();

            let heading = |ui: &mut egui::Ui, text: &str| {
                ui.label(
                    RichText::new(text)
                        .size(13.5)
                        .family(bold())
                        .color(pal.text_secondary),
                );
            };
            let name = |client: &str| if client.trim().is_empty() { "No client".to_string() } else { client.to_string() };

            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                heading(ui, "From");
                let before = draft.client.clone();
                egui::ComboBox::from_id_salt("payment_client")
                    .width(ui.available_width())
                    .selected_text(RichText::new(name(&draft.client)).size(14.0))
                    .show_ui(ui, |ui| {
                        for cl in &clients {
                            ui.selectable_value(&mut draft.client, cl.clone(), name(cl));
                        }
                    });
                if draft.client != before {
                    // The invoice it was opened from belongs to the other client
                    draft.first = None;
                }
            });

            let mut amount_resp = None;
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    heading(ui, "Amount received");
                    amount_resp = Some(ui.add_sized(
                        Vec2::new(170.0, 32.0),
                        egui::TextEdit::singleline(&mut draft.amount)
                            .id(Id::new("payment_amount"))
                            .margin(Vec2::new(8.0, 7.0))
                            .font(FontId::monospace(14.5))
                            .hint_text("0.00"),
                    ));
                });
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    heading(ui, "Received on");
                    ui.horizontal(|ui| {
                        let _ = date_field(ui, &mut draft.date, 120.0, today, "Date", pal);
                    });
                });
            });
            if just_opened {
                if let Some(resp) = &amount_resp {
                    resp.request_focus();
                }
            }

            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                heading(ui, "Note (optional)");
                ui.add_sized(
                    Vec2::new(ui.available_width(), 32.0),
                    egui::TextEdit::singleline(&mut draft.note)
                        .margin(Vec2::new(8.0, 7.0))
                        .font(FontId::proportional(14.0))
                        .hint_text("Bank reference, transfer ID…"),
                );
            });

            // ---- Where the money goes ----
            let amount = parse_money(&draft.amount);
            let date = parse_date_loose(&draft.date, today);
            let invoices = owed(&app.invoices, &draft.client, draft.first.as_deref());
            let (applied, left) = allocate(&app.invoices, &draft.client, draft.first.as_deref(), amount.unwrap_or(0.0));
            let total_owed: f64 = invoices.iter().map(|i| i.balance()).sum();
            egui::Frame::new()
                .fill(pal.desc_fill())
                .corner_radius(CornerRadius::same(10))
                .inner_margin(egui::Margin::symmetric(14, 11))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.spacing_mut().item_spacing.y = 5.0;
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(if draft.first.is_some() {
                                "This invoice first, then the oldest"
                            } else {
                                "Oldest invoice first"
                            })
                            .size(12.5)
                            .family(bold())
                            .color(pal.text_secondary),
                        );
                        ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!(
                                    "{} owed in all",
                                    money(&app.config.currency_symbol, total_owed)
                                ))
                                .size(12.5)
                                .color(pal.text_muted),
                            );
                        });
                    });
                    for inv in &invoices {
                        let part = applied
                            .iter()
                            .find(|a| a.invoice_id == inv.id)
                            .map_or(0.0, |a| a.amount);
                        let after = ((inv.balance() - part) * 100.0).round() / 100.0;
                        // One line per invoice, in columns: number, owed, this payment, what is left
                        let (row, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 22.0),
                            egui::Sense::hover(),
                        );
                        let y = row.center().y;
                        let painter = ui.painter();
                        let number = if inv.number.trim().is_empty() { "(no number)" } else { inv.number.trim() };
                        painter.text(
                            egui::pos2(row.left(), y),
                            egui::Align2::LEFT_CENTER,
                            number,
                            FontId::new(13.5, bold()),
                            pal.text_primary,
                        );
                        painter.text(
                            egui::pos2(row.left() + 150.0, y),
                            egui::Align2::LEFT_CENTER,
                            format!("owes {}", money(&inv.currency, inv.balance())),
                            FontId::proportional(13.0),
                            pal.text_secondary,
                        );
                        if part > 0.0 {
                            painter.text(
                                egui::pos2(row.right() - 128.0, y),
                                egui::Align2::RIGHT_CENTER,
                                format!("+{}", money(&inv.currency, part)),
                                FontId::monospace(13.5),
                                pal.text_primary,
                            );
                        }
                        let (text, color) = if part <= 0.0 {
                            ("not covered".to_string(), pal.text_muted)
                        } else if after <= 0.0 {
                            ("paid in full".to_string(), pal.running_green)
                        } else {
                            (format!("{} left", money(&inv.currency, after)), pal.warning)
                        };
                        painter.text(
                            egui::pos2(row.right(), y),
                            egui::Align2::RIGHT_CENTER,
                            text,
                            FontId::proportional(12.5),
                            color,
                        );
                    }
                    if left > 0.0 {
                        ui.label(
                            RichText::new(format!(
                                "{} is more than this client owes. Only {} will be recorded.",
                                money(&app.config.currency_symbol, left),
                                money(&app.config.currency_symbol, total_owed)
                            ))
                            .size(12.5)
                            .color(pal.warning),
                        );
                    }
                    if !draft.amount.trim().is_empty() && amount.is_none() {
                        ui.label(
                            RichText::new("Enter the amount as a number, like 1500 or 1,500.50.")
                                .size(12.5)
                                .color(pal.danger),
                        );
                    }
                    if date.is_none() {
                        ui.label(
                            RichText::new("Enter the day the money arrived, like 3 Dec or 2026-12-03.")
                                .size(12.5)
                                .color(pal.danger),
                        );
                    }
                });

            ui.add_space(2.0);
            ui.separator();
            let ready = !applied.is_empty() && date.is_some();
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    if ui
                        .add_enabled(ready, primary_btn("Record payment", pal, 140.0))
                        .clicked()
                    {
                        record = true;
                    }
                    if ui.add(secondary_btn("Cancel", pal, 100.0)).clicked() {
                        close = true;
                    }
                });
            });
            let enter = amount_resp.is_some_and(|r| r.lost_focus()) && ui.input(|i| i.key_pressed(Key::Enter));
            if enter && ready {
                record = true;
            }
        });

    if record {
        app.payment_draft = Some(draft);
        app.record_payment();
    } else if close {
        app.payment_draft = None;
    } else {
        app.payment_draft = Some(draft);
    }
    if app.payment_draft.is_none() {
        ctx.data_mut(|d| d.remove::<bool>(Id::new("payment_dialog_open")));
    }
}

fn confirm_dialog(ctx: &egui::Context, app: &mut WorkLoggerApp, pal: Palette) {
    let Some(ask) = app.invoice_confirm.clone() else {
        return;
    };
    let (id, title, body, yes, danger) = match &ask {
        InvoiceConfirm::Delete(id) => (
            id.clone(),
            "Delete this draft?",
            "The draft is removed for good, on every Mac. The tracked time it was built from stays in your log and can be invoiced again.",
            "Delete draft",
            true,
        ),
        InvoiceConfirm::Rebuild(id) => (
            id.clone(),
            "Rebuild the rows from the log?",
            "Rows that came from tracked time are replaced with fresh ones for this invoice's period, so edits made to them are lost. Rows you added by hand are kept.",
            "Rebuild",
            false,
        ),
        InvoiceConfirm::RemovePayment(id, _) => (
            id.clone(),
            "Remove this payment?",
            "The amount counts as still owed again. If the invoice was paid in full, it goes back to sent.",
            "Remove payment",
            true,
        ),
    };
    let Some(number) = app.invoice(&id).map(|i| i.number.clone()) else {
        app.invoice_confirm = None;
        return;
    };

    let mut go = false;
    let mut close = render_modal_scrim(ctx, "invoice_confirm_scrim", pal)
        || ctx.input(|i| i.key_pressed(Key::Escape));
    egui::Window::new("invoice_confirm_window")
        .title_bar(false)
        .collapsible(false)
        .resizable(false)
        .order(egui::Order::Foreground)
        .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
        .default_width(420.0)
        .min_width(420.0)
        .max_width(420.0)
        .show(ctx, |ui| {
            ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);
            ui.label(
                RichText::new(title)
                    .size(17.5)
                    .family(bold())
                    .color(pal.text_primary),
            );
            if !number.trim().is_empty() {
                ui.label(RichText::new(number.trim()).size(13.5).family(bold()).color(pal.text_secondary));
            }
            ui.label(RichText::new(body).size(13.5).color(pal.text_secondary));
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.with_layout(egui::Layout::right_to_left(Align::Center), |ui| {
                    let mut btn = primary_btn(yes, pal, 118.0);
                    if danger {
                        btn = btn.fill(pal.danger);
                    }
                    if ui.add(btn).clicked() {
                        go = true;
                    }
                    if ui.add(secondary_btn("Cancel", pal, 100.0)).clicked() {
                        close = true;
                    }
                });
            });
        });

    if go {
        app.invoice_confirm = None;
        match ask {
            InvoiceConfirm::Delete(id) => app.delete_invoice(&id),
            InvoiceConfirm::Rebuild(id) => app.rebuild_invoice(&id),
            InvoiceConfirm::RemovePayment(id, payment) => app.remove_payment(&id, &payment),
        }
    } else if close {
        app.invoice_confirm = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invoice::{lines_sorted, new_invoice, BuiltLines};

    /// A draft whose second row was just given an earlier date than the first.
    fn out_of_order() -> Invoice {
        let day = |d| NaiveDate::from_ymd_opt(2026, 12, d).unwrap();
        let now = day(9).and_hms_opt(8, 0, 0).unwrap().and_utc();
        let mut inv = new_invoice(
            &[],
            "Client",
            "",
            "",
            "$",
            day(1),
            day(9),
            HoursRounding::Exact,
            BuiltLines::default(),
            day(9),
            now,
        );
        inv.lines = vec![blank_line(Some(day(5))), blank_line(Some(day(3)))];
        inv
    }

    /// One frame of a sheet at `time`, with or without a text field in focus.
    fn frame(ctx: &egui::Context, time: f64, editing: bool, inv: &mut Invoice) {
        let input = egui::RawInput {
            time: Some(time),
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                let mut text = String::new();
                let field = ui.add(egui::TextEdit::singleline(&mut text).id(Id::new("field")));
                if editing {
                    field.request_focus();
                } else {
                    field.surrender_focus();
                }
                settle_row_order(ui, inv, Id::new("sheet"), false);
            });
        });
    }

    #[test]
    fn rows_fall_into_order_only_after_a_pause() {
        let ctx = egui::Context::default();
        let mut inv = out_of_order();
        frame(&ctx, 10.0, false, &mut inv);
        assert!(!lines_sorted(&inv), "not on the spot");
        frame(&ctx, 10.0 + SORT_PAUSE * 0.5, false, &mut inv);
        assert!(!lines_sorted(&inv), "not halfway through the pause");
        frame(&ctx, 10.0 + SORT_PAUSE + 0.05, false, &mut inv);
        assert!(lines_sorted(&inv), "once the pause is over");
    }

    #[test]
    fn rows_stay_put_while_a_field_is_being_edited() {
        let ctx = egui::Context::default();
        let mut inv = out_of_order();
        for step in 0..40 {
            frame(&ctx, 10.0 + step as f64 * 0.5, true, &mut inv);
        }
        assert!(!lines_sorted(&inv), "20 s in a field and the row has not moved");
        // Leaving the field starts the pause; it does not count the time spent typing
        frame(&ctx, 30.0, false, &mut inv);
        assert!(!lines_sorted(&inv));
        frame(&ctx, 30.0 + SORT_PAUSE * 0.5, false, &mut inv);
        assert!(!lines_sorted(&inv));
        frame(&ctx, 30.0 + SORT_PAUSE + 0.05, false, &mut inv);
        assert!(lines_sorted(&inv));
    }

    #[test]
    fn a_locked_invoice_keeps_its_rows_as_they_are() {
        let ctx = egui::Context::default();
        let mut inv = out_of_order();
        for time in [10.0, 12.0, 14.0] {
            let input = egui::RawInput {
                time: Some(time),
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    settle_row_order(ui, &mut inv, Id::new("sheet"), true);
                });
            });
        }
        assert!(!lines_sorted(&inv));
    }
}
