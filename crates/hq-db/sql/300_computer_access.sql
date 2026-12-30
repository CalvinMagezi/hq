-- How much of HQ a paired computer's own key opens (`docs/security/PAIRING.md`, section 15, U6).
-- 0 is limited: it can send text to the owner's devices and nothing else. 1 is full, which only
-- the owner sets. Every computer paired before this starts limited.
ALTER TABLE bridge_setup ADD COLUMN full_access INTEGER NOT NULL DEFAULT 0;
