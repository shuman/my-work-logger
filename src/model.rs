use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const COLOR_PRESETS: [(&str, &str); 6] = [
    ("Emerald", "#22c55e"),
    ("Purple", "#a855f7"),
    ("Blue", "#3b82f6"),
    ("Amber", "#f59e0b"),
    ("Teal", "#14b8a6"),
    ("Rose", "#f43f5e"),
];

/// Extended swatch grid shown by the "+" button in the box color picker (8 x 3).
pub const COLOR_PALETTE: [(&str, &str); 24] = [
    ("Red", "#ef4444"),
    ("Orange", "#f97316"),
    ("Amber", "#f59e0b"),
    ("Yellow", "#eab308"),
    ("Lime", "#84cc16"),
    ("Emerald", "#22c55e"),
    ("Green", "#10b981"),
    ("Teal", "#14b8a6"),
    ("Cyan", "#06b6d4"),
    ("Sky", "#0ea5e9"),
    ("Blue", "#3b82f6"),
    ("Indigo", "#6366f1"),
    ("Violet", "#8b5cf6"),
    ("Purple", "#a855f7"),
    ("Fuchsia", "#d946ef"),
    ("Pink", "#ec4899"),
    ("Rose", "#f43f5e"),
    ("Crimson", "#be123c"),
    ("Brown", "#a16207"),
    ("Olive", "#4d7c0f"),
    ("Pine", "#0f766e"),
    ("Navy", "#1d4ed8"),
    ("Plum", "#7e22ce"),
    ("Slate", "#64748b"),
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ProjectCard {
    pub id: String,
    pub title: String,
    pub client: String,
    pub billable: bool,
    pub hourly_rate: f64,
    pub color_hex: String,
    pub x: f32,
    pub y: f32,
    pub z_index: u32,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub current_desc: String,
    /// Optional icon shown before the title: a small base64 PNG (see `crate::icon`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkspaceData {
    pub version: u32,
    pub cards: Vec<ProjectCard>,
}

impl Default for WorkspaceData {
    fn default() -> Self {
        Self {
            version: 1,
            cards: Vec::new(),
        }
    }
}

/// Paper colours for sticky notes: (key stored on disk, display name, paper hex).
pub const NOTE_COLORS: [(&str, &str, &str); 6] = [
    ("yellow", "Yellow", "#FFEB8A"),
    ("orange", "Orange", "#FFCE9E"),
    ("pink", "Pink", "#FFC2D4"),
    ("purple", "Purple", "#D9CCFF"),
    ("blue", "Blue", "#BFE1FF"),
    ("green", "Green", "#C6EDBE"),
];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StickyNote {
    pub id: String,
    #[serde(default)]
    pub text: String,
    /// Key from `NOTE_COLORS` (e.g. "yellow").
    pub color: String,
    pub x: f32,
    pub y: f32,
    /// User-chosen size in world units. The note is drawn taller when its text needs it.
    pub w: f32,
    pub h: f32,
    #[serde(default)]
    pub z_index: u32,
    #[serde(default)]
    pub archived: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// Stored separately from `workspace.json` (as `notes.json`) so devices running an
/// older build, which rewrite the workspace file, can never drop notes.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotesData {
    pub version: u32,
    pub notes: Vec<StickyNote>,
}

impl Default for NotesData {
    fn default() -> Self {
        Self {
            version: 1,
            notes: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SessionRecord {
    pub id: String,
    pub card_id: String,
    pub description: String,
    pub started_at: DateTime<Utc>,
    pub ended_at: DateTime<Utc>,
    pub duration_secs: u64,
    #[serde(default)]
    pub manual: bool,
    pub device_id: String,
    pub updated_at: DateTime<Utc>,
    #[serde(default)]
    pub deleted: bool,
    /// Carries on a session that was split at the day boundary, so it counts
    /// however short it is (the sitting as a whole was long enough).
    #[serde(default, skip_serializing_if = "is_false")]
    pub continued: bool,
}

fn is_false(b: &bool) -> bool {
    !*b
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum SessionEvent {
    Logged(SessionRecord),
    Updated {
        session_id: String,
        description: String,
        duration_secs: u64,
        /// Set when the edit moved the session to another day.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        started_at: Option<DateTime<Utc>>,
        updated_at: DateTime<Utc>,
    },
    Deleted {
        session_id: String,
        updated_at: DateTime<Utc>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ActiveTimerState {
    pub card_id: String,
    pub session_id: String,
    pub description: String,
    pub accumulated_secs: u64,
    pub running: bool,
    pub started_at: DateTime<Utc>,
    pub resumed_at: Option<DateTime<Utc>>,
    pub last_heartbeat: DateTime<Utc>,
    /// Seconds and memo last written to the session log for this session, so the
    /// periodic checkpoint only writes when something actually changed.
    #[serde(default)]
    pub logged_secs: u64,
    #[serde(default)]
    pub logged_desc: String,
    /// This session carries on one that was split at the day boundary.
    #[serde(default)]
    pub continued: bool,
}

impl ActiveTimerState {
    pub fn elapsed_secs(&self, now: DateTime<Utc>) -> u64 {
        if self.running {
            if let Some(resumed) = self.resumed_at {
                let delta = (now - resumed).num_seconds().max(0) as u64;
                return self.accumulated_secs.saturating_add(delta);
            }
        }
        self.accumulated_secs
    }

    pub fn elapsed_at_heartbeat(&self) -> u64 {
        if self.running {
            if let Some(resumed) = self.resumed_at {
                let delta = (self.last_heartbeat - resumed).num_seconds().max(0) as u64;
                return self.accumulated_secs.saturating_add(delta);
            }
        }
        self.accumulated_secs
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceActiveFile {
    pub device_id: String,
    pub device_name: String,
    pub updated_at: DateTime<Utc>,
    pub timers: Vec<ActiveTimerState>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum RoundingRule {
    #[default]
    Exact,
    Min15,
    Min30,
}

impl RoundingRule {
    pub fn label(&self) -> &'static str {
        match self {
            RoundingRule::Exact => "Exact",
            RoundingRule::Min15 => "Round up 15 min",
            RoundingRule::Min30 => "Round up 30 min",
        }
    }

    pub fn apply(&self, secs: u64) -> u64 {
        if secs == 0 {
            return 0;
        }
        match self {
            RoundingRule::Exact => secs,
            RoundingRule::Min15 => secs.div_ceil(900) * 900,
            RoundingRule::Min30 => secs.div_ceil(1800) * 1800,
        }
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum ThemeMode {
    #[default]
    Dark,
    Light,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LocalConfig {
    /// Internal storage: the only folder the app itself reads and writes.
    pub data_dir: PathBuf,
    /// Folder shared with other Macs through a cloud drive, if any. Only the
    /// background sync touches it (see `mirror.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sync_dir: Option<PathBuf>,
    pub device_id: String,
    pub device_name: String,
    #[serde(default)]
    pub theme: ThemeMode,
    #[serde(default = "default_currency")]
    pub currency_symbol: String,
    #[serde(default)]
    pub default_rounding: RoundingRule,
    #[serde(default = "default_recovery_gap_mins")]
    pub recovery_gap_mins: u64,
    #[serde(default = "default_true")]
    pub snap_to_grid: bool,
    #[serde(default)]
    pub pan_x: f32,
    #[serde(default)]
    pub pan_y: f32,
    #[serde(default = "default_zoom")]
    pub zoom: f32,
    #[serde(default)]
    pub notes_pan_x: f32,
    #[serde(default)]
    pub notes_pan_y: f32,
    #[serde(default = "default_zoom")]
    pub notes_zoom: f32,
    /// Show the number of running timers as a badge on the Dock icon
    #[serde(default = "default_true")]
    pub dock_badge: bool,
    /// Hardware id of the Mac this config belongs to (detects copied settings)
    #[serde(default)]
    pub machine_id: String,
    /// Tracked sessions shorter than this aren't counted anywhere (0 = count all).
    /// Manual entries always count.
    #[serde(default = "default_min_session_mins")]
    pub min_session_mins: u64,
    /// Hour of the night a new work day begins (0 = midnight). Work before it
    /// belongs to the previous day, so a late night stays on one date.
    /// Which clock counts a day (local time or UTC) and the hour it begins.
    #[serde(default)]
    pub day_zone: DayZone,
    #[serde(default)]
    pub day_start_hour: u32,
    /// "From" block put on new invoices: your name, then any details.
    /// Rounding used for the last invoice, offered again for the next
    #[serde(default)]
    pub invoice_rounding: HoursRounding,
}

impl LocalConfig {
    pub fn day_rule(&self) -> DayRule {
        DayRule {
            zone: self.day_zone,
            start_hour: self.day_start_hour.min(MAX_DAY_START_HOUR),
        }
    }
}

pub fn default_min_session_mins() -> u64 {
    10
}

/// Latest hour the work day can be set to start at.
pub const MAX_DAY_START_HOUR: u32 = 10;

/// Which clock decides where one day ends and the next begins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DayZone {
    /// This Mac's time zone
    #[default]
    Local,
    Utc,
}

impl DayZone {
    pub fn label(self) -> &'static str {
        match self {
            DayZone::Local => "Local time",
            DayZone::Utc => "UTC",
        }
    }
}

/// How days are counted: a day begins at `start_hour` on the `zone` clock.
/// Reports, "today" totals and invoices all use the same rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DayRule {
    pub zone: DayZone,
    pub start_hour: u32,
}

impl DayRule {
    fn hour(self) -> u32 {
        self.start_hour.min(MAX_DAY_START_HOUR)
    }

    /// The work day a moment belongs to.
    pub fn date_of(self, t: DateTime<Utc>) -> NaiveDate {
        let shift = Duration::hours(self.hour() as i64);
        match self.zone {
            DayZone::Local => (t.with_timezone(&Local) - shift).date_naive(),
            DayZone::Utc => (t - shift).date_naive(),
        }
    }

    /// The moment work day `date` begins.
    pub fn start_of(self, date: NaiveDate) -> DateTime<Utc> {
        let naive = date
            .and_hms_opt(self.hour(), 0, 0)
            .unwrap_or_else(|| date.and_time(Default::default()));
        match self.zone {
            DayZone::Utc => Utc.from_utc_datetime(&naive),
            // A clock change can skip or repeat this hour; take the first valid moment
            DayZone::Local => Local
                .from_local_datetime(&naive)
                .earliest()
                .or_else(|| Local.from_local_datetime(&(naive + Duration::hours(1))).earliest())
                .map(|t| t.with_timezone(&Utc))
                .unwrap_or_else(|| Utc.from_utc_datetime(&naive)),
        }
    }

    /// "6:00 AM – 6:00 AM": when a day begins and ends on this Mac's clock.
    pub fn local_span(self, date: NaiveDate) -> String {
        let fmt = |d: NaiveDate| {
            self.start_of(d)
                .with_timezone(&Local)
                .format("%-I:%M %p")
                .to_string()
        };
        format!("{} – {}", fmt(date), fmt(date + Duration::days(1)))
    }
}

/// Reads a date however it was typed: "2026-12-03", "03 Dec 2026", "Dec 3",
/// "3/12/2026" (day first). A date without a year means the most recent such
/// day: this year's, or last year's if that would be well into the future.
pub fn parse_date_loose(text: &str, today: NaiveDate) -> Option<NaiveDate> {
    let cleaned = text.replace(',', " ");
    let t = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    if t.is_empty() {
        return None;
    }
    const FORMATS: [&str; 9] = [
        "%Y-%m-%d", "%Y/%m/%d", "%d %b %Y", "%d %B %Y", "%b %d %Y", "%B %d %Y", "%d/%m/%Y",
        "%d-%m-%Y", "%d.%m.%Y",
    ];
    let sane = |d: &NaiveDate| (2000..2200).contains(&d.year());
    let try_all = |s: &str| {
        FORMATS
            .iter()
            .filter_map(|f| NaiveDate::parse_from_str(s, f).ok())
            .find(sane)
    };
    if let Some(d) = try_all(&t) {
        return Some(d);
    }
    let in_year = |year: i32| {
        try_all(&format!("{t} {year}")).or_else(|| try_all(&format!("{t}/{year}")))
    };
    let d = in_year(today.year())?;
    if d > today + Duration::days(31) {
        return in_year(today.year() - 1).or(Some(d));
    }
    Some(d)
}

/// "15:43–00:20 +1d": a session's clock times on this Mac, marking an end that
/// falls on a later calendar day than the start.
pub fn time_span_label(start: DateTime<Utc>, end: DateTime<Utc>) -> String {
    let (s, e) = (start.with_timezone(&Local), end.with_timezone(&Local));
    let days = (e.date_naive() - s.date_naive()).num_days();
    let span = format!("{}–{}", s.format("%H:%M"), e.format("%H:%M"));
    if days > 0 {
        format!("{span} +{days}d")
    } else {
        span
    }
}

/// "Midnight", "6:00 AM": the day's starting hour, for settings.
pub fn day_start_label(hour: u32) -> String {
    match hour {
        0 => "Midnight".to_string(),
        h => format!("{h}:00 AM"),
    }
}

fn default_currency() -> String {
    "$".to_string()
}

fn default_recovery_gap_mins() -> u64 {
    5
}

fn default_true() -> bool {
    true
}

fn default_zoom() -> f32 {
    1.0
}

#[derive(Debug, Clone)]
pub struct RecoveryItem {
    pub card_id: String,
    pub card_title: String,
    pub description: String,
    pub gap_secs: u64,
    pub total_if_kept: u64,
    pub total_if_trimmed: u64,
    pub last_heartbeat: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryAction {
    KeepAll,
    TrimAndContinue,
    TrimAndPause,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DateRangePreset {
    Today,
    ThisWeek,
    ThisMonth,
    /// Days 1-15 of the current month.
    FirstHalf,
    /// Day 16 through the last day of the current month.
    SecondHalf,
    Custom,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BillableFilter {
    All,
    BillableOnly,
    NonBillableOnly,
}

#[derive(Debug, Clone)]
pub struct ReportRow {
    pub session_id: Option<String>,
    pub card_id: String,
    pub card_title: String,
    pub client: String,
    pub color_hex: String,
    pub billable: bool,
    pub hourly_rate: f64,
    pub description: String,
    pub started_at: DateTime<Utc>,
    pub ended_at: DateTime<Utc>,
    /// The work day this session counts on (the day it started)
    pub day: NaiveDate,
    pub raw_secs: u64,
    pub rounded_secs: u64,
    pub amount: f64,
    pub is_live: bool,
    pub is_running: bool,
    pub manual: bool,
    /// Set when this session is still in progress on another Mac (read-only here).
    pub remote_device: Option<String>,
}

#[derive(Debug, Clone)]
pub struct ClientRollup {
    pub client: String,
    pub color_hex: String,
    pub billable: bool,
    pub board_count: usize,
    pub total_secs: u64,
    pub total_amount: f64,
}

pub fn format_hms(total_secs: u64) -> String {
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

pub fn format_short_hm(total_secs: u64) -> String {
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    if h == 0 {
        format!("{m}m")
    } else {
        format!("{h}h {m:02}m")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounding_rules_handle_boundaries() {
        assert_eq!(RoundingRule::Exact.apply(0), 0);
        assert_eq!(RoundingRule::Exact.apply(125), 125);

        assert_eq!(RoundingRule::Min15.apply(0), 0);
        assert_eq!(RoundingRule::Min15.apply(1), 900);
        assert_eq!(RoundingRule::Min15.apply(900), 900);
        assert_eq!(RoundingRule::Min15.apply(901), 1800);

        assert_eq!(RoundingRule::Min30.apply(0), 0);
        assert_eq!(RoundingRule::Min30.apply(1), 1800);
        assert_eq!(RoundingRule::Min30.apply(1800), 1800);
        assert_eq!(RoundingRule::Min30.apply(1801), 3600);
    }

    #[test]
    fn format_helpers_work() {
        assert_eq!(format_hms(0), "00:00:00");
        assert_eq!(format_hms(3661), "01:01:01");
        assert_eq!(format_short_hm(45 * 60), "45m");
        assert_eq!(format_short_hm(2 * 3600 + 5 * 60), "2h 05m");
    }
}

/// One line of the memo summary: the same memo on one box, added up over the range.
#[derive(Debug, Clone)]
pub struct MemoGroup {
    pub client: String,
    pub card_title: String,
    pub color_hex: String,
    pub billable: bool,
    pub hourly_rate: f64,
    /// The memo as most recently written
    pub memo: String,
    pub count: usize,
    pub raw_secs: u64,
    pub rounded_secs: u64,
    pub amount: f64,
    /// First and last work day the memo was worked on
    pub first: NaiveDate,
    pub last: NaiveDate,
    /// End of the most recent session (decides which wording of the memo is shown)
    pub latest: DateTime<Utc>,
}

/// How an invoice turns tracked time into billed hours, line by line.
#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum HoursRounding {
    /// Hundredths of an hour (5.27)
    #[default]
    Exact,
    Quarter,
    Half,
    Whole,
}

impl HoursRounding {
    pub const ALL: [HoursRounding; 4] = [
        HoursRounding::Exact,
        HoursRounding::Quarter,
        HoursRounding::Half,
        HoursRounding::Whole,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            HoursRounding::Exact => "Exact",
            HoursRounding::Quarter => "0.25 h",
            HoursRounding::Half => "0.5 h",
            HoursRounding::Whole => "1 h",
        }
    }

    /// Tracked seconds as billed hours: to the nearest step, and never down to
    /// nothing for time that was really worked.
    pub fn hours(&self, secs: u64) -> f64 {
        if secs == 0 {
            return 0.0;
        }
        let hours = secs as f64 / 3600.0;
        let step = match self {
            HoursRounding::Exact => 0.01,
            HoursRounding::Quarter => 0.25,
            HoursRounding::Half => 0.5,
            HoursRounding::Whole => 1.0,
        };
        let rounded = ((hours / step).round() * step).max(step);
        (rounded * 100.0).round() / 100.0
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "snake_case")]
pub enum InvoiceStatus {
    /// Still being put together: everything can be edited, and it can be deleted.
    #[default]
    Draft,
    /// Sent to the client: locked until explicitly unlocked.
    Sent,
    /// Sent and paid: locked.
    Paid,
}

impl InvoiceStatus {
    pub fn label(&self) -> &'static str {
        match self {
            InvoiceStatus::Draft => "Draft",
            InvoiceStatus::Sent => "Sent",
            InvoiceStatus::Paid => "Paid",
        }
    }

    pub fn locked(&self) -> bool {
        !matches!(self, InvoiceStatus::Draft)
    }
}

/// One row of an invoice: a task on a day and the hours billed for it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct InvoiceLine {
    pub id: String,
    #[serde(default)]
    pub date: Option<NaiveDate>,
    #[serde(default)]
    pub ticket: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub hours: f64,
    /// Tracked time the row was built from (0 for a row typed by hand).
    #[serde(default)]
    pub tracked_secs: u64,
    /// Sessions the row was built from, so their time isn't invoiced twice.
    #[serde(default)]
    pub session_ids: Vec<String>,
}

/// Money received for an invoice. One transfer from a client that covers several
/// invoices is one payment on each of them.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Payment {
    pub id: String,
    pub date: NaiveDate,
    #[serde(default)]
    pub amount: f64,
    #[serde(default)]
    pub note: String,
}

/// An invoice for one client and period. Built from tracked time, then freely
/// edited; synced between Macs like boxes and notes.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Invoice {
    pub id: String,
    #[serde(default)]
    pub number: String,
    /// Who the invoice is from: name on the first line, details below.
    #[serde(default)]
    pub from: String,
    /// Who is billed: name on the first line, details below.
    #[serde(default)]
    pub bill_to: String,
    /// Client group whose time the rows came from.
    #[serde(default)]
    pub client: String,
    pub period_start: NaiveDate,
    pub period_end: NaiveDate,
    pub issued_on: NaiveDate,
    #[serde(default)]
    pub hourly_rate: f64,
    #[serde(default)]
    pub currency: String,
    #[serde(default)]
    pub status: InvoiceStatus,
    /// How tracked time was turned into the rows' hours.
    #[serde(default)]
    pub rounding: HoursRounding,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub lines: Vec<InvoiceLine>,
    /// Day it was marked as sent / as paid.
    #[serde(default)]
    pub sent_on: Option<NaiveDate>,
    #[serde(default)]
    pub paid_on: Option<NaiveDate>,
    /// Money received so far, oldest first.
    #[serde(default)]
    pub payments: Vec<Payment>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

impl Invoice {
    pub fn total_hours(&self) -> f64 {
        let sum: f64 = self.lines.iter().map(|l| l.hours).sum();
        // Adding zero turns the -0.0 an empty sum gives into a plain 0
        (sum * 100.0).round() / 100.0 + 0.0
    }

    pub fn total_amount(&self) -> f64 {
        (self.total_hours() * self.hourly_rate * 100.0).round() / 100.0
    }

    pub fn locked(&self) -> bool {
        self.status.locked()
    }

    /// Money received. An invoice marked as paid before payments were recorded
    /// counts as received in full.
    pub fn received(&self) -> f64 {
        if self.payments.is_empty() {
            return if self.status == InvoiceStatus::Paid { self.total_amount() } else { 0.0 };
        }
        let sum: f64 = self.payments.iter().map(|p| p.amount).sum();
        (sum * 100.0).round() / 100.0 + 0.0
    }

    /// What is still owed, never below zero.
    pub fn balance(&self) -> f64 {
        ((self.total_amount() - self.received()) * 100.0).round().max(0.0) / 100.0
    }

    /// Sent, with some of the money in but not all of it.
    pub fn partly_paid(&self) -> bool {
        self.status == InvoiceStatus::Sent && self.received() > 0.0
    }

    /// Sent and still owed money: what a new payment can go towards.
    pub fn awaiting_payment(&self) -> bool {
        self.status == InvoiceStatus::Sent && self.balance() > 0.0
    }
}

/// Reads a typed duration as minutes. A bare number means minutes; `h`/`hr`/`hrs`/
/// `hour(s)` and `m`/`min(s)`/`minute(s)` may follow each number, with or without a
/// space; `h:mm` works too. "120", "120m", "2h", "2 hrs", "1.5h", "1h 30m", "1:30".
pub fn parse_duration_mins(input: &str) -> Option<u64> {
    let text = input.trim().to_lowercase();
    if text.is_empty() {
        return None;
    }
    if let Some((h, m)) = text.split_once(':') {
        let h: u64 = h.trim().parse().ok()?;
        let m: u64 = m.trim().parse().ok()?;
        return (m < 60).then_some(h * 60 + m).filter(|&t| t > 0);
    }
    let mut total = 0.0_f64;
    let mut rest = text.as_str();
    let mut parts = 0;
    while !rest.trim_start().is_empty() {
        rest = rest.trim_start();
        let num_len = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(rest.len());
        let value: f64 = rest[..num_len].parse().ok()?;
        rest = rest[num_len..].trim_start();
        let unit_len = rest
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        let unit = &rest[..unit_len];
        rest = &rest[unit_len..];
        total += match unit {
            "h" | "hr" | "hrs" | "hour" | "hours" => value * 60.0,
            "" | "m" | "min" | "mins" | "minute" | "minutes" => value,
            _ => return None,
        };
        parts += 1;
        if parts > 3 {
            return None;
        }
    }
    let mins = total.round();
    (mins >= 1.0 && mins <= 24.0 * 60.0).then_some(mins as u64)
}

/// "2h 05m", "45m": how a typed duration was understood.
pub fn format_duration_mins(mins: u64) -> String {
    match (mins / 60, mins % 60) {
        (0, m) => format!("{m}m"),
        (h, m) => format!("{h}h {m:02}m"),
    }
}

#[cfg(test)]
mod duration_tests {
    use super::*;

    #[test]
    fn typed_durations_are_understood() {
        for (text, mins) in [
            ("120", 120),
            ("120m", 120),
            ("120 m", 120),
            ("120 min", 120),
            ("2h", 120),
            ("2 h", 120),
            ("2 hrs", 120),
            ("2 hours", 120),
            ("1.5h", 90),
            ("1h 30m", 90),
            ("1h30", 90),
            ("1:30", 90),
            (" 45 ", 45),
        ] {
            assert_eq!(parse_duration_mins(text), Some(mins), "{text}");
        }
        for bad in ["", "abc", "2x", "0", "1:75", "25h"] {
            assert_eq!(parse_duration_mins(bad), None, "{bad}");
        }
        assert_eq!(format_duration_mins(125), "2h 05m");
        assert_eq!(format_duration_mins(45), "45m");
    }
}
