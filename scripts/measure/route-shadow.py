#!/usr/bin/env python3
"""Topic router shadow log: how the router did, in counts only.

Read-only (mode=ro), prints no message text and no topic names, so the output is safe to paste.
Run it on a copy of the real database:

    python3 -I scripts/measure/route-shadow.py path/to/vault.db --since 2026-12-06

What it prints
  * messages routed, by band (certain / confident / maybe / none).
  * blind accuracy: of messages sent from inside a topic (the owner named the topic), how often the
    router, which does not see that choice, picked the same one. By band, with a Wilson 95% lower
    bound for the confident-or-better bands, which is the number that decides if the card may be
    turned on (spec: lower bound of at least 0.9).
  * latency (median, p95) and how many were embedded on the device.
"""
import argparse
import math
import sqlite3
import statistics as st


def wilson_lower(ok, n, z=1.96):
    if n == 0:
        return 0.0
    p = ok / n
    d = 1 + z * z / n
    c = p + z * z / (2 * n)
    m = z * math.sqrt(p * (1 - p) / n + z * z / (4 * n * n))
    return (c - m) / d


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("db")
    ap.add_argument("--since", default="1970-01-01")
    a = ap.parse_args()
    conn = sqlite3.connect(f"file:{a.db}?mode=ro", uri=True)
    rows = conn.execute(
        "SELECT band, blind_topic, explicit_topic, latency_ms, embedded FROM topic_route_log "
        "WHERE created_at >= ?",
        (a.since,),
    ).fetchall()
    print(f"routed: {len(rows)}")
    for band in ("certain", "confident", "maybe", "none"):
        n = sum(1 for r in rows if r[0] == band)
        print(f"  {band:<10} {n}")
    labelled = [r for r in rows if r[1] is not None and r[2] is not None]
    print(f"labelled (sent from a topic, router had a guess): {len(labelled)}")
    for label, bands in (
        ("certain", ("certain",)),
        ("confident or better", ("certain", "confident")),
        ("maybe", ("maybe",)),
        ("all", ("certain", "confident", "maybe", "none")),
    ):
        sel = [r for r in labelled if r[0] in bands]
        ok = sum(1 for r in sel if r[1] == r[2])
        if sel:
            print(
                f"  {label:<20} {ok}/{len(sel)} = {ok / len(sel):.2f}, "
                f"Wilson lower bound {wilson_lower(ok, len(sel)):.2f}"
            )
        else:
            print(f"  {label:<20} no data")
    lat = sorted(r[3] for r in rows if r[3] is not None)
    if lat:
        p95 = lat[min(len(lat) - 1, int(len(lat) * 0.95))]
        print(f"latency ms: median {st.median(lat):.0f}, p95 {p95}")
    print(f"embedded on device: {sum(1 for r in rows if r[4])}")


if __name__ == "__main__":
    main()
