-- Which extractor wrote each memory's summary: the model ('model'), the on-device extractor
-- ('local', when no model is set up) or the on-device extractor after a model call failed
-- ('fallback'). Older rows stay empty. `hq memory stats` counts the fallbacks, so a provider that
-- keeps failing shows up instead of quietly lowering the quality of what HQ writes down.
ALTER TABLE memories ADD COLUMN extractor TEXT NOT NULL DEFAULT '';
