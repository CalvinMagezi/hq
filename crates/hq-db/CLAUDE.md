# The database, search and vault events

Notes for working under `crates/hq-db/`, moved out of the root `CLAUDE.md` so an assistant loads them only when it is in this area. The root file has the rules that apply everywhere.

## Entry points

| What | Path |
|------|------|
| Search (FTS5 + semantic) | `crates/hq-db/src/search/` |
| Memory index: keyword search over what HQ remembers (`memories_fts`, `View::Recall` for what may surface on its own, `View::Owner` for the owner's own look), the `memories` status/origin/provenance columns, and the one-time timestamp fix (`sql/154_memory_index.sql`, `sql/155_memory_timestamps_text.sql`) | `crates/hq-db/src/memories_search.rs`, `crates/hq-db/tests/memory_index_scale.rs` (ignored timing diagnostic) |
| Vault change events: watcher, debounce queue, index and embedding freshness (`vault_watch:` config, `hq doctor` Search index, `hq vault repair`) | `crates/hq-daemon/src/vault_watch/` (`watcher.rs`, `queue.rs`, `pipeline.rs`, `status.rs`), `crates/hq-db/src/search/reconcile.rs` (the shared index writes and the full scan), `crates/hq-daemon/src/embeddings.rs` and `embedding_worker.rs`, `crates/hq-core/src/config/vault_watch.rs`, `docs/architecture/vault-events.md` |
| The note index: one row per listed note (`note_index`, `note_index_state`, migration 182) for the Vault's recent, work, review and pinned lists and counts; written by the reconcile pass, read only once a full pass finished; `note_index/meta.rs` is the one reading of a note's front matter (the web walk uses it too); who wrote a note is not stored | `crates/hq-db/src/note_index/`, `docs/architecture/vault-events.md` |
| Stored notes-check scans, the items the owner ignored, repair runs for undo, the last scan's notes and the renames seen | `crates/hq-db/src/vault_health.rs` (`sql/153_vault_health.sql`, `sql/158_vault_repairs.sql`); the scan is `hq_vault::health`, run and stored by `hq_tools::vault_health` |
| Topics (a view over the one main chat: grouping, folding, settling; the client contract is versioned) | `crates/hq-db/src/topics/` (`wire.rs` the JSON the routes send and accept, with tests that pin it), `auto_fold.rs` (quiet topics fold by themselves, no model), `settle.rs` (a topic quiet for a week settles unless held; `actions::settle` and `unfold`; tag headers and quiet-card groups are drawn by `view.rs`), `read.rs` (what HQ reads of a topic, `topic_links` and related topics), `seen.rs`, `loose.rs` (loose messages for the classifier, the fold offer), `summary.rs` (a model-written summary per topic, ignored once a message leaves the topic), `route.rs` (the topic router: pure scoring from words, on-device meaning and carry-over, plus the signature, focus and `topic_route_log` tables; shadow mode logs ids and scores only, never text), `index.rs` (the short list a model sees; only `trust::model_name` names, and the line of an untainted summary), `docs/TOPICS_CONTRACT.md`. A topic is not a thread: `thread_id` means a chat. |

## Rules

- **Search freshness has two sources.** The vault watcher (events, seconds) and the scheduled `embeddings` task's full scan (every 30 minutes, the correctness floor). Index writes go through `hq_db::search::reconcile`, never hand-written SQL on `notes_fts`, so a delete clears every derived row. Tests that touch the index use the real migrated schema (`crate::migrations::run`).
