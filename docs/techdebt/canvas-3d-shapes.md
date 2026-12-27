# 3D models cannot cut one shape from another and do not export a printer file

**Reason skipped:** objects are whole shapes put against each other, with round holes through flat parts only. Cutting any shape out of another needs real solid geometry, and no one has asked to print a model yet.
**Date:** 2026-12-27
**Where:** `crates/hq-canvas/src/solid/shapes.rs`

## The drawn outlines are a guess at some joins

**Reason skipped:** a line is drawn where depth jumps between neighbouring points and neither face's slope explains it. Where two faces are seen almost exactly edge on, this can draw a faint line on a smooth join or miss a small step. Telling these apart needs to know which faces touch, and ordinary objects do not show it.
**Date:** 2026-12-27
**Where:** `crates/hq-canvas/src/solid/raster.rs`

## Only a square notch on a level edge can reach the edge of its face

**Reason skipped:** that covers doors and tray lips. A round or upright-edge notch needs the outline and the hole to be merged in general.
**Date:** 2026-12-27
**Where:** `crates/hq-canvas/src/solid/mod.rs`
