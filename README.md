<div align="center">

<img src="assets/app-icon-256.png" width="96" alt="My Work Logger icon" />

# My Work Logger

A fast, lightweight, open-source visual time tracker written in **100% Pure Rust** (`eframe` / `egui` on Metal) for freelancers and developers managing multiple clients and projects.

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

<sub>All names and numbers in the screenshots are fictional demo data from <code>scripts/seed-demo.py</code>.</sub>

## Why My Work Logger?

- **Sticky-Note Spatial Canvas:** Every client or project lives as a color-coded timer box on an infinite pan-and-zoom dot-grid canvas.
- **Effortless Start/Stop:** The entire middle zone of each card is a large, tactile Start/Stop button. Run multiple client timers independently.
- **Task Switching = Auto Session Split:** Click any card's description, write your next task, and press `Cmd+Enter` (**New session**)—your current session logs automatically and a new one begins at `00:00:00`. Need to fix a spelling mistake? Click **Fix typo** without splitting.
- **Lightweight & Fast:** Single native Rust binary, zero Electron/webview bloat, **0% CPU when paused**, reactive **1 FPS** redraws while timers tick, and silky-smooth panning/zooming via `Cmd+Tab`.
- **Cloud-Sync-Safe (Dropbox / Google Drive):** Store your data in any custom folder (configured locally outside this repo). Uses atomic `workspace.json` + append-only **per-device monthly `.jsonl` logs** + live file watching so multiple computers merge cleanly with **zero SQLite corruption**.
- **Crash & Sleep Resilient:** Running sessions are written to the permanent session log every 5 minutes and whenever you pause or quit, plus a 60-second heartbeat. After a crash, shutdown or sleep, at most a few minutes are missing, and reopening lets you **Keep**, **Trim & Run**, or **Trim & Pause** the away gap. A session paused on one day and resumed on another is split, so each day's time stays on its day.
- **Memos for invoicing:** Each session carries a memo (what you worked on). While typing a memo, the box's recent memos are offered so the same task keeps the same wording.
- **Accurate Billing Reports:** Filter by date range, client group, or billable/learning status; roll up multiple boards under one client; apply **Exact / 15 min / 30 min** rounding; edit sessions inline or add manual entries (durations like `90`, `2h`, `120m`, `1h 30m`, `1:30`; a bare number is minutes); and export clean **CSV** files.
- **Memo Summary:** Switch the report to *Memo summary* to see each client → project → memo added up ("Review PR ×30 · 12.5h · $312.50"), and export exactly that as an invoice-ready CSV. Memos match regardless of capitals, extra spaces or a trailing full stop.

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

## Multi-Computer Sync (Dropbox / Google Drive)

1. Open **Settings** inside the app and click **Choose Folder…**.
2. Pick a folder inside your Dropbox, Google Drive, or iCloud Drive (e.g. `~/Dropbox/my-work-logger`).
3. Your chosen path and machine label are saved **only** in your local OS config (`~/Library/Application Support/my-work-logger/config.toml`)—nothing personal is ever stored inside this repository.

### How sync works
Every file in the sync folder has **exactly one writer**: each Mac only ever appends to files named after itself. Cloud drives (Google Drive, Dropbox, iCloud) therefore can't create conflicting copies or overwrite another Mac's data.

```text
<your-sync-folder>/
├── ops/2026-12/
│   ├── macbook-pro-a1b2c3.jsonl     # Box & note changes made on Mac A (append-only)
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
- Deleting a note is an explicit "deleted" line. Nothing is ever removed because a file is missing, half-downloaded or replaced mid-sync; such files simply contribute nothing new until they're complete.
- Changes are picked up from file events plus a light check every few seconds that only reads newly appended bytes.
- One local backup of boxes and notes per day (last 30 days) is kept in `~/Library/Application Support/my-work-logger/backups/`, outside the sync folder.

### Changing or joining a sync folder
- **Moving to an empty folder:** this Mac's logs are copied there; the old folder is left untouched as a backup.
- **Joining a folder another Mac already uses:** this Mac's logs are added to what's there, so both Macs' data simply adds up. Untouched sample boxes are left out.
- Each Mac has its own device id. If settings are copied to a new Mac (e.g. by Migration Assistant), it gets a fresh id automatically.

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
