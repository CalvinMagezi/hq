#!/usr/bin/env bash
# Writes the invented notes that go with seed.py into a demo vault folder:
#   scripts/media/demo/seed-vault.sh <vault folder>
set -euo pipefail
dir="${1:?usage: seed-vault.sh <vault folder>}/Notebooks"
note() { mkdir -p "$dir/$(dirname "$1")"; cat > "$dir/$1.md"; }
note "Café/Café launch list" <<'N'
---
title: Café launch list
tags: [cafe-website]
---

# Café launch list

What has to be true before the site goes live.

- [x] Contact page with a map
- [x] Loads in under two seconds
- [x] Booking form counts seats
- [ ] Photos for six dishes
- [ ] Opening hours in the footer

## Decisions

The button uses the **green from the logo**. We close on Mondays, so the form hides them.

| Page | Status |
|---|---|
| Home | Done |
| Menu | Needs photos |
| Booking | In review |
N
note "Café/Menu, spring" <<'N'
# Menu, spring

Flat white, cardamom bun, tomato toast, lentil soup, lemon cake, iced hibiscus.
N
note "Garden/Garden planner" <<'N'
---
title: Garden planner
tags: [garden-planner]
---

# Garden planner

Beds two and three get beans and courgettes. Basil goes by the kitchen door.

- Sow the beans after the last frost.
- Order seeds by Friday.
N
note "Garden/Seed list" <<'N'
# Seed list

Tomatoes, courgettes, runner beans, basil.
N
note "Trips/Cabins by the lake" <<'N'
---
title: Cabins by the lake
tags: [trip-to-the-lakes]
---

# Cabins by the lake

Three cabins compared on price, beds and the walk to the water. The one with the boat wins.
N
note "Reading/Reading group" <<'N'
# Reading group

Two chapters left before the 14th. Bring the question about the lighthouse.
N
note "Meetings/Café tasting plan" <<'N'
# Café tasting plan

## Agenda

Taste the six spring dishes and pick the photo order.

## Actions

- Send the photo list to the kitchen.
N
echo "Wrote the demo notes under $dir."
