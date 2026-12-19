-- vault_cache.content (the note's full text) and token_count were written for every note and
-- never read: each note sat in vault.db a second time. They are no longer written; clear what
-- earlier builds stored. The freed pages return to the file through the daily incremental vacuum.
UPDATE vault_cache SET content = NULL, token_count = NULL
 WHERE content IS NOT NULL OR token_count IS NOT NULL;
