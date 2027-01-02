use crate::model::{
    ActiveTimerState, BillableFilter, ClientRollup, DateRangePreset, DayRule, MemoGroup,
    ProjectCard, RecoveryAction, RecoveryItem, ReportRow, RoundingRule, SessionEvent,
    SessionRecord,
};
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, TimeZone, Utc};
use std::collections::{BTreeMap, HashMap, HashSet};
use uuid::Uuid;

#[derive(Debug, Default)]
pub struct WorkEngine {
    pub cards: Vec<ProjectCard>,
    pub sessions: HashMap<String, SessionRecord>,
    pub active_timers: HashMap<String, ActiveTimerState>,
    /// Read-only view of timers currently running on other synced devices: card_id -> device_name
    pub remote_active: HashMap<String, String>,
    /// Sessions still in progress on other Macs: session_id -> device name
    pub remote_sessions: HashMap<String, String>,
    pub top_z: u32,
    /// How days are counted (which clock, which starting hour).
    pub day: DayRule,
    /// Tracked sessions shorter than this aren't counted (0 = count everything).
    pub min_session_secs: u64,
}

/// Id prefix of the sample boxes a fresh install starts with.
pub const STARTER_ID_PREFIX: &str = "starter-";

impl WorkEngine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_cards(&mut self, cards: Vec<ProjectCard>) {
        self.top_z = cards.iter().map(|c| c.z_index).max().unwrap_or(1);
        self.cards = cards;
    }

    pub fn apply_events(&mut self, events: Vec<SessionEvent>) {
        self.sessions.clear();
        struct Edit {
            session_id: String,
            description: String,
            duration_secs: u64,
            started_at: Option<DateTime<Utc>>,
            updated_at: DateTime<Utc>,
        }
        let mut updates: Vec<Edit> = Vec::new();
        let mut deletes: Vec<(String, DateTime<Utc>)> = Vec::new();

        for ev in events {
            match ev {
                SessionEvent::Logged(rec) => {
                    let should_insert = match self.sessions.get(&rec.id) {
                        Some(existing) => rec.updated_at >= existing.updated_at,
                        None => true,
                    };
                    if should_insert {
                        self.sessions.insert(rec.id.clone(), rec);
                    }
                }
                SessionEvent::Updated {
                    session_id,
                    description,
                    duration_secs,
                    started_at,
                    updated_at,
                } => {
                    updates.push(Edit {
                        session_id,
                        description,
                        duration_secs,
                        started_at,
                        updated_at,
                    });
                }
                SessionEvent::Deleted {
                    session_id,
                    updated_at,
                } => {
                    deletes.push((session_id, updated_at));
                }
            }
        }

        // Apply updates deterministically in timestamp order (last-write-wins)
        updates.sort_by_key(|u| u.updated_at);
        for Edit {
            session_id,
            description,
            duration_secs,
            started_at,
            updated_at,
        } in updates
        {
            if let Some(rec) = self.sessions.get_mut(&session_id) {
                if updated_at >= rec.updated_at {
                    rec.description = description;
                    rec.duration_secs = duration_secs;
                    if let Some(start) = started_at {
                        rec.started_at = start;
                    }
                    rec.ended_at = rec.started_at + Duration::seconds(duration_secs as i64);
                    rec.updated_at = updated_at;
                }
            }
        }

        deletes.sort_by_key(|d| d.1);
        for (session_id, updated_at) in deletes {
            if let Some(rec) = self.sessions.get_mut(&session_id) {
                if updated_at >= rec.updated_at {
                    rec.deleted = true;
                    rec.updated_at = updated_at;
                }
            }
        }
    }

    pub fn seed_starter_cards(&mut self) {
        let now = Utc::now();
        let starter = [
            (
                "Client Project A",
                "Acme Corp",
                true,
                85.0,
                "#22c55e",
                40.0,
                40.0,
                "Building core API endpoints and unit tests.",
            ),
            (
                "Website Upgrade",
                "Greenway",
                true,
                90.0,
                "#3b82f6",
                390.0,
                40.0,
                "Planning layout and implementing new docs flow.",
            ),
            (
                "Learning & R&D",
                "Personal Learning",
                false,
                0.0,
                "#a855f7",
                740.0,
                40.0,
                "Experimenting with new tools and notes.",
            ),
        ];

        for (idx, (title, client, billable, rate, color, x, y, desc)) in starter.into_iter().enumerate() {
            let z = (idx as u32) + 1;
            self.cards.push(ProjectCard {
                id: format!("{STARTER_ID_PREFIX}{}", Uuid::new_v4()),
                title: title.to_string(),
                client: client.to_string(),
                billable,
                hourly_rate: rate,
                color_hex: color.to_string(),
                x,
                y,
                z_index: z,
                archived: false,
                current_desc: desc.to_string(),
                icon: None,
                updated_at: now,
            });
            self.top_z = z;
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn add_card(
        &mut self,
        title: String,
        client: String,
        billable: bool,
        hourly_rate: f64,
        color_hex: String,
        current_desc: String,
        x: f32,
        y: f32,
    ) -> ProjectCard {
        self.top_z += 1;
        let card = ProjectCard {
            id: Uuid::new_v4().to_string(),
            title,
            client,
            billable,
            hourly_rate: if billable { hourly_rate.max(0.0) } else { 0.0 },
            color_hex,
            x,
            y,
            z_index: self.top_z,
            archived: false,
            current_desc,
            icon: None,
            updated_at: Utc::now(),
        };
        self.cards.push(card.clone());
        card
    }

    /// Duplicates a card's settings (client, rate, color, billable, note) into a brand-new
    /// card with its own id, a unique "(copy)" title, no sessions or running timer, and a
    /// canvas spot that doesn't overlap any existing card.
    pub fn duplicate_card(
        &mut self,
        card_id: &str,
        card_w: f32,
        card_h: f32,
        snap: Option<f32>,
    ) -> Option<ProjectCard> {
        let src = self.cards.iter().find(|c| c.id == card_id)?.clone();

        // Unique title: "Title (copy)", "Title (copy 2)", ... (archived cards count too)
        let base = strip_copy_suffix(&src.title);
        let taken = |t: &str| self.cards.iter().any(|c| c.title == t);
        let mut title = format!("{base} (copy)");
        let mut n = 2;
        while taken(&title) {
            title = format!("{base} (copy {n})");
            n += 1;
        }

        let pos = self.find_free_spot(src.x, src.y, card_w, card_h, snap, None);

        self.top_z += 1;
        let card = ProjectCard {
            id: Uuid::new_v4().to_string(),
            title,
            client: src.client,
            billable: src.billable,
            hourly_rate: src.hourly_rate,
            color_hex: src.color_hex,
            x: pos.0,
            y: pos.1,
            z_index: self.top_z,
            archived: false,
            current_desc: src.current_desc,
            icon: src.icon,
            updated_at: Utc::now(),
        };
        self.cards.push(card.clone());
        Some(card)
    }

    /// Finds a canvas position near (`x`, `y`) that doesn't overlap any live card
    /// (ignoring `exclude_id`). Tries the spot itself first, then walks outward.
    pub fn find_free_spot(
        &self,
        x: f32,
        y: f32,
        card_w: f32,
        card_h: f32,
        snap: Option<f32>,
        exclude_id: Option<&str>,
    ) -> (f32, f32) {
        let gap = 32.0;
        let overlaps = |px: f32, py: f32| {
            self.cards
                .iter()
                .filter(|c| !c.archived && Some(c.id.as_str()) != exclude_id)
                .any(|c| {
                    px < c.x + card_w + 8.0
                        && px + card_w + 8.0 > c.x
                        && py < c.y + card_h + 8.0
                        && py + card_h + 8.0 > c.y
                })
        };
        let snap_pos = |v: f32| match snap {
            Some(step) if step > 0.0 => (v / step).round() * step,
            _ => v,
        };
        let home = (snap_pos(x), snap_pos(y));
        if exclude_id.is_some() && !overlaps(home.0, home.1) {
            return home;
        }
        for ring in 1..=24 {
            let r = ring as f32;
            for (dx, dy) in [(r, 0.0), (0.0, r), (r, r), (-r, 0.0), (0.0, -r)] {
                let px = snap_pos(x + dx * (card_w + gap));
                let py = snap_pos(y + dy * (card_h + gap));
                if !overlaps(px, py) {
                    return (px, py);
                }
            }
        }
        (snap_pos(x + 24.0), snap_pos(y + 24.0))
    }

    /// Un-archives a card. It returns to its old spot, or the nearest free one if
    /// something now occupies it. Its sessions were never removed, so history is intact.
    pub fn restore_card(
        &mut self,
        card_id: &str,
        card_w: f32,
        card_h: f32,
        snap: Option<f32>,
    ) -> Option<ProjectCard> {
        let (x, y) = {
            let c = self.cards.iter().find(|c| c.id == card_id && c.archived)?;
            (c.x, c.y)
        };
        let pos = self.find_free_spot(x, y, card_w, card_h, snap, Some(card_id));
        self.top_z += 1;
        let z = self.top_z;
        let card = self.cards.iter_mut().find(|c| c.id == card_id)?;
        card.archived = false;
        card.x = pos.0;
        card.y = pos.1;
        card.z_index = z;
        card.updated_at = Utc::now();
        Some(card.clone())
    }

    /// Align or distribute a group of cards. All cards share one size (`card_w` x `card_h`).
    /// Distributing keeps the outermost cards where they are, but never packs cards
    /// tighter than `min_gap` apart, so a bunched-up group spreads out instead of overlapping.
    /// Returns true when any card moved.
    pub fn arrange_cards(
        &mut self,
        ids: &[String],
        op: ArrangeOp,
        card_w: f32,
        card_h: f32,
        min_gap: f32,
    ) -> bool {
        let mut group: Vec<usize> = self
            .cards
            .iter()
            .enumerate()
            .filter(|(_, c)| !c.archived && ids.contains(&c.id))
            .map(|(i, _)| i)
            .collect();
        let min_n = match op {
            ArrangeOp::DistributeH | ArrangeOp::DistributeV => 3,
            _ => 2,
        };
        if group.len() < min_n {
            return false;
        }

        let xs = group.iter().map(|&i| self.cards[i].x);
        let ys = group.iter().map(|&i| self.cards[i].y);
        let (min_x, max_x) = xs.fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)));
        let (min_y, max_y) = ys.fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)));

        let mut targets: Vec<(usize, f32, f32)> = Vec::with_capacity(group.len());
        match op {
            ArrangeOp::Left | ArrangeOp::CenterH | ArrangeOp::Right => {
                let x = match op {
                    ArrangeOp::Left => min_x,
                    ArrangeOp::Right => max_x,
                    _ => (min_x + max_x) * 0.5,
                };
                targets.extend(group.iter().map(|&i| (i, x, self.cards[i].y)));
            }
            ArrangeOp::Top | ArrangeOp::CenterV | ArrangeOp::Bottom => {
                let y = match op {
                    ArrangeOp::Top => min_y,
                    ArrangeOp::Bottom => max_y,
                    _ => (min_y + max_y) * 0.5,
                };
                targets.extend(group.iter().map(|&i| (i, self.cards[i].x, y)));
            }
            ArrangeOp::DistributeH => {
                group.sort_by(|&a, &b| {
                    let (ca, cb) = (&self.cards[a], &self.cards[b]);
                    ca.x.total_cmp(&cb.x).then(ca.y.total_cmp(&cb.y))
                });
                let step = ((max_x - min_x) / (group.len() - 1) as f32).max(card_w + min_gap);
                targets.extend(
                    group
                        .iter()
                        .enumerate()
                        .map(|(k, &i)| (i, min_x + k as f32 * step, self.cards[i].y)),
                );
            }
            ArrangeOp::DistributeV => {
                group.sort_by(|&a, &b| {
                    let (ca, cb) = (&self.cards[a], &self.cards[b]);
                    ca.y.total_cmp(&cb.y).then(ca.x.total_cmp(&cb.x))
                });
                let step = ((max_y - min_y) / (group.len() - 1) as f32).max(card_h + min_gap);
                targets.extend(
                    group
                        .iter()
                        .enumerate()
                        .map(|(k, &i)| (i, self.cards[i].x, min_y + k as f32 * step)),
                );
            }
        }

        let now = Utc::now();
        let mut moved = false;
        for (i, x, y) in targets {
            let c = &mut self.cards[i];
            if (c.x - x).abs() > 0.01 || (c.y - y).abs() > 0.01 {
                c.x = x;
                c.y = y;
                c.updated_at = now;
                moved = true;
            }
        }
        moved
    }

    pub fn archived_cards(&self) -> Vec<&ProjectCard> {
        let mut list: Vec<&ProjectCard> = self.cards.iter().filter(|c| c.archived).collect();
        list.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
        list
    }

    pub fn bring_to_front(&mut self, card_id: &str) {
        self.top_z += 1;
        if let Some(card) = self.cards.iter_mut().find(|c| c.id == card_id) {
            card.z_index = self.top_z;
        }
    }

    pub fn running_count(&self) -> usize {
        self.active_timers.values().filter(|t| t.running).count()
    }

    pub fn is_card_running(&self, card_id: &str) -> bool {
        self.active_timers
            .get(card_id)
            .map(|t| t.running)
            .unwrap_or(false)
    }

    pub fn current_session_secs(&self, card_id: &str, now: DateTime<Utc>) -> u64 {
        self.active_timers
            .get(card_id)
            .map(|t| t.elapsed_secs(now))
            .unwrap_or(0)
    }

    /// Toggles a card's timer between running and paused.
    /// Returns true if the card is now running.
    pub fn toggle_timer(&mut self, card_id: &str, now: DateTime<Utc>) -> bool {
        let card_desc = self
            .cards
            .iter()
            .find(|c| c.id == card_id)
            .map(|c| c.current_desc.clone())
            .unwrap_or_default();

        if let Some(timer) = self.active_timers.get_mut(card_id) {
            if timer.running {
                timer.accumulated_secs = timer.elapsed_secs(now);
                timer.running = false;
                timer.resumed_at = None;
                timer.last_heartbeat = now;
                false
            } else {
                timer.running = true;
                timer.resumed_at = Some(now);
                timer.last_heartbeat = now;
                if timer.description.trim().is_empty() && !card_desc.trim().is_empty() {
                    timer.description = card_desc;
                }
                true
            }
        } else {
            self.active_timers.insert(
                card_id.to_string(),
                ActiveTimerState {
                    card_id: card_id.to_string(),
                    session_id: Uuid::new_v4().to_string(),
                    description: card_desc,
                    accumulated_secs: 0,
                    running: true,
                    started_at: now,
                    resumed_at: Some(now),
                    last_heartbeat: now,
                    logged_secs: 0,
                    logged_desc: String::new(),
                    continued: false,
                },
            );
            true
        }
    }

    pub fn pause_all(&mut self, now: DateTime<Utc>) -> usize {
        let mut paused = 0;
        for timer in self.active_timers.values_mut() {
            if timer.running {
                timer.accumulated_secs = timer.elapsed_secs(now);
                timer.running = false;
                timer.resumed_at = None;
                timer.last_heartbeat = now;
                paused += 1;
            }
        }
        paused
    }

    /// Updates description WITHOUT splitting the active session ("Fix typo").
    pub fn fix_description_typo(&mut self, card_id: &str, new_desc: String, now: DateTime<Utc>) {
        if let Some(card) = self.cards.iter_mut().find(|c| c.id == card_id) {
            card.current_desc = new_desc.clone();
            card.updated_at = now;
        }
        if let Some(timer) = self.active_timers.get_mut(card_id) {
            timer.description = new_desc;
        }
    }

    /// Task Switch: commits the current elapsed session under the previous description,
    /// updates card description, resets current timer to 00:00:00, and immediately starts a new session!
    pub fn switch_task(
        &mut self,
        card_id: &str,
        new_desc: String,
        device_id: &str,
        now: DateTime<Utc>,
    ) -> Option<SessionEvent> {
        let committed_event = self.commit_active_timer(card_id, device_id, now);

        if let Some(card) = self.cards.iter_mut().find(|c| c.id == card_id) {
            card.current_desc = new_desc.clone();
            card.updated_at = now;
        }

        // Automatically start the fresh session for the new task
        self.active_timers.insert(
            card_id.to_string(),
            ActiveTimerState {
                card_id: card_id.to_string(),
                session_id: Uuid::new_v4().to_string(),
                description: new_desc,
                accumulated_secs: 0,
                running: true,
                started_at: now,
                resumed_at: Some(now),
                last_heartbeat: now,
                logged_secs: 0,
                logged_desc: String::new(),
                continued: false,
            },
        );

        committed_event
    }

    /// Explicitly stops & commits a card's current session (e.g., before archiving).
    pub fn commit_active_timer(
        &mut self,
        card_id: &str,
        device_id: &str,
        now: DateTime<Utc>,
    ) -> Option<SessionEvent> {
        let prev = self.active_timers.remove(card_id)?;
        let rec = self.record_for_timer(&prev, device_id, now)?;
        self.sessions.insert(rec.id.clone(), rec.clone());
        Some(SessionEvent::Logged(rec))
    }

    /// The session-log record for a timer's time so far. The same session id is
    /// written again as time goes on; the newest line wins everywhere.
    fn record_for_timer(
        &self,
        timer: &ActiveTimerState,
        device_id: &str,
        now: DateTime<Utc>,
    ) -> Option<SessionRecord> {
        let secs = timer.elapsed_secs(now);
        if secs == 0 {
            return None;
        }
        let ended_at = if timer.running { now } else { timer.last_heartbeat };
        Some(SessionRecord {
            id: timer.session_id.clone(),
            card_id: timer.card_id.clone(),
            description: self.timer_memo(timer),
            started_at: timer.started_at,
            ended_at: ended_at.max(timer.started_at),
            duration_secs: secs,
            manual: false,
            device_id: device_id.to_string(),
            updated_at: now,
            deleted: false,
            continued: timer.continued,
        })
    }

    /// A timer's memo, falling back to the box's memo so time is never logged blank.
    fn timer_memo(&self, timer: &ActiveTimerState) -> String {
        if !timer.description.trim().is_empty() {
            return timer.description.clone();
        }
        let card_desc = self
            .cards
            .iter()
            .find(|c| c.id == timer.card_id)
            .map(|c| c.current_desc.clone())
            .unwrap_or_default();
        if card_desc.trim().is_empty() {
            "Work session".to_string()
        } else {
            card_desc
        }
    }

    /// Writes the time of every open session (running or paused) into the session
    /// log, so a crash, shutdown or lost "running timers" file can't lose it and the
    /// other Mac's report sees it. Only sessions that changed produce a line.
    pub fn checkpoint_events(&mut self, device_id: &str, now: DateTime<Utc>) -> Vec<SessionEvent> {
        let ids: Vec<String> = self.active_timers.keys().cloned().collect();
        let mut events = Vec::new();
        for id in ids {
            let Some(timer) = self.active_timers.get(&id) else {
                continue;
            };
            let Some(rec) = self.record_for_timer(timer, device_id, now) else {
                continue;
            };
            if rec.duration_secs == timer.logged_secs && rec.description == timer.logged_desc {
                continue;
            }
            if let Some(t) = self.active_timers.get_mut(&id) {
                t.logged_secs = rec.duration_secs;
                t.logged_desc = rec.description.clone();
            }
            self.sessions.insert(rec.id.clone(), rec.clone());
            events.push(SessionEvent::Logged(rec));
        }
        events
    }

    /// The work day a moment belongs to (see `DayRule`).
    pub fn day_of(&self, t: DateTime<Utc>) -> NaiveDate {
        self.day.date_of(t)
    }

    /// The work day a session counts on: the day it started. Timers are split at
    /// the day boundary, so a session never holds time from two days.
    pub fn session_day(&self, s: &SessionRecord) -> NaiveDate {
        self.day_of(s.started_at)
    }

    /// True when resuming this paused timer would continue a session from an
    /// earlier day; that session is closed instead, so each day's time stays on its day.
    pub fn resume_starts_new_day(&self, card_id: &str, now: DateTime<Utc>) -> bool {
        self.active_timers.get(card_id).is_some_and(|t| {
            !t.running && t.accumulated_secs > 0 && self.day_of(t.started_at) != self.day_of(now)
        })
    }

    /// Splits every running session at each work-day boundary it has run past: the
    /// part before the boundary is logged on its own day, and the timer carries on
    /// as a new session starting exactly at the boundary. Cards in `skip` (waiting
    /// on an interrupted-timer prompt) are left alone. `None` when no timer had
    /// crossed a boundary; otherwise the sessions to write to the log.
    pub fn roll_over_days(
        &mut self,
        device_id: &str,
        now: DateTime<Utc>,
        skip: &HashSet<String>,
    ) -> Option<Vec<SessionEvent>> {
        let ids: Vec<String> = self
            .active_timers
            .values()
            .filter(|t| {
                t.running
                    && !skip.contains(&t.card_id)
                    && t.resumed_at.is_some_and(|r| self.day_of(r) != self.day_of(now))
            })
            .map(|t| t.card_id.clone())
            .collect();
        if ids.is_empty() {
            return None;
        }
        let mut events = Vec::new();
        for id in ids {
            events.extend(self.roll_over_timer(&id, device_id, now, now));
        }
        Some(events)
    }

    /// Splits one running timer at the day boundaries between its current start
    /// and `upto`. `now` stamps the logged parts.
    fn roll_over_timer(
        &mut self,
        card_id: &str,
        device_id: &str,
        upto: DateTime<Utc>,
        now: DateTime<Utc>,
    ) -> Vec<SessionEvent> {
        let mut events = Vec::new();
        // A timer can't sensibly run for longer than this without a prompt
        for _ in 0..400 {
            let Some(timer) = self.active_timers.get(card_id) else {
                break;
            };
            let (true, Some(resumed)) = (timer.running, timer.resumed_at) else {
                break;
            };
            let boundary = self.day.start_of(self.day_of(resumed) + Duration::days(1));
            if upto < boundary || boundary <= resumed {
                break;
            }
            let secs = timer
                .accumulated_secs
                .saturating_add((boundary - resumed).num_seconds().max(0) as u64);
            if secs < self.min_session_secs && !timer.continued {
                // Too short to stand on its own: the whole session moves to the
                // new day, where the rest of it is being worked.
                if let Some(t) = self.active_timers.get_mut(card_id) {
                    t.started_at = boundary;
                    t.resumed_at = Some(boundary);
                    t.accumulated_secs = secs;
                    t.logged_secs = 0;
                }
                continue;
            }
            let rec = SessionRecord {
                id: timer.session_id.clone(),
                card_id: timer.card_id.clone(),
                description: self.timer_memo(timer),
                started_at: timer.started_at,
                ended_at: boundary.max(timer.started_at),
                duration_secs: secs,
                manual: false,
                device_id: device_id.to_string(),
                updated_at: now,
                deleted: false,
                continued: timer.continued,
            };
            self.sessions.insert(rec.id.clone(), rec.clone());
            events.push(SessionEvent::Logged(rec));
            if let Some(t) = self.active_timers.get_mut(card_id) {
                t.session_id = Uuid::new_v4().to_string();
                t.started_at = boundary;
                t.resumed_at = Some(boundary);
                t.accumulated_secs = 0;
                t.logged_secs = 0;
                t.logged_desc = String::new();
                t.continued = true;
            }
        }
        events
    }

    /// Whether a session is long enough to count. Manual entries always are.
    pub fn counts(&self, s: &SessionRecord) -> bool {
        s.manual || s.continued || s.duration_secs >= self.min_session_secs
    }

    /// A finished session: logged, long enough to count, and not the open session
    /// of a timer on this Mac (that one is shown live instead, so it's never
    /// counted twice).
    pub fn is_logged(&self, s: &SessionRecord) -> bool {
        !s.deleted
            && self.counts(s)
            && !self.active_timers.values().any(|t| t.session_id == s.id)
    }

    /// Adds time worked away from the timer, on work day `date` (today if `None`).
    pub fn add_manual_session(
        &mut self,
        card_id: &str,
        description: String,
        duration_mins: u64,
        date: Option<NaiveDate>,
        device_id: &str,
        now: DateTime<Utc>,
    ) -> SessionEvent {
        let secs = duration_mins.max(1) * 60;
        let today = self.day_of(now);
        let started_at = match date {
            // Another day: its time of day is unknown, so it sits in the middle of it
            Some(day) if day != today => self.day.start_of(day) + Duration::hours(12),
            // Today: ends now, but never reaches back into yesterday
            _ => (now - Duration::seconds(secs as i64)).max(self.day.start_of(today)),
        };
        let rec = SessionRecord {
            id: Uuid::new_v4().to_string(),
            card_id: card_id.to_string(),
            description: if description.trim().is_empty() {
                "Manual time entry".to_string()
            } else {
                description
            },
            started_at,
            ended_at: started_at + Duration::seconds(secs as i64),
            duration_secs: secs,
            manual: true,
            device_id: device_id.to_string(),
            updated_at: now,
            deleted: false,
            continued: false,
        };
        self.sessions.insert(rec.id.clone(), rec.clone());
        SessionEvent::Logged(rec)
    }

    /// Edits a logged session. `date` moves it to another work day, keeping its
    /// time of day; `None` leaves the day alone.
    pub fn update_session(
        &mut self,
        session_id: &str,
        description: String,
        duration_secs: u64,
        date: Option<NaiveDate>,
        now: DateTime<Utc>,
    ) -> Option<SessionEvent> {
        let day = self.day;
        let rec = self.sessions.get_mut(session_id)?;
        let shift_days = date
            .map(|d| (d - day.date_of(rec.started_at)).num_days())
            .filter(|n| *n != 0);
        if let Some(days) = shift_days {
            rec.started_at += Duration::days(days);
        }
        rec.description = description.clone();
        rec.duration_secs = duration_secs.max(60);
        rec.ended_at = rec.started_at + Duration::seconds(rec.duration_secs as i64);
        rec.updated_at = now;
        Some(SessionEvent::Updated {
            session_id: session_id.to_string(),
            description,
            duration_secs: rec.duration_secs,
            started_at: shift_days.map(|_| rec.started_at),
            updated_at: now,
        })
    }

    pub fn delete_session(&mut self, session_id: &str, now: DateTime<Utc>) -> Option<SessionEvent> {
        let rec = self.sessions.get_mut(session_id)?;
        rec.deleted = true;
        rec.updated_at = now;
        Some(SessionEvent::Deleted {
            session_id: session_id.to_string(),
            updated_at: now,
        })
    }

    pub fn touch_heartbeats(&mut self, now: DateTime<Utc>) {
        for timer in self.active_timers.values_mut() {
            if timer.running {
                timer.last_heartbeat = now;
            }
        }
    }

    /// Detects active timers that experienced a gap > `gap_threshold_mins` since last heartbeat
    /// (e.g., macOS sleep or unexpected system crash).
    pub fn detect_recovery_items(
        &self,
        now: DateTime<Utc>,
        gap_threshold_mins: u64,
    ) -> Vec<RecoveryItem> {
        let threshold_secs = gap_threshold_mins.max(1) * 60;
        let mut items = Vec::new();

        for timer in self.active_timers.values() {
            if !timer.running {
                continue;
            }
            let gap = (now - timer.last_heartbeat).num_seconds().max(0) as u64;
            if gap >= threshold_secs {
                let card_title = self
                    .cards
                    .iter()
                    .find(|c| c.id == timer.card_id)
                    .map(|c| c.title.clone())
                    .unwrap_or_else(|| "Unknown Box".to_string());
                items.push(RecoveryItem {
                    card_id: timer.card_id.clone(),
                    card_title,
                    description: timer.description.clone(),
                    gap_secs: gap,
                    total_if_kept: timer.elapsed_secs(now),
                    total_if_trimmed: timer.elapsed_at_heartbeat(),
                    last_heartbeat: timer.last_heartbeat,
                });
            }
        }
        items
    }

    /// Settles a timer that was interrupted by sleep or a crash. Returns the
    /// sessions this logged (time that belongs to earlier days).
    pub fn resolve_recovery(
        &mut self,
        card_id: &str,
        action: RecoveryAction,
        device_id: &str,
        now: DateTime<Utc>,
    ) -> Vec<SessionEvent> {
        let mut events = Vec::new();
        let Some(stopped_at) = self.active_timers.get(card_id).map(|t| t.last_heartbeat) else {
            return events;
        };
        match action {
            RecoveryAction::KeepAll => {
                // The away time counts: spread it over the days it covers
                events.extend(self.roll_over_timer(card_id, device_id, now, now));
                if let Some(timer) = self.active_timers.get_mut(card_id) {
                    timer.last_heartbeat = now;
                }
            }
            RecoveryAction::TrimAndContinue | RecoveryAction::TrimAndPause => {
                // Work stopped at the last sign of life. The session ends there,
                // not now, so it stays on the day it was actually worked.
                events.extend(self.roll_over_timer(card_id, device_id, stopped_at, now));
                if let Some(timer) = self.active_timers.get_mut(card_id) {
                    timer.accumulated_secs = timer.elapsed_at_heartbeat();
                    timer.resumed_at = None;
                    timer.running = false;
                }
                if action == RecoveryAction::TrimAndContinue {
                    if self.resume_starts_new_day(card_id, now) {
                        events.extend(self.commit_active_timer(card_id, device_id, now));
                    }
                    self.toggle_timer(card_id, now);
                }
            }
        }
        events
    }

    /// An open session's time so far, if it belongs to work day `day`.
    fn live_secs_on(&self, timer: &ActiveTimerState, day: NaiveDate, now: DateTime<Utc>) -> u64 {
        if self.day_of(timer.started_at) == day {
            timer.elapsed_secs(now)
        } else {
            0
        }
    }

    pub fn card_today_secs(&self, card_id: &str, now: DateTime<Utc>) -> u64 {
        let today = self.day_of(now);
        let logged: u64 = self
            .sessions
            .values()
            .filter(|s| self.is_logged(s) && s.card_id == card_id && self.session_day(s) == today)
            .map(|s| s.duration_secs)
            .sum();
        let live = self
            .active_timers
            .get(card_id)
            .map_or(0, |t| self.live_secs_on(t, today, now));
        logged.saturating_add(live)
    }

    pub fn card_today_session_count(&self, card_id: &str, now: DateTime<Utc>) -> usize {
        let today = self.day_of(now);
        let logged = self
            .sessions
            .values()
            .filter(|s| self.is_logged(s) && s.card_id == card_id && self.session_day(s) == today)
            .count();
        let has_current = self
            .active_timers
            .get(card_id)
            .map(|t| t.elapsed_secs(now) > 0 || t.running)
            .unwrap_or(false);
        logged + usize::from(has_current)
    }

    pub fn global_today_secs(&self, now: DateTime<Utc>) -> u64 {
        let today = self.day_of(now);
        let logged: u64 = self
            .sessions
            .values()
            .filter(|s| self.is_logged(s) && self.session_day(s) == today)
            .map(|s| s.duration_secs)
            .sum();
        let live: u64 = self
            .active_timers
            .values()
            .map(|t| self.live_secs_on(t, today, now))
            .sum();
        logged.saturating_add(live)
    }

    pub fn sessions_for_card(&self, card_id: &str) -> Vec<&SessionRecord> {
        let mut list: Vec<&SessionRecord> = self
            .sessions
            .values()
            .filter(|s| self.is_logged(s) && s.card_id == card_id)
            .collect();
        list.sort_by_key(|a| (std::cmp::Reverse(a.ended_at), a.id.clone()));
        list
    }

    /// This box's memos, most recently used first, each once: offered while typing
    /// a memo so the same task keeps the same wording.
    pub fn recent_memos(&self, card_id: &str, limit: usize) -> Vec<String> {
        let mut list: Vec<&SessionRecord> = self
            .sessions
            .values()
            .filter(|s| !s.deleted && s.card_id == card_id)
            .collect();
        list.sort_by_key(|s| (std::cmp::Reverse(s.ended_at), s.id.clone()));
        let mut seen = HashSet::new();
        list.into_iter()
            .filter(|s| !s.description.trim().is_empty() && seen.insert(normalize_memo(&s.description)))
            .map(|s| s.description.trim().to_string())
            .take(limit)
            .collect()
    }

    pub fn unique_clients(&self) -> Vec<String> {
        let mut set = HashSet::new();
        let mut list = Vec::new();
        for c in &self.cards {
            if set.insert(c.client.clone()) {
                list.push(c.client.clone());
            }
        }
        list.sort();
        list
    }

    pub fn date_bounds(
        preset: DateRangePreset,
        custom_start: NaiveDate,
        custom_end: NaiveDate,
        today: NaiveDate,
    ) -> (NaiveDate, NaiveDate) {
        match preset {
            DateRangePreset::Today => (today, today),
            DateRangePreset::ThisWeek => {
                let offset = today.weekday().num_days_from_monday() as i64;
                (today - Duration::days(offset), today)
            }
            DateRangePreset::ThisMonth => {
                let first = NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap_or(today);
                (first, today)
            }
            DateRangePreset::FirstHalf => {
                let first = NaiveDate::from_ymd_opt(today.year(), today.month(), 1).unwrap_or(today);
                let mid = NaiveDate::from_ymd_opt(today.year(), today.month(), 15).unwrap_or(today);
                (first, mid)
            }
            DateRangePreset::SecondHalf => {
                let start = NaiveDate::from_ymd_opt(today.year(), today.month(), 16).unwrap_or(today);
                (start, last_day_of_month(today))
            }
            DateRangePreset::Custom => {
                if custom_start <= custom_end {
                    (custom_start, custom_end)
                } else {
                    (custom_end, custom_start)
                }
            }
        }
    }

    pub fn build_report_rows(
        &self,
        start_date: NaiveDate,
        end_date: NaiveDate,
        client_filter: Option<&str>,
        billable_filter: BillableFilter,
        rounding: RoundingRule,
        now: DateTime<Utc>,
    ) -> Vec<ReportRow> {
        let card_map: HashMap<&str, &ProjectCard> =
            self.cards.iter().map(|c| (c.id.as_str(), c)).collect();
        let mut rows = Vec::new();

        // Include logged sessions within date range
        for s in self.sessions.values().filter(|s| self.is_logged(s)) {
            let day = self.session_day(s);
            if day < start_date || day > end_date {
                continue;
            }
            let Some(card) = card_map.get(s.card_id.as_str()) else {
                continue;
            };
            if !Self::matches_filters(card, client_filter, billable_filter) {
                continue;
            }
            let rounded = rounding.apply(s.duration_secs);
            let amount = if card.billable {
                (rounded as f64 / 3600.0) * card.hourly_rate
            } else {
                0.0
            };
            rows.push(ReportRow {
                session_id: Some(s.id.clone()),
                card_id: card.id.clone(),
                card_title: card.title.clone(),
                client: card.client.clone(),
                color_hex: card.color_hex.clone(),
                billable: card.billable,
                hourly_rate: card.hourly_rate,
                description: s.description.clone(),
                started_at: s.started_at,
                ended_at: s.ended_at,
                day,
                raw_secs: s.duration_secs,
                rounded_secs: rounded,
                amount,
                is_live: false,
                is_running: false,
                manual: s.manual,
                remote_device: self.remote_sessions.get(&s.id).cloned(),
            });
        }

        // Open sessions (running or paused) count on the day they started
        {
            for timer in self.active_timers.values() {
                let raw = timer.elapsed_secs(now);
                if raw == 0 && !timer.running {
                    continue;
                }
                let day = self.day_of(timer.started_at);
                if day < start_date || day > end_date {
                    continue;
                }
                let Some(card) = card_map.get(timer.card_id.as_str()) else {
                    continue;
                };
                if !Self::matches_filters(card, client_filter, billable_filter) {
                    continue;
                }
                let rounded = rounding.apply(raw);
                let amount = if card.billable {
                    (rounded as f64 / 3600.0) * card.hourly_rate
                } else {
                    0.0
                };
                rows.push(ReportRow {
                    session_id: None,
                    card_id: card.id.clone(),
                    card_title: card.title.clone(),
                    client: card.client.clone(),
                    color_hex: card.color_hex.clone(),
                    billable: card.billable,
                    hourly_rate: card.hourly_rate,
                    description: if timer.description.trim().is_empty() {
                        card.current_desc.clone()
                    } else {
                        timer.description.clone()
                    },
                    started_at: timer.started_at,
                    ended_at: now,
                    day,
                    raw_secs: raw,
                    rounded_secs: rounded,
                    amount,
                    is_live: true,
                    is_running: timer.running,
                    manual: false,
                    remote_device: None,
                });
            }
        }

        // Newest first; sessions that started at the same moment keep a fixed order
        rows.sort_by(|a, b| {
            (b.day, b.started_at)
                .cmp(&(a.day, a.started_at))
                .then_with(|| a.card_id.cmp(&b.card_id))
                .then_with(|| a.session_id.cmp(&b.session_id))
        });
        rows
    }

    pub fn client_rollups(rows: &[ReportRow]) -> Vec<ClientRollup> {
        struct Acc {
            color_hex: String,
            billable: bool,
            boards: HashSet<String>,
            total_secs: u64,
            total_amount: f64,
        }
        let mut map: HashMap<String, Acc> = HashMap::new();
        for r in rows {
            let entry = map.entry(r.client.clone()).or_insert_with(|| Acc {
                color_hex: r.color_hex.clone(),
                billable: r.billable,
                boards: HashSet::new(),
                total_secs: 0,
                total_amount: 0.0,
            });
            entry.boards.insert(r.card_id.clone());
            entry.total_secs += r.rounded_secs;
            entry.total_amount += r.amount;
            if r.billable {
                entry.billable = true;
            }
        }

        let mut list: Vec<ClientRollup> = map
            .into_iter()
            .map(|(client, acc)| ClientRollup {
                client,
                color_hex: acc.color_hex,
                billable: acc.billable,
                board_count: acc.boards.len(),
                total_secs: acc.total_secs,
                total_amount: acc.total_amount,
            })
            .collect();
        // Most time first. Clients with the same time keep a fixed order (by
        // name): the map above hands them over in a different order each time.
        list.sort_by(|a, b| {
            b.total_secs
                .cmp(&a.total_secs)
                .then_with(|| a.client.to_lowercase().cmp(&b.client.to_lowercase()))
                .then_with(|| a.client.cmp(&b.client))
        });
        list
    }

    /// Returns last 5 days (ending at `now` local date) of total tracked hours for the rhythm chart.
    pub fn daily_rhythm(&self, now: DateTime<Utc>) -> Vec<(String, f32, bool)> {
        let today = self.day_of(now);
        let mut buckets: BTreeMap<NaiveDate, u64> = BTreeMap::new();
        for offset in (0..5).rev() {
            buckets.insert(today - Duration::days(offset), 0);
        }

        for s in self.sessions.values().filter(|s| self.is_logged(s)) {
            if let Some(entry) = buckets.get_mut(&self.session_day(s)) {
                *entry += s.duration_secs;
            }
        }
        for t in self.active_timers.values() {
            if let Some(entry) = buckets.get_mut(&self.day_of(t.started_at)) {
                *entry += t.elapsed_secs(now);
            }
        }

        buckets
            .into_iter()
            .map(|(date, secs)| {
                let label = Local
                    .from_local_datetime(&date.and_hms_opt(12, 0, 0).unwrap())
                    .single()
                    .map(|dt| dt.format("%a").to_string())
                    .unwrap_or_else(|| date.format("%m/%d").to_string());
                (label, secs as f32 / 3600.0, date == today)
            })
            .collect()
    }

    fn matches_filters(
        card: &ProjectCard,
        client_filter: Option<&str>,
        billable_filter: BillableFilter,
    ) -> bool {
        if let Some(cl) = client_filter {
            if card.client != cl {
                return false;
            }
        }
        match billable_filter {
            BillableFilter::All => true,
            BillableFilter::BillableOnly => card.billable,
            BillableFilter::NonBillableOnly => !card.billable,
        }
    }
}

/// Key used to treat memos as the same task: case, extra spaces and trailing
/// punctuation don't matter ("Review PR", "review  pr." are one task).
pub fn normalize_memo(memo: &str) -> String {
    memo.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .trim_end_matches(['.', ',', ';', ':', '!'])
        .trim()
        .to_lowercase()
}

/// Adds up report rows per client, project name and memo, for invoices: "Review PR ×30, 12.5h".
pub fn memo_summary(rows: &[ReportRow]) -> Vec<MemoGroup> {
    let mut map: HashMap<(String, String, String), MemoGroup> = HashMap::new();
    for r in rows {
        // Boxes with the same client and name count as one project on an invoice
        let key = (
            normalize_memo(&r.client),
            normalize_memo(&r.card_title),
            normalize_memo(&r.description),
        );
        let g = map.entry(key).or_insert_with(|| MemoGroup {
            client: r.client.clone(),
            card_title: r.card_title.clone(),
            color_hex: r.color_hex.clone(),
            billable: r.billable,
            hourly_rate: r.hourly_rate,
            memo: r.description.trim().to_string(),
            count: 0,
            raw_secs: 0,
            rounded_secs: 0,
            amount: 0.0,
            first: r.day,
            last: r.day,
            latest: r.ended_at,
        });
        g.count += 1;
        g.raw_secs += r.raw_secs;
        g.rounded_secs += r.rounded_secs;
        g.amount += r.amount;
        g.first = g.first.min(r.day);
        g.last = g.last.max(r.day);
        if r.ended_at >= g.latest {
            g.latest = r.ended_at;
            g.memo = r.description.trim().to_string();
        }
    }
    let mut list: Vec<MemoGroup> = map.into_values().collect();
    list.sort_by(|a, b| {
        normalize_memo(&a.client)
            .cmp(&normalize_memo(&b.client))
            .then_with(|| normalize_memo(&a.card_title).cmp(&normalize_memo(&b.card_title)))
            .then_with(|| b.rounded_secs.cmp(&a.rounded_secs))
            .then_with(|| a.memo.cmp(&b.memo))
    });
    list
}

/// "Site (copy 3)" -> "Site", so duplicating a duplicate doesn't stack suffixes.
fn strip_copy_suffix(title: &str) -> String {
    let t = title.trim();
    if let Some(open) = t.rfind(" (copy") {
        let tail = &t[open + 6..];
        if tail == ")"
            || (tail.starts_with(' ')
                && tail.ends_with(')')
                && tail[1..tail.len() - 1].chars().all(|c| c.is_ascii_digit()))
        {
            return t[..open].to_string();
        }
    }
    t.to_string()
}

/// Ways to line up a multi-card selection on the canvas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArrangeOp {
    Left,
    CenterH,
    Right,
    Top,
    CenterV,
    Bottom,
    DistributeH,
    DistributeV,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::DayZone;

    #[test]
    fn duplicate_card_gets_unique_id_title_and_free_spot() {
        let mut engine = WorkEngine::new();
        let src = engine.add_card(
            "Site".into(),
            "Acme".into(),
            true,
            50.0,
            "#3b82f6".into(),
            "Fix header".into(),
            0.0,
            0.0,
        );
        let now = Utc::now();
        engine.toggle_timer(&src.id, now);

        let a = engine.duplicate_card(&src.id, 316.0, 250.0, Some(20.0)).unwrap();
        let b = engine.duplicate_card(&src.id, 316.0, 250.0, Some(20.0)).unwrap();
        let c = engine.duplicate_card(&a.id, 316.0, 250.0, Some(20.0)).unwrap();

        assert_ne!(a.id, src.id);
        assert_ne!(a.id, b.id);
        assert_eq!(a.title, "Site (copy)");
        assert_eq!(b.title, "Site (copy 2)");
        assert_eq!(c.title, "Site (copy 3)");
        assert_eq!(a.client, "Acme");
        assert_eq!(a.hourly_rate, 50.0);
        assert_eq!(a.current_desc, "Fix header");
        // No timer or sessions carried over
        assert!(!engine.is_card_running(&a.id));
        assert!(engine.sessions_for_card(&a.id).is_empty());
        // No two live cards overlap
        let live: Vec<_> = engine.cards.iter().filter(|c| !c.archived).collect();
        for (i, p) in live.iter().enumerate() {
            for q in live.iter().skip(i + 1) {
                let overlap = p.x < q.x + 316.0
                    && p.x + 316.0 > q.x
                    && p.y < q.y + 250.0
                    && p.y + 250.0 > q.y;
                assert!(!overlap, "{} overlaps {}", p.title, q.title);
            }
        }
    }

    #[test]
    fn restore_card_unarchives_and_avoids_overlap() {
        let mut engine = WorkEngine::new();
        let old = engine.add_card(
            "Old".into(), "Acme".into(), true, 40.0, "#22c55e".into(), "x".into(), 0.0, 0.0,
        );
        engine.cards.iter_mut().find(|c| c.id == old.id).unwrap().archived = true;
        assert_eq!(engine.archived_cards().len(), 1);

        // Something new now sits on the old spot
        engine.add_card(
            "New".into(), "Acme".into(), true, 40.0, "#3b82f6".into(), "y".into(), 0.0, 0.0,
        );

        let restored = engine.restore_card(&old.id, 316.0, 250.0, Some(20.0)).unwrap();
        assert!(!restored.archived);
        assert_eq!(restored.id, old.id);
        assert!(engine.archived_cards().is_empty());
        assert!(restored.x != 0.0 || restored.y != 0.0, "should move off the occupied spot");

        // Restoring a non-archived card is a no-op
        assert!(engine.restore_card(&old.id, 316.0, 250.0, None).is_none());
    }

    #[test]
    fn restore_card_keeps_free_original_spot() {
        let mut engine = WorkEngine::new();
        let c = engine.add_card(
            "Solo".into(), "A".into(), false, 0.0, "#22c55e".into(), "".into(), 120.0, 80.0,
        );
        engine.cards.iter_mut().find(|x| x.id == c.id).unwrap().archived = true;
        let r = engine.restore_card(&c.id, 316.0, 250.0, Some(20.0)).unwrap();
        assert_eq!((r.x, r.y), (120.0, 80.0));
    }

    fn three_cards(engine: &mut WorkEngine, pos: [(f32, f32); 3]) -> Vec<String> {
        pos.iter()
            .enumerate()
            .map(|(i, (x, y))| {
                engine
                    .add_card(
                        format!("C{i}"), "A".into(), false, 0.0, "#22c55e".into(), "".into(), *x, *y,
                    )
                    .id
            })
            .collect()
    }

    fn pos_of(engine: &WorkEngine, id: &str) -> (f32, f32) {
        let c = engine.cards.iter().find(|c| c.id == id).unwrap();
        (c.x, c.y)
    }

    #[test]
    fn arrange_aligns_edges_and_centers() {
        let mut engine = WorkEngine::new();
        let ids = three_cards(&mut engine, [(100.0, 0.0), (300.0, 500.0), (500.0, 900.0)]);
        assert!(engine.arrange_cards(&ids, ArrangeOp::Left, 316.0, 250.0, 32.0));
        assert!(ids.iter().all(|id| pos_of(&engine, id).0 == 100.0));
        assert_eq!(pos_of(&engine, &ids[2]).1, 900.0, "align left keeps y");

        engine.arrange_cards(&ids, ArrangeOp::CenterV, 316.0, 250.0, 32.0);
        assert!(ids.iter().all(|id| pos_of(&engine, id).1 == 450.0));
        assert!(!engine.arrange_cards(&ids, ArrangeOp::CenterV, 316.0, 250.0, 32.0));

        engine.arrange_cards(&ids, ArrangeOp::Bottom, 316.0, 250.0, 32.0);
        assert!(ids.iter().all(|id| pos_of(&engine, id).1 == 450.0));
    }

    #[test]
    fn arrange_distributes_evenly_and_spreads_bunched_cards() {
        let mut engine = WorkEngine::new();
        let ids = three_cards(&mut engine, [(0.0, 0.0), (1000.0, 40.0), (200.0, 80.0)]);
        engine.arrange_cards(&ids, ArrangeOp::DistributeH, 316.0, 250.0, 32.0);
        assert_eq!(pos_of(&engine, &ids[0]), (0.0, 0.0));
        assert_eq!(pos_of(&engine, &ids[2]), (500.0, 80.0));
        assert_eq!(pos_of(&engine, &ids[1]), (1000.0, 40.0));

        let mut engine = WorkEngine::new();
        let ids = three_cards(&mut engine, [(0.0, 0.0), (0.0, 10.0), (0.0, 20.0)]);
        engine.arrange_cards(&ids, ArrangeOp::DistributeV, 316.0, 250.0, 32.0);
        assert_eq!(pos_of(&engine, &ids[1]).1, 282.0);
        assert_eq!(pos_of(&engine, &ids[2]).1, 564.0);

        assert!(!engine.arrange_cards(&ids[..2], ArrangeOp::DistributeV, 316.0, 250.0, 32.0));
    }

    #[test]
    fn strip_copy_suffix_only_strips_copy_markers() {
        assert_eq!(strip_copy_suffix("Site (copy)"), "Site");
        assert_eq!(strip_copy_suffix("Site (copy 12)"), "Site");
        assert_eq!(strip_copy_suffix("Site (copyright)"), "Site (copyright)");
        assert_eq!(strip_copy_suffix("Site"), "Site");
    }

    #[test]
    fn task_switch_commits_previous_and_starts_new() {
        let mut engine = WorkEngine::new();
        let t0 = Utc::now();
        let card = engine.add_card(
            "API Work".into(),
            "Greenway".into(),
            true,
            85.0,
            "#22c55e".into(),
            "Initial schema".into(),
            0.0,
            0.0,
        );

        assert!(engine.toggle_timer(&card.id, t0));
        let t1 = t0 + Duration::seconds(1800);
        assert_eq!(engine.current_session_secs(&card.id, t1), 1800);

        let ev = engine.switch_task(&card.id, "Webhook tests".into(), "dev-1", t1);
        assert!(ev.is_some());
        assert_eq!(engine.sessions.len(), 1);
        let logged = engine.sessions.values().next().unwrap();
        assert_eq!(logged.description, "Initial schema");
        assert_eq!(logged.duration_secs, 1800);

        // New session should be running at 00:00:00 immediately
        assert!(engine.is_card_running(&card.id));
        assert_eq!(engine.current_session_secs(&card.id, t1), 0);
        assert_eq!(engine.current_session_secs(&card.id, t1 + Duration::seconds(45)), 45);
    }

    #[test]
    fn fix_typo_does_not_split_session() {
        let mut engine = WorkEngine::new();
        let t0 = Utc::now();
        let card = engine.add_card(
            "Docs".into(),
            "Greenway".into(),
            true,
            80.0,
            "#14b8a6".into(),
            "Wrting blog".into(),
            0.0,
            0.0,
        );
        engine.toggle_timer(&card.id, t0);
        let t1 = t0 + Duration::seconds(600);
        engine.fix_description_typo(&card.id, "Writing blog".into(), t1);

        assert_eq!(engine.sessions.len(), 0);
        assert_eq!(engine.current_session_secs(&card.id, t1), 600);
        assert_eq!(engine.active_timers[&card.id].description, "Writing blog");
    }

    #[test]
    fn multi_device_event_merge_is_deterministic() {
        let mut engine = WorkEngine::new();
        let t0 = Utc::now();
        let rec = SessionRecord {
            id: "sess-1".into(),
            card_id: "card-1".into(),
            description: "Draft".into(),
            started_at: t0,
            ended_at: t0 + Duration::seconds(900),
            duration_secs: 900,
            manual: false,
            device_id: "mac-a".into(),
            updated_at: t0,
            deleted: false,
            continued: false,
        };
        let events = vec![
            SessionEvent::Updated {
                session_id: "sess-1".into(),
                description: "Edited on Mac B".into(),
                duration_secs: 1200,
                started_at: None,
                updated_at: t0 + Duration::seconds(30),
            },
            SessionEvent::Logged(rec),
        ];

        engine.apply_events(events);
        let merged = &engine.sessions["sess-1"];
        assert_eq!(merged.description, "Edited on Mac B");
        assert_eq!(merged.duration_secs, 1200);
        assert!(!merged.deleted);
    }

    #[test]
    fn crash_recovery_detects_gap_and_resolves() {
        let mut engine = WorkEngine::new();
        let t0 = Utc::now();
        let card = engine.add_card(
            "n8n".into(),
            "Acme".into(),
            true,
            95.0,
            "#3b82f6".into(),
            "Workflows".into(),
            0.0,
            0.0,
        );
        engine.toggle_timer(&card.id, t0);

        // Heartbeat at +10m, then crash/sleep for 25m
        let hb = t0 + Duration::minutes(10);
        engine.touch_heartbeats(hb);
        let wake = hb + Duration::minutes(25);

        let items = engine.detect_recovery_items(wake, 5);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].total_if_trimmed, 600);
        assert_eq!(items[0].total_if_kept, 35 * 60);

        engine.resolve_recovery(&card.id, RecoveryAction::TrimAndPause, "mac-a", wake);
        assert!(!engine.is_card_running(&card.id));
        assert_eq!(engine.current_session_secs(&card.id, wake), 600);
    }

    #[test]
    fn running_time_is_checkpointed_and_never_counted_twice() {
        let mut engine = WorkEngine::new();
        engine.seed_starter_cards();
        let card = engine.cards[0].id.clone();
        let t0 = Utc::now() - Duration::hours(1);
        engine.toggle_timer(&card, t0);
        engine.fix_description_typo(&card, "Review PR".into(), t0);

        let evs = engine.checkpoint_events("mac-a", t0 + Duration::minutes(10));
        assert_eq!(evs.len(), 1);
        // Nothing changed since the last checkpoint: nothing written
        assert!(engine.checkpoint_events("mac-a", t0 + Duration::minutes(10)).is_empty());

        let now = t0 + Duration::minutes(20);
        // Live timer is counted once, not live + checkpoint
        assert_eq!(engine.card_today_secs(&card, now), 20 * 60);
        assert!(engine.sessions_for_card(&card).is_empty());
        let (start, end) = (now.with_timezone(&Local).date_naive(), now.with_timezone(&Local).date_naive());
        let rows = engine.build_report_rows(start, end, None, BillableFilter::All, RoundingRule::Exact, now);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].raw_secs, 20 * 60);

        // The app crashes: another Mac (or this one after restart) reads the log
        let mut other = WorkEngine::new();
        other.set_cards(engine.cards.clone());
        other.apply_events(evs);
        let rows = other.build_report_rows(start, end, None, BillableFilter::All, RoundingRule::Exact, now);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].raw_secs, 10 * 60);
        assert_eq!(rows[0].description, "Review PR");

        // Stopping logs the final time under the same session id: still one session
        let fin = engine.commit_active_timer(&card, "mac-a", now).unwrap();
        other.apply_events(vec![
            SessionEvent::Logged(engine.sessions.values().next().unwrap().clone()),
            fin,
        ]);
        let rows = other.build_report_rows(start, end, None, BillableFilter::All, RoundingRule::Exact, now);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].raw_secs, 20 * 60);
    }

    #[test]
    fn stopping_logs_the_session_and_the_next_start_is_a_new_one() {
        let mut engine = WorkEngine::new();
        engine.seed_starter_cards();
        let card = engine.cards[0].id.clone();
        let t0 = Utc::now() - Duration::minutes(50);

        // Stopped while running: everything up to the stop is logged
        engine.toggle_timer(&card, t0);
        let first_id = engine.active_timers[&card].session_id.clone();
        let t1 = t0 + Duration::minutes(10);
        assert!(engine.commit_active_timer(&card, "mac-a", t1).is_some());
        assert!(!engine.active_timers.contains_key(&card));
        assert_eq!(engine.current_session_secs(&card, t1), 0);
        assert_eq!(engine.sessions[&first_id].duration_secs, 10 * 60);
        assert_eq!(engine.card_today_secs(&card, t1), 10 * 60);

        // Stopped while paused: only the time before the pause, ending at the pause
        engine.toggle_timer(&card, t1);
        let second_id = engine.active_timers[&card].session_id.clone();
        assert_ne!(second_id, first_id);
        let paused_at = t1 + Duration::minutes(5);
        assert!(!engine.toggle_timer(&card, paused_at));
        let t2 = paused_at + Duration::minutes(20);
        assert!(engine.commit_active_timer(&card, "mac-a", t2).is_some());
        let second = &engine.sessions[&second_id];
        assert_eq!(second.duration_secs, 5 * 60);
        assert_eq!(second.ended_at, paused_at);
        assert_eq!(engine.sessions_for_card(&card).len(), 2);
        assert_eq!(engine.card_today_secs(&card, t2), 15 * 60);

        // Stopped before any time passed: nothing logged, timer gone
        engine.toggle_timer(&card, t2);
        assert!(engine.commit_active_timer(&card, "mac-a", t2).is_none());
        assert!(!engine.active_timers.contains_key(&card));
        assert_eq!(engine.sessions_for_card(&card).len(), 2);
    }

    #[test]
    fn resuming_a_session_paused_yesterday_starts_a_new_one() {
        let (mut engine, card) = utc_engine(0);
        let yesterday = at(14, 10, 0);
        let today = at(15, 10, 0);
        engine.toggle_timer(&card, yesterday);
        engine.toggle_timer(&card, yesterday + Duration::minutes(30));
        assert!(engine.resume_starts_new_day(&card, today));
        assert!(!engine.resume_starts_new_day(&card, yesterday + Duration::minutes(40)));
        let paused = engine.checkpoint_events("mac-a", today);
        let SessionEvent::Logged(rec) = &paused[0] else { panic!() };
        // A paused session ends when it was paused, not when it's checkpointed
        assert_eq!(rec.ended_at, yesterday + Duration::minutes(30));
        assert_eq!(rec.duration_secs, 30 * 60);
    }


    #[test]
    fn memo_summary_groups_the_same_task_per_box() {
        let mut engine = WorkEngine::new();
        engine.seed_starter_cards();
        let card = engine.cards[0].id.clone();
        let base = Utc::now() - Duration::days(2);
        for (i, memo) in ["Review PR", "review  pr.", "Review PR", "Fix login bug"].iter().enumerate() {
            engine.add_manual_session(&card, memo.to_string(), 30, None, "mac-a", base + Duration::hours(i as i64));
        }
        let today = Utc::now().with_timezone(&Local).date_naive();
        let rows = engine.build_report_rows(today - Duration::days(7), today, None, BillableFilter::All, RoundingRule::Exact, Utc::now());
        let groups = memo_summary(&rows);
        assert_eq!(groups.len(), 2);
        assert_eq!(groups[0].memo, "Review PR");
        assert_eq!(groups[0].count, 3);
        assert_eq!(groups[0].raw_secs, 90 * 60);
        assert_eq!(groups[1].count, 1);
        assert_eq!(engine.recent_memos(&card, 5), vec!["Fix login bug".to_string(), "Review PR".to_string()]);
    }

    #[test]
    fn clients_with_the_same_time_keep_their_order_in_the_report() {
        let mut engine = WorkEngine::new();
        engine.seed_starter_cards();
        let base = Utc::now() - Duration::days(2);
        let names = ["Kartikey", "dfgmbh", "YPIDev", "Acme", "Zeta", "Beta"];
        let mut ids = Vec::new();
        for (i, name) in names.iter().enumerate() {
            let id = if i < engine.cards.len() {
                engine.cards[i].id.clone()
            } else {
                let first = engine.cards[0].id.clone();
                engine.duplicate_card(&first, 316.0, 250.0, Some(20.0)).expect("a copy").id
            };
            engine.cards.iter_mut().find(|c| c.id == id).unwrap().client = name.to_string();
            ids.push(id);
        }
        for (i, id) in ids.iter().enumerate() {
            // YPIDev has the most time; everyone else has the same
            let mins = if names[i] == "YPIDev" { 120 } else { 45 };
            engine.add_manual_session(id, "Work".into(), mins, None, "mac-a", base);
        }
        let today = Utc::now().with_timezone(&Local).date_naive();
        let order = |engine: &WorkEngine| -> Vec<String> {
            let rows = engine.build_report_rows(today - Duration::days(7), today, None, BillableFilter::All, RoundingRule::Exact, Utc::now());
            WorkEngine::client_rollups(&rows).into_iter().map(|r| r.client).collect()
        };
        let first = order(&engine);
        assert_eq!(first, vec!["YPIDev", "Acme", "Beta", "dfgmbh", "Kartikey", "Zeta"]);
        // The same every time it is worked out, as it is on every redraw
        for _ in 0..50 {
            assert_eq!(order(&engine), first);
        }
    }

    // ---- Days: which day a session counts on ----

    /// A moment in December 2026, UTC.
    fn at(day: u32, hour: u32, min: u32) -> DateTime<Utc> {
        Utc.with_ymd_and_hms(2026, 12, day, hour, min, 0).unwrap()
    }

    fn dec(day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, day).unwrap()
    }

    /// An engine counting days in UTC (so tests don't depend on this Mac's time
    /// zone), with one box and the given minimum session length.
    fn utc_engine(min_session_secs: u64) -> (WorkEngine, String) {
        let mut engine = WorkEngine::new();
        engine.day = DayRule { zone: DayZone::Utc, start_hour: 0 };
        engine.min_session_secs = min_session_secs;
        engine.seed_starter_cards();
        let card = engine.cards[0].id.clone();
        (engine, card)
    }

    fn secs_on(engine: &WorkEngine, day: NaiveDate, now: DateTime<Utc>) -> u64 {
        engine
            .build_report_rows(day, day, None, BillableFilter::All, RoundingRule::Exact, now)
            .iter()
            .map(|r| r.raw_secs)
            .sum()
    }

    fn logged(card: &str, id: &str, start: DateTime<Utc>, end: DateTime<Utc>, secs: u64) -> SessionEvent {
        SessionEvent::Logged(SessionRecord {
            id: id.into(),
            card_id: card.into(),
            description: "work".into(),
            started_at: start,
            ended_at: end,
            duration_secs: secs,
            manual: false,
            device_id: "mac-a".into(),
            updated_at: end,
            deleted: false,
            continued: false,
        })
    }

    #[test]
    fn a_session_counts_on_the_day_it_started() {
        let (mut engine, card) = utc_engine(600);
        // Started on the 14th, finished 20 minutes into the 15th
        engine.apply_events(vec![logged(&card, "s1", at(14, 15, 43), at(15, 0, 20), 8 * 3600)]);
        let now = at(16, 12, 0);
        assert_eq!(secs_on(&engine, dec(14), now), 8 * 3600);
        assert_eq!(secs_on(&engine, dec(15), now), 0);
        let rows = engine.build_report_rows(dec(1), dec(15), None, BillableFilter::All, RoundingRule::Exact, now);
        assert_eq!(rows[0].day, dec(14));
    }

    #[test]
    fn a_timer_running_past_the_day_boundary_is_split_there() {
        let (mut engine, card) = utc_engine(600);
        engine.toggle_timer(&card, at(14, 15, 0));
        let first_id = engine.active_timers[&card].session_id.clone();
        assert!(engine.roll_over_days("mac-a", at(14, 23, 59), &HashSet::new()).is_none());

        let now = at(15, 0, 4);
        let events = engine.roll_over_days("mac-a", now, &HashSet::new()).unwrap();
        assert_eq!(events.len(), 1);
        let SessionEvent::Logged(rec) = &events[0] else { panic!() };
        assert_eq!((rec.id.as_str(), rec.duration_secs), (first_id.as_str(), 9 * 3600));
        assert_eq!(rec.ended_at, at(15, 0, 0));

        // The timer carries on as a new session that began at the boundary
        let timer = engine.active_timers[&card].clone();
        assert!(timer.running && timer.continued);
        assert_ne!(timer.session_id, first_id);
        assert_eq!(timer.started_at, at(15, 0, 0));
        assert_eq!(engine.current_session_secs(&card, now), 4 * 60);
        assert_eq!(engine.card_today_secs(&card, now), 4 * 60);

        // Its last 4 minutes count although they're under the minimum
        engine.commit_active_timer(&card, "mac-a", now).unwrap();
        assert_eq!(secs_on(&engine, dec(14), now), 9 * 3600);
        assert_eq!(secs_on(&engine, dec(15), now), 4 * 60);
    }

    #[test]
    fn a_few_minutes_before_the_boundary_move_to_the_new_day() {
        let (mut engine, card) = utc_engine(600);
        engine.toggle_timer(&card, at(14, 23, 55));
        let id = engine.active_timers[&card].session_id.clone();
        let now = at(15, 0, 30);
        let events = engine.roll_over_days("mac-a", now, &HashSet::new()).unwrap();
        assert!(events.is_empty());
        let timer = &engine.active_timers[&card];
        assert_eq!((timer.session_id.as_str(), timer.started_at), (id.as_str(), at(15, 0, 0)));
        assert_eq!(engine.current_session_secs(&card, now), 35 * 60);
        assert_eq!(secs_on(&engine, dec(15), now), 35 * 60);
        assert_eq!(secs_on(&engine, dec(14), now), 0);
    }

    #[test]
    fn a_timer_left_running_for_days_gets_a_session_per_day() {
        let (mut engine, card) = utc_engine(600);
        engine.toggle_timer(&card, at(10, 22, 0));
        let now = at(13, 1, 0);
        let events = engine.roll_over_days("mac-a", now, &HashSet::new()).unwrap();
        assert_eq!(events.len(), 3);
        assert_eq!(secs_on(&engine, dec(10), now), 2 * 3600);
        assert_eq!(secs_on(&engine, dec(11), now), 24 * 3600);
        assert_eq!(secs_on(&engine, dec(12), now), 24 * 3600);
        assert_eq!(secs_on(&engine, dec(13), now), 3600);
    }

    #[test]
    fn sessions_under_the_minimum_are_left_out_but_manual_ones_count() {
        let (mut engine, card) = utc_engine(600);
        let t0 = at(14, 9, 0);
        engine.toggle_timer(&card, t0);
        engine.commit_active_timer(&card, "mac-a", t0 + Duration::seconds(61)).unwrap();
        engine.toggle_timer(&card, at(14, 10, 0));
        engine.commit_active_timer(&card, "mac-a", at(14, 10, 10)).unwrap();
        let now = at(14, 12, 0);
        // Only the 10-minute one counts
        assert_eq!(secs_on(&engine, dec(14), now), 600);
        assert_eq!(engine.card_today_secs(&card, now), 600);
        assert_eq!(engine.global_today_secs(now), 600);
        assert_eq!(engine.sessions_for_card(&card).len(), 1);

        engine.add_manual_session(&card, "Call".into(), 5, None, "mac-a", now);
        assert_eq!(secs_on(&engine, dec(14), now), 600 + 300);

        // The short one was kept in the log: lowering the minimum brings it back
        engine.min_session_secs = 0;
        assert_eq!(secs_on(&engine, dec(14), now), 600 + 300 + 61);
    }

    #[test]
    fn days_can_be_counted_in_utc_or_from_a_later_hour() {
        let (mut engine, card) = utc_engine(0);
        // 22:00 UTC on the 14th is already the 15th in Dhaka, but a UTC day says the 14th
        engine.apply_events(vec![
            logged(&card, "late", at(14, 22, 0), at(14, 23, 0), 3600),
            logged(&card, "early", at(15, 4, 0), at(15, 5, 0), 3600),
        ]);
        let now = at(16, 12, 0);
        assert_eq!(secs_on(&engine, dec(14), now), 3600);
        assert_eq!(secs_on(&engine, dec(15), now), 3600);
        // A day that starts at 06:00 keeps the small hours with the day before
        engine.day.start_hour = 6;
        assert_eq!(secs_on(&engine, dec(14), now), 2 * 3600);
        assert_eq!(secs_on(&engine, dec(15), now), 0);
        assert_eq!(engine.day.start_of(dec(15)), at(15, 6, 0));
    }

    #[test]
    fn trimming_an_interrupted_timer_ends_it_when_work_stopped() {
        let (mut engine, card) = utc_engine(600);
        engine.toggle_timer(&card, at(14, 20, 0));
        engine.touch_heartbeats(at(14, 22, 0));
        // The Mac slept until the next morning
        let wake = at(15, 8, 0);
        assert_eq!(engine.detect_recovery_items(wake, 5).len(), 1);
        let events = engine.resolve_recovery(&card, RecoveryAction::TrimAndPause, "mac-a", wake);
        assert!(events.is_empty());
        let SessionEvent::Logged(rec) = engine.commit_active_timer(&card, "mac-a", wake).unwrap() else {
            panic!()
        };
        assert_eq!((rec.duration_secs, rec.ended_at), (2 * 3600, at(14, 22, 0)));
        assert_eq!(secs_on(&engine, dec(14), wake), 2 * 3600);
        assert_eq!(secs_on(&engine, dec(15), wake), 0);
    }

    #[test]
    fn trim_and_run_the_next_day_starts_a_new_session() {
        let (mut engine, card) = utc_engine(600);
        engine.toggle_timer(&card, at(14, 20, 0));
        engine.touch_heartbeats(at(14, 22, 0));
        let wake = at(15, 8, 0);
        let events = engine.resolve_recovery(&card, RecoveryAction::TrimAndContinue, "mac-a", wake);
        assert_eq!(events.len(), 1);
        let timer = &engine.active_timers[&card];
        assert!(timer.running);
        assert_eq!(timer.started_at, wake);
        let later = wake + Duration::minutes(30);
        assert_eq!(secs_on(&engine, dec(14), later), 2 * 3600);
        assert_eq!(secs_on(&engine, dec(15), later), 30 * 60);
    }

    #[test]
    fn keeping_the_away_time_spreads_it_over_the_days_it_covers() {
        let (mut engine, card) = utc_engine(600);
        engine.toggle_timer(&card, at(14, 20, 0));
        engine.touch_heartbeats(at(14, 22, 0));
        let wake = at(15, 2, 0);
        let events = engine.resolve_recovery(&card, RecoveryAction::KeepAll, "mac-a", wake);
        assert_eq!(events.len(), 1);
        assert!(engine.is_card_running(&card));
        assert_eq!(secs_on(&engine, dec(14), wake), 4 * 3600);
        assert_eq!(secs_on(&engine, dec(15), wake), 2 * 3600);
    }

    #[test]
    fn manual_entries_and_edits_can_be_put_on_another_day() {
        let (mut engine, card) = utc_engine(600);
        let now = at(17, 9, 0);
        let added = engine.add_manual_session(&card, "Planning".into(), 90, Some(dec(3)), "mac-a", now);
        let SessionEvent::Logged(rec) = &added else { panic!() };
        assert_eq!(engine.session_day(rec), dec(3));
        assert_eq!(secs_on(&engine, dec(3), now), 90 * 60);

        // Entered shortly after the day began: it stays on today
        let early = engine.add_manual_session(&card, "Early".into(), 120, None, "mac-a", at(17, 0, 30));
        let SessionEvent::Logged(early_rec) = &early else { panic!() };
        assert_eq!(engine.session_day(early_rec), dec(17));

        let id = rec.id.clone();
        let moved = engine
            .update_session(&id, "Planning".into(), 60 * 60, Some(dec(5)), now + Duration::minutes(1))
            .unwrap();
        assert_eq!(secs_on(&engine, dec(3), now), 0);
        assert_eq!(secs_on(&engine, dec(5), now), 3600);

        // The same log read on another Mac gives the same days
        let mut other = utc_engine(600).0;
        other.cards = engine.cards.clone();
        other.apply_events(vec![moved, added, early]);
        assert_eq!(secs_on(&other, dec(5), now), 3600);
        assert_eq!(secs_on(&other, dec(3), now), 0);

        // Leaving the day alone doesn't write a new start time
        let same = engine.update_session(&id, "Planning".into(), 3600, None, now + Duration::minutes(2)).unwrap();
        assert!(matches!(same, SessionEvent::Updated { started_at: None, .. }));
    }

}

/// Last calendar day of the month `date` falls in.
pub fn last_day_of_month(date: NaiveDate) -> NaiveDate {
    let (y, m) = if date.month() == 12 {
        (date.year() + 1, 1)
    } else {
        (date.year(), date.month() + 1)
    };
    NaiveDate::from_ymd_opt(y, m, 1)
        .and_then(|d| d.pred_opt())
        .unwrap_or(date)
}

#[cfg(test)]
mod half_month_tests {
    use super::*;
    use chrono::TimeZone;

    fn bounds(preset: DateRangePreset, y: i32, m: u32, d: u32) -> (NaiveDate, NaiveDate) {
        let now = Local
            .with_ymd_and_hms(y, m, d, 12, 0, 0)
            .unwrap()
            .with_timezone(&Utc);
        let today = NaiveDate::from_ymd_opt(y, m, d).unwrap();
        let _ = now;
        WorkEngine::date_bounds(preset, today, today, today)
    }

    fn ymd(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    #[test]
    fn half_month_bounds() {
        assert_eq!(
            bounds(DateRangePreset::FirstHalf, 2026, 12, 20),
            (ymd(2026, 12, 1), ymd(2026, 12, 15))
        );
        assert_eq!(
            bounds(DateRangePreset::SecondHalf, 2026, 12, 20),
            (ymd(2026, 12, 16), ymd(2026, 12, 31))
        );
        assert_eq!(
            bounds(DateRangePreset::SecondHalf, 2027, 2, 18),
            (ymd(2027, 2, 16), ymd(2027, 2, 28))
        );
        assert_eq!(
            bounds(DateRangePreset::SecondHalf, 2028, 2, 18).1,
            ymd(2028, 2, 29)
        );
        assert_eq!(
            bounds(DateRangePreset::SecondHalf, 2026, 4, 30).1,
            ymd(2026, 4, 30)
        );
    }
}
