-- A device may be reached through more than one forwarder, so that one of them stopping does not
-- take the device's names down (docs/EDGE.md, "A second forwarder"). Slot 1 is the first one: the
-- connector's public name and the hub's lease voter come from it. The rest only carry visitors.
-- SQLite cannot change a CHECK, so the table is made again with the same columns.
CREATE TABLE bridge_edge_several (
    slot INTEGER PRIMARY KEY CHECK (slot BETWEEN 1 AND 3),
    -- The edge's iroh endpoint id, lowercase hex: only these peers are allowed on the edge
    -- protocol.
    id TEXT NOT NULL UNIQUE,
    -- The domain the edge serves devices under, and the name this device is reached at.
    domain TEXT NOT NULL,
    hostname TEXT NOT NULL,
    -- The relay the edge offered, when it has one.
    relay TEXT,
    -- Unix seconds.
    registered_at INTEGER NOT NULL
);
INSERT INTO bridge_edge_several (slot, id, domain, hostname, relay, registered_at)
    SELECT slot, id, domain, hostname, relay, registered_at FROM bridge_edge;
DROP TABLE bridge_edge;
ALTER TABLE bridge_edge_several RENAME TO bridge_edge;
