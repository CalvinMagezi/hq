# A tile's trend arrow and sparkline are still read in the browser

**Reason skipped:** The tile's number, a plot's chart and the dropdown filters now come from HQ (`/api/suite/tile` and `/plot`), so the page, the chat and the exported file agree. The `trend=yes` arrow and sparkline need the individual cells of the column, which the tile route does not return, so they are still worked out by `dashQuery.ts` and `sheetCalc.ts`.
**Date:** 2026-12-03
**Where:** `apps/hq-web/src/components/suite/DashboardView.tsx` (`Tile`), `apps/hq-web/src/lib/dashQuery.ts`
**Remove when:** the tile route can return the cells it read (or a short series), and the trend is drawn from that.

The page already draws a trend only when the browser read as many cells as HQ did (`cells`), so a column of formulas the browser cannot work out shows no trend instead of a wrong one. `dashQuery.ts` stays as the offline fallback; the page marks that figure "Approximate".
