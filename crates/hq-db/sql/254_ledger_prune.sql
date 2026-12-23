-- The one controlled way to remove ledger rows: by age, and only after they are in a monthly file.
--
-- `hq_ledger` stays append-only for every ordinary statement. A DELETE is allowed only while the
-- one-row gate below is open, and then only for a row past its retention: a read (an open or a
-- search) older than 90 days, or any other row older than 365 days. Those two floors live in the
-- trigger, so a bug in the pruning code, or an agent with database reach, cannot remove a newer row
-- even with the gate open. The pruning code opens the gate inside one transaction and closes it
-- before the commit, so a crash leaves it closed. Rows are copied to `_data/ledger/` first
-- (`hq_tools::trace_export`).
CREATE TABLE IF NOT EXISTS hq_ledger_prune_gate (
    id   INTEGER PRIMARY KEY CHECK (id = 1),
    open INTEGER NOT NULL DEFAULT 0
);
INSERT OR IGNORE INTO hq_ledger_prune_gate (id, open) VALUES (1, 0);

DROP TRIGGER IF EXISTS hq_ledger_no_delete;
CREATE TRIGGER hq_ledger_no_delete BEFORE DELETE ON hq_ledger
WHEN NOT (
    COALESCE((SELECT open FROM hq_ledger_prune_gate WHERE id = 1), 0) = 1
    AND OLD.at < strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-90 days')
    AND (OLD.kind IN ('open', 'search')
         OR OLD.at < strftime('%Y-%m-%dT%H:%M:%fZ', 'now', '-365 days'))
)
BEGIN
    SELECT RAISE(ABORT, 'hq_ledger is append-only');
END;
