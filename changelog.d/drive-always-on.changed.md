**HQ drives every helper it starts, and nobody switches it.** Drive is on from the first minute and
there is no switch for it anywhere: the Watching panel, the settings page, the `harness_session_mode`
tool, the `drive` argument and `POST /api/harness-sessions/<id>/drive` are gone. A goal or
definition of done that is too thin is filled in by HQ instead of stopping Drive, a helper waiting
behind the driven-session cap is promoted when a slot frees, and one that gave its slot up for
idling is promoted again as soon as it works. A helper that is stuck (instruction budget,
key allowance, no progress) is first handed to another lane before Drive pauses.
