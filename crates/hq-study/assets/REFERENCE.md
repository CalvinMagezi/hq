# Layout study

Compare ways of building something before buying for it. You write what was measured, what each
option holds and what things cost. HQ works out quantities, totals and drawings.

Lengths are mm. Money is whole shillings (or the study's `currency`). Dates are `YYYY-MM-DD`.

Never fill in a number nobody gave you. A measurement without `value` is unknown, a price without
`price` is unknown, and both stay visible as unknown.

```
{
  "schema": "hq.study.v1",
  "title": "…", "site": "lab-01", "site_entity_id": "uuid, optional",
  "measurements": [
    {"id": "pen.length", "label": "Pen length", "unit": "mm" or "count", "value": 10000,
     "method": "tape", "observed": "2027-01-02", "by": "…", "uncertainty": 50,
     "evidence": ["id of the note, photo or assertion"], "image": "vault/picture.jpg"}
  ],
  "prices": [
    {"id": "post", "label": "Post", "unit": "each", "price": 12000,
     "quoted": "2026-12-20", "source": "who said so"}
  ],
  "alternatives": [
    {"id": "expansion", "name": "Expansion",
     "values": {"post_spacing": 2500},
     "assumptions": ["The ground is level"],
     "elements": [
       {"id": "fence", "name": "Fence", "kind": "fence", "entity_id": "uuid, optional",
        "at": [0, 0], "size": ["pen.length + 4000", "pen.width", "fence.height"],
        "items": [{"id": "posts", "price": "post", "qty": "ceil(2*(w+d)/post_spacing)",
                   "waste_pct": 0, "labour": false}],
        "task": "Set the fence posts", "after": []}
     ]}
  ]
}
```

- `kind`: `box`, `fence` (posts and rails round a rectangle), `roof` (a sheet on four posts)
  or `none` (work or material with nothing to draw, so no `at` or `size`).
- `at` is `[x, y]` on the plan: x to the right, y downwards. `size` is `[width, depth, height]`.
- Sums take numbers, measurement ids, the alternative's `values`, the element's `w`, `d`, `h`,
  `+ - * /`, brackets and `ceil floor round min max`.
- A `value` is a choice (a spacing, a rail count). It cannot stand in for a measurement.
- A unit of `m`, `m2`, `m3`, `kg`, `l`, `day` or `hour` is bought in parts; any other is rounded up.
- A current state, a small fix and a larger change are three alternatives, each complete in itself.
- Element ids never change. Rename with the `rename` change.
