use crate::engine::{ArrangeOp, WorkEngine};
use crate::notes::NoteBoard;
use crate::model::{
    format_hms, BillableFilter, DateRangePreset, HoursRounding, Invoice, InvoiceStatus,
    LocalConfig, RecoveryAction, RecoveryItem, RoundingRule,
};
use crate::mirror::{Mirror, Outcome};
use crate::storage::{load_or_create_local_config, save_local_config, Downloads, StorageManager};
use crate::ui::canvas::{
    clamp_zoom, render_canvas_view, CARD_WORLD_HEIGHT_NORMAL, CARD_WORLD_WIDTH,
};
use crate::ui::header::render_header;
use crate::ui::history_drawer::render_history_drawer;
use crate::ui::invoices::render_invoices_view;
use crate::ui::modals::render_modals;
use crate::ui::notes_board::render_notes_view;
use crate::ui::report::render_report_view;

/// How often today's local backup is refreshed while the app stays open.
const BACKUP_EVERY: Duration = Duration::from_secs(30 * 60);
/// How often open sessions' time is written to the permanent session log.
const CHECKPOINT_EVERY: Duration = Duration::from_secs(5 * 60);
use crate::ui::theme::{apply_egui_theme, install_fonts, Palette};
use chrono::{DateTime, Datelike, Local, NaiveDate, Utc};
use eframe::egui::{self, CornerRadius, Id, Pos2, Rect, RichText, Stroke, Vec2};
use notify_debouncer_mini::{notify::RecommendedWatcher, Debouncer};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActiveView {
    Canvas,
    Notes,
    Report,
    Invoices,
}

/// What the "New invoice" dialog holds while it's open.
#[derive(Debug, Clone)]
pub struct NewInvoiceDraft {
    pub client: String,
    /// Period, as typed
    pub start: String,
    pub end: String,
    pub rounding: HoursRounding,
    pub include_non_billable: bool,
    /// Also bill time that another invoice already has
    pub include_invoiced: bool,
}

/// An invoice action waiting for a yes or no.
#[derive(Debug, Clone, PartialEq)]
pub enum InvoiceConfirm {
    Delete(String),
    Rebuild(String),
    /// Invoice id, payment id
    RemovePayment(String, String),
}

/// What the "Record payment" dialog holds while it's open.
#[derive(Debug, Clone)]
pub struct PaymentDraft {
    pub client: String,
    /// The invoice the payment is used on first, when the dialog was opened from one.
    pub first: Option<String>,
    /// Day the money arrived, as typed
    pub date: String,
    /// Amount, as typed
    pub amount: String,
    pub note: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanvasFilter {
    All,
    Running,
    Billable,
    NonBillable,
}

/// How often the sync folder is checked when nothing announces a change. Cloud
/// drives don't always raise file events.
const SYNC_EVERY: Duration = Duration::from_secs(4);
/// How long a sync pass may take before the folder counts as not responding.
const SYNC_SLOW_AFTER: Duration = Duration::from_secs(10);

/// Runs one half of the mirror (publishing or fetching) on its own thread, so a
/// cloud drive that is slow, offline or closed can never freeze the window.
struct MirrorWorker {
    requests: Sender<PathBuf>,
    results: Receiver<Outcome>,
    /// A pass was sent and hasn't come back yet
    busy: bool,
    sent_at: Instant,
    /// How the last finished pass went
    last_error: Option<String>,
    last_done: Option<DateTime<Local>>,
}

impl MirrorWorker {
    fn start(
        name: &str,
        mut mirror: Mirror,
        ctx: egui::Context,
        pass: fn(&mut Mirror, &std::path::Path, Downloads) -> Outcome,
    ) -> Self {
        let (req_tx, req_rx) = mpsc::channel::<PathBuf>();
        let (res_tx, res_rx) = mpsc::channel();
        std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                for folder in req_rx {
                    let outcome = pass(&mut mirror, &folder, Downloads::Wait);
                    if res_tx.send(outcome).is_err() {
                        break;
                    }
                    ctx.request_repaint();
                }
            })
            .expect("spawn sync thread");
        Self {
            requests: req_tx,
            results: res_rx,
            busy: false,
            sent_at: Instant::now(),
            last_error: None,
            last_done: None,
        }
    }

    /// Starts a pass unless one is still running.
    fn send(&mut self, folder: &std::path::Path) {
        if !self.busy && self.requests.send(folder.to_path_buf()).is_ok() {
            self.busy = true;
            self.sent_at = Instant::now();
        }
    }

    fn finished(&mut self, outcome: &Outcome) {
        self.busy = false;
        self.last_error = outcome.error.clone();
        self.last_done = Some(Local::now());
    }

    fn slow(&self) -> bool {
        self.busy && self.sent_at.elapsed() >= SYNC_SLOW_AFTER
    }
}

/// What the header shows about syncing.
#[derive(Debug, Clone, PartialEq)]
pub enum SyncStatus {
    /// No sync folder chosen: data stays on this Mac.
    Off,
    /// First pass after launch (or after choosing a folder) still running.
    Syncing,
    /// Everything went both ways; when that last happened.
    Synced(DateTime<Local>),
    /// The folder isn't answering: cloud drive offline, slow, or its app closed.
    NotResponding,
    Problem(String),
}

pub struct WorkLoggerApp {
    pub config: LocalConfig,
    pub storage: StorageManager,
    pub engine: WorkEngine,
    _watcher: Option<Debouncer<RecommendedWatcher>>,
    sync_rx: Option<Receiver<()>>,
    publisher: MirrorWorker,
    fetcher: MirrorWorker,
    /// The user clicked "sync now" and hasn't been told how it went yet
    sync_asked: bool,

    pub active_view: ActiveView,
    pub canvas_filter: CanvasFilter,
    pub last_canvas_rect: Rect,
    pub viewport_dirty: bool,
    last_viewport_save: Instant,
    last_heartbeat_at: DateTime<Utc>,

    // Inline card description edit
    pub editing_desc_card_id: Option<String>,
    pub editing_desc_draft: String,

    // Session history drawer & inline session editing
    pub history_drawer_card_id: Option<String>,
    /// Card the drawer last showed, kept so it can slide out after closing.
    pub history_drawer_last_id: Option<String>,
    pub manual_desc_draft: String,
    pub manual_dur_draft: String,
    pub editing_session_id: Option<String>,
    pub editing_session_desc: String,
    pub editing_session_dur: String,
    /// Day of the session being edited, as typed
    pub editing_session_date: String,
    /// Day typed for a manual entry; empty means today
    pub manual_date_draft: String,
    /// Report shows memos added up per box instead of single sessions
    pub report_by_memo: bool,

    // Report filters
    pub report_range: DateRangePreset,
    pub report_custom_start: NaiveDate,
    pub report_custom_end: NaiveDate,
    pub report_custom_start_str: String,
    pub report_custom_end_str: String,
    pub report_client_filter: Option<String>,
    pub report_billable_filter: BillableFilter,
    pub report_rounding: RoundingRule,

    // Add / Edit Client Modal
    pub client_modal_open: bool,
    pub client_modal_edit_id: Option<String>,
    pub modal_title: String,
    pub modal_client: String,
    pub modal_rate: f64,
    pub modal_billable: bool,
    pub modal_desc: String,
    pub modal_color: String,
    /// Box icon being edited in the modal (base64 PNG), if any.
    pub modal_icon: Option<String>,

    // Manual Entry Modal (from Report view)
    pub manual_modal_open: bool,
    pub manual_modal_card_id: Option<String>,
    /// Client picked in the manual entry modal; `None` shows every project box.
    pub manual_modal_client: Option<String>,

    // Settings & Recovery Modals
    pub settings_modal_open: bool,
    pub archived_modal_open: bool,
    /// Cards selected on the canvas (marquee or Shift/Cmd-click), moved together.
    pub selected_cards: std::collections::HashSet<String>,
    /// Screen-space origin of an in-progress selection box, plus whether it adds to the selection.
    pub marquee: Option<(Pos2, bool)>,

    // ---- Sticky notes board ----
    pub notes: NoteBoard,
    pub notes_selected: std::collections::HashSet<String>,
    pub notes_marquee: Option<(Pos2, bool)>,
    pub editing_note_id: Option<String>,
    pub note_draft: String,
    /// True for the first frame of an edit, so the text field grabs focus once.
    pub note_focus_pending: bool,
    /// The note being edited was just created (discard it if left empty).
    pub editing_note_is_new: bool,
    /// Unsaved note edits; flushed about once a second while typing.
    pub notes_dirty: bool,
    pub last_notes_save: Instant,
    /// Only show notes of this colour key (None = all).
    pub notes_filter: Option<String>,
    /// Colour used for new notes; follows the last colour you picked.
    pub note_color: String,
    pub archived_notes_modal_open: bool,
    /// Notes removed by the last delete, kept so Cmd+Z can bring them back.
    pub deleted_notes_undo: Vec<crate::model::StickyNote>,
    /// Notes copied with Cmd+C / Cmd+X, and the text put on the system clipboard
    /// alongside them (so a paste can tell our copy from text copied elsewhere).
    pub notes_clipboard: Vec<crate::model::StickyNote>,
    pub notes_clipboard_text: String,
    pub last_notes_rect: Rect,
    pub pending_recoveries: Vec<RecoveryItem>,

    // ---- Invoices ----
    pub invoices: Vec<Invoice>,
    /// Invoice open in the editor; `None` shows the list.
    pub open_invoice_id: Option<String>,
    /// Only list invoices with this status (None = all).
    pub invoice_filter: Option<InvoiceStatus>,
    /// Unsaved invoice edits; flushed about once a second while typing.
    pub invoices_dirty: bool,
    last_invoices_save: Instant,
    pub new_invoice: Option<NewInvoiceDraft>,
    pub invoice_confirm: Option<InvoiceConfirm>,
    pub payment_draft: Option<PaymentDraft>,

    // Toast notification
    toast: Option<(String, Instant)>,
    /// When the sync folder was last checked for changes from other Macs
    last_sync_scan: Instant,
    last_checkpoint: Instant,
    last_backup: Instant,
    /// Debounce: last start/pause toggle per card, to swallow accidental double-clicks.
    last_toggle: Option<(String, Instant)>,
}

impl WorkLoggerApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let mut config = load_or_create_local_config();
        install_fonts(&cc.egui_ctx);
        apply_egui_theme(&cc.egui_ctx, config.theme);

        // Older versions kept the data in the sync folder itself. Move to internal
        // storage once: fill it from the folder (which is left exactly as it is).
        let internal = crate::storage::internal_data_dir();
        let set_aside = crate::storage::local_config_dir().join(format!(
            "data-before-internal-storage-{}",
            Local::now().format("%Y%m%d-%H%M%S")
        ));
        let mut startup_notice = None;
        match crate::storage::adopt_internal_storage(&mut config, &internal, &set_aside) {
            Ok(true) => {
                let _ = save_local_config(&config);
                if let Some(folder) = config.sync_dir.clone() {
                    // Only files already on this Mac; the rest follow in the background
                    let mut mirror = Mirror::new(&internal, &config.device_id);
                    let own = mirror.publish(&folder, Downloads::Skip);
                    let others = mirror.fetch(&folder, Downloads::Skip);
                    if let Some(err) = own.error.or(others.error) {
                        startup_notice = Some(format!(
                            "{err}. Your data will appear as soon as the sync folder is reachable."
                        ));
                    }
                }
            }
            Ok(false) => {}
            Err(err) => startup_notice = Some(format!("Couldn't set up local storage: {err}")),
        }

        let storage = StorageManager::new(
            config.data_dir.clone(),
            config.device_id.clone(),
            config.device_name.clone(),
        );
        if let Err(err) = storage.load() {
            startup_notice = Some(format!("Couldn't open the data folder: {err}"));
        }

        let mut engine = WorkEngine::new();
        engine.day = config.day_rule();
        engine.min_session_secs = config.min_session_mins * 60;
        engine.set_cards(storage.cards());
        // Sample boxes only on a brand-new, local-only install. With a sync folder the
        // other Mac's data may still be downloading; never seed junk into it.
        if !storage.has_any_cards() && config.sync_dir.is_none() && config.data_dir == internal {
            engine.seed_starter_cards();
            let _ = storage.commit_cards(&engine.cards);
        }
        engine.apply_events(storage.session_events());

        let notes = NoteBoard::new(storage.notes());
        let invoices = storage.invoices();
        storage.backup_snapshot();

        if let Ok(active_list) = storage.load_local_active_timers() {
            for t in active_list {
                engine.active_timers.insert(t.card_id.clone(), t);
            }
        }
        if let Ok(remote) = storage.load_remote_active_timers() {
            engine.remote_active = remote.cards;
            engine.remote_sessions = remote.sessions;
        }

        let now = Utc::now();
        let pending_recoveries = engine.detect_recovery_items(now, config.recovery_gap_mins);

        let watcher_pair = config
            .sync_dir
            .as_deref()
            .and_then(|dir| crate::storage::start_watcher(dir, cc.egui_ctx.clone()));
        let publisher = MirrorWorker::start(
            "sync-publish",
            Mirror::new(&config.data_dir, &config.device_id),
            cc.egui_ctx.clone(),
            Mirror::publish,
        );
        let fetcher = MirrorWorker::start(
            "sync-fetch",
            Mirror::new(&config.data_dir, &config.device_id),
            cc.egui_ctx.clone(),
            Mirror::fetch,
        );
        let (_watcher, sync_rx) = match watcher_pair {
            Some((w, rx)) => (Some(w), Some(rx)),
            None => (None, None),
        };

        let today = engine.day_of(now);
        let today_str = today.format("%Y-%m-%d").to_string();

        Self {
            report_rounding: config.default_rounding,
            config,
            storage,
            engine,
            _watcher,
            sync_rx,
            publisher,
            fetcher,
            sync_asked: false,
            active_view: ActiveView::Canvas,
            canvas_filter: CanvasFilter::All,
            last_canvas_rect: Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 720.0)),
            viewport_dirty: false,
            last_viewport_save: Instant::now(),
            last_heartbeat_at: now,
            editing_desc_card_id: None,
            editing_desc_draft: String::new(),
            history_drawer_card_id: None,
            history_drawer_last_id: None,
            manual_desc_draft: String::new(),
            manual_dur_draft: "30".to_string(),
            editing_session_id: None,
            editing_session_desc: String::new(),
            editing_session_dur: String::new(),
            editing_session_date: String::new(),
            manual_date_draft: String::new(),
            report_by_memo: false,
            report_range: DateRangePreset::Today,
            report_custom_start: today,
            report_custom_end: today,
            report_custom_start_str: today_str.clone(),
            report_custom_end_str: today_str,
            report_client_filter: None,
            report_billable_filter: BillableFilter::All,
            client_modal_open: false,
            client_modal_edit_id: None,
            modal_title: String::new(),
            modal_client: String::new(),
            modal_rate: 85.0,
            modal_billable: true,
            modal_desc: String::new(),
            modal_color: "#22c55e".to_string(),
            modal_icon: None,
            manual_modal_open: false,
            manual_modal_card_id: None,
            manual_modal_client: None,
            settings_modal_open: false,
            archived_modal_open: false,
            selected_cards: Default::default(),
            marquee: None,
            notes,
            notes_selected: Default::default(),
            notes_marquee: None,
            editing_note_id: None,
            note_draft: String::new(),
            note_focus_pending: false,
            editing_note_is_new: false,
            notes_dirty: false,
            last_notes_save: Instant::now(),
            notes_filter: None,
            note_color: "yellow".to_string(),
            archived_notes_modal_open: false,
            deleted_notes_undo: Vec::new(),
            notes_clipboard: Vec::new(),
            notes_clipboard_text: String::new(),
            last_notes_rect: Rect::from_min_size(Pos2::ZERO, Vec2::new(1200.0, 720.0)),
            pending_recoveries,
            invoices,
            open_invoice_id: None,
            invoice_filter: None,
            invoices_dirty: false,
            last_invoices_save: Instant::now(),
            new_invoice: None,
            invoice_confirm: None,
            payment_draft: None,
            toast: startup_notice.map(|m| (m, Instant::now())),
            // First pass right after startup
            last_sync_scan: Instant::now()
                .checked_sub(SYNC_EVERY)
                .unwrap_or_else(Instant::now),
            // First checkpoint right after startup
            last_checkpoint: Instant::now()
                .checked_sub(CHECKPOINT_EVERY)
                .unwrap_or_else(Instant::now),
            last_backup: Instant::now(),
            last_toggle: None,
        }
    }

    pub fn pan(&self) -> Vec2 {
        Vec2::new(self.config.pan_x, self.config.pan_y)
    }

    pub fn zoom_around_point(&mut self, target_zoom: f32, screen_focus: Pos2, canvas_rect: Rect) {
        let next_zoom = clamp_zoom(target_zoom);
        let rel = screen_focus - canvas_rect.min;
        let world_x = (rel.x - self.config.pan_x) / self.config.zoom;
        let world_y = (rel.y - self.config.pan_y) / self.config.zoom;
        self.config.zoom = next_zoom;
        self.config.pan_x = rel.x - world_x * next_zoom;
        self.config.pan_y = rel.y - world_y * next_zoom;
        self.viewport_dirty = true;
    }

    pub fn fit_canvas_to_cards(&mut self) {
        let visible: Vec<_> = self.engine.cards.iter().filter(|c| !c.archived).collect();
        if visible.is_empty() {
            self.config.zoom = 1.0;
            self.config.pan_x = 0.0;
            self.config.pan_y = 0.0;
            self.save_config();
            return;
        }
        let min_x = visible.iter().map(|c| c.x).fold(f32::INFINITY, f32::min);
        let min_y = visible.iter().map(|c| c.y).fold(f32::INFINITY, f32::min);
        let max_x = visible
            .iter()
            .map(|c| c.x + CARD_WORLD_WIDTH)
            .fold(f32::NEG_INFINITY, f32::max);
        let max_y = visible
            .iter()
            .map(|c| c.y + 312.0)
            .fold(f32::NEG_INFINITY, f32::max);

        let content_w = (max_x - min_x).max(CARD_WORLD_WIDTH);
        let content_h = (max_y - min_y).max(304.0);
        let pad = 44.0;
        let avail_w = (self.last_canvas_rect.width() - pad * 2.0).max(200.0);
        let avail_h = (self.last_canvas_rect.height() - pad * 2.0 - 40.0).max(200.0);

        let zoom = (avail_w / content_w).min(avail_h / content_h).clamp(0.4, 1.15);
        self.config.zoom = zoom;
        self.config.pan_x = (self.last_canvas_rect.width() - content_w * zoom) * 0.5 - min_x * zoom;
        self.config.pan_y =
            (self.last_canvas_rect.height() - 32.0 - content_h * zoom) * 0.5 - min_y * zoom;
        self.save_config();
    }

    pub fn tidy_canvas_layout(&mut self) {
        let active_indices: Vec<usize> = self
            .engine
            .cards
            .iter()
            .enumerate()
            .filter(|(_, c)| !c.archived)
            .map(|(idx, _)| idx)
            .collect();
        if active_indices.is_empty() {
            return;
        }
        let cols = ((active_indices.len() as f32).sqrt().ceil() as usize).clamp(2, 4);
        let now = Utc::now();
        for (pos, idx) in active_indices.into_iter().enumerate() {
            let col = pos % cols;
            let row = pos / cols;
            let card = &mut self.engine.cards[idx];
            card.x = 40.0 + col as f32 * 348.0;
            card.y = 40.0 + row as f32 * 336.0;
            card.updated_at = now;
        }
        self.save_workspace();
        self.fit_canvas_to_cards();
        self.show_toast("Tidied & centered canvas layout");
    }

    pub fn show_toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    pub fn save_config(&self) {
        let _ = save_local_config(&self.config);
    }

    /// Records box changes in this Mac's sync log.
    pub fn save_workspace(&mut self) {
        if let Err(err) = self.storage.commit_cards(&self.engine.cards) {
            self.show_toast(format!("Couldn't save boxes: {err}"));
        }
    }

    /// Records note changes in this Mac's sync log.
    pub fn save_notes(&mut self) {
        if let Err(err) = self.storage.commit_notes(&self.notes.notes) {
            self.show_toast(format!("Couldn't save notes: {err}"));
        }
        self.notes_dirty = false;
        self.last_notes_save = Instant::now();
    }

    // ---------------------------------------------------------------- invoices

    /// Records invoice changes in this Mac's sync log.
    pub fn save_invoices(&mut self) {
        if let Err(err) = self.storage.commit_invoices(&self.invoices) {
            self.show_toast(format!("Couldn't save invoices: {err}"));
        }
        self.invoices_dirty = false;
        self.last_invoices_save = Instant::now();
    }

    /// An invoice was edited: it's saved once typing pauses.
    pub fn invoice_edited(&mut self) {
        if !self.invoices_dirty {
            self.last_invoices_save = Instant::now();
        }
        self.invoices_dirty = true;
    }

    pub fn invoice(&self, id: &str) -> Option<&Invoice> {
        self.invoices.iter().find(|i| i.id == id)
    }

    /// Opens the "New invoice" dialog. Without a period it proposes the half
    /// month that last ended (1–15, or 16–end), the usual billing rhythm.
    pub fn open_new_invoice(&mut self, client: Option<String>, period: Option<(NaiveDate, NaiveDate)>) {
        // So the dialog knows how much time is still on open timers
        self.checkpoint_sessions();
        let today = self.today();
        let (start, end) = period.unwrap_or_else(|| {
            if today.day() >= 16 {
                (today.with_day(1).unwrap_or(today), today.with_day(15).unwrap_or(today))
            } else {
                let last_month_end = today.with_day(1).unwrap_or(today) - chrono::Duration::days(1);
                (last_month_end.with_day(16).unwrap_or(last_month_end), last_month_end)
            }
        });
        let clients = self.engine.unique_clients();
        // The client billed last time, unless one was asked for
        let client = client
            .filter(|c| clients.contains(c))
            .or_else(|| {
                self.invoices
                    .iter()
                    .max_by_key(|i| i.created_at)
                    .map(|i| i.client.clone())
                    .filter(|c| clients.contains(c))
            })
            .or_else(|| {
                self.engine
                    .cards
                    .iter()
                    .find(|c| c.billable && !c.archived)
                    .map(|c| c.client.clone())
            })
            .or_else(|| clients.first().cloned())
            .unwrap_or_default();
        self.new_invoice = Some(NewInvoiceDraft {
            client,
            start: start.format("%Y-%m-%d").to_string(),
            end: end.format("%Y-%m-%d").to_string(),
            rounding: self.config.invoice_rounding,
            include_non_billable: false,
            include_invoiced: false,
        });
    }

    /// The rows the dialog's choices would give, with the period they cover.
    pub fn preview_new_invoice(
        &self,
        draft: &NewInvoiceDraft,
    ) -> Option<(NaiveDate, NaiveDate, crate::invoice::BuiltLines)> {
        let today = self.today();
        let start = crate::model::parse_date_loose(&draft.start, today)?;
        let end = crate::model::parse_date_loose(&draft.end, today)?;
        if end < start {
            return None;
        }
        let taken: std::collections::HashSet<String> = if draft.include_invoiced {
            Default::default()
        } else {
            crate::invoice::invoiced_sessions(&self.invoices, None)
                .into_keys()
                .collect()
        };
        let built = crate::invoice::build_lines(
            &self.engine,
            &crate::invoice::LineSource {
                client: &draft.client,
                start,
                end,
                rounding: draft.rounding,
                include_non_billable: draft.include_non_billable,
                skip: &taken,
            },
        );
        Some((start, end, built))
    }

    /// Creates the invoice the dialog describes and opens it for editing.
    pub fn create_invoice(&mut self) {
        let Some(draft) = self.new_invoice.clone() else {
            return;
        };
        // Time still on a running timer becomes part of the log first
        self.checkpoint_sessions();
        let Some((start, end, built)) = self.preview_new_invoice(&draft) else {
            return;
        };
        // "From" and the notes carry over from the last invoice
        let last = self.invoices.iter().max_by_key(|i| i.created_at);
        let from = last.map(|i| i.from.clone()).unwrap_or_default();
        let notes = last.map(|i| i.notes.clone()).unwrap_or_default();
        let inv = crate::invoice::new_invoice(
            &self.invoices,
            &draft.client,
            &from,
            &notes,
            &self.config.currency_symbol,
            start,
            end,
            draft.rounding,
            built,
            self.today(),
            Utc::now(),
        );
        if self.config.invoice_rounding != draft.rounding {
            self.config.invoice_rounding = draft.rounding;
            self.save_config();
        }
        self.show_toast(format!(
            "Created {} with {} rows",
            inv.number,
            inv.lines.len()
        ));
        self.open_invoice_id = Some(inv.id.clone());
        self.invoices.push(inv);
        self.new_invoice = None;
        self.active_view = ActiveView::Invoices;
        self.save_invoices();
    }

    /// Draft → Sent → Paid. Sent and paid invoices are locked; setting one back
    /// to draft unlocks it.
    pub fn set_invoice_status(&mut self, id: &str, status: InvoiceStatus) {
        let today = self.today();
        let Some(inv) = self.invoices.iter_mut().find(|i| i.id == id) else {
            return;
        };
        inv.status = status;
        match status {
            InvoiceStatus::Draft => {}
            InvoiceStatus::Sent => {
                inv.sent_on = Some(today);
                inv.paid_on = None;
                // Payments recorded before it was unlocked still count
                crate::invoice::settle(inv);
            }
            InvoiceStatus::Paid => {
                inv.sent_on = inv.sent_on.or(Some(today));
                crate::invoice::pay_in_full(inv, today);
            }
        }
        inv.updated_at = Utc::now();
        let status = inv.status;
        let number = inv.number.clone();
        self.save_invoices();
        self.show_toast(match status {
            InvoiceStatus::Draft => format!("{number} unlocked for editing"),
            InvoiceStatus::Sent => format!("{number} marked as sent and locked"),
            InvoiceStatus::Paid => format!("{number} marked as paid"),
        });
    }

    /// Opens the "Record payment" dialog: for the invoice given, or else for the
    /// client whose unpaid invoice is the oldest.
    pub fn open_record_payment(&mut self, invoice_id: Option<&str>) {
        self.save_invoices();
        let from = invoice_id.and_then(|id| self.invoice(id)).filter(|i| i.awaiting_payment());
        let (client, first, amount) = match from {
            Some(inv) => (
                inv.client.clone(),
                Some(inv.id.clone()),
                crate::invoice::format_money(inv.balance()),
            ),
            None => {
                let oldest = self
                    .invoices
                    .iter()
                    .filter(|i| i.awaiting_payment())
                    .min_by_key(|i| (i.issued_on, i.period_start, i.created_at));
                let Some(oldest) = oldest else {
                    self.show_toast("No sent invoice is waiting for payment");
                    return;
                };
                (oldest.client.clone(), None, String::new())
            }
        };
        self.payment_draft = Some(PaymentDraft {
            client,
            first,
            date: self.today().format("%Y-%m-%d").to_string(),
            amount,
            note: String::new(),
        });
    }

    /// Records the payment the dialog describes.
    pub fn record_payment(&mut self) {
        let Some(draft) = self.payment_draft.clone() else {
            return;
        };
        let today = self.today();
        let (Some(date), Some(amount)) = (
            crate::model::parse_date_loose(&draft.date, today),
            crate::invoice::parse_money(&draft.amount),
        ) else {
            return;
        };
        let (applied, left) = crate::invoice::record_payment(
            &mut self.invoices,
            &draft.client,
            draft.first.as_deref(),
            date,
            amount,
            &draft.note,
            Utc::now(),
        );
        if applied.is_empty() {
            return;
        }
        self.payment_draft = None;
        self.save_invoices();
        let curr = self.config.currency_symbol.trim().to_string();
        let money = |v: f64| format!("{curr}{}", crate::invoice::format_money(v));
        let paid_off = applied
            .iter()
            .filter(|a| self.invoice(&a.invoice_id).is_some_and(|i| i.status == InvoiceStatus::Paid))
            .count();
        let recorded: f64 = applied.iter().map(|a| a.amount).sum();
        let mut text = if applied.len() == 1 {
            let number = self.invoice(&applied[0].invoice_id).map(|i| i.number.clone()).unwrap_or_default();
            format!("Recorded {} on {number}", money(recorded))
        } else {
            format!("Recorded {} across {} invoices", money(recorded), applied.len())
        };
        if paid_off > 0 {
            text.push_str(&format!(", {paid_off} now paid in full"));
        }
        if left > 0.0 {
            text.push_str(&format!(". {} was more than is owed and is not recorded", money(left)));
        }
        self.show_toast(text);
    }

    /// Takes a recorded payment back.
    pub fn remove_payment(&mut self, id: &str, payment_id: &str) {
        let Some(inv) = self.invoices.iter_mut().find(|i| i.id == id) else {
            return;
        };
        crate::invoice::remove_payment(inv, payment_id);
        inv.updated_at = Utc::now();
        self.save_invoices();
        self.show_toast("Payment removed");
    }

    /// Deletes a draft. Sent and paid invoices are kept until unlocked.
    pub fn delete_invoice(&mut self, id: &str) {
        let Some(inv) = self.invoice(id).cloned() else {
            return;
        };
        if inv.locked() {
            self.show_toast("Unlock the invoice before deleting it");
            return;
        }
        if !inv.payments.is_empty() {
            self.show_toast("This invoice has payments recorded. Remove them before deleting it");
            return;
        }
        self.save_invoices();
        if let Err(err) = self.storage.delete_invoices(&[id.to_string()]) {
            self.show_toast(format!("Couldn't delete: {err}"));
            return;
        }
        self.invoices.retain(|i| i.id != id);
        if self.open_invoice_id.as_deref() == Some(id) {
            self.open_invoice_id = None;
        }
        self.show_toast(format!("Deleted draft {}", inv.number));
    }

    /// Replaces a draft's rows with fresh ones from the log (same client, period
    /// and rounding). Rows typed by hand are kept.
    pub fn rebuild_invoice(&mut self, id: &str) {
        self.checkpoint_sessions();
        let Some(inv) = self.invoice(id).cloned() else {
            return;
        };
        if inv.locked() {
            return;
        }
        let taken: std::collections::HashSet<String> =
            crate::invoice::invoiced_sessions(&self.invoices, Some(id))
                .into_keys()
                .collect();
        let built = crate::invoice::build_lines(
            &self.engine,
            &crate::invoice::LineSource {
                client: &inv.client,
                start: inv.period_start,
                end: inv.period_end,
                rounding: inv.rounding,
                include_non_billable: false,
                skip: &taken,
            },
        );
        let mut lines = built.lines;
        lines.extend(inv.lines.iter().filter(|l| l.session_ids.is_empty()).cloned());
        let count = lines.len();
        if let Some(inv) = self.invoices.iter_mut().find(|i| i.id == id) {
            inv.lines = lines;
            crate::invoice::sort_lines(inv);
        }
        self.save_invoices();
        self.show_toast(format!("Rebuilt from the log: {count} rows"));
    }

    pub fn export_invoice_pdf(&mut self, id: &str) {
        let Some(inv) = self.invoice(id).cloned() else {
            return;
        };
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("{}.pdf", crate::invoice::file_stem(&inv)))
            .add_filter("PDF", &["pdf"])
            .save_file()
        else {
            return;
        };
        match std::fs::write(&path, crate::pdf::invoice_pdf(&inv)) {
            Ok(()) => self.show_toast(format!(
                "Saved {}",
                path.file_name().and_then(|s| s.to_str()).unwrap_or("PDF")
            )),
            Err(err) => self.show_toast(format!("Couldn't save the PDF: {err}")),
        }
    }

    pub fn export_invoice_csv(&mut self, id: &str) {
        let Some(inv) = self.invoice(id).cloned() else {
            return;
        };
        let Some(path) = rfd::FileDialog::new()
            .set_file_name(format!("{}.csv", crate::invoice::file_stem(&inv)))
            .add_filter("CSV", &["csv"])
            .save_file()
        else {
            return;
        };
        match crate::export::export_invoice_csv(&path, &inv) {
            Ok(()) => self.show_toast(format!(
                "Saved {}",
                path.file_name().and_then(|s| s.to_str()).unwrap_or("CSV")
            )),
            Err(err) => self.show_toast(format!("CSV export failed: {err}")),
        }
    }

    /// Removes notes everywhere. Deleting is always explicit, never inferred.
    fn delete_notes_synced(&mut self, ids: &[String]) {
        if let Err(err) = self.storage.delete_notes(ids) {
            self.show_toast(format!("Couldn't delete: {err}"));
        }
    }

    /// Live-updates the edited note's text and saves at most about once a second,
    /// so nothing typed is lost even if the app is closed mid-edit.
    pub fn note_draft_changed(&mut self) {
        if let Some(id) = self.editing_note_id.clone() {
            if self.notes.set_text(&id, &self.note_draft) {
                self.notes_dirty = true;
            }
        }
        if self.notes_dirty && self.last_notes_save.elapsed() > Duration::from_millis(900) {
            self.save_notes();
        }
    }

    /// Adds a note with its top-left near `world` and opens it for typing.
    pub fn add_note_at(&mut self, world: Pos2) {
        self.commit_note_edit();
        let color = self
            .notes_filter
            .clone()
            .unwrap_or_else(|| self.note_color.clone());
        let id = self.notes.add(world.x, world.y, &color);
        self.notes_selected.clear();
        self.notes_selected.insert(id.clone());
        self.editing_note_id = Some(id);
        self.editing_note_is_new = true;
        self.note_draft.clear();
        self.note_focus_pending = true;
        self.save_notes();
    }

    /// World point at the centre of the notes board view.
    pub fn notes_view_center(&self) -> Pos2 {
        let r = self.last_notes_rect;
        Pos2::new(
            (r.width() * 0.5 - self.config.notes_pan_x) / self.config.notes_zoom,
            (r.height() * 0.5 - self.config.notes_pan_y) / self.config.notes_zoom,
        )
    }

    pub fn quick_add_note(&mut self) {
        let c = self.notes_view_center();
        let half = crate::notes::NOTE_DEFAULT_SIZE * 0.5;
        self.add_note_at(Pos2::new(c.x - half, c.y - half));
    }

    pub fn start_note_edit(&mut self, id: &str) {
        self.commit_note_edit();
        if let Some(n) = self.notes.get(id) {
            self.note_draft = n.text.clone();
            self.editing_note_id = Some(id.to_string());
            self.editing_note_is_new = false;
            self.note_focus_pending = true;
            self.notes.bring_to_front(id);
        }
    }

    /// Saves the note being edited. A brand-new note left empty is discarded.
    pub fn commit_note_edit(&mut self) {
        let Some(id) = self.editing_note_id.take() else {
            return;
        };
        self.note_focus_pending = false;
        let draft = std::mem::take(&mut self.note_draft);
        let draft = draft.trim_end().to_string();
        let is_new = std::mem::take(&mut self.editing_note_is_new);
        if draft.trim().is_empty() && is_new {
            self.notes.delete(&[id.clone()]);
            self.notes_selected.remove(&id);
            self.delete_notes_synced(&[id]);
        } else if self.notes.set_text(&id, &draft) || self.notes_dirty {
            self.save_notes();
        }
    }

    /// Selected notes, top-to-bottom then left-to-right.
    fn selected_notes_sorted(&self) -> Vec<crate::model::StickyNote> {
        let mut list: Vec<crate::model::StickyNote> = self
            .notes
            .active()
            .filter(|n| self.notes_selected.contains(&n.id))
            .cloned()
            .collect();
        list.sort_by(|a, b| a.y.total_cmp(&b.y).then(a.x.total_cmp(&b.x)));
        list
    }

    fn select_new_notes(&mut self, ids: Vec<String>, verb: &str) {
        let n = ids.len();
        if n == 0 {
            return;
        }
        self.notes_selected = ids.into_iter().collect();
        self.save_notes();
        self.show_toast(if n == 1 {
            format!("{verb} 1 note")
        } else {
            format!("{verb} {n} notes")
        });
    }

    /// Copies the selected notes; returns their text for the system clipboard.
    pub fn copy_selected_notes(&mut self) -> Option<String> {
        self.commit_note_edit();
        let notes = self.selected_notes_sorted();
        if notes.is_empty() {
            return None;
        }
        let text = notes
            .iter()
            .map(|n| n.text.trim())
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        self.notes_clipboard = notes;
        self.notes_clipboard_text = text.clone();
        Some(text)
    }

    /// Pastes copied notes beside the originals. Text copied from somewhere else
    /// (clipboard no longer matches our copy) becomes a new note instead.
    pub fn paste_notes(&mut self, clipboard_text: Option<&str>) {
        self.commit_note_edit();
        let ours = !self.notes_clipboard.is_empty()
            && clipboard_text.is_none_or(|t| t == self.notes_clipboard_text);
        if ours {
            let src = self.notes_clipboard.clone();
            let ids = self.notes.duplicate(&src);
            self.select_new_notes(ids, "Pasted");
        } else if let Some(text) = clipboard_text.map(str::trim).filter(|t| !t.is_empty()) {
            let c = self.notes_view_center();
            let half = crate::notes::NOTE_DEFAULT_SIZE * 0.5;
            let color = self
                .notes_filter
                .clone()
                .unwrap_or_else(|| self.note_color.clone());
            let id = self.notes.add(c.x - half, c.y - half, &color);
            self.notes.set_text(&id, text);
            self.select_new_notes(vec![id], "Pasted");
        }
    }

    pub fn duplicate_selected_notes(&mut self) {
        self.commit_note_edit();
        let src = self.selected_notes_sorted();
        let ids = self.notes.duplicate(&src);
        self.select_new_notes(ids, "Duplicated");
    }

    pub fn archive_selected_notes(&mut self) {
        self.commit_note_edit();
        let ids: Vec<String> = self.notes_selected.drain().collect();
        let n = self.notes.archive(&ids);
        if n > 0 {
            self.save_notes();
            self.show_toast(if n == 1 {
                "Archived 1 note".to_string()
            } else {
                format!("Archived {n} notes")
            });
        }
    }

    pub fn delete_selected_notes(&mut self) {
        self.commit_note_edit();
        let ids: Vec<String> = self.notes_selected.drain().collect();
        let removed = self.notes.delete(&ids);
        if !removed.is_empty() {
            let n = removed.len();
            let gone: Vec<String> = removed.iter().map(|n| n.id.clone()).collect();
            self.deleted_notes_undo = removed;
            self.delete_notes_synced(&gone);
            self.show_toast(if n == 1 {
                "Deleted 1 note  ·  Cmd+Z to undo".to_string()
            } else {
                format!("Deleted {n} notes  ·  Cmd+Z to undo")
            });
        }
    }

    pub fn undo_delete_notes(&mut self) {
        if self.deleted_notes_undo.is_empty() {
            return;
        }
        let restored = std::mem::take(&mut self.deleted_notes_undo);
        let n = restored.len();
        self.notes_selected = restored
            .iter()
            .filter(|n| !n.archived)
            .map(|n| n.id.clone())
            .collect();
        self.notes.reinsert(restored);
        self.save_notes();
        self.show_toast(if n == 1 {
            "Restored 1 note".to_string()
        } else {
            format!("Restored {n} notes")
        });
    }

    pub fn recolor_selected_notes(&mut self, color: &str) {
        let ids: Vec<String> = self.notes_selected.iter().cloned().collect();
        self.note_color = color.to_string();
        if self.notes.set_color(&ids, color) > 0 {
            self.save_notes();
        }
    }

    pub fn restore_note(&mut self, id: &str) {
        if self.notes.restore(id) {
            self.save_notes();
            self.show_toast("Restored note to the board");
        }
    }

    pub fn delete_note_forever(&mut self, id: &str) {
        if !self.notes.delete(&[id.to_string()]).is_empty() {
            self.delete_notes_synced(&[id.to_string()]);
            self.show_toast("Deleted note permanently");
        }
    }

    pub fn save_active_timers(&self) {
        let list: Vec<_> = self.engine.active_timers.values().cloned().collect();
        let _ = self.storage.save_active_timers(&list);
    }

    /// Writes open sessions' time so far into the permanent session log (see
    /// `WorkEngine::checkpoint_events`). Skipped while an interrupted-timer prompt
    /// is waiting, so time the Mac was asleep or off is never logged unasked.
    pub fn checkpoint_sessions(&mut self) {
        self.last_checkpoint = Instant::now();
        self.roll_over_days();
        if !self.pending_recoveries.is_empty() {
            return;
        }
        let events = self
            .engine
            .checkpoint_events(&self.config.device_id, Utc::now());
        if events.is_empty() {
            return;
        }
        for ev in &events {
            let _ = self.storage.append_session_event(ev);
        }
        self.save_active_timers();
    }

    /// Splits running sessions at the day boundary once they have run past it, so
    /// each day's time is logged on its own day. Timers waiting on an
    /// interrupted-timer prompt are settled by that prompt instead.
    fn roll_over_days(&mut self) {
        if self.engine.running_count() == 0 {
            return;
        }
        let waiting: std::collections::HashSet<String> = self
            .pending_recoveries
            .iter()
            .map(|i| i.card_id.clone())
            .collect();
        let Some(events) =
            self.engine
                .roll_over_days(&self.config.device_id, Utc::now(), &waiting)
        else {
            return;
        };
        for ev in &events {
            let _ = self.storage.append_session_event(ev);
        }
        self.save_active_timers();
    }

    /// Takes the day rule and the minimum session length from the settings.
    pub fn apply_time_rules(&mut self) {
        self.engine.day = self.config.day_rule();
        self.engine.min_session_secs = self.config.min_session_mins * 60;
    }

    /// Today, by the day rule in the settings.
    pub fn today(&self) -> NaiveDate {
        self.engine.day_of(Utc::now())
    }

    /// " · under 10 min, not counted" when a tracked session this short is left out.
    fn too_short_note(&self, secs: u64, continued: bool) -> Option<String> {
        let min = self.engine.min_session_secs;
        (secs > 0 && secs < min && !continued)
            .then(|| format!("under {} min, not counted", min / 60))
    }

    /// Name of the Mac whose running timer makes this box read-only here. A box
    /// with a timer running on this Mac too is never locked, so it can be paused.
    pub fn card_locked_by(&self, card_id: &str) -> Option<&str> {
        if self.engine.is_card_running(card_id) {
            return None;
        }
        self.engine.remote_active.get(card_id).map(String::as_str)
    }

    /// True (after telling the user) if the box is read-only right now.
    fn refuse_if_locked(&mut self, card_id: &str) -> bool {
        let Some(device) = self.card_locked_by(card_id).map(str::to_string) else {
            return false;
        };
        self.show_toast(format!(
            "Locked: this box's timer is running on {device}. It unlocks when that timer stops."
        ));
        true
    }

    pub fn toggle_card_timer(&mut self, card_id: &str) {
        if self.refuse_if_locked(card_id) {
            return;
        }
        if let Some((last_id, at)) = &self.last_toggle {
            if last_id == card_id && at.elapsed() < Duration::from_millis(500) {
                return;
            }
        }
        self.last_toggle = Some((card_id.to_string(), Instant::now()));
        self.roll_over_days();
        let now = Utc::now();
        if self.engine.resume_starts_new_day(card_id, now) {
            // Yesterday's paused time stays on yesterday; today gets a fresh session
            self.commit_card_active_session(card_id);
        }
        let now_running = self.engine.toggle_timer(card_id, now);
        self.last_heartbeat_at = now;
        self.save_active_timers();
        if !now_running {
            self.checkpoint_sessions();
        }

        let title = self
            .engine
            .cards
            .iter()
            .find(|c| c.id == card_id)
            .map(|c| c.title.clone())
            .unwrap_or_default();
        self.show_toast(if now_running {
            format!("Started \"{title}\"")
        } else {
            format!("Paused \"{title}\"")
        });
    }

    pub fn pause_all_timers(&mut self) {
        self.roll_over_days();
        let now = Utc::now();
        let n = self.engine.pause_all(now);
        self.save_active_timers();
        self.checkpoint_sessions();
        if n > 0 {
            self.show_toast(format!("Paused {n} running timer(s)"));
        }
    }

    pub fn fix_card_typo(&mut self, card_id: &str, new_desc: String) {
        if self.refuse_if_locked(card_id) {
            return;
        }
        let cleaned = new_desc.trim().to_string();
        if cleaned.is_empty() {
            return;
        }
        self.engine.fix_description_typo(card_id, cleaned, Utc::now());
        self.save_workspace();
        self.save_active_timers();
        self.checkpoint_sessions();
        self.show_toast("Updated memo");
    }

    pub fn switch_card_task(&mut self, card_id: &str, new_desc: String) {
        if self.refuse_if_locked(card_id) {
            return;
        }
        self.roll_over_days();
        let now = Utc::now();
        let cleaned = new_desc.trim().to_string();
        let prev_secs = self.engine.current_session_secs(card_id, now);
        let short = self.engine.active_timers.get(card_id).and_then(|t| {
            self.too_short_note(prev_secs, t.continued)
        });
        if let Some(ev) =
            self.engine
                .switch_task(card_id, cleaned, &self.config.device_id, now)
        {
            let _ = self.storage.append_session_event(&ev);
        }
        self.last_heartbeat_at = now;
        self.save_workspace();
        self.save_active_timers();
        if let Some(note) = short {
            self.show_toast(format!("{} was {note} → New session started", format_hms(prev_secs)));
        } else if prev_secs > 0 {
            self.show_toast(format!(
                "Logged {} → New session started",
                format_hms(prev_secs)
            ));
        } else {
            self.show_toast("Started new session");
        }
    }

    /// Ends the box's open session, running or paused: its time goes to history
    /// and the counter returns to zero, so the next start is a new session.
    pub fn stop_card_timer(&mut self, card_id: &str) {
        // An interrupted-timer prompt decides how much of this session counts
        if self.pending_recoveries.iter().any(|i| i.card_id == card_id) {
            return;
        }
        self.roll_over_days();
        let Some(timer) = self.engine.active_timers.get(card_id).cloned() else {
            return;
        };
        let now = Utc::now();
        let secs = timer.elapsed_secs(now);
        let earlier = self.engine.sessions.get(&timer.session_id).cloned();
        if let Some(ev) = self
            .engine
            .commit_active_timer(card_id, &self.config.device_id, now)
        {
            if let Err(err) = self.storage.append_session_event(&ev) {
                // Not saved: keep the session open rather than lose its time
                match earlier {
                    Some(rec) => self.engine.sessions.insert(rec.id.clone(), rec),
                    None => self.engine.sessions.remove(&timer.session_id),
                };
                self.engine.active_timers.insert(card_id.to_string(), timer);
                self.show_toast(format!("Couldn't save the session, timer kept: {err}"));
                return;
            }
        }
        self.last_heartbeat_at = now;
        self.save_active_timers();
        self.show_toast(match self.too_short_note(secs, timer.continued) {
            Some(note) => format!("Stopped · {} was {note}", format_hms(secs)),
            None if secs > 0 => format!("Stopped · {} logged", format_hms(secs)),
            None => "Stopped".to_string(),
        });
        // Publish right away so the box unlocks on the other Mac
        self.sync_now();
    }

    pub fn commit_card_active_session(&mut self, card_id: &str) {
        self.roll_over_days();
        let now = Utc::now();
        if let Some(ev) = self
            .engine
            .commit_active_timer(card_id, &self.config.device_id, now)
        {
            let _ = self.storage.append_session_event(&ev);
            self.save_active_timers();
            self.show_toast("Logged session to history");
        }
    }

    /// Adds time worked away from the timer, on `date` (today when `None`).
    pub fn add_manual_session(
        &mut self,
        card_id: &str,
        description: String,
        mins: u64,
        date: Option<NaiveDate>,
    ) {
        let ev = self.engine.add_manual_session(
            card_id,
            description,
            mins,
            date,
            &self.config.device_id,
            Utc::now(),
        );
        let _ = self.storage.append_session_event(&ev);
        self.show_toast(match date.filter(|d| *d != self.today()) {
            Some(d) => format!("Added {mins}m manual session on {}", d.format("%b %d")),
            None => format!("Added {mins}m manual session"),
        });
    }

    /// The day typed into a date field: `Ok(None)` when left empty (today),
    /// `Err` when it can't be read as a date.
    pub fn typed_date(&self, text: &str) -> Result<Option<NaiveDate>, ()> {
        if text.trim().is_empty() {
            return Ok(None);
        }
        crate::model::parse_date_loose(text, self.today())
            .map(Some)
            .ok_or(())
    }

    pub fn update_session(
        &mut self,
        session_id: &str,
        description: String,
        duration_secs: u64,
        date: Option<NaiveDate>,
    ) {
        if let Some(ev) =
            self.engine
                .update_session(session_id, description, duration_secs, date, Utc::now())
        {
            let _ = self.storage.append_session_event(&ev);
            self.show_toast("Updated session");
        }
    }

    pub fn delete_session(&mut self, session_id: &str) {
        if let Some(ev) = self.engine.delete_session(session_id, Utc::now()) {
            let _ = self.storage.append_session_event(&ev);
            self.show_toast("Deleted session");
        }
    }

    /// One-click duplicate: copies settings into a new independent card (new id,
    /// unique title, no sessions/timer) placed where it doesn't overlap anything.
    /// Align or distribute the selected canvas cards, then save.
    pub fn arrange_selected(&mut self, op: ArrangeOp) {
        let ids: Vec<String> = self.selected_cards.iter().cloned().collect();
        if self.engine.arrange_cards(
            &ids,
            op,
            CARD_WORLD_WIDTH,
            CARD_WORLD_HEIGHT_NORMAL,
            32.0,
        ) {
            self.save_workspace();
        }
    }

    pub fn duplicate_card(&mut self, card_id: &str) {
        let snap = self.config.snap_to_grid.then_some(20.0);
        if let Some(card) = self.engine.duplicate_card(
            card_id,
            CARD_WORLD_WIDTH,
            CARD_WORLD_HEIGHT_NORMAL,
            snap,
        ) {
            self.save_workspace();
            self.show_toast(format!("Duplicated as \"{}\"", card.title));
        }
    }

    /// Starts a fresh session on `card_id` using `description` (e.g. continuing a past
    /// session from history). Any current session with time on it is logged first, so
    /// nothing is lost or merged; logged sessions stay append-only for safe sync.
    pub fn continue_with_description(&mut self, card_id: &str, description: String) {
        if self.refuse_if_locked(card_id) {
            return;
        }
        let desc = description.trim().to_string();
        let now = Utc::now();
        let running = self.engine.is_card_running(card_id);
        let current_secs = self.engine.current_session_secs(card_id, now);
        let current_desc = self
            .engine
            .cards
            .iter()
            .find(|c| c.id == card_id)
            .map(|c| c.current_desc.trim().to_string())
            .unwrap_or_default();

        if running && current_desc == desc {
            self.show_toast("Already running this task");
            return;
        }
        if !running && current_secs > 0 && current_desc == desc {
            // Same task is paused: just resume it instead of splitting
            self.toggle_card_timer(card_id);
            return;
        }
        if current_secs > 0 {
            // Logs the current session and starts a new running one with `desc`
            self.switch_card_task(card_id, desc);
            return;
        }
        if !desc.is_empty() {
            self.engine.fix_description_typo(card_id, desc, now);
            self.save_workspace();
        }
        if !running {
            self.toggle_card_timer(card_id);
        }
    }

    /// Brings an archived card back to the canvas (old spot, or nearest free one).
    pub fn restore_card(&mut self, card_id: &str) {
        let snap = self.config.snap_to_grid.then_some(20.0);
        if let Some(card) = self.engine.restore_card(
            card_id,
            CARD_WORLD_WIDTH,
            CARD_WORLD_HEIGHT_NORMAL,
            snap,
        ) {
            self.save_workspace();
            self.show_toast(format!("Restored \"{}\"", card.title));
        }
    }

    pub fn archive_card(&mut self, card_id: &str) {
        if self.refuse_if_locked(card_id) {
            return;
        }
        let now = Utc::now();
        if let Some(ev) = self
            .engine
            .commit_active_timer(card_id, &self.config.device_id, now)
        {
            let _ = self.storage.append_session_event(&ev);
        }
        let mut archived_title = String::new();
        if let Some(card) = self.engine.cards.iter_mut().find(|c| c.id == card_id) {
            card.archived = true;
            card.updated_at = now;
            archived_title = card.title.clone();
        }
        if self.history_drawer_card_id.as_deref() == Some(card_id) {
            self.history_drawer_card_id = None;
        }
        self.save_workspace();
        self.save_active_timers();
        self.show_toast(format!(
            "Archived \"{archived_title}\" (billing history preserved)"
        ));
    }

    pub fn open_new_client_modal(&mut self) {
        self.client_modal_open = true;
        self.client_modal_edit_id = None;
        self.modal_title.clear();
        self.modal_client.clear();
        self.modal_rate = 85.0;
        self.modal_billable = true;
        self.modal_desc.clear();
        self.modal_color = "#22c55e".to_string();
        self.modal_icon = None;
    }

    pub fn open_edit_client_modal(&mut self, card_id: &str) {
        if self.refuse_if_locked(card_id) {
            return;
        }
        if let Some(card) = self.engine.cards.iter().find(|c| c.id == card_id) {
            self.client_modal_open = true;
            self.client_modal_edit_id = Some(card.id.clone());
            self.modal_title = card.title.clone();
            self.modal_client = card.client.clone();
            self.modal_rate = card.hourly_rate;
            self.modal_billable = card.billable;
            self.modal_desc = card.current_desc.clone();
            self.modal_color = card.color_hex.clone();
            self.modal_icon = card.icon.clone();
        }
    }

    pub fn submit_client_modal(&mut self) {
        let title = self.modal_title.trim().to_string();
        if title.is_empty() {
            return;
        }
        let client = if self.modal_client.trim().is_empty() {
            title.clone()
        } else {
            self.modal_client.trim().to_string()
        };
        let desc = if self.modal_desc.trim().is_empty() {
            format!("Working on {title}")
        } else {
            self.modal_desc.trim().to_string()
        };

        if let Some(edit_id) = self.client_modal_edit_id.clone() {
            if let Some(card) = self.engine.cards.iter_mut().find(|c| c.id == edit_id) {
                card.title = title.clone();
                card.client = client;
                card.billable = self.modal_billable;
                card.hourly_rate = if self.modal_billable {
                    self.modal_rate.max(0.0)
                } else {
                    0.0
                };
                card.current_desc = desc.clone();
                card.color_hex = self.modal_color.clone();
                card.icon = self.modal_icon.clone();
                card.updated_at = Utc::now();
            }
            // A memo changed here also applies to the session already running,
            // like "Fix typo", so the running time is never billed under the old memo.
            if let Some(timer) = self.engine.active_timers.get_mut(&edit_id) {
                if timer.description != desc {
                    timer.description = desc;
                    self.save_active_timers();
                    self.checkpoint_sessions();
                }
            }
            self.show_toast(format!("Updated \"{title}\""));
        } else {
            // Spawn right in the center of the current pan/zoom viewport
            let center_x =
                (self.last_canvas_rect.width() * 0.5 - self.config.pan_x) / self.config.zoom
                    - CARD_WORLD_WIDTH * 0.5;
            let center_y =
                (self.last_canvas_rect.height() * 0.5 - self.config.pan_y) / self.config.zoom
                    - 140.0;
            let offset = (self.engine.cards.len() % 4) as f32 * 24.0;
            let mut x = center_x + offset;
            let mut y = center_y + offset;
            if self.config.snap_to_grid {
                x = (x / 20.0).round() * 20.0;
                y = (y / 20.0).round() * 20.0;
            }
            let new_id = self
                .engine
                .add_card(
                    title.clone(),
                    client,
                    self.modal_billable,
                    self.modal_rate,
                    self.modal_color.clone(),
                    desc,
                    x,
                    y,
                )
                .id;
            if let Some(card) = self.engine.cards.iter_mut().find(|c| c.id == new_id) {
                card.icon = self.modal_icon.clone();
            }
            self.show_toast(format!("Added \"{title}\" to canvas"));
        }

        self.client_modal_open = false;
        self.save_workspace();
    }

    pub fn open_manual_entry_modal(&mut self) {
        self.manual_modal_open = true;
        self.manual_desc_draft.clear();
        self.manual_dur_draft = "30".to_string();
        self.manual_date_draft.clear();
    }

    pub fn open_settings_modal(&mut self) {
        self.settings_modal_open = true;
    }

    /// Puts everything still only in memory into the logs: typed note text, box
    /// and note edits, and running timers' time so far.
    fn flush_pending(&mut self) {
        self.commit_pending_note_text();
        self.save_workspace();
        self.save_notes();
        self.save_invoices();
        self.checkpoint_sessions();
    }

    /// Shows what the storage holds after it took in data from elsewhere.
    fn show_storage_state(&mut self, items: bool, sessions: bool) {
        if items {
            let cards = self.storage.cards();
            if !crate::sync::same_items(&cards, &self.engine.cards) {
                self.engine.set_cards(cards);
            }
            let notes = self.storage.notes();
            if !crate::sync::same_items(&notes, &self.notes.notes) {
                self.notes.set_notes(notes);
            }
            let invoices = self.storage.invoices();
            if !crate::sync::same_items(&invoices, &self.invoices) {
                self.invoices = invoices;
            }
            if let Some(id) = &self.open_invoice_id {
                // Deleted on the other Mac while open here
                if !self.invoices.iter().any(|i| &i.id == id) {
                    self.open_invoice_id = None;
                }
            }
        }
        if sessions {
            self.engine.apply_events(self.storage.session_events());
        }
    }

    /// Saves one file with everything: boxes, notes and all time sessions.
    pub fn export_backup(&mut self, path: &std::path::Path) {
        self.flush_pending();
        match self.storage.export_backup(path) {
            Ok(counts) => self.show_toast(format!(
                "Backup saved: {} time entries, boxes and notes",
                counts.sessions
            )),
            Err(err) => self.show_toast(format!("Backup failed: {err}")),
        }
    }

    /// Merges a backup file in. Nothing here is removed; a copy of the current
    /// data is kept first, next to the daily backups.
    pub fn restore_backup(&mut self, path: &std::path::Path) {
        self.flush_pending();
        let before = crate::storage::local_config_dir()
            .join("backups")
            .join(format!("before-restore-{}.json", Local::now().format("%Y%m%d-%H%M%S")));
        if let Err(err) = self.storage.export_backup(&before) {
            self.show_toast(format!("Restore cancelled, couldn't save a safety copy first: {err}"));
            return;
        }
        match self.storage.restore_backup(path) {
            Ok(counts) => {
                self.show_storage_state(counts.changes > 0, counts.sessions > 0);
                self.show_toast(if counts == crate::storage::BackupCounts::default() {
                    "Nothing to restore: everything in that backup is already here".to_string()
                } else {
                    format!(
                        "Restored {} time entries and {} box/note changes",
                        counts.sessions, counts.changes
                    )
                });
            }
            Err(err) => self.show_toast(format!("Restore failed: {err}")),
        }
    }

    /// Starts sharing through `folder` (inside Google Drive, Dropbox...). This Mac's
    /// data is added to whatever another Mac keeps there, and theirs comes here;
    /// nothing in internal storage or in a previously used folder is removed.
    pub fn set_sync_folder(&mut self, ctx: &egui::Context, folder: PathBuf) {
        if self.config.sync_dir.as_ref() == Some(&folder) {
            return;
        }
        if folder.starts_with(crate::storage::local_config_dir()) {
            self.show_toast("Pick a folder in your cloud drive, not the app's own folder");
            return;
        }
        let probe = folder.join(format!(".write-probe-{}.tmp", uuid::Uuid::new_v4().simple()));
        if let Err(err) = std::fs::write(&probe, b"ok") {
            self.show_toast(format!("Could not use folder: {err}"));
            return;
        }
        let _ = std::fs::remove_file(&probe);

        self.flush_pending();
        // Untouched sample boxes are removed rather than landing on a shared board
        let samples: Vec<String> = self
            .engine
            .cards
            .iter()
            .filter(|c| {
                c.id.starts_with(crate::engine::STARTER_ID_PREFIX)
                    && !self.engine.sessions.values().any(|s| s.card_id == c.id)
                    && !self.engine.active_timers.contains_key(&c.id)
            })
            .map(|c| c.id.clone())
            .collect();
        if !samples.is_empty() && self.storage.delete_cards(&samples).is_ok() {
            self.engine.set_cards(self.storage.cards());
        }

        match crate::storage::start_watcher(&folder, ctx.clone()) {
            Some((w, rx)) => {
                self._watcher = Some(w);
                self.sync_rx = Some(rx);
            }
            None => {
                self._watcher = None;
                self.sync_rx = None;
            }
        }
        self.config.sync_dir = Some(folder);
        self.save_config();
        self.publisher.last_done = None;
        self.fetcher.last_done = None;
        self.sync_now();
        self.show_toast("Sync folder set: this Mac's data is being added to it");
    }

    /// Stops sharing. Everything stays in internal storage and in the folder.
    pub fn stop_syncing(&mut self) {
        self.config.sync_dir = None;
        self._watcher = None;
        self.sync_rx = None;
        self.sync_asked = false;
        self.save_config();
        self.show_toast("Sync turned off: your data stays on this Mac");
    }

    /// Publishes and fetches right away instead of at the next regular check.
    pub fn sync_now(&mut self) {
        let Some(folder) = self.config.sync_dir.clone() else {
            return;
        };
        self.flush_pending();
        self.last_sync_scan = Instant::now();
        self.publisher.send(&folder);
        self.fetcher.send(&folder);
        self.sync_asked = true;
    }

    pub fn sync_status(&self) -> SyncStatus {
        if self.config.sync_dir.is_none() {
            return SyncStatus::Off;
        }
        if self.publisher.slow() || self.fetcher.slow() {
            return SyncStatus::NotResponding;
        }
        if let Some(err) = self.publisher.last_error.as_ref().or(self.fetcher.last_error.as_ref()) {
            return SyncStatus::Problem(err.clone());
        }
        match (self.publisher.last_done, self.fetcher.last_done) {
            (Some(a), Some(b)) => SyncStatus::Synced(a.min(b)),
            _ => SyncStatus::Syncing,
        }
    }

    /// The sync state in a sentence, for the header tooltip and Settings.
    pub fn sync_status_text(&self) -> String {
        match self.sync_status() {
            SyncStatus::Off => "Not syncing: your data stays on this Mac".to_string(),
            SyncStatus::Syncing => "Syncing…".to_string(),
            SyncStatus::Synced(at) => format!("Synced at {}", at.format("%H:%M:%S")),
            SyncStatus::NotResponding => {
                "Sync folder isn't responding: is your cloud drive app running and online? \
                 Everything keeps being saved on this Mac."
                    .to_string()
            }
            SyncStatus::Problem(err) => format!("Sync problem: {err}"),
        }
    }

    /// Reads in what the mirror put into internal storage. This Mac's own pending
    /// edits are saved first, so nothing local is ever replaced by older data.
    fn take_in_fetched(&mut self) -> bool {
        self.commit_pending_note_text();
        self.save_workspace();
        self.save_notes();
        if self.invoices_dirty {
            self.save_invoices();
        }
        let r = self.storage.refresh();
        self.show_storage_state(r.items, r.sessions);
        self.refresh_remote_timers();
        r.any()
    }

    fn refresh_remote_timers(&mut self) {
        if let Ok(remote) = self.storage.load_remote_active_timers() {
            self.engine.remote_active = remote.cards;
            self.engine.remote_sessions = remote.sessions;
        }
    }

    /// Makes sure text typed into the open note is in the note list before merging.
    fn commit_pending_note_text(&mut self) {
        if let Some(id) = self.editing_note_id.clone() {
            self.notes.set_text(&id, &self.note_draft);
        }
    }

    pub fn resolve_recovery_item(&mut self, card_id: &str, action: RecoveryAction) {
        let now = Utc::now();
        let events = self
            .engine
            .resolve_recovery(card_id, action, &self.config.device_id, now);
        for ev in &events {
            let _ = self.storage.append_session_event(ev);
        }
        self.pending_recoveries.retain(|i| i.card_id != card_id);
        self.last_heartbeat_at = now;
        self.save_active_timers();
        self.checkpoint_sessions();
        if self.pending_recoveries.is_empty() {
            self.show_toast("Recovered interrupted timer(s)");
        }
    }

    fn poll_external_sync(&mut self) {
        let mut fetched = false;
        while let Ok(outcome) = self.publisher.results.try_recv() {
            self.publisher.finished(&outcome);
            fetched |= outcome.fetched;
        }
        while let Ok(outcome) = self.fetcher.results.try_recv() {
            self.fetcher.finished(&outcome);
            fetched |= outcome.fetched;
        }
        let news = fetched && self.take_in_fetched();
        if news {
            self.show_toast("Synced updates from your other Mac");
        }
        if self.sync_asked && !self.publisher.busy && !self.fetcher.busy {
            self.sync_asked = false;
            match self.sync_status() {
                SyncStatus::Problem(err) => self.show_toast(format!("Sync problem: {err}")),
                _ if !news => self.show_toast("Synced"),
                _ => {}
            }
        }

        let Some(folder) = self.config.sync_dir.clone() else {
            return;
        };
        let mut notified = false;
        if let Some(rx) = &self.sync_rx {
            while rx.try_recv().is_ok() {
                notified = true;
            }
        }
        if !(notified || self.last_sync_scan.elapsed() >= SYNC_EVERY) {
            return;
        }
        self.last_sync_scan = Instant::now();
        // Locks expire by the clock, not only when something new arrives
        self.refresh_remote_timers();
        // A half still waiting on the cloud drive is left alone; the other carries on
        self.publisher.send(&folder);
        self.fetcher.send(&folder);
    }

    /// On quit: gives this Mac's last changes a few seconds to reach the sync
    /// folder. If the folder isn't answering they go out at the next launch.
    fn publish_before_exit(&mut self) {
        let Some(folder) = self.config.sync_dir.clone() else {
            return;
        };
        let deadline = Instant::now() + Duration::from_secs(3);
        let left = |d: Instant| d.saturating_duration_since(Instant::now());
        if self.publisher.busy {
            if self.publisher.results.recv_timeout(left(deadline)).is_err() {
                return;
            }
            self.publisher.busy = false;
        }
        self.publisher.send(&folder);
        let _ = self.publisher.results.recv_timeout(left(deadline));
    }

    fn handle_heartbeat_and_sleep_detection(&mut self) {
        if self.engine.running_count() == 0 {
            self.last_heartbeat_at = Utc::now();
            return;
        }
        let now = Utc::now();
        let elapsed_since_hb = (now - self.last_heartbeat_at).num_seconds();
        let gap_threshold = (self.config.recovery_gap_mins.max(1) * 60) as i64;

        if elapsed_since_hb >= gap_threshold && self.pending_recoveries.is_empty() {
            let items = self
                .engine
                .detect_recovery_items(now, self.config.recovery_gap_mins);
            if !items.is_empty() {
                self.pending_recoveries = items;
                self.last_heartbeat_at = now;
                return;
            }
        }

        self.roll_over_days();

        if elapsed_since_hb >= 60 && self.pending_recoveries.is_empty() {
            self.engine.touch_heartbeats(now);
            self.last_heartbeat_at = now;
            self.save_active_timers();
        }

        if self.last_checkpoint.elapsed() >= CHECKPOINT_EVERY {
            self.checkpoint_sessions();
        }
        if self.last_backup.elapsed() >= BACKUP_EVERY {
            self.last_backup = Instant::now();
            self.flush_pending();
            self.storage.backup_snapshot();
        }
    }

    fn render_toast(&mut self, ctx: &egui::Context, pal: Palette) {
        if let Some((msg, created)) = &self.toast {
            if created.elapsed() > Duration::from_secs(3) {
                self.toast = None;
                return;
            }
            let screen = ctx.screen_rect();
            let msg = msg.clone();
            egui::Area::new(Id::new("app_toast_overlay"))
                .pivot(egui::Align2::CENTER_BOTTOM)
                .fixed_pos(Pos2::new(screen.center().x, screen.max.y - 24.0))
                .order(egui::Order::Tooltip)
                .show(ctx, |ui| {
                    egui::Frame::new()
                        .fill(pal.bg_elevated)
                        .stroke(Stroke::new(1.0_f32, pal.border_strong))
                        .corner_radius(CornerRadius::same(99))
                        .shadow(ctx.style().visuals.popup_shadow)
                        .inner_margin(egui::Margin::symmetric(16, 9))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 10.0;
                                let (d, _) =
                                    ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                                ui.painter().circle_filled(d.center(), 4.0, pal.running_green);
                                ui.label(
                                    RichText::new(msg).size(13.0).color(pal.text_primary),
                                );
                            });
                        });
                });
        }
    }
}

impl eframe::App for WorkLoggerApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        crate::titlebar::align_traffic_lights(frame, 20.0, crate::titlebar::HEADER_HEIGHT as f64);
        self.poll_external_sync();
        self.handle_heartbeat_and_sleep_detection();

        if self.viewport_dirty && self.last_viewport_save.elapsed() > Duration::from_millis(1200) {
            self.save_config();
            self.viewport_dirty = false;
            self.last_viewport_save = Instant::now();
        }

        let pal = Palette::for_mode(self.config.theme);
        crate::titlebar::pin_content_during_resize(frame, pal.bg_canvas);
        crate::dock::set_running_badge(if self.config.dock_badge {
            self.engine.running_count()
        } else {
            0
        });


        // Top Bar
        render_header(ctx, self, pal);

        // Optional Right-Side Session History Drawer
        render_history_drawer(ctx, self, pal);

        // Main Workspace View
        match self.active_view {
            ActiveView::Canvas => render_canvas_view(ctx, self, pal),
            ActiveView::Notes => render_notes_view(ctx, self, pal),
            ActiveView::Report => render_report_view(ctx, self, pal),
            ActiveView::Invoices => render_invoices_view(ctx, self, pal),
        }

        // Modals & Toast
        render_modals(ctx, self, pal);
        self.render_toast(ctx, pal);

        // Reactive low-CPU repaint scheduling:
        // 1 FPS when timers are ticking or toast is active; 0 FPS (zero CPU/GPU!) when completely idle.
        if self.engine.running_count() > 0 || self.toast.is_some() {
            ctx.request_repaint_after(Duration::from_secs(1));
        } else {
            // Idle: wake every few seconds only to check the sync folder
            ctx.request_repaint_after(Duration::from_secs(5));
        }

        // Same for invoice edits
        if self.invoices_dirty {
            if self.last_invoices_save.elapsed() > Duration::from_millis(900) {
                self.save_invoices();
            } else {
                ctx.request_repaint_after(Duration::from_millis(950));
            }
        }

        // Flush note edits that are still unsaved once typing pauses
        if self.notes_dirty {
            if self.last_notes_save.elapsed() > Duration::from_millis(900) {
                self.save_notes();
            } else {
                ctx.request_repaint_after(Duration::from_millis(950));
            }
        }
    }

    /// Only the window geometry is persisted by eframe; app data has its own files,
    /// and restoring transient UI memory (open popups, focus) would be confusing.
    fn persist_egui_memory(&self) -> bool {
        false
    }

    fn on_exit(&mut self) {
        self.commit_note_edit();
        self.save_notes();
        self.save_invoices();
        self.save_config();
        self.save_workspace();
        self.save_active_timers();
        self.checkpoint_sessions();
        self.publish_before_exit();
    }
}
