#!/usr/bin/env python3
"""Deterministic synthetic dataset generator matching the Night Handover Console PRD."""

import csv
import math
import os
import random
from datetime import datetime, timedelta, timezone

OUT_DIR = os.path.join(os.path.dirname(os.path.dirname(os.path.abspath(__file__))), "data")
SEED = 42

START_UTC = datetime(2026, 12, 7, 0, 0, 0, tzinfo=timezone.utc)
INTERVALS = 576  # 48h * 12 per hour
NUM_SITES = 160
CELLS_PER_SITE = 3  # 480 cells total

VENDORS = ["ALPHA", "BRAVO", "CHARLIE"]
BANDS = [900, 1800, 2100, 3500]
CLUSTERS = ["CL-NORTH", "CL-SOUTH", "CL-EAST", "CL-WEST", "CL-CENTRAL"]


def fmt_ist(dt_utc: datetime, extra_spaces: bool = False) -> str:
    ist = dt_utc + timedelta(hours=5, minutes=30)
    hour12 = ist.hour % 12
    if hour12 == 0:
        hour12 = 12
    ampm = "AM" if ist.hour < 12 else "PM"
    sep = "  " if extra_spaces else " "
    return f"{ist.day:02d}/{ist.month:02d}/{ist.year:04d}{sep}{hour12}:{ist.minute:02d}:{ist.second:02d}{sep}{ampm}"


def main() -> None:
    os.makedirs(OUT_DIR, exist_ok=True)
    rng = random.Random(SEED)

    cells = []
    for s_idx in range(NUM_SITES):
        site_id = f"MH{1001 + s_idx}"
        cluster = CLUSTERS[s_idx % len(CLUSTERS)]
        vendor = VENDORS[s_idx % len(VENDORS)]
        for c_num in range(1, CELLS_PER_SITE + 1):
            cell_id = f"{site_id}-{c_num}"
            band = BANDS[(s_idx + c_num) % len(BANDS)]
            status = "active"
            decomm = ""
            # Mark 3 cells as decommissioned
            if cell_id in ("MH1015-3", "MH1060-2", "MH1140-1"):
                status = "decommissioned"
                decomm = "2026-12-07T12:00:00Z"
            cells.append({
                "cell_id": cell_id,
                "site_id": site_id,
                "cluster": cluster,
                "vendor": vendor,
                "band_mhz": band,
                "status": status,
                "decommissioned_at": decomm,
            })

    # Write cells.csv with intentional messy whitespace matching PRD section 4 / T8.1
    cells_path = os.path.join(OUT_DIR, "cells.csv")
    with open(cells_path, "w", newline="", encoding="utf-8") as f:
        f.write("cell_id , site_id , cluster , vendor , band_mhz , status , decommissioned_at\n")
        for idx, c in enumerate(cells):
            pad = " " if idx % 5 == 0 else ""
            f.write(
                f"{c['cell_id']}{pad} , {pad}{c['site_id']} , {c['cluster']} , "
                f"{c['vendor']} , {c['band_mhz']} , {c['status']} , {c['decommissioned_at']}\n"
            )

    # Define maintenance windows (stored in IST with trailing '|' and irregular spacing)
    maint_windows_utc = [
        # Fully covers planned outage on MH1005 (Day 1 night IST -> UTC 20:30-22:30)
        ("CRQ-9001", "MH1005", "RRU Firmware Upgrade", START_UTC + timedelta(hours=20, minutes=30), START_UTC + timedelta(hours=22, minutes=30)),
        # Planned outage on MH1022
        ("CRQ-9002", "MH1022", "Battery Bank Swap", START_UTC + timedelta(hours=3, minutes=0), START_UTC + timedelta(hours=5, minutes=0)),
        # Planned outage on MH1075 (Day 2)
        ("CRQ-9003", "MH1075", "Backhaul Fiber Cutover", START_UTC + timedelta(hours=26, minutes=0), START_UTC + timedelta(hours=28, minutes=30)),
        # Maintenance window on MH1033 where actual outage spills 10 mins past end -> unplanned!
        ("CRQ-9004", "MH1033", "Antenna Tilt Adjustment", START_UTC + timedelta(hours=10, minutes=0), START_UTC + timedelta(hours=11, minutes=0)),
        # Maintenance window on MH1110 (quiet maintenance)
        ("CRQ-9005", "MH1110", "Power Cabinet Inspection", START_UTC + timedelta(hours=30, minutes=0), START_UTC + timedelta(hours=31, minutes=30)),
    ]

    maint_path = os.path.join(OUT_DIR, "maintenance.csv")
    with open(maint_path, "w", newline="", encoding="utf-8") as f:
        f.write("ticket,site_id,activity,start_ist,end_ist|\n")
        for idx, (ticket, site, act, s_utc, e_utc) in enumerate(maint_windows_utc):
            extra = idx % 2 == 1
            f.write(f" {ticket} , {site} , {act} , {fmt_ist(s_utc, extra)} , {fmt_ist(e_utc, extra)} |\n")

    # Configure injected events in slot indices (0..575)
    # 1. Planned incidents (inside maintenance windows)
    down_intervals = {}  # cell_id -> set of down slots
    missing_intervals = {}  # cell_id -> set of missing slots

    def add_down(cid, slots):
        down_intervals.setdefault(cid, set()).update(slots)

    def add_missing(cid, slots):
        missing_intervals.setdefault(cid, set()).update(slots)

    # MH1005-1 and MH1005-2 overlapping inside CRQ-9001 (20:30Z = slot 246 .. 22:30Z = slot 270)
    add_down("MH1005-1", range(248, 256))
    add_down("MH1005-2", range(252, 260))

    # MH1022-3 inside CRQ-9002 (03:00Z = slot 36 .. 05:00Z = slot 60)
    add_down("MH1022-3", range(40, 48))

    # MH1075-1 inside CRQ-9003 (26:00Z = slot 312 .. 28:30Z = slot 342)
    add_down("MH1075-1", range(315, 325))

    # 2. Unplanned incidents
    # MH1033-1 starts inside CRQ-9004 (slot 120..132) but spills to 134 -> UNPLANNED
    add_down("MH1033-1", range(122, 134))

    # MH1010-1 & MH1010-2 overlapping unplanned site incident
    add_down("MH1010-1", range(80, 88))
    add_down("MH1010-2", range(84, 92))

    # MH1050-1 two separate non-overlapping incidents
    add_down("MH1050-1", range(150, 154))
    add_down("MH1050-1", range(400, 407))

    # MH1088-2 single long outage
    add_down("MH1088-2", range(350, 368))

    # MH1120-1 & MH1120-3 overlapping unplanned incident
    add_down("MH1120-1", range(490, 500))
    add_down("MH1120-3", range(495, 505))

    # MH1145-2 unplanned incident crossing end of dataset
    add_down("MH1145-2", range(570, 576))

    # Isolated single downs (NOT incidents per R5)
    add_down("MH1001-1", [100])
    add_down("MH1012-2", [210])
    # D M D broken run (NOT incident per Assumption 2)
    add_down("MH1018-1", [170, 172])
    add_missing("MH1018-1", [171])

    # Random missing slots (~0.3% across network)
    for c in cells:
        cid = c["cell_id"]
        if c["status"] == "decommissioned":
            # Stop sending after decommissioned_at (slot 144)
            add_missing(cid, range(145, INTERVALS))
            continue
        for _ in range(rng.randint(0, 3)):
            s = rng.randint(0, INTERVALS - 1)
            if s not in down_intervals.get(cid, set()):
                add_missing(cid, [s])

    # 3. Planted Sleeping Cells on Day 2 (slots 288..575)
    # Available (avail_sec=300), zero traffic/rrc/calls during busy daytime hours!
    sleeping_plants = {
        "MH1042-2": range(372, 420),  # Day 2 07:00Z - 11:00Z (48 intervals = 4h)
        "MH1087-1": range(420, 468),  # Day 2 11:00Z - 15:00Z (48 intervals = 4h)
        "MH1123-3": range(396, 444),  # Day 2 09:00Z - 13:00Z (48 intervals = 4h)
    }

    # Naturally quiet night cells (low traffic at night BOTH Day 1 and Day 2 -> NOT sleeping)
    quiet_night_cells = {"MH1003-1", "MH1029-2", "MH1099-3"}

    # Counter restart slots
    restart_cells = {
        "MH1002-1": 200,
        "MH1044-3": 330,
        "MH1091-2": 110,
        "MH1135-1": 450,
    }

    # Build canonical rows first, then emit in realistic arrival order with late rows + duplicates
    arrival_events = []  # (arrival_slot_float, row_dict)

    for c_idx, c in enumerate(cells):
        cid = c["cell_id"]
        counter = rng.randint(50_000_000, 500_000_000)
        base_scale = 0.7 + (c_idx % 7) * 0.15
        downs = down_intervals.get(cid, set())
        miss = missing_intervals.get(cid, set())
        sleep_range = sleeping_plants.get(cid, range(0, 0))

        for slot in range(INTERVALS):
            if slot in miss:
                continue

            ts = START_UTC + timedelta(minutes=5 * slot)
            ts_str = ts.strftime("%Y-%m-%dT%H:%M:%SZ")

            # Diurnal traffic curve (peak around 10:00-18:00 UTC, trough around 01:00-04:00 UTC)
            hour_of_day = (slot % 288) / 12.0
            diurnal = 0.55 + 0.45 * math.sin((hour_of_day - 6.0) * math.pi / 12.0)

            if cid in quiet_night_cells and (hour_of_day < 5.0 or hour_of_day > 22.0):
                diurnal = 0.01

            if slot in downs:
                avail_sec = 0
                delta_bytes = 0
                prb = 0.0
                rrc = 0
                drops = rng.randint(0, 3)
                attempts = rng.randint(0, 5)
            elif slot in sleep_range:
                # Sleeping cell: reports healthy availability, carries 0 traffic!
                avail_sec = 300
                delta_bytes = 0
                prb = 0.2 if rng.random() < 0.2 else 0.0
                rrc = 0
                drops = 0
                attempts = 0
            else:
                avail_sec = 300 if rng.random() > 0.01 else rng.randint(250, 299)
                if slot == restart_cells.get(cid):
                    # Counter restart: new counter starts low
                    delta_bytes = int(rng.uniform(2_500_000, 6_000_000) * diurnal * base_scale)
                    counter = delta_bytes
                else:
                    delta_bytes = int(rng.uniform(3_000_000, 12_000_000) * diurnal * base_scale)
                    counter += delta_bytes
                prb = round(min(99.5, max(1.0, 15.0 + 62.0 * diurnal * base_scale + rng.uniform(-6, 6))), 2)
                rrc = int(max(1, 25 + 140 * diurnal * base_scale + rng.randint(-10, 10)))
                attempts = int(rrc * rng.uniform(1.1, 1.5))
                drops = rng.randint(0, 2) if rng.random() < 0.1 else 0

            # Occasional empty prb_util per R7
            prb_str = "" if (slot not in downs and rng.random() < 0.008) else f"{prb:.2f}"

            row = {
                "ts": ts_str,
                "cell_id": cid,
                "dl_bytes_total": counter,
                "prb_util": prb_str,
                "rrc_conn": rrc,
                "drop_calls": drops,
                "call_attempts": attempts,
                "avail_sec": avail_sec,
                "is_dup": False,
            }

            # 1.2% late arrival up to 2 hours (24 slots)
            delay = 0.0
            if rng.random() < 0.012:
                delay = rng.uniform(1.0, 23.5)
            arrival_events.append((slot + delay + rng.uniform(0.0, 0.9), row, False))

            # 0.8% duplicates (some arriving with lower ingest_seq AFTER higher, some before)
            if rng.random() < 0.008:
                dup_row = dict(row)
                # Slightly perturbed bytes in loser duplicate to verify R1 picks highest ingest_seq!
                dup_row["dl_bytes_total"] = max(0, counter - rng.randint(1000, 50000))
                dup_delay = delay + rng.uniform(0.1, 10.0)
                # Clamp dup arrival within 2h
                dup_delay = min(dup_delay, 23.8)
                arrival_events.append((slot + dup_delay, dup_row, True))

    # Sort by arrival order
    arrival_events.sort(key=lambda x: x[0])

    kpi_path = os.path.join(OUT_DIR, "kpi_5min.csv")
    seq = 1000
    with open(kpi_path, "w", newline="", encoding="utf-8") as f:
        writer = csv.writer(f)
        writer.writerow([
            "ingest_seq", "ts", "cell_id", "dl_bytes_total", "prb_util",
            "rrc_conn", "drop_calls", "call_attempts", "avail_sec",
        ])
        for idx, (_, row, is_dup) in enumerate(arrival_events):
            seq += 1
            # Occasionally inject reversed seq for duplicate testing (T1.2)
            out_seq = seq - 5 if (is_dup and idx % 2 == 0) else seq
            writer.writerow([
                out_seq,
                row["ts"],
                row["cell_id"],
                row["dl_bytes_total"],
                row["prb_util"],
                row["rrc_conn"],
                row["drop_calls"],
                row["call_attempts"],
                row["avail_sec"],
            ])
            # Inject 3 malformed rows to test robustness (T8.3)
            if idx in (5000, 125000, 210000):
                f.write("bad_seq,not-a-timestamp,MH1001-1,abc\n")

    print(f"Generated dataset in {OUT_DIR}:")
    print(f"  cells.csv: {len(cells)} cells")
    print(f"  maintenance.csv: {len(maint_windows_utc)} windows")
    print(f"  kpi_5min.csv: {len(arrival_events) + 3} rows")


if __name__ == "__main__":
    main()
