-- Settling a team (team orchestration brief T6). A lead that delegates with `report: "when_settled"`
-- opts its team in: the members' finished-turn relays are held, and when the last member has
-- settled the lead hears once (the `team_settled` message), a roll-up note is written in the team
-- folder and staged for the owner's one tap. NULL means the team behaves as before.
ALTER TABLE teams ADD COLUMN report_mode TEXT;
-- The roll-up note's vault path and the handoff that carries it to the owner, kept so the same
-- team is not rolled up twice and a later reader can find both.
ALTER TABLE teams ADD COLUMN rollup_note TEXT;
ALTER TABLE teams ADD COLUMN rollup_handoff TEXT;
