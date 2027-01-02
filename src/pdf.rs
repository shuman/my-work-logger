//! Invoices as PDF. A small writer of its own: A4 pages, the two standard
//! Helvetica faces (every PDF reader has them, so nothing is embedded), text,
//! rules and filled boxes. Text outside Western European scripts can't be drawn
//! with those faces and is replaced.

use crate::invoice::{format_hours, format_money, period_label};
use crate::model::{Invoice, InvoiceStatus};
use chrono::NaiveDate;

const PAGE_W: f32 = 595.28;
const PAGE_H: f32 = 841.89;
const MARGIN: f32 = 48.0;
const CONTENT_W: f32 = PAGE_W - MARGIN * 2.0;
/// Lowest point (from the top) page content may reach, leaving room for the footer.
const BOTTOM: f32 = PAGE_H - MARGIN - 22.0;

// Grays: 0 is black, 1 is white
const INK: f32 = 0.10;
const SOFT: f32 = 0.38;
const FAINT: f32 = 0.55;
const RULE: f32 = 0.82;
const RULE_LIGHT: f32 = 0.91;
const FILL: f32 = 0.955;

#[derive(Clone, Copy, PartialEq)]
enum Face {
    Regular,
    Bold,
}

/// Advance widths (1/1000 em) of characters 32..=126 in Helvetica.
const HELVETICA: [u16; 95] = [
    278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722,
    667, 611, 778, 722, 278, 500, 667, 556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944,
    667, 667, 611, 278, 278, 278, 469, 556, 333, 556, 556, 500, 556, 556, 278, 556, 556, 222, 222,
    500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722, 500, 500, 500, 334, 260, 334,
    584,
];

/// The same for Helvetica-Bold.
const HELVETICA_BOLD: [u16; 95] = [
    278, 333, 474, 556, 556, 889, 722, 238, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556,
    556, 556, 556, 556, 556, 556, 556, 333, 333, 584, 584, 584, 611, 975, 722, 722, 722, 722, 667,
    611, 778, 722, 278, 556, 722, 611, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667,
    667, 611, 333, 278, 333, 584, 556, 333, 556, 611, 556, 611, 556, 333, 611, 611, 278, 278, 556,
    278, 889, 611, 611, 611, 611, 389, 556, 333, 611, 556, 778, 556, 556, 500, 389, 280, 389, 584,
];

/// The unaccented letter an accented Latin-1 letter (192..=255) is as wide as.
const LATIN1_BASE: &[u8; 64] = b"AAAAAAACEEEEIIIIDNOOOOOxOUUUUYPsaaaaaaaceeeeiiiidnooooo-ouuuuypy";

/// A character as its Windows-1252 byte, the encoding the standard fonts are used with.
fn win_ansi(ch: char) -> Option<u8> {
    Some(match ch {
        ' '..='~' => ch as u8,
        '\u{a0}'..='\u{ff}' => ch as u32 as u8,
        '€' => 128,
        '‚' => 130,
        '„' => 132,
        '…' => 133,
        '‘' => 145,
        '’' => 146,
        '“' => 147,
        '”' => 148,
        '•' => 149,
        '–' => 150,
        '—' => 151,
        '™' => 153,
        _ => return None,
    })
}

/// Text as the bytes that get drawn. What the fonts can't show is spelled out
/// where there's a usual way to ("Tk" for the taka sign) and "?" otherwise.
fn encode(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    for ch in text.chars() {
        match (win_ansi(ch), ch) {
            (Some(b), _) => out.push(b),
            (None, '৳') => out.extend_from_slice(b"Tk"),
            (None, '₹') => out.extend_from_slice(b"Rs"),
            (None, '\t') => out.push(b' '),
            (None, '\u{2009}' | '\u{202f}' | '\u{2002}' | '\u{2003}') => out.push(b' '),
            (None, '−' | '‐' | '‑') => out.push(b'-'),
            (None, c) if c.is_control() => {}
            (None, _) => out.push(b'?'),
        }
    }
    out
}

fn glyph_width(face: Face, byte: u8) -> f32 {
    let table = match face {
        Face::Regular => &HELVETICA,
        Face::Bold => &HELVETICA_BOLD,
    };
    let at = |b: u8| table[(b - 32) as usize] as f32;
    match byte {
        32..=126 => at(byte),
        150 => 556.0,
        151 | 133 | 153 => 1000.0,
        145 | 146 | 130 => at(b'\''),
        147 | 148 | 132 => at(b'"'),
        149 => 350.0,
        128 => 556.0,
        192..=255 => at(LATIN1_BASE[(byte - 192) as usize]),
        160 => at(b' '),
        _ => 556.0,
    }
}

fn width_of(face: Face, size: f32, bytes: &[u8]) -> f32 {
    bytes.iter().map(|b| glyph_width(face, *b)).sum::<f32>() * size / 1000.0
}

#[cfg(test)]
fn text_width(face: Face, size: f32, text: &str) -> f32 {
    width_of(face, size, &encode(text))
}

/// Breaks text into lines no wider than `max_w`: at spaces where possible, inside
/// a word only when the word alone is too long. Typed line breaks are kept.
fn wrap(face: Face, size: f32, text: &str, max_w: f32) -> Vec<Vec<u8>> {
    let mut lines: Vec<Vec<u8>> = Vec::new();
    for para in text.lines() {
        let bytes = encode(para);
        let mut line: Vec<u8> = Vec::new();
        for word in bytes.split(|b| *b == b' ').filter(|w| !w.is_empty()) {
            let mut word = word.to_vec();
            loop {
                let mut candidate = line.clone();
                if !candidate.is_empty() {
                    candidate.push(b' ');
                }
                candidate.extend_from_slice(&word);
                if width_of(face, size, &candidate) <= max_w {
                    line = candidate;
                    break;
                }
                if !line.is_empty() {
                    lines.push(std::mem::take(&mut line));
                    continue;
                }
                // A single word wider than the column: cut it where it stops fitting
                let mut fit = 1;
                while fit < word.len() && width_of(face, size, &word[..fit + 1]) <= max_w {
                    fit += 1;
                }
                lines.push(word[..fit].to_vec());
                word.drain(..fit);
                if word.is_empty() {
                    break;
                }
            }
        }
        lines.push(line);
    }
    while lines.len() > 1 && lines.last().is_some_and(Vec::is_empty) {
        lines.pop();
    }
    if lines.is_empty() {
        lines.push(Vec::new());
    }
    lines
}

/// Drawing commands of one page. Positions are in points from the top-left corner.
#[derive(Default)]
struct Page {
    ops: String,
}

impl Page {
    fn bytes(&mut self, face: Face, size: f32, x: f32, y: f32, gray: f32, bytes: &[u8]) {
        if bytes.is_empty() {
            return;
        }
        let font = match face {
            Face::Regular => "F1",
            Face::Bold => "F2",
        };
        let mut text = String::with_capacity(bytes.len() + 8);
        for &b in bytes {
            match b {
                b'(' | b')' | b'\\' => {
                    text.push('\\');
                    text.push(b as char);
                }
                32..=126 => text.push(b as char),
                _ => text.push_str(&format!("\\{b:03o}")),
            }
        }
        self.ops.push_str(&format!(
            "BT /{font} {size:.2} Tf {gray:.3} g {x:.2} {:.2} Td ({text}) Tj ET\n",
            PAGE_H - y
        ));
    }

    fn text(&mut self, face: Face, size: f32, x: f32, y: f32, gray: f32, text: &str) {
        self.bytes(face, size, x, y, gray, &encode(text));
    }

    /// Text ending at `right`.
    fn text_right(&mut self, face: Face, size: f32, right: f32, y: f32, gray: f32, text: &str) {
        let bytes = encode(text);
        let x = right - width_of(face, size, &bytes);
        self.bytes(face, size, x, y, gray, &bytes);
    }

    fn rule(&mut self, x1: f32, x2: f32, y: f32, gray: f32, width: f32) {
        self.ops.push_str(&format!(
            "{gray:.3} G {width:.2} w {x1:.2} {y:.2} m {x2:.2} {y:.2} l S\n",
            y = PAGE_H - y
        ));
    }

    fn fill(&mut self, x: f32, y: f32, w: f32, h: f32, gray: f32) {
        self.ops.push_str(&format!(
            "{gray:.3} g {x:.2} {:.2} {w:.2} {h:.2} re f\n",
            PAGE_H - y - h
        ));
    }
}

/// "$1,025.00", "USD 1,025.00": an amount with its currency.
fn money(currency: &str, amount: f64) -> String {
    let currency = currency.trim();
    let spelled = String::from_utf8_lossy(&encode(currency)).into_owned();
    let is_word = !spelled.is_empty() && spelled.chars().all(|c| c.is_ascii_alphabetic());
    if is_word && win_ansi(currency.chars().next().unwrap_or(' ')).is_some() {
        format!("{currency} {}", format_money(amount))
    } else if is_word {
        // Spelled out because the sign itself can't be drawn ("Tk")
        format!("{spelled} {}", format_money(amount))
    } else {
        format!("{currency}{}", format_money(amount))
    }
}

fn day(date: NaiveDate) -> String {
    date.format("%d %b %Y").to_string()
}

struct Columns {
    date_x: f32,
    ticket_x: f32,
    ticket_w: f32,
    desc_x: f32,
    desc_w: f32,
    hours_right: f32,
}

fn columns(has_tickets: bool) -> Columns {
    let date_w = 78.0;
    let ticket_w = if has_tickets { 84.0 } else { 0.0 };
    let hours_w = 54.0;
    let pad = 10.0;
    let date_x = MARGIN + pad;
    let ticket_x = date_x + date_w;
    let desc_x = ticket_x + ticket_w;
    let hours_right = MARGIN + CONTENT_W - pad;
    Columns {
        date_x,
        ticket_x,
        ticket_w: (ticket_w - 10.0).max(0.0),
        desc_x,
        desc_w: hours_right - hours_w - desc_x,
        hours_right,
    }
}

fn table_header(page: &mut Page, y: f32, cols: &Columns) -> f32 {
    let h = 24.0;
    page.fill(MARGIN, y, CONTENT_W, h, FILL);
    let base = y + 15.5;
    page.text(Face::Bold, 8.5, cols.date_x, base, SOFT, "DATE");
    if cols.ticket_w > 0.0 {
        page.text(Face::Bold, 8.5, cols.ticket_x, base, SOFT, "TICKET");
    }
    page.text(Face::Bold, 8.5, cols.desc_x, base, SOFT, "DESCRIPTION");
    page.text_right(Face::Bold, 8.5, cols.hours_right, base, SOFT, "HOURS");
    y + h
}

/// A name-and-details block ("From", "Bill to"). Returns where it ends.
fn party(page: &mut Page, label: &str, text: &str, x: f32, y: f32, max_w: f32) -> f32 {
    page.text(Face::Bold, 8.0, x, y, FAINT, label);
    let mut y = y + 16.0;
    let mut first = true;
    for raw in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let (face, size, gray, lead) = if first {
            (Face::Bold, 11.5, INK, 15.0)
        } else {
            (Face::Regular, 9.5, SOFT, 13.0)
        };
        for line in wrap(face, size, raw, max_w) {
            page.bytes(face, size, x, y, gray, &line);
            y += lead;
        }
        first = false;
    }
    if first {
        page.text(Face::Regular, 9.5, x, y, FAINT, "-");
        y += 13.0;
    }
    y
}

/// The invoice as a PDF file.
pub fn invoice_pdf(inv: &Invoice) -> Vec<u8> {
    let mut pages: Vec<Page> = vec![Page::default()];
    let right = MARGIN + CONTENT_W;
    let half = CONTENT_W / 2.0;

    // ---- Title, number and date ----
    let page = pages.last_mut().expect("one page");
    let mut y = MARGIN + 24.0;
    page.text(Face::Bold, 26.0, MARGIN, y, INK, "INVOICE");
    if !inv.number.trim().is_empty() {
        page.text_right(Face::Bold, 12.0, right, y - 11.0, INK, inv.number.trim());
    }
    page.text_right(
        Face::Regular,
        9.5,
        right,
        y + 4.0,
        SOFT,
        &format!("Issued {}", day(inv.issued_on)),
    );
    y += 22.0;
    page.rule(MARGIN, right, y, RULE, 0.8);
    y += 24.0;

    // ---- From / Bill to ----
    let from_end = party(page, "FROM", &inv.from, MARGIN, y, half - 24.0);
    let to_end = party(page, "BILL TO", &inv.bill_to, MARGIN + half, y, half);
    y = from_end.max(to_end) + 12.0;

    // Once money has come in, the invoice shows what was received and what is left
    let part_paid = inv.status != InvoiceStatus::Draft && inv.received() > 0.0;

    // ---- Period, rate and totals at a glance ----
    let strip_h = 46.0;
    page.fill(MARGIN, y, CONTENT_W, strip_h, FILL);
    let cells = [
        ("PERIOD", period_label(inv.period_start, inv.period_end)),
        ("HOURLY RATE", money(&inv.currency, inv.hourly_rate)),
        ("TOTAL HOURS", format_hours(inv.total_hours())),
        if part_paid {
            ("BALANCE DUE", money(&inv.currency, inv.balance()))
        } else {
            ("AMOUNT DUE", money(&inv.currency, inv.total_amount()))
        },
    ];
    // The period is the longest value: it gets the widest cell
    let widths = [0.37, 0.21, 0.19, 0.23];
    let mut x = MARGIN;
    for ((label, value), share) in cells.iter().zip(widths) {
        page.text(Face::Bold, 7.5, x + 12.0, y + 17.0, FAINT, label);
        page.text(Face::Bold, 11.0, x + 12.0, y + 34.0, INK, value);
        x += CONTENT_W * share;
    }
    y += strip_h + 22.0;

    // ---- Rows ----
    let has_tickets = inv.lines.iter().any(|l| !l.ticket.trim().is_empty());
    let cols = columns(has_tickets);
    y = table_header(pages.last_mut().expect("one page"), y, &cols);

    const SIZE: f32 = 10.0;
    const LEAD: f32 = 13.5;
    const PAD: f32 = 7.5;
    let mut shown_date: Option<Option<NaiveDate>> = None;
    for line in &inv.lines {
        let desc = wrap(Face::Regular, SIZE, &line.description, cols.desc_w);
        let ticket = if has_tickets {
            wrap(Face::Regular, SIZE, &line.ticket, cols.ticket_w)
        } else {
            vec![Vec::new()]
        };
        let rows = desc.len().max(ticket.len()).max(1);
        let row_h = rows as f32 * LEAD + PAD * 2.0 - 3.0;

        if y + row_h > BOTTOM {
            pages.push(Page::default());
            y = table_header(pages.last_mut().expect("new page"), MARGIN, &cols);
            shown_date = None;
        }
        let page = pages.last_mut().expect("a page");
        let new_day = shown_date != Some(line.date);
        if shown_date.is_some() {
            // A firmer rule where a new day begins
            let (gray, x1) = if new_day { (RULE, MARGIN) } else { (RULE_LIGHT, cols.ticket_x) };
            page.rule(x1, right, y, gray, 0.6);
        }
        let base = y + PAD + SIZE - 1.5;
        if new_day {
            if let Some(d) = line.date {
                page.text(Face::Bold, SIZE, cols.date_x, base, INK, &day(d));
            }
        }
        for (i, t) in ticket.iter().enumerate() {
            page.bytes(Face::Regular, SIZE, cols.ticket_x, base + i as f32 * LEAD, SOFT, t);
        }
        for (i, d) in desc.iter().enumerate() {
            page.bytes(Face::Regular, SIZE, cols.desc_x, base + i as f32 * LEAD, INK, d);
        }
        page.text_right(Face::Regular, SIZE, cols.hours_right, base, INK, &format_hours(line.hours));
        shown_date = Some(line.date);
        y += row_h;
    }
    if inv.lines.is_empty() {
        let page = pages.last_mut().expect("a page");
        page.text(Face::Regular, SIZE, cols.date_x, y + 20.0, FAINT, "No rows");
        y += 32.0;
    }

    // ---- Totals (kept together on one page) ----
    let notes: Vec<Vec<u8>> = if inv.notes.trim().is_empty() {
        Vec::new()
    } else {
        wrap(Face::Regular, 9.5, inv.notes.trim(), CONTENT_W)
    };
    let totals_h = if part_paid { 131.0 } else { 86.0 };
    if y + totals_h > BOTTOM {
        pages.push(Page::default());
        y = MARGIN;
    }
    let page = pages.last_mut().expect("a page");
    page.rule(MARGIN, right, y, INK, 0.9);
    y += 22.0;
    let label_x = right - 210.0;
    let value_right = right - 10.0;
    page.text(Face::Regular, 10.0, label_x, y, SOFT, "Total hours");
    page.text_right(Face::Regular, 10.0, value_right, y, INK, &format_hours(inv.total_hours()));
    y += 17.0;
    page.text(Face::Regular, 10.0, label_x, y, SOFT, "Hourly rate");
    page.text_right(Face::Regular, 10.0, value_right, y, INK, &money(&inv.currency, inv.hourly_rate));
    y += 11.0;
    page.rule(label_x, right, y, RULE, 0.6);
    y += 20.0;
    if part_paid {
        y -= 3.0;
        page.text(Face::Regular, 10.0, label_x, y, SOFT, "Invoice total");
        page.text_right(Face::Regular, 10.0, value_right, y, INK, &money(&inv.currency, inv.total_amount()));
        y += 17.0;
        page.text(Face::Regular, 10.0, label_x, y, SOFT, "Received");
        page.text_right(Face::Regular, 10.0, value_right, y, INK, &money(&inv.currency, inv.received()));
        y += 11.0;
        page.rule(label_x, right, y, RULE, 0.6);
        y += 20.0;
        page.text(Face::Bold, 12.5, label_x, y, INK, "Balance due");
        page.text_right(Face::Bold, 12.5, value_right, y, INK, &money(&inv.currency, inv.balance()));
    } else {
        page.text(Face::Bold, 12.5, label_x, y, INK, "Amount due");
        page.text_right(Face::Bold, 12.5, value_right, y, INK, &money(&inv.currency, inv.total_amount()));
    }
    y += 30.0;

    // ---- Notes ----
    if !notes.is_empty() {
        if y + 30.0 > BOTTOM {
            pages.push(Page::default());
            y = MARGIN + 10.0;
        }
        pages
            .last_mut()
            .expect("a page")
            .text(Face::Bold, 8.0, MARGIN, y, FAINT, "NOTES");
        y += 15.0;
        for line in notes {
            if y > BOTTOM {
                pages.push(Page::default());
                y = MARGIN + 10.0;
            }
            pages
                .last_mut()
                .expect("a page")
                .bytes(Face::Regular, 9.5, MARGIN, y, SOFT, &line);
            y += 13.0;
        }
    }

    // ---- Footer ----
    let count = pages.len();
    for (i, page) in pages.iter_mut().enumerate() {
        let mut parts: Vec<String> = Vec::new();
        if !inv.number.trim().is_empty() {
            parts.push(inv.number.trim().to_string());
        }
        parts.push(period_label(inv.period_start, inv.period_end));
        let left = parts.join("  ·  ");
        let y = PAGE_H - MARGIN + 6.0;
        page.text(Face::Regular, 8.0, MARGIN, y, FAINT, &left);
        page.text_right(Face::Regular, 8.0, right, y, FAINT, &format!("Page {} of {count}", i + 1));
    }

    let title = if inv.number.trim().is_empty() {
        "Invoice".to_string()
    } else {
        format!("Invoice {}", inv.number.trim())
    };
    assemble(&pages, &title)
}

fn pdf_string(text: &str) -> String {
    let mut out = String::new();
    for b in encode(text) {
        match b {
            b'(' | b')' | b'\\' => {
                out.push('\\');
                out.push(b as char);
            }
            32..=126 => out.push(b as char),
            _ => out.push_str(&format!("\\{b:03o}")),
        }
    }
    out
}

/// Puts the pages into a PDF file: catalog, page tree, fonts, one page object
/// and one content stream per page, and the cross-reference table.
fn assemble(pages: &[Page], title: &str) -> Vec<u8> {
    let mut out: Vec<u8> = Vec::new();
    let mut offsets: Vec<usize> = Vec::new();
    out.extend_from_slice(b"%PDF-1.4\n%\xE2\xE3\xCF\xD3\n");

    let page_obj = |i: usize| 6 + i * 2;
    let mut add = |out: &mut Vec<u8>, body: &[u8]| {
        offsets.push(out.len());
        let n = offsets.len();
        out.extend_from_slice(format!("{n} 0 obj\n").as_bytes());
        out.extend_from_slice(body);
        out.extend_from_slice(b"\nendobj\n");
    };

    add(&mut out, b"<< /Type /Catalog /Pages 2 0 R >>");
    let kids: Vec<String> = (0..pages.len()).map(|i| format!("{} 0 R", page_obj(i))).collect();
    add(
        &mut out,
        format!("<< /Type /Pages /Kids [{}] /Count {} >>", kids.join(" "), pages.len()).as_bytes(),
    );
    for name in ["Helvetica", "Helvetica-Bold"] {
        add(
            &mut out,
            format!("<< /Type /Font /Subtype /Type1 /BaseFont /{name} /Encoding /WinAnsiEncoding >>")
                .as_bytes(),
        );
    }
    add(
        &mut out,
        format!("<< /Title ({}) /Producer (My Work Logger) >>", pdf_string(title)).as_bytes(),
    );
    for (i, page) in pages.iter().enumerate() {
        add(
            &mut out,
            format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {PAGE_W} {PAGE_H}] \
                 /Resources << /Font << /F1 3 0 R /F2 4 0 R >> >> /Contents {} 0 R >>",
                page_obj(i) + 1
            )
            .as_bytes(),
        );
        let mut body = format!("<< /Length {} >>\nstream\n", page.ops.len()).into_bytes();
        body.extend_from_slice(page.ops.as_bytes());
        body.extend_from_slice(b"endstream");
        add(&mut out, &body);
    }

    let xref_at = out.len();
    out.extend_from_slice(format!("xref\n0 {}\n", offsets.len() + 1).as_bytes());
    out.extend_from_slice(b"0000000000 65535 f \n");
    for off in &offsets {
        out.extend_from_slice(format!("{off:010} 00000 n \n").as_bytes());
    }
    out.extend_from_slice(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R /Info 5 0 R >>\nstartxref\n{xref_at}\n%%EOF\n",
            offsets.len() + 1
        )
        .as_bytes(),
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::invoice::blank_line;
    use crate::model::{HoursRounding, InvoiceLine, Payment};
    use chrono::Utc;

    fn line(day: u32, ticket: &str, text: &str, hours: f64) -> InvoiceLine {
        InvoiceLine {
            date: NaiveDate::from_ymd_opt(2026, 12, day),
            ticket: ticket.into(),
            description: text.into(),
            hours,
            ..blank_line(None)
        }
    }

    fn sample(lines: Vec<InvoiceLine>) -> Invoice {
        Invoice {
            id: "i1".into(),
            number: "INV-004".into(),
            from: "Jobaer Shuman\nSoftware engineer\nDhaka, Bangladesh".into(),
            bill_to: "YPIDev\nAccounts payable".into(),
            client: "YPIDev".into(),
            period_start: NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
            period_end: NaiveDate::from_ymd_opt(2026, 12, 15).unwrap(),
            issued_on: NaiveDate::from_ymd_opt(2026, 12, 16).unwrap(),
            hourly_rate: 25.0,
            currency: "$".into(),
            status: InvoiceStatus::Draft,
            rounding: HoursRounding::Quarter,
            notes: "Payment by bank transfer within 14 days. Thank you!".into(),
            lines,
            sent_on: None,
            paid_on: None,
            payments: Vec::new(),
            created_at: Utc::now(),
            updated_at: Utc::now(),
        }
    }

    fn text(pdf: &[u8]) -> String {
        String::from_utf8_lossy(pdf).into_owned()
    }

    /// Every object the cross-reference table points at is where it says.
    fn assert_well_formed(pdf: &[u8]) -> usize {
        let s = text(pdf);
        assert!(s.starts_with("%PDF-1.4"));
        assert!(s.ends_with("%%EOF\n"));
        let xref_at: usize = s
            .rsplit("startxref\n")
            .next()
            .and_then(|t| t.lines().next())
            .and_then(|n| n.parse().ok())
            .expect("startxref");
        assert!(pdf[xref_at..].starts_with(b"xref\n"));
        let table = String::from_utf8_lossy(&pdf[xref_at..]).into_owned();
        let mut objects = 0;
        for (i, row) in table.lines().skip(3).take_while(|l| l.ends_with(" n ")).enumerate() {
            let off: usize = row[..10].parse().unwrap();
            assert!(pdf[off..].starts_with(format!("{} 0 obj\n", i + 1).as_bytes()), "object {}", i + 1);
            objects += 1;
        }
        assert!(objects >= 7);
        s.matches("/Type /Page ").count()
    }

    #[test]
    fn invoice_becomes_a_well_formed_one_page_pdf() {
        let pdf = invoice_pdf(&sample(vec![
            line(3, "OIP-16", "Security incident: PR review (round 2)", 5.25),
            line(3, "", "Standup", 0.5),
            line(4, "", "Pentest", 8.0),
        ]));
        assert_eq!(assert_well_formed(&pdf), 1);
        let s = text(&pdf);
        for expected in ["(INVOICE)", "(INV-004)", "(03 Dec 2026)", "(OIP-16)", "(13.75)", "($343.75)", "(Page 1 of 1)"] {
            assert!(s.contains(expected), "{expected}");
        }
        // Brackets in text can't end the string early; the date shows once per day
        assert!(s.contains("PR review \\(round 2\\)"));
        assert_eq!(s.matches("(03 Dec 2026)").count(), 1);
        // The en dash of the period is written as its Windows-1252 code
        assert!(s.contains("01 Dec 2026 \\226 15 Dec 2026"));
    }

    #[test]
    fn a_partly_paid_invoice_shows_what_was_received_and_what_is_left() {
        let mut inv = sample(vec![line(3, "", "Pentest", 8.0), line(4, "", "Review", 5.75)]);
        // A draft never shows payments
        let s = text(&invoice_pdf(&inv));
        assert!(s.contains("(Amount due)") && s.contains("(AMOUNT DUE)") && !s.contains("(Received)"));
        inv.status = InvoiceStatus::Sent;
        inv.payments.push(Payment {
            id: "p1".into(),
            date: NaiveDate::from_ymd_opt(2026, 12, 20).unwrap(),
            amount: 143.75,
            note: String::new(),
        });
        let pdf = invoice_pdf(&inv);
        assert_eq!(assert_well_formed(&pdf), 1);
        let s = text(&pdf);
        for expected in ["(Invoice total)", "($343.75)", "(Received)", "($143.75)", "(Balance due)", "(BALANCE DUE)", "($200.00)"] {
            assert!(s.contains(expected), "{expected}");
        }
        assert!(!s.contains("(Amount due)"));
    }

    #[test]
    fn long_invoices_continue_on_more_pages_with_the_header_repeated() {
        let lines = (0..90)
            .map(|i| line(1 + i / 6, "YPI-14184", "Reviewing vulnerabilities found during the audit and fixing them one by one across services", 1.5))
            .collect();
        let pdf = invoice_pdf(&sample(lines));
        let pages = assert_well_formed(&pdf);
        assert!(pages >= 3, "{pages}");
        let s = text(&pdf);
        assert_eq!(s.matches("(DESCRIPTION)").count(), pages);
        assert!(s.contains(&format!("(Page {pages} of {pages})")));
    }

    #[test]
    fn text_is_wrapped_and_unsupported_signs_are_spelled_out() {
        let lines = wrap(Face::Regular, 10.0, "one two three four five six seven", 60.0);
        assert!(lines.len() >= 3);
        assert!(lines.iter().all(|l| width_of(Face::Regular, 10.0, l) <= 60.0));
        // A word longer than the column is cut instead of running over
        let cut = wrap(Face::Regular, 10.0, "Supercalifragilisticexpialidocious", 50.0);
        assert!(cut.len() > 1 && cut.iter().all(|l| width_of(Face::Regular, 10.0, l) <= 50.0));
        assert_eq!(wrap(Face::Regular, 10.0, "a\nb", 100.0), vec![b"a".to_vec(), b"b".to_vec()]);

        assert_eq!(encode("৳ café – “ok” 日本"), b"Tk caf\xe9 \x96 \x93ok\x94 ??".to_vec());
        assert_eq!(money("৳", 1500.0), "Tk 1,500.00");
        assert_eq!(money("USD", 1500.0), "USD 1,500.00");
        assert_eq!(money("$", 1500.0), "$1,500.00");
        // H 722 + o 556 + u 556 + r 333 + s 500, at 10 pt
        assert!((text_width(Face::Regular, 10.0, "Hours") - 26.67).abs() < 0.01);
    }

    #[test]
    fn an_invoice_without_tickets_or_rows_still_renders() {
        let mut inv = sample(vec![line(3, "", "Standup", 0.5)]);
        let s = text(&invoice_pdf(&inv));
        assert!(!s.contains("(TICKET)"));
        inv.lines.clear();
        inv.notes.clear();
        inv.number.clear();
        assert_eq!(assert_well_formed(&invoice_pdf(&inv)), 1);
    }

    /// `MWL_SAMPLE_PDF=/tmp/sample.pdf cargo test sample_pdf -- --ignored` writes
    /// an invoice to look at.
    #[test]
    #[ignore]
    fn sample_pdf() {
        let Ok(path) = std::env::var("MWL_SAMPLE_PDF") else {
            return;
        };
        let mut lines = vec![
            line(1, "", "Local simulator, testing, auditing and fixing", 6.25),
            line(2, "", "Pentest", 7.5),
            line(3, "OIP-16", "Security Incident: OIP-16/jobaers-log", 5.25),
            line(3, "", "Standup", 0.5),
            line(4, "", "Security incident: reviewing vulnerabilities found by Luna, with notes for each finding and a follow-up list for the team", 8.0),
            line(5, "YPI-14184, YPI-14185", "Security incident PRs review", 4.75),
            line(5, "", "Unusual alerts", 1.0),
        ];
        if std::env::var("MWL_SAMPLE_LONG").is_ok() {
            for i in 0..70 {
                lines.push(line(6 + i / 8, "", "Routine work", 1.0));
            }
        }
        std::fs::write(path, invoice_pdf(&sample(lines))).unwrap();
    }
}
