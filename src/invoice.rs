//! Invoices: turning tracked time into rows a client can read (which day, which
//! task, how long), plus the small text helpers the invoice editor needs.

use crate::engine::{normalize_memo, WorkEngine};
use crate::model::{HoursRounding, Invoice, InvoiceLine, InvoiceStatus, Payment};
use chrono::{DateTime, Datelike, NaiveDate, Utc};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

/// What an invoice's rows are built from.
pub struct LineSource<'a> {
    /// Client group whose boxes are billed
    pub client: &'a str,
    pub start: NaiveDate,
    pub end: NaiveDate,
    pub rounding: HoursRounding,
    /// Also bill boxes marked non-billable
    pub include_non_billable: bool,
    /// Sessions already on another invoice: left out, so no time is billed twice
    pub skip: &'a HashSet<String>,
}

#[derive(Debug, Default)]
pub struct BuiltLines {
    pub lines: Vec<InvoiceLine>,
    /// Time left out because another invoice already has it
    pub already_invoiced_secs: u64,
    /// The rate most of this time was tracked at
    pub hourly_rate: f64,
    /// Time on timers that haven't been finished yet. It is left out: such a
    /// session can still grow, and billing part of it would lose the rest.
    pub open_secs: u64,
    /// Every rate this time was tracked at, lowest first. More than one means
    /// the boxes differ and the invoice's single rate needs a look.
    pub rates: Vec<f64>,
}

impl BuiltLines {
    pub fn total_hours(&self) -> f64 {
        round2(self.lines.iter().map(|l| l.hours).sum())
    }
}

fn round2(v: f64) -> f64 {
    // Adding zero turns the -0.0 an empty sum gives into a plain 0
    (v * 100.0).round() / 100.0 + 0.0
}

/// One row per day and task: sessions with the same memo on the same day are
/// added up, days in order, tasks in the order they were started.
pub fn build_lines(engine: &WorkEngine, src: &LineSource) -> BuiltLines {
    struct Group {
        day: NaiveDate,
        first: DateTime<Utc>,
        memo: String,
        secs: u64,
        ids: Vec<String>,
    }
    let cards: HashMap<&str, (bool, f64)> = engine
        .cards
        .iter()
        .filter(|c| c.client == src.client)
        .map(|c| (c.id.as_str(), (c.billable, c.hourly_rate)))
        .collect();

    // Sessions still on a timer, here or on another Mac
    let open: HashSet<&str> = engine
        .active_timers
        .values()
        .map(|t| t.session_id.as_str())
        .chain(engine.remote_sessions.keys().map(|id| id.as_str()))
        .collect();

    let mut groups: Vec<Group> = Vec::new();
    let mut index: HashMap<(NaiveDate, String), usize> = HashMap::new();
    let mut rate_secs: Vec<(f64, u64)> = Vec::new();
    let mut out = BuiltLines::default();

    let mut sessions: Vec<_> = engine.sessions.values().filter(|s| !s.deleted).collect();
    sessions.sort_by(|a, b| (a.started_at, &a.id).cmp(&(b.started_at, &b.id)));

    for s in sessions {
        let Some(&(billable, rate)) = cards.get(s.card_id.as_str()) else {
            continue;
        };
        if !billable && !src.include_non_billable {
            continue;
        }
        let day = engine.session_day(s);
        if day < src.start || day > src.end {
            continue;
        }
        if open.contains(s.id.as_str()) {
            out.open_secs += s.duration_secs;
            continue;
        }
        if !engine.is_logged(s) {
            continue;
        }
        if src.skip.contains(&s.id) {
            out.already_invoiced_secs += s.duration_secs;
            continue;
        }
        match rate_secs.iter_mut().find(|(r, _)| (*r - rate).abs() < 0.005) {
            Some(entry) => entry.1 += s.duration_secs,
            None => rate_secs.push((rate, s.duration_secs)),
        }
        let key = (day, normalize_memo(&s.description));
        let at = *index.entry(key).or_insert_with(|| {
            groups.push(Group {
                day,
                first: s.started_at,
                memo: s.description.trim().to_string(),
                secs: 0,
                ids: Vec::new(),
            });
            groups.len() - 1
        });
        groups[at].secs += s.duration_secs;
        groups[at].ids.push(s.id.clone());
    }

    groups.sort_by_key(|g| (g.day, g.first));
    out.lines = groups
        .into_iter()
        .map(|g| {
            let (ticket, description) = split_ticket(&g.memo);
            InvoiceLine {
                id: Uuid::new_v4().to_string(),
                date: Some(g.day),
                ticket,
                description,
                hours: src.rounding.hours(g.secs),
                tracked_secs: g.secs,
                session_ids: g.ids,
            }
        })
        .collect();
    out.rates = rate_secs.iter().map(|(rate, _)| *rate).collect();
    out.rates.sort_by(|a, b| a.total_cmp(b));
    out.hourly_rate = rate_secs
        .iter()
        .max_by_key(|(_, secs)| *secs)
        .map(|(rate, _)| *rate)
        .or_else(|| {
            // Nothing tracked in the period: the client's usual rate
            engine
                .cards
                .iter()
                .find(|c| c.client == src.client && c.billable)
                .map(|c| c.hourly_rate)
        })
        .unwrap_or(0.0);
    out
}

/// Sessions that are on an invoice already (other than `except`), with that
/// invoice's number.
pub fn invoiced_sessions(invoices: &[Invoice], except: Option<&str>) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for inv in invoices.iter().filter(|i| Some(i.id.as_str()) != except) {
        for line in &inv.lines {
            for id in &line.session_ids {
                map.insert(id.clone(), inv.number.clone());
            }
        }
    }
    map
}

/// Applies another rounding to the rows built from tracked time. Hours typed by
/// hand are left as they are.
pub fn reround(inv: &mut Invoice, rounding: HoursRounding) {
    for line in inv.lines.iter_mut().filter(|l| l.tracked_secs > 0) {
        let untouched = (line.hours - inv.rounding.hours(line.tracked_secs)).abs() < 0.005;
        if untouched {
            line.hours = rounding.hours(line.tracked_secs);
        }
    }
    inv.rounding = rounding;
}

/// A new draft invoice with these rows.
#[allow(clippy::too_many_arguments)]
pub fn new_invoice(
    existing: &[Invoice],
    client: &str,
    from: &str,
    notes: &str,
    currency: &str,
    start: NaiveDate,
    end: NaiveDate,
    rounding: HoursRounding,
    built: BuiltLines,
    today: NaiveDate,
    now: DateTime<Utc>,
) -> Invoice {
    // Bill the same party as last time for this client
    let bill_to = existing
        .iter()
        .filter(|i| i.client == client && !i.bill_to.trim().is_empty())
        .max_by_key(|i| i.created_at)
        .map(|i| i.bill_to.clone())
        .unwrap_or_else(|| client.to_string());
    Invoice {
        id: Uuid::new_v4().to_string(),
        number: next_number(existing, today),
        from: from.to_string(),
        bill_to,
        client: client.to_string(),
        period_start: start,
        period_end: end,
        issued_on: today,
        hourly_rate: built.hourly_rate,
        currency: currency.to_string(),
        status: InvoiceStatus::Draft,
        rounding,
        notes: notes.to_string(),
        lines: built.lines,
        sent_on: None,
        paid_on: None,
        payments: Vec::new(),
        created_at: now,
        updated_at: now,
    }
}

/// An empty row for typing in by hand.
pub fn blank_line(date: Option<NaiveDate>) -> InvoiceLine {
    InvoiceLine {
        id: Uuid::new_v4().to_string(),
        date,
        ticket: String::new(),
        description: String::new(),
        hours: 0.0,
        tracked_secs: 0,
        session_ids: Vec::new(),
    }
}

/// The number for a new invoice. The first one is "INV-2026-001": a prefix, the
/// year it is issued in, and a count that starts again each year. After that the
/// newest invoice decides the style, so a number typed by hand is continued
/// ("YPI-0041" → "YPI-0042", "2026/12" → "2026/13"). A year inside the number
/// moves on with the calendar ("INV-2026-031" → "INV-2027-001").
///
/// The plain "INV-007" this app numbered with at first is not continued: it
/// moves to the format above and keeps its count ("INV-2026-008").
pub fn next_number(existing: &[Invoice], today: NaiveDate) -> String {
    const OLD_PREFIX: &str = "INV-";
    const OLD_WIDTH: usize = 3;
    fn split(number: &str) -> Option<(&str, u64, usize)> {
        let digits = number.chars().rev().take_while(char::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        let (prefix, tail) = number.split_at(number.len() - digits);
        Some((prefix, tail.parse().ok()?, digits))
    }
    let newest = existing
        .iter()
        .filter_map(|i| split(i.number.trim()).map(|parts| (i, parts)))
        // The newest invoice decides the style; among equals the highest number
        .max_by_key(|(i, (_, n, _))| (i.created_at, *n));
    let Some((newest, (prefix, _, width))) = newest else {
        return format!("INV-{}-001", today.year());
    };
    let (was, now) = (newest.issued_on.year().to_string(), today.year().to_string());
    let old_style = prefix == OLD_PREFIX && width == OLD_WIDTH;
    let prefix = if old_style {
        format!("{OLD_PREFIX}{now}-")
    } else if was != now && prefix.contains(&was) {
        prefix.replace(&was, &now)
    } else {
        prefix.to_string()
    };
    let highest = existing
        .iter()
        .filter_map(|i| split(i.number.trim()))
        // Old-style numbers count too when the count is carried over from them
        .filter(|(p, _, w)| *p == prefix || (old_style && *p == OLD_PREFIX && *w == OLD_WIDTH))
        .map(|(_, n, _)| n)
        .max()
        .unwrap_or(0);
    format!("{prefix}{:0width$}", highest + 1)
}

/// Rows in date order, rows without a date last. Rows of the same day keep the
/// order they were in.
pub fn sort_lines(inv: &mut Invoice) {
    inv.lines.sort_by_key(line_order);
}

/// True when the rows are in the order [`sort_lines`] gives.
pub fn lines_sorted(inv: &Invoice) -> bool {
    inv.lines
        .windows(2)
        .all(|pair| line_order(&pair[0]) <= line_order(&pair[1]))
}

fn line_order(line: &InvoiceLine) -> (bool, Option<NaiveDate>) {
    (line.date.is_none(), line.date)
}

/// "01 Dec 2026 – 15 Dec 2026"
pub fn period_label(start: NaiveDate, end: NaiveDate) -> String {
    format!("{} – {}", start.format("%d %b %Y"), end.format("%d %b %Y"))
}

/// "YPIDev-Invoice-01-15-Dec-2026": a file name for the invoice, without extension.
pub fn file_stem(inv: &Invoice) -> String {
    let who: String = inv
        .client
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { '-' })
        .collect();
    let who = who.trim_matches('-');
    let who = if who.is_empty() { "Client" } else { who };
    let (s, e) = (inv.period_start, inv.period_end);
    let period = if (s.year(), s.month()) == (e.year(), e.month()) {
        format!("{}-{}", s.format("%d"), e.format("%d-%b-%Y"))
    } else if s.year() == e.year() {
        format!("{}-to-{}", s.format("%d-%b"), e.format("%d-%b-%Y"))
    } else {
        format!("{}-to-{}", s.format("%d-%b-%Y"), e.format("%d-%b-%Y"))
    };
    format!("{who}-Invoice-{period}")
}

/// Hours as typed in an invoice cell: "5", "5.5", "5h", "5h 30m", "5:30", "90m".
/// A bare number means hours.
pub fn parse_hours(text: &str) -> Option<f64> {
    let t = text.trim().to_lowercase().replace(',', ".");
    if t.is_empty() {
        return None;
    }
    let hours = match t.parse::<f64>() {
        Ok(h) => h,
        Err(_) => crate::model::parse_duration_mins(&t)? as f64 / 60.0,
    };
    (hours.is_finite() && (0.0..=999.0).contains(&hours)).then(|| round2(hours))
}

/// "5", "5.5", "5.25": hours without needless zeros.
pub fn format_hours(hours: f64) -> String {
    let text = format!("{:.2}", round2(hours));
    let text = text.trim_end_matches('0').trim_end_matches('.');
    if text.is_empty() || text == "-" {
        "0".to_string()
    } else {
        text.to_string()
    }
}

/// "1,025.00": an amount with thousands separators.
pub fn format_money(amount: f64) -> String {
    let cents = (amount.abs() * 100.0).round() as u64;
    let whole = (cents / 100).to_string();
    let mut grouped = String::new();
    for (i, ch) in whole.chars().enumerate() {
        if i > 0 && (whole.len() - i) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(ch);
    }
    format!(
        "{}{grouped}.{:02}",
        if amount < 0.0 && cents > 0 { "-" } else { "" },
        cents % 100
    )
}

/// Ticket keys in a memo, like "OIP-16" or "YPI-14184": capital letters (and
/// digits), a dash, a number.
pub fn ticket_keys(memo: &str) -> Vec<String> {
    let chars: Vec<char> = memo.chars().collect();
    let mut keys: Vec<String> = Vec::new();
    let mut i = 0;
    while i < chars.len() {
        let at_word_start = i == 0 || !chars[i - 1].is_alphanumeric();
        if !(at_word_start && chars[i].is_ascii_uppercase()) {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < chars.len() && (chars[j].is_ascii_uppercase() || chars[j].is_ascii_digit()) {
            j += 1;
        }
        let prefix_len = j - i;
        let mut k = j;
        if k < chars.len() && chars[k] == '-' {
            k += 1;
            let digits_from = k;
            while k < chars.len() && chars[k].is_ascii_digit() {
                k += 1;
            }
            let digits = k - digits_from;
            let ends_word = k == chars.len() || !chars[k].is_alphanumeric();
            if (2..=10).contains(&prefix_len) && (1..=7).contains(&digits) && ends_word {
                let key: String = chars[i..k].iter().collect();
                if !keys.contains(&key) {
                    keys.push(key);
                }
                i = k;
                continue;
            }
        }
        i = j.max(i + 1);
    }
    keys
}

/// A memo as an invoice row: its ticket keys, and the text to show beside them.
/// Keys that lead or trail the memo ("OIP-16: Fix login", "Fix login (OIP-16)")
/// are taken out of the text; one in the middle of a sentence stays where it is.
pub fn split_ticket(memo: &str) -> (String, String) {
    let keys = ticket_keys(memo);
    let mut text = memo.trim();
    if keys.is_empty() {
        return (String::new(), text.to_string());
    }
    const OPEN: &[char] = &['[', '(', '#', ' '];
    const CLOSE: &[char] = &[']', ')', ' '];
    const SEP: &[char] = &[':', '-', '–', '—', '|', ',', '/', ' '];
    loop {
        let lead = text.trim_start_matches(OPEN);
        let hit = keys.iter().find(|k| {
            lead.strip_prefix(k.as_str())
                .is_some_and(|rest| !rest.starts_with(|c: char| c.is_alphanumeric()))
        });
        let Some(key) = hit else { break };
        text = lead[key.len()..].trim_start_matches(CLOSE).trim_start_matches(SEP);
    }
    loop {
        let tail = text.trim_end_matches(CLOSE);
        let hit = keys.iter().find(|k| {
            tail.strip_suffix(k.as_str())
                .is_some_and(|rest| !rest.ends_with(|c: char| c.is_alphanumeric()))
        });
        let Some(key) = hit else { break };
        text = tail[..tail.len() - key.len()]
            .trim_end_matches(OPEN)
            .trim_end_matches(SEP);
    }
    (keys.join(", "), text.trim().to_string())
}

// ---------------------------------------------------------------- payments

/// Part of a payment going to one invoice.
#[derive(Debug, Clone, PartialEq)]
pub struct Applied {
    pub invoice_id: String,
    pub amount: f64,
}

fn cents(amount: f64) -> i64 {
    (amount * 100.0).round() as i64
}

/// A typed amount: "1500", "1,500.50", "$1 500". More than zero.
pub fn parse_money(text: &str) -> Option<f64> {
    let cleaned: String = text
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    if text.contains('-') || cleaned.is_empty() {
        return None;
    }
    let amount: f64 = cleaned.parse().ok()?;
    (amount.is_finite() && amount > 0.0 && amount < 1e12).then(|| round2(amount))
}

/// The client's sent invoices that are still owed money, in the order a payment
/// is used on them: `first` if it is one of them, then the oldest.
pub fn owed<'a>(invoices: &'a [Invoice], client: &str, first: Option<&str>) -> Vec<&'a Invoice> {
    let mut of: Vec<&Invoice> = invoices
        .iter()
        .filter(|i| i.client == client && i.awaiting_payment())
        .collect();
    of.sort_by(|a, b| {
        // Issued on the same day: the one for the earlier period is the older
        (Some(a.id.as_str()) != first, a.issued_on, a.period_start, a.created_at, &a.number)
            .cmp(&(Some(b.id.as_str()) != first, b.issued_on, b.period_start, b.created_at, &b.number))
    });
    of
}

/// How a payment from a client is split over what they owe: each invoice in
/// turn is paid off before the next gets anything. Also gives what is left of
/// the amount once nothing more is owed.
pub fn allocate(invoices: &[Invoice], client: &str, first: Option<&str>, amount: f64) -> (Vec<Applied>, f64) {
    let mut left = cents(amount).max(0);
    let mut out = Vec::new();
    for inv in owed(invoices, client, first) {
        if left == 0 {
            break;
        }
        let part = left.min(cents(inv.balance()));
        if part > 0 {
            out.push(Applied {
                invoice_id: inv.id.clone(),
                amount: part as f64 / 100.0,
            });
            left -= part;
        }
    }
    (out, left as f64 / 100.0)
}

/// Brings the status in line with the money received: paid once nothing is
/// owed, sent again when a payment is taken back.
pub fn settle(inv: &mut Invoice) {
    if inv.payments.is_empty() {
        return;
    }
    inv.payments.sort_by_key(|p| p.date);
    match inv.status {
        InvoiceStatus::Sent if inv.balance() <= 0.0 => {
            inv.status = InvoiceStatus::Paid;
            inv.paid_on = inv.payments.iter().map(|p| p.date).max();
        }
        InvoiceStatus::Paid if inv.balance() > 0.0 => {
            inv.status = InvoiceStatus::Sent;
            inv.paid_on = None;
        }
        _ => {}
    }
}

/// Records a payment from a client, split as [`allocate`] says. Returns where
/// it went and what was left over (and so not recorded).
pub fn record_payment(
    invoices: &mut [Invoice],
    client: &str,
    first: Option<&str>,
    date: NaiveDate,
    amount: f64,
    note: &str,
    now: DateTime<Utc>,
) -> (Vec<Applied>, f64) {
    let (applied, left) = allocate(invoices, client, first, amount);
    for part in &applied {
        if let Some(inv) = invoices.iter_mut().find(|i| i.id == part.invoice_id) {
            inv.payments.push(Payment {
                id: Uuid::new_v4().to_string(),
                date,
                amount: part.amount,
                note: note.trim().to_string(),
            });
            inv.updated_at = now;
            settle(inv);
        }
    }
    (applied, left)
}

/// Takes a payment back. A paid invoice goes back to sent.
pub fn remove_payment(inv: &mut Invoice, payment_id: &str) {
    let before = inv.payments.len();
    inv.payments.retain(|p| p.id != payment_id);
    if inv.payments.len() == before {
        return;
    }
    if inv.payments.is_empty() && inv.status == InvoiceStatus::Paid {
        inv.status = InvoiceStatus::Sent;
        inv.paid_on = None;
    }
    settle(inv);
}

/// Marks an invoice as paid in full: whatever is still owed is recorded as
/// received on `date`.
pub fn pay_in_full(inv: &mut Invoice, date: NaiveDate) {
    inv.status = InvoiceStatus::Sent;
    let owed = inv.balance();
    if owed > 0.0 || inv.payments.is_empty() {
        inv.payments.push(Payment {
            id: Uuid::new_v4().to_string(),
            date,
            amount: owed,
            note: String::new(),
        });
    }
    inv.status = InvoiceStatus::Paid;
    inv.paid_on = inv.payments.iter().map(|p| p.date).max();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DayRule, DayZone, SessionEvent, SessionRecord};
    use chrono::{Duration, TimeZone};

    fn at(day: u32, hour: u32, min: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, day, hour, min, 0).unwrap()
    }

    fn dec(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, day).unwrap()
    }

    fn engine_with(sessions: &[(&str, &str, DateTime<Utc>, u64)]) -> WorkEngine {
        let mut engine = WorkEngine::new();
        engine.day = DayRule { zone: DayZone::Utc, start_hour: 0 };
        engine.min_session_secs = 600;
        for (title, client, billable) in [("API", "YPIDev", true), ("Admin", "YPIDev", true), ("Notes", "YPIDev", false), ("Shop", "Other", true)] {
            let card = engine.add_card(title.into(), client.into(), billable, 25.0, "#3b82f6".into(), String::new(), 0.0, 0.0);
            let id = card.id.clone();
            engine.cards.iter_mut().find(|c| c.id == id).unwrap().id = title.to_string();
        }
        let events = sessions
            .iter()
            .enumerate()
            .map(|(i, (card, memo, start, secs))| {
                SessionEvent::Logged(SessionRecord {
                    id: format!("s{i}"),
                    card_id: card.to_string(),
                    description: memo.to_string(),
                    started_at: *start,
                    ended_at: *start + Duration::seconds(*secs as i64),
                    duration_secs: *secs,
                    manual: false,
                    device_id: "mac".into(),
                    updated_at: *start,
                    deleted: false,
                    continued: false,
                })
            })
            .collect();
        engine.apply_events(events);
        engine
    }

    fn source<'a>(skip: &'a HashSet<String>, rounding: HoursRounding) -> LineSource<'a> {
        LineSource {
            client: "YPIDev",
            start: dec(1),
            end: dec(15),
            rounding,
            include_non_billable: false,
            skip,
        }
    }

    #[test]
    fn rows_are_one_per_day_and_task() {
        let engine = engine_with(&[
            ("API", "Standup", at(3, 9, 0), 1800),
            ("Admin", "standup.", at(3, 15, 0), 1800),
            ("API", "Security Incident: OIP-16/jobaers-log", at(3, 10, 0), 2 * 3600),
            ("API", "Standup", at(4, 9, 0), 900),
            // Not billed: non-billable box, another client, too short, outside the period
            ("Notes", "Reading", at(4, 10, 0), 3600),
            ("Shop", "Standup", at(4, 11, 0), 3600),
            ("API", "Oops", at(5, 9, 0), 61),
            ("API", "Later", at(16, 9, 0), 3600),
        ]);
        let skip = HashSet::new();
        let built = build_lines(&engine, &source(&skip, HoursRounding::Exact));
        let rows: Vec<_> = built
            .lines
            .iter()
            .map(|l| (l.date.unwrap(), l.ticket.as_str(), l.description.as_str(), l.hours))
            .collect();
        assert_eq!(
            rows,
            vec![
                (dec(3), "", "Standup", 1.0),
                (dec(3), "OIP-16", "Security Incident: OIP-16/jobaers-log", 2.0),
                (dec(4), "", "Standup", 0.25),
            ]
        );
        assert_eq!(built.lines[0].session_ids.len(), 2);
        assert_eq!(built.total_hours(), 3.25);
        assert_eq!(built.hourly_rate, 25.0);
    }

    #[test]
    fn boxes_with_different_rates_are_reported() {
        let mut engine = engine_with(&[
            ("API", "Build", at(3, 9, 0), 3 * 3600),
            ("Admin", "Paperwork", at(3, 14, 0), 3600),
        ]);
        engine.cards.iter_mut().find(|c| c.id == "Admin").unwrap().hourly_rate = 40.0;
        let skip = HashSet::new();
        let built = build_lines(&engine, &source(&skip, HoursRounding::Exact));
        // One rate per invoice: the one most of the time was tracked at
        assert_eq!(built.hourly_rate, 25.0);
        assert_eq!(built.rates, vec![25.0, 40.0]);

        engine.cards.iter_mut().find(|c| c.id == "Admin").unwrap().hourly_rate = 25.0;
        let built = build_lines(&engine, &source(&skip, HoursRounding::Exact));
        assert_eq!(built.rates, vec![25.0]);
    }

    #[test]
    fn unfinished_timers_wait_for_a_later_invoice() {
        let mut engine = engine_with(&[
            ("API", "Done", at(3, 9, 0), 3600),
            ("API", "Still going", at(15, 20, 0), 1800),
        ]);
        engine.active_timers.insert(
            "API".into(),
            crate::model::ActiveTimerState {
                card_id: "API".into(),
                session_id: "s1".into(),
                description: "Still going".into(),
                accumulated_secs: 1800,
                running: false,
                started_at: at(15, 20, 0),
                resumed_at: None,
                last_heartbeat: at(15, 20, 30),
                logged_secs: 1800,
                logged_desc: "Still going".into(),
                continued: false,
            },
        );
        let skip = HashSet::new();
        let built = build_lines(&engine, &source(&skip, HoursRounding::Exact));
        assert_eq!(built.lines.len(), 1);
        assert_eq!(built.lines[0].description, "Done");
        assert_eq!(built.open_secs, 1800);

        // Once the timer is finished the whole session can be billed
        engine.active_timers.clear();
        let built = build_lines(&engine, &source(&skip, HoursRounding::Exact));
        assert_eq!(built.lines.len(), 2);
        assert_eq!(built.open_secs, 0);
    }

    #[test]
    fn time_on_another_invoice_is_not_billed_twice() {
        let engine = engine_with(&[
            ("API", "Standup", at(3, 9, 0), 3600),
            ("API", "Review", at(4, 9, 0), 7200),
        ]);
        let none = HashSet::new();
        let first = build_lines(&engine, &source(&none, HoursRounding::Exact));
        let inv = new_invoice(&[], "YPIDev", "Me", "", "$", dec(1), dec(3), HoursRounding::Exact, BuiltLines {
            lines: first.lines[..1].to_vec(),
            ..Default::default()
        }, dec(16), at(16, 0, 0));
        assert_eq!(inv.number, "INV-2026-001");

        let taken: HashSet<String> = invoiced_sessions(std::slice::from_ref(&inv), None).into_keys().collect();
        let second = build_lines(&engine, &source(&taken, HoursRounding::Exact));
        assert_eq!(second.lines.len(), 1);
        assert_eq!(second.lines[0].description, "Review");
        assert_eq!(second.already_invoiced_secs, 3600);
        // Rebuilding the first invoice itself still sees its own time
        assert!(invoiced_sessions(std::slice::from_ref(&inv), Some(&inv.id)).is_empty());
    }

    #[test]
    fn rounding_changes_tracked_rows_but_keeps_typed_hours() {
        let engine = engine_with(&[
            ("API", "A", at(3, 9, 0), 4 * 3600 + 20 * 60),
            ("API", "B", at(4, 9, 0), 50 * 60),
        ]);
        let skip = HashSet::new();
        let built = build_lines(&engine, &source(&skip, HoursRounding::Exact));
        let mut inv = new_invoice(&[], "YPIDev", "", "", "$", dec(1), dec(15), HoursRounding::Exact, built, dec(16), at(16, 0, 0));
        assert_eq!((inv.lines[0].hours, inv.lines[1].hours), (4.33, 0.83));
        inv.lines[1].hours = 2.0; // typed by hand
        inv.lines.push(blank_line(Some(dec(5))));
        reround(&mut inv, HoursRounding::Whole);
        assert_eq!((inv.lines[0].hours, inv.lines[1].hours, inv.lines[2].hours), (4.0, 2.0, 0.0));
        reround(&mut inv, HoursRounding::Half);
        assert_eq!(inv.lines[0].hours, 4.5);
        assert_eq!(inv.total_hours(), 6.5);
        assert_eq!(inv.total_amount(), 162.5);
    }

    #[test]
    fn hours_rounding_steps() {
        assert_eq!(HoursRounding::Exact.hours(18_972), 5.27);
        assert_eq!(HoursRounding::Quarter.hours(18_972), 5.25);
        assert_eq!(HoursRounding::Half.hours(18_972), 5.5);
        assert_eq!(HoursRounding::Whole.hours(18_972), 5.0);
        // Real work never rounds down to nothing
        assert_eq!(HoursRounding::Whole.hours(600), 1.0);
        assert_eq!(HoursRounding::Whole.hours(0), 0.0);
    }

    #[test]
    fn numbers_continue_in_the_same_style() {
        let mk = |number: &str, day: u32| {
            let mut inv = new_invoice(&[], "C", "", "", "$", dec(1), dec(2), HoursRounding::Exact, BuiltLines::default(), dec(day), at(day, 0, 0));
            inv.number = number.to_string();
            inv
        };
        let today = dec(20);
        assert_eq!(next_number(&[], today), "INV-2026-001");
        assert_eq!(next_number(&[mk("INV-2026-001", 1)], today), "INV-2026-002");
        assert_eq!(next_number(&[mk("INV-0007", 1), mk("INV-0003", 2)], today), "INV-0008");
        assert_eq!(next_number(&[mk("INV-007", 1), mk("2026/12", 2)], today), "2026/13");
        assert_eq!(next_number(&[mk("YPI-0041", 1)], today), "YPI-0042");
        assert_eq!(next_number(&[mk("First one", 1)], today), "INV-2026-001");
        assert_eq!(next_number(&[mk("99", 1)], today), "100");
    }

    #[test]
    fn the_first_plain_numbers_move_to_the_format_with_a_year() {
        let mk = |number: &str, day: u32| {
            let mut inv = new_invoice(&[], "C", "", "", "$", dec(1), dec(2), HoursRounding::Exact, BuiltLines::default(), dec(day), at(day, 0, 0));
            inv.number = number.to_string();
            inv
        };
        let today = dec(20);
        // The count carries over, so no number is given twice
        assert_eq!(next_number(&[mk("INV-001", 1)], today), "INV-2026-002");
        assert_eq!(next_number(&[mk("INV-007", 1), mk("INV-003", 2)], today), "INV-2026-008");
        // From there on it is an ordinary series
        let series = [mk("INV-001", 1), mk("INV-002", 2), mk("INV-2026-003", 3)];
        assert_eq!(next_number(&series, today), "INV-2026-004");
        // A number already taken in the new format is not handed out again
        assert_eq!(next_number(&[mk("INV-2026-005", 1), mk("INV-002", 2)], today), "INV-2026-006");
    }

    #[test]
    fn a_year_in_the_number_moves_on_with_the_calendar() {
        let mk = |number: &str, day: u32| {
            let mut inv = new_invoice(&[], "C", "", "", "$", dec(1), dec(2), HoursRounding::Exact, BuiltLines::default(), dec(day), at(day, 0, 0));
            inv.number = number.to_string();
            inv
        };
        let january = NaiveDate::from_ymd_opt(2027, 1, 4).unwrap();
        assert_eq!(next_number(&[mk("INV-2026-031", 16)], january), "INV-2027-001");
        assert_eq!(next_number(&[mk("2026/12", 16)], january), "2027/01");
        // Already invoiced in the new year: the count carries on
        let mut first = mk("INV-2027-001", 17);
        first.issued_on = january;
        assert_eq!(next_number(&[mk("INV-2026-031", 16), first], january), "INV-2027-002");
        // No year in the number: nothing to move on
        assert_eq!(next_number(&[mk("YPI-0041", 16)], january), "YPI-0042");
    }

    #[test]
    fn rows_sort_by_day_and_keep_their_order_within_one() {
        let mut inv = new_invoice(&[], "C", "", "", "$", dec(1), dec(9), HoursRounding::Exact, BuiltLines::default(), dec(9), at(9, 0, 0));
        for (day, text) in [(Some(5), "b"), (None, "note"), (Some(3), "a"), (Some(5), "c")] {
            let mut line = blank_line(day.map(dec));
            line.description = text.into();
            inv.lines.push(line);
        }
        assert!(!lines_sorted(&inv));
        sort_lines(&mut inv);
        let order: Vec<_> = inv.lines.iter().map(|l| l.description.as_str()).collect();
        assert_eq!(order, vec!["a", "b", "c", "note"]);
        assert!(lines_sorted(&inv));
    }

    #[test]
    fn tickets_are_found_and_taken_out_of_the_text() {
        assert_eq!(ticket_keys("Security Incident: OIP-16/jobaers-log"), vec!["OIP-16"]);
        assert_eq!(ticket_keys("YPI-14184, YPI-14185 and YPI-14184 again"), vec!["YPI-14184", "YPI-14185"]);
        assert!(ticket_keys("covid-19 notes, v-2, UTF-8x, A-1, well-known").is_empty());

        let cases = [
            ("OIP-16: Fix login", "OIP-16", "Fix login"),
            ("[OIP-16] Fix login", "OIP-16", "Fix login"),
            ("Fix login (OIP-16)", "OIP-16", "Fix login"),
            ("Fix login - YPI-14184", "YPI-14184", "Fix login"),
            ("OIP-16, OIP-17 review", "OIP-16, OIP-17", "review"),
            ("Security Incident: OIP-16/jobaers-log", "OIP-16", "Security Incident: OIP-16/jobaers-log"),
            ("OIP-16", "OIP-16", ""),
            ("Standup", "", "Standup"),
        ];
        for (memo, ticket, text) in cases {
            assert_eq!(split_ticket(memo), (ticket.to_string(), text.to_string()), "{memo}");
        }
    }

    #[test]
    fn typed_hours_and_formats() {
        for (text, hours) in [("5", 5.0), ("5.5", 5.5), ("5,25", 5.25), ("5h", 5.0), ("5h 30m", 5.5), ("5:30", 5.5), ("90m", 1.5), ("0", 0.0)] {
            assert_eq!(parse_hours(text), Some(hours), "{text}");
        }
        for bad in ["", "abc", "-1", "1000"] {
            assert_eq!(parse_hours(bad), None, "{bad}");
        }
        assert_eq!(format_hours(5.0), "5");
        assert_eq!(format_hours(5.5), "5.5");
        assert_eq!(format_hours(5.27), "5.27");
        assert_eq!(format_hours(0.0), "0");
        // An invoice without rows totals nought, not "-0"
        let empty = new_invoice(&[], "C", "", "", "$", dec(1), dec(2), HoursRounding::Exact, BuiltLines::default(), dec(2), at(2, 0, 0));
        assert_eq!(format_hours(empty.total_hours()), "0");
        assert_eq!(format_hours(-0.0), "0");
        assert_eq!(format_money(1025.0), "1,025.00");
        assert_eq!(format_money(2081.754), "2,081.75");
        assert_eq!(format_money(1234567.5), "1,234,567.50");
        assert_eq!(format_money(12.0), "12.00");
    }

    #[test]
    fn file_names_and_periods() {
        let mut inv = new_invoice(&[], "YPI Dev/Team", "", "", "$", dec(1), dec(15), HoursRounding::Exact, BuiltLines::default(), dec(16), at(16, 0, 0));
        assert_eq!(file_stem(&inv), "YPI-Dev-Team-Invoice-01-15-Dec-2026");
        assert_eq!(period_label(inv.period_start, inv.period_end), "01 Dec 2026 – 15 Dec 2026");
        inv.period_start = NaiveDate::from_ymd_opt(2026, 11, 16).unwrap();
        assert_eq!(file_stem(&inv), "YPI-Dev-Team-Invoice-16-Nov-to-15-Dec-2026");
    }

    /// A sent invoice for `hours` at $10/h, issued on the given day.
    fn sent(number: &str, day: u32, hours: f64) -> Invoice {
        let mut inv = new_invoice(&[], "C", "", "", "$", dec(1), dec(2), HoursRounding::Exact, BuiltLines::default(), dec(day), at(day, 0, 0));
        inv.number = number.to_string();
        inv.hourly_rate = 10.0;
        let mut line = blank_line(Some(dec(day)));
        line.hours = hours;
        inv.lines.push(line);
        inv.status = InvoiceStatus::Sent;
        inv
    }

    #[test]
    fn a_payment_pays_off_the_oldest_invoice_first() {
        // Owed: 100, 200, 300, given newest first
        let mut all = vec![sent("3", 9, 30.0), sent("1", 3, 10.0), sent("2", 6, 20.0)];
        let (applied, left) = record_payment(&mut all, "C", None, dec(20), 250.0, " wire 42 ", at(20, 0, 0));
        assert_eq!(left, 0.0);
        assert_eq!(applied.iter().map(|a| a.amount).collect::<Vec<_>>(), vec![100.0, 150.0]);
        let by = |n: &str| all.iter().find(|i| i.number == n).unwrap();
        assert_eq!((by("1").status, by("1").balance(), by("1").paid_on), (InvoiceStatus::Paid, 0.0, Some(dec(20))));
        assert_eq!((by("2").status, by("2").received(), by("2").balance()), (InvoiceStatus::Sent, 150.0, 50.0));
        assert!(by("2").partly_paid());
        assert_eq!(by("2").payments[0].note, "wire 42");
        assert!(by("3").payments.is_empty() && !by("3").partly_paid());

        // The rest, and more than is owed: the extra is handed back
        let (applied, left) = record_payment(&mut all, "C", None, dec(22), 400.0, "", at(22, 0, 0));
        assert_eq!(applied.iter().map(|a| a.amount).collect::<Vec<_>>(), vec![50.0, 300.0]);
        assert_eq!(left, 50.0);
        assert!(all.iter().all(|i| i.status == InvoiceStatus::Paid));
        assert_eq!(by_number(&all, "2").payments.len(), 2);
        assert!(owed(&all, "C", None).is_empty());
    }

    fn by_number<'a>(all: &'a [Invoice], n: &str) -> &'a Invoice {
        all.iter().find(|i| i.number == n).unwrap()
    }

    #[test]
    fn a_payment_can_start_with_one_invoice_and_skips_drafts_and_other_clients() {
        let mut other = sent("other", 1, 50.0);
        other.client = "D".into();
        let mut draft = sent("draft", 2, 50.0);
        draft.status = InvoiceStatus::Draft;
        let mut all = vec![sent("1", 3, 10.0), sent("2", 6, 20.0), other, draft];
        let second = all[1].id.clone();
        let (applied, left) = allocate(&all, "C", Some(&second), 230.0);
        assert_eq!(left, 0.0);
        assert_eq!(applied[0], Applied { invoice_id: second.clone(), amount: 200.0 });
        assert_eq!(applied[1].amount, 30.0);
        record_payment(&mut all, "C", Some(&second), dec(20), 0.1 + 0.2, "", at(20, 0, 0));
        assert_eq!(all[1].received(), 0.3);
        assert_eq!(all[1].balance(), 199.7);
        assert_eq!((all[2].received(), all[3].received()), (0.0, 0.0));
    }

    #[test]
    fn taking_a_payment_back_reopens_the_invoice() {
        let mut inv = sent("1", 3, 10.0);
        let mut all = vec![inv.clone()];
        record_payment(&mut all, "C", None, dec(10), 40.0, "", at(10, 0, 0));
        record_payment(&mut all, "C", None, dec(12), 60.0, "", at(12, 0, 0));
        inv = all.remove(0);
        assert_eq!((inv.status, inv.paid_on), (InvoiceStatus::Paid, Some(dec(12))));
        let last = inv.payments[1].id.clone();
        remove_payment(&mut inv, &last);
        assert_eq!((inv.status, inv.paid_on, inv.balance()), (InvoiceStatus::Sent, None, 60.0));
        let first = inv.payments[0].id.clone();
        remove_payment(&mut inv, &first);
        assert_eq!((inv.status, inv.received(), inv.balance()), (InvoiceStatus::Sent, 0.0, 100.0));
    }

    #[test]
    fn marking_as_paid_records_what_was_still_owed() {
        let mut all = vec![sent("1", 3, 10.0)];
        record_payment(&mut all, "C", None, dec(10), 40.0, "", at(10, 0, 0));
        let mut inv = all.remove(0);
        pay_in_full(&mut inv, dec(15));
        assert_eq!((inv.status, inv.paid_on, inv.balance()), (InvoiceStatus::Paid, Some(dec(15)), 0.0));
        assert_eq!(inv.payments.iter().map(|p| p.amount).collect::<Vec<_>>(), vec![40.0, 60.0]);

        // Marked as paid before payments existed: counts as received in full
        let mut old = sent("old", 3, 10.0);
        old.status = InvoiceStatus::Paid;
        assert_eq!((old.received(), old.balance(), old.partly_paid()), (100.0, 0.0, false));
        // and reads the same from a file written before payments existed
        let mut json = serde_json::to_value(&old).unwrap();
        json.as_object_mut().unwrap().remove("payments");
        let back: Invoice = serde_json::from_value(json).unwrap();
        assert_eq!(back, old);
    }

    #[test]
    fn amounts_are_read_as_typed() {
        assert_eq!(parse_money("1500"), Some(1500.0));
        assert_eq!(parse_money(" $1,500.50 "), Some(1500.5));
        assert_eq!(parse_money("1 500"), Some(1500.0));
        assert_eq!(parse_money("0"), None);
        assert_eq!(parse_money("-20"), None);
        assert_eq!(parse_money(""), None);
        assert_eq!(parse_money("abc"), None);
        assert_eq!(parse_money("1.2.3"), None);
    }
}
