-- When a host last refused a call because its build is older than the hub's (the gate's
-- `gate_denied`, or a method it does not know). Set by the periodic desktop look, cleared when the
-- host answers with a different build or looks without a refusal. Device only.
ALTER TABLE host_builds ADD COLUMN refused_at INTEGER;
