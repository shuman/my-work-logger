#!/usr/bin/env python3
"""Generate a self-contained demo workspace for My Work Logger.

Creates a throwaway HOME directory containing a local config, project boxes,
sticky notes, ~6 weeks of session history and two running timers. Launch the
app with that HOME to explore it (or take screenshots) without touching your
real data:

    python3 scripts/seed-demo.py /tmp/mwl-demo
    HOME=/tmp/mwl-demo cargo run --release

All names and numbers are fictional.
"""

import json
import random
import sys
import uuid
from datetime import datetime, time, timedelta, timezone
from pathlib import Path

DEVICE_ID = "demo-macbook-a1b2c3"
DEVICE_NAME = "Demo MacBook"

# (title, client, billable, rate, colour, current memo, memos used in history)
CARDS = [
    ("Checkout Redesign", "Northwind Traders", True, 95.0, "#22c55e",
     "Stripe webhook retries + idempotency keys",
     ["Review PR", "Stripe webhook handling", "Cart state refactor", "Client call", "Fix flaky e2e tests"]),
    ("Mobile API", "Bluefin Health", True, 110.0, "#3b82f6",
     "Paginate /appointments endpoint",
     ["Auth token refresh", "Review PR", "Write OpenAPI spec", "Sprint planning", "Rate limiting middleware"]),
    ("Marketing Site", "Copperleaf Studio", True, 75.0, "#f59e0b",
     "Hero animation + Lighthouse pass",
     ["Landing page build", "CMS integration", "Client call", "Image optimisation"]),
    ("Data Pipeline", "Orbital Analytics", True, 120.0, "#14b8a6",
     "Backfill November events",
     ["dbt model cleanup", "Airflow DAG fixes", "Review PR", "Cost report query"]),
    ("Support Retainer", "Northwind Traders", True, 85.0, "#f43f5e",
     "Triage weekend tickets",
     ["Bug triage", "Hotfix deploy", "Customer email follow-up"]),
    ("Learning & R&D", "Personal", False, 0.0, "#a855f7",
     "Reading: Rust async internals",
     ["Rust async deep dive", "egui experiments", "Conference talk notes"]),
]

NOTES = [
    ("yellow", "Invoice Northwind by Friday", 40, 40, 220, 220),
    ("pink", "Bluefin: ask about staging DB access", 290, 40, 220, 220),
    ("blue", "Ideas\n- Weekly summary email\n- Dark-mode export\n- Keyboard-only flow", 540, 40, 280, 220),
    ("green", "Ship v1.2 of the checkout before Black Friday", 40, 290, 220, 220),
    ("purple", "Read: DDIA chapter 5 (replication)", 290, 290, 220, 220),
    ("orange", "Call Copperleaf re: hero copy", 540, 290, 280, 220),
]


def iso(dt: datetime) -> str:
    return dt.astimezone(timezone.utc).strftime("%Y-%m-%dT%H:%M:%S.%fZ")


def main() -> None:
    if len(sys.argv) != 2:
        sys.exit("usage: seed-demo.py <demo-home-dir>")
    home = Path(sys.argv[1]).expanduser().resolve()
    cfg_dir = home / "Library" / "Application Support" / "my-work-logger"
    data_dir = cfg_dir / "data-demo"
    if cfg_dir.exists():
        sys.exit(f"{cfg_dir} already exists; pick an empty directory")
    for sub in ("ops", "sessions", "active"):
        (data_dir / sub).mkdir(parents=True, exist_ok=True)

    rng = random.Random(42)
    now = datetime.now(timezone.utc)
    local_tz = datetime.now().astimezone().tzinfo

    (cfg_dir / "config.toml").write_text(
        f'data_dir = "{data_dir}"\n'
        f'device_id = "{DEVICE_ID}"\n'
        f'device_name = "{DEVICE_NAME}"\n'
        'theme = "dark"\ncurrency_symbol = "$"\ndefault_rounding = "exact"\n'
        "recovery_gap_mins = 5\nsnap_to_grid = true\n"
        "pan_x = 0.0\npan_y = 0.0\nzoom = 1.0\n"
        "notes_pan_x = 0.0\nnotes_pan_y = 0.0\nnotes_zoom = 1.0\n"
        'dock_badge = true\nmachine_id = ""\n'
    )

    cards = []
    for i, (title, client, billable, rate, color, desc, _) in enumerate(CARDS):
        cards.append({
            "id": str(uuid.UUID(int=rng.getrandbits(128))),
            "title": title, "client": client, "billable": billable,
            "hourly_rate": rate, "color_hex": color,
            "x": 40.0 + (i % 3) * 360.0, "y": 40.0 + (i // 3) * 300.0,
            "z_index": i + 1, "archived": False, "current_desc": desc,
            "updated_at": iso(now),
        })
    (data_dir / "workspace.json").write_text(json.dumps({"version": 1, "cards": cards}, indent=2))

    notes = []
    for i, (color, text, x, y, w, h) in enumerate(NOTES):
        notes.append({
            "id": str(uuid.UUID(int=rng.getrandbits(128))), "text": text, "color": color,
            "x": float(x), "y": float(y), "w": float(w), "h": float(h),
            "z_index": i + 1, "archived": False,
            "created_at": iso(now), "updated_at": iso(now),
        })
    (data_dir / "notes.json").write_text(json.dumps({"version": 1, "notes": notes}, indent=2))

    # ~6 weeks of weekday sessions, 9:00-18:00 local time
    by_month: dict[str, list[str]] = {}
    today = datetime.now(local_tz).date()
    for back in range(42, -1, -1):
        day = today - timedelta(days=back)
        if day.weekday() >= 5 and rng.random() < 0.85:
            continue
        cursor = datetime.combine(day, time(9, rng.randint(0, 30)), tzinfo=local_tz)
        end_of_day = datetime.combine(day, time(18, 0), tzinfo=local_tz)
        if back == 0:  # today: stop a bit before "now" so running timers follow on
            end_of_day = min(end_of_day, datetime.now(local_tz) - timedelta(hours=1))
        while cursor < end_of_day:
            idx = rng.choices(range(len(CARDS)), weights=[5, 5, 3, 3, 2, 1])[0]
            dur = rng.choice([15, 25, 30, 45, 60, 75, 90, 120]) * 60 + rng.randint(0, 240)
            start, end = cursor, cursor + timedelta(seconds=dur)
            if end > end_of_day:
                break
            rec = {
                "event": "logged", "id": str(uuid.UUID(int=rng.getrandbits(128))),
                "card_id": cards[idx]["id"], "description": rng.choice(CARDS[idx][6]),
                "started_at": iso(start), "ended_at": iso(end), "duration_secs": dur,
                "manual": False, "device_id": DEVICE_ID, "updated_at": iso(end), "deleted": False,
            }
            month = end.astimezone(timezone.utc).strftime("%Y-%m")
            by_month.setdefault(month, []).append(json.dumps(rec))
            cursor = end + timedelta(minutes=rng.randint(5, 40))
    for month, lines in by_month.items():
        d = data_dir / "sessions" / month
        d.mkdir(parents=True, exist_ok=True)
        (d / f"{DEVICE_ID}.jsonl").write_text("\n".join(lines) + "\n")

    # Two running timers and one paused one, so the canvas looks alive
    timers = []
    for idx, elapsed, running in ((0, 47 * 60 + 12, True), (3, 1 * 3600 + 18 * 60 + 5, True), (1, 22 * 60 + 40, False)):
        started = now - timedelta(seconds=elapsed)
        timers.append({
            "card_id": cards[idx]["id"], "session_id": str(uuid.uuid4()),
            "description": cards[idx]["current_desc"],
            "accumulated_secs": 0 if running else elapsed, "running": running,
            "started_at": iso(started), "resumed_at": iso(started) if running else None,
            "last_heartbeat": iso(now), "logged_secs": 0, "logged_desc": "",
        })
    (data_dir / "active" / f"{DEVICE_ID}.json").write_text(json.dumps({
        "device_id": DEVICE_ID, "device_name": DEVICE_NAME,
        "updated_at": iso(now), "timers": timers,
    }, indent=2))

    total = sum(len(v) for v in by_month.values())
    print(f"Demo workspace ready: {len(cards)} boxes, {len(notes)} notes, {total} sessions")
    print(f'Run it with:  HOME="{home}" cargo run --release')


if __name__ == "__main__":
    main()
