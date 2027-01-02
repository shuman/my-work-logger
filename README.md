<div align="center">

<img src="assets/app-icon-256.png" width="96" alt="My Work Logger icon" />

# My Work Logger

A fast, lightweight, open-source visual time tracker written in **100% Pure Rust** (`eframe` / `egui` on Metal) for freelancers and developers managing multiple clients and projects, with billing reports and client-ready **PDF invoices** built from your tracked time.

[![License: MIT](https://img.shields.io/badge/License-MIT-green.svg)](LICENSE)
![Platform: macOS](https://img.shields.io/badge/platform-macOS-lightgrey)
![Built with Rust](https://img.shields.io/badge/built%20with-Rust-orange?logo=rust)

<img src="docs/screenshots/canvas.jpg" alt="Canvas: color-coded client timer boxes" width="100%" />

</div>

## Screenshots

| Notes board | Billing report |
| :---: | :---: |
| <img src="docs/screenshots/notes.jpg" alt="Sticky notes board" /> | <img src="docs/screenshots/report.jpg" alt="Time report and billing" /> |
| **Memo summary (invoice-ready)** | **Session history drawer** |
| <img src="docs/screenshots/memo-summary.jpg" alt="Memo summary grouped by client and project" /> | <img src="docs/screenshots/history.jpg" alt="Per-box session history and manual entry" /> |

<img src="docs/screenshots/invoice.jpg" alt="An invoice built from tracked time: one row per day and task, every text editable in place" width="100%" />

<sub><b>Invoice</b>: one row per day and task, built from your time log; click any text to change it, then export a PDF.</sub>

<sub>All names and numbers in the screenshots are fictional demo data from <code>scripts/seed-demo.py</code>.</sub>

## Why My Work Logger?

- **Sticky-Note Spatial Canvas:** Every client or project lives as a color-coded timer box on an infinite pan-and-zoom dot-grid canvas.
- **Effortless Start/Stop:** The entire middle zone of each card is a large, tactile Start/Stop button. Run multiple client timers independently.
- **Task Switching = Auto Session Split:** Click any card's description, write your next task, and press `Cmd+Enter` (**New session**)—your current session logs automatically and a new one begins at `00:00:00`. Need to fix a spelling mistake? Click **Fix typo** without splitting.
- **Lightweight & Fast:** Single native Rust binary, zero Electron/webview bloat, **0% CPU when paused**, reactive **1 FPS** redraws while timers tick, and silky-smooth panning/zooming via `Cmd+Tab`.
- **Local-First, Cloud-Sync-Safe (Dropbox / Google Drive / iCloud Drive):** Your data lives on your Mac and the app works the same offline. To share it between computers, pick any synced folder: each Mac publishes its own append-only **per-device monthly `.jsonl` logs** there and picks up the others', so multiple computers merge cleanly with no conflicts and **zero SQLite corruption**.
- **Backups You Can Restore:** A full backup (boxes, notes, invoices, every time entry) is kept automatically each day for 30 days, and **Export Backup / Restore** in Settings saves or merges one file by hand. Restoring only adds what's missing; it never removes or overwrites.
- **Crash & Sleep Resilient:** Running sessions are written to the permanent session log every 5 minutes and whenever you pause or quit, plus a 60-second heartbeat. After a crash, shutdown or sleep, at most a few minutes are missing, and reopening lets you **Keep**, **Trim & Run**, or **Trim & Pause** the away gap.
- **Every Day Keeps Its Own Hours:** A session belongs to the day it started, and a timer still running when the day ends is split right there, so late-night work never lands on the wrong date. You choose what a day is: your local clock or **UTC**, and the hour it starts (see [Days, dates and short sessions](#days-dates-and-short-sessions)).
- **Memos for invoicing:** Each session carries a memo (what you worked on). While typing a memo, the box's recent memos are offered so the same task keeps the same wording.
- **Accurate Billing Reports:** Filter by date range, client group, or billable/learning status; roll up multiple boards under one client; apply **Exact / 15 min / 30 min** rounding; edit sessions inline (memo, duration and day) or add manual entries for today or any earlier day (durations like `90`, `2h`, `120m`, `1h 30m`, `1:30`; a bare number is minutes); and export clean **CSV** files.
- **Memo Summary:** Switch the report to *Memo summary* to see each client → project → memo added up ("Review PR ×30 · 12.5h · $312.50"), and export exactly that as an invoice-ready CSV. Memos match regardless of capitals, extra spaces or a trailing full stop.
- **Invoices:** Pick a client and a period and get an invoice with one row per day and task: date, ticket, what was done, hours. Click any text to change it (dates come with a calendar), mark it **sent** to lock it, record payments in full or in part, export a **PDF** or CSV, and keep every past invoice in one list (see [Invoices](#invoices)).

---

## Quick Start (Build from Source)

### Prerequisites
- Rust stable toolchain (`https://rustup.rs`)
- macOS Xcode Command Line Tools (`xcode-select --install`)

### Run in Release Mode
```bash
cargo run --release
```

### Build & Install Local macOS `.app` (No Apple Developer Account Needed)
```bash
chmod +x scripts/bundle-macos.sh
./scripts/bundle-macos.sh --install
```
This compiles an optimized release binary, generates a Retina `.icns` app icon, applies a local ad-hoc signature (`codesign --sign -`), and installs **My Work Logger.app** into `/Applications` so you can open it via Spotlight and switch effortlessly with `Cmd+Tab`.

---

## Invoices

The **Invoices** tab turns tracked time into something you can send to a client.

1. Click **New invoice** (or **Create invoice** on the Report tab), pick the client and the period. Half months and whole months are one click; any two dates work.
2. The rows are filled in from your time log: **one row per day and task**. Sessions with the same memo on the same day are added up, and a ticket key in the memo (`OIP-16`, `YPI-14184`) gets its own Ticket column.
3. **Click any text to change it**: number, issue date, From, Bill to, period, rate, any row's date, ticket, description or hours, and the notes. There is no edit form and nothing to save; hours take `1.5`, `1h 30m` or `1:30`; dates take `3 Dec` or `2026-12-03`, or pick the day from the calendar that opens under the field. **From** and **Bill to** take as many lines as you need (Enter starts a new one). Add rows of your own or remove rows with the ×. Rows stay in date order: one whose date you changed moves to its place a moment after you leave its fields, not while you are still typing in it.
4. **Export PDF** (or CSV) and send it. Then **Mark as sent**.

- **Draft → Sent → Paid.** A sent or paid invoice is **locked** so it stays exactly as the client received it. **Unlock** puts it back to draft. Only drafts can be deleted.
- **Part payments.** When money arrives, click **Record payment** and enter the amount, the day and an optional note. It is used on that client's oldest unpaid invoice first and the rest carries to the next, so one transfer can cover several invoices. An invoice with some money in shows as **Partly paid** with its balance, turns **Paid** by itself once nothing is owed, and its PDF then shows *Received* and *Balance due*. Opened from one invoice, the payment goes to that invoice first. Payments are listed under the invoice and can be removed there.
- **No time is billed twice.** Time that is already on another invoice is left out of new ones (the dialog tells you how much), unless you tick the box to include it. Deleting a draft frees its time again.
- **Unfinished timers wait.** A session whose timer is still running or paused isn't put on an invoice, because it can still grow. The dialog shows how much is waiting; finish the timer and it can be billed.
- **Rounding** is per row: exact, or to the nearest 0.25 h, 0.5 h or 1 h. Changing it later re-rounds the rows that came from tracked time and leaves hours you typed alone.
- **Rebuild from log** refills a draft's tracked rows for its period (after you fixed a session, say). Rows you added by hand are kept.
- **One rate per invoice.** It starts as the rate most of the time was tracked at; if the client's boxes use different rates the dialog says so, and you can change the rate or the hours on the invoice.
- A new invoice is numbered `INV-2026-001`, `INV-2026-002`, … with the count starting again each year. Type a number in your own style and the next invoice continues that instead (`YPI-0041` → `YPI-0042`). It also copies **From** and the notes from your last invoice, and **Bill to** from that client's last one.
- Invoices sync between your Macs and are part of every backup, like boxes and notes.
- The PDF uses the standard Helvetica fonts, so it covers Western European text; other scripts and symbols such as `৳` are replaced (`৳` becomes `Tk`).

## Days, Dates and Short Sessions

**Settings → Days & Sessions** decides which day your time counts on, everywhere: "Today", reports, CSV exports and invoices.

- **Count days in: Local time or UTC.** With UTC a day runs from 00:00 to 00:00 UTC, whatever your own clock says (06:00 to 06:00 in Bangladesh, for example). Settings shows the hours on this Mac's clock.
- **A day starts at:** midnight by default, or any hour up to 10:00 AM if you often work past midnight and want that to stay on the same day.
- **A session belongs to the day it started.** A timer that is still running when the day ends is split at that moment: the part before stays on the old day and the timer carries on as a new session on the new day. Nothing is lost and no day gets hours from another one.
- **Shortest session** (10 minutes by default, 0 turns it off): tracked sessions shorter than this, such as a timer started by accident, aren't counted anywhere. They stay in the log, so lowering the setting brings them back. Manual entries always count.
- A wrong day can be fixed by hand: editing a session (Report tab or a box's history) lets you move it to another day, and manual entries can be added for any earlier day.

These settings are per Mac. If you use two Macs, set them the same way on both and update the app on both: older versions don't know about invoices or moved days.

---

## Multi-Computer Sync (Dropbox / Google Drive / iCloud Drive)

1. Open **Settings** inside the app and click **Choose Folder…**.
2. Pick a folder inside your Dropbox, Google Drive, or iCloud Drive (e.g. `~/Dropbox/my-work-logger`).
3. Do the same on the other Mac, picking the same folder.

Your chosen path and machine label are saved **only** in your local OS config (`~/Library/Application Support/my-work-logger/config.toml`)—nothing personal is ever stored inside this repository.

The indicator at the top right of the canvas shows the sync state (synced, syncing, waiting, problem). **Click it to sync right now**; otherwise changes are published and fetched every few seconds. How quickly they reach the other Mac after that is up to your cloud drive.

### How sync works
The app itself only ever reads and writes its **internal storage** (`~/Library/Application Support/my-work-logger/data/`), so it keeps working, and never freezes, when the cloud drive is offline, slow, or its app is closed. The sync folder is a mailbox that a background step fills and empties:

```text
this Mac's logs:    internal storage  ->  sync folder      (publish)
other Macs' logs:   sync folder       ->  internal storage (fetch)
```

Every file in the sync folder has **exactly one writer**: each Mac only ever appends to files named after itself. Cloud drives therefore can't create conflicting copies or overwrite another Mac's data.

```text
<your-sync-folder>/                  (internal storage has the same layout)
├── ops/2026-12/
│   ├── macbook-pro-a1b2c3.jsonl     # Box, note & invoice changes made on Mac A (append-only)
│   └── imac-d4e5f6.jsonl            # ...and on Mac B
├── sessions/2026-12/
│   ├── macbook-pro-a1b2c3.jsonl     # Time sessions from Mac A (append-only)
│   └── imac-d4e5f6.jsonl
├── active/
│   └── macbook-pro-a1b2c3.json      # Mac A's running timers (only Mac A writes it)
└── workspace.json, notes.json       # Old format: imported once, never written again
```

- Each change is one line: *"set these fields of this box/note, at this time"*. Every Mac folds all lines from all Macs together; for each field the latest change wins. That result doesn't depend on order, delays or duplicates, so all Macs converge to the same state, and two different edits to the same box (one Mac moves it, the other renames it) both survive.
- Timestamps come from a hybrid clock that always moves past everything already seen, so a Mac whose clock runs ahead can't shadow newer edits.
- Files are compared **line by line**: a sync pass appends the lines the other side is missing and never removes or rewrites anything. A file the cloud drive truncated, replaced or delivered late only delays data; it can't lose any, and this Mac republishes whatever went missing.
- Deleting a note is an explicit "deleted" line. Nothing is ever removed because a file is missing, half-downloaded or replaced mid-sync.
- Publishing and fetching run on separate background threads, so a download that is stuck never holds back this Mac's own changes.

### One timer per box across Macs
While a box's timer runs on one Mac, that box is **locked (read-only)** on the others and shows "Locked · running on <Mac>". The running Mac sends a sign of life every minute; if none arrives for 5 minutes (Mac asleep, off, or offline) the box unlocks. Because the lock travels through the cloud drive it arrives with the drive's delay: if both Macs start the same box in that window, both sessions are simply kept.

### Backups
- A full backup is written to `~/Library/Application Support/my-work-logger/backups/<date>/backup.json` at launch and every 30 minutes, keeping the last 30 days. It is outside the sync folder, so no sync problem can reach it.
- **Settings → Export Backup…** saves the same file anywhere you like; **Restore…** merges a backup into your data (a safety copy of the current state is saved first).

### Changing or joining a sync folder
- **Choosing a folder** adds this Mac's logs to whatever is already there, and brings in what other Macs keep there, so everyone's data simply adds up. Untouched sample boxes are removed first.
- **Stop Syncing** leaves everything in internal storage and in the folder.
- Each Mac has its own device id. If settings are copied to a new Mac (e.g. by Migration Assistant), it gets a fresh id automatically.
- Versions that kept the data inside the sync folder are moved to internal storage automatically on first launch; the folder itself is left exactly as it is.

---

## Keyboard Shortcuts

- **Drag empty canvas:** Draw a selection box around boxes (hold `Shift` / `Cmd` to add to the selection)
- **Drag any box:** Move it; if it's part of the selection, the whole group moves together
- **`Shift` / `Cmd` + click a box:** Add it to / remove it from the selection
- **`Cmd + A` / `Esc`:** Select all visible boxes / Clear the selection
- **Two-finger scroll / Space + Drag / Middle-click Drag:** Pan canvas
- **Trackpad pinch / `Cmd` + Scroll:** Zoom toward cursor (`35%`–`220%`)
- **`+` / `-` / `0`:** Zoom in / Zoom out / Fit all boxes
- **`Cmd+Enter` (while editing description):** Log current session & start new session
- **`Esc` (while editing description):** Cancel edit

### Notes board

- **Double-click empty board / `N` / "+ New note":** Add a sticky note and start typing
- **Double-click a note / `Enter` on a selected note:** Edit it; click outside, `Esc` or `Cmd+Enter` to finish
- **Drag a note's folded corner:** Resize it. Text shrinks to fit, and the note grows if it still needs room, so nothing is ever cut off
- **Drag empty board / `Shift`+click / `Cmd + A`:** Select notes; drag any selected note to move the group
- **Selection toolbar:** Recolour, align, distribute, Archive or Delete
- **`Backspace` / `Delete`:** Delete selected notes (`Cmd + Z` brings them back)
- **Colour chips:** Show only one colour; "Archived (N)" restores or permanently deletes archived notes

---

## Try It with Demo Data

Want to explore the app (or take screenshots) without touching your real workspace? Generate a throwaway demo home with fictional clients, notes and ~6 weeks of sessions, then point the app at it:

```bash
python3 scripts/seed-demo.py /tmp/mwl-demo
HOME=/tmp/mwl-demo cargo run --release
```

Everything (config, data, backups, window state) stays inside `/tmp/mwl-demo`.

---

## Contributing

Issues and pull requests are welcome. Before opening a PR:

```bash
cargo fmt
cargo clippy --all-targets
cargo test
```

Please never commit personal config or time logs; `.gitignore` already excludes `config.toml`, `workspace.json` and `*.jsonl`.

---

## License

MIT — see [LICENSE](LICENSE).
