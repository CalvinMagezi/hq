-- Whether the newest connection with this machine agreed its keys with ML-KEM as well
-- (`hq_bridge::quantum`), so a recording of it stays closed to a quantum computer. NULL until a
-- connection was made by a build that asks. The Lockbox sends nothing over a link that is not.
ALTER TABLE bridge_peers ADD COLUMN quantum_safe INTEGER;
