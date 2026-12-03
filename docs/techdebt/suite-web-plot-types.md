# The web works out a dashboard's `where`, `group`, tiles and plots in the browser

**Reason skipped:** the dashboard's `where` and `group` are worked out in the browser (`dashQuery.ts`) so a dropdown can narrow a view without writing the note. The server's `/api/suite/plot` and `/tile` take only a note and a block number: the `where` and `group` they use are the ones written in the block, never one sent with the request. So the browser reads the sheet rows itself.
**Date:** 2026-11-20
**Where:** `apps/hq-web/src/lib/dashQuery.ts`, `apps/hq-web/src/lib/sheetCalc.ts`, `apps/hq-web/src/components/suite/DashboardView.tsx`, `apps/hq-web/src/components/chat/ReplyExtras.tsx`
**Remove when:** `/api/suite/tile` and `/plot` accept a `where` and `group` from the request and the dashboard, its plots and the inline sheets in chat use them, with the browser path kept only as an offline fallback that says it is approximate.

If the two engines disagree on an edge (a text compare, a cell that is a formula the browser cannot work out) the page and an exported file can differ. `sheetCalc.ts` works out five functions (`SUM`, `COUNT`, `MIN`, `MAX`, `AVERAGE`) and a cell whose formula it cannot work out counts as empty in a filter or a tile, with no warning. The sheet grid is the exception: it asks `GET /api/suite/sheet` for the cells the browser cannot work out (`useServerValues` in `SheetView.tsx`), but the dashboard's tiles and plots and the inline sheets in chat have no such fallback.

History (rewritten 2026-12-03): this file began as "the web draws only the plot types the plot format has". That part is closed: `area`, `stacked` and `scatter` are in `hq-suite-md`, in the server's plot code (`hq-suite-adapter::sheets`), in the `.xlsx` writer, and drawn by `PlotView.tsx`.
