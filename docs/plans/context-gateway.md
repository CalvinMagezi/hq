# Context gateway: shared contract (phase 1)

Coding sessions that HQ launches need to read the owner's notes without being handed the
whole vault. The gateway is one place that decides who is calling and what they may read.
Phase 1 is only that decision: identity and scope. Retrieval, MCP tools and adapters come later.

Code: `crates/hq-tools/src/context_gateway/`. Grant lookups: `crates/hq-db/src/context_grants.rs`.

## Identity

The caller is proven by the session secret (`hqs_...`, `hq_db::session_tokens`). From the proven
session id the resolver reads, and nothing else:

1. the secret's row: gone means `Revoked`, past `expires_at` means `Expired`;
2. the session row in `harness_sessions`: not running means `NotRunning`; its `mission_id` is
   copied into the grant for the audit trail;
3. the open `task_work_sessions` row of that session: none means `NoTask`;
4. the task's `task_context_scope` row: none means `Unmarked`.

No argument can name a task or a session. A failure is a typed `Unavailable`; there is no
fallback to a wider tool, and a database error is also a refusal (`Backend`).

## Scope

`task_context_scope.allow_prefixes` is a JSON list of vault folders per task. A task without a
row is unmarked and owner-only. Every folder and every candidate is parsed as a `SourceId`,
which uses `hq_vault::rel_path::RelPath` and additionally refuses the vault root, `_system`,
`_threads`, `_data` and the instruction folders (`skills`, `_skills`, `_commands`, `agents`,
`_mailboxes`). A folder that does not parse is dropped; if none remain the task is unmarked.
Matching is by whole path components. Chat evidence refs are not sources yet, so they are denied.

Denied sources appear only as `GapKind::Denied { count }`. The gap names nothing.

## Types

`SessionGrant`, `SourceScope`, `Caps` (read only for now), `SourceId`, `ContextOp`,
`ContextEntry`, `ContextResult`, `ScopeCheck` (`PrefixScope`), `GrantResolver`
(`DbGrantResolver`). `Freshness`, `EntryProvenance` and `PacketGap` are reused from
`hq_memory::context_packet`, which gained `GapKind::Denied { count }` and `GapKind::RateLimited`.

## Phase 2: retrieval

`context_gateway::retrieval` is the one front door: `Retriever::run(grant, op, now)`. A missing or
expired grant returns `Unavailable` and reads nothing. Every candidate is parsed as a `SourceId`
and checked against the grant before it is read, including each edge of a graph chain; a chain is
cut at its first out-of-scope edge and its text names only the kept nodes. The excerpt budget is
split per source and what does not fit is an `OverBudget` gap. Calls are rate limited per grant
(`RATE_MAX_CALLS`, `RATE_MAX_CHARS` per `RATE_WINDOW_SECS`, in memory) and every call writes one
`context_gateway_audit` row with counts only. `Read.section` is honoured (see Phase 6).

## Not yet built

Adapters for other harnesses, `include_task_links`, and evaluation.

## Phase 3: the tools

`context_orient`, `context_search`, `context_read`, `context_expand` and `context_related`
(`context_gateway::tools`) are read-only wrappers over `Retriever`, in `SESSION_ALLOWLIST` so a
session token can call them. The session comes only from the id the gateway attested from the
`hqs_` token; the schemas carry no task, session or scope field. A call with no proven session, or
one whose grant cannot be resolved, returns a typed `unavailable` result and reads nothing. One
rate limiter is shared across the five tools.

## Phase 4: `context_ask_hq` and the retrieval trail

`context_ask_hq` takes one bounded question (at most `ASK_MAX_QUESTION_CHARS`). It is answered
only from the task's folders: a keyword search over the same scope, at most five cited sources
and a smaller character budget, so it never widens access and calls no other tool. When nothing
in scope matches it returns an empty result with a `no_match` gap; HQ never answers from memory.
It needs `Caps::ASK_HQ`, which the resolver grants beside read. A task with no `allow_prefixes`
fails closed (`unmarked`) exactly like the read tools. The answer is synchronous: there is no
pending or answered state, and no owner hand-off for judgment questions yet.

The trail: every source a call returns writes one `context_gateway_trail` row (task, session,
operation, source id, content hash, time). Never note text and never the query, so a resumed
session can fetch the cited sources again and the owner can see what was shown.
`context_trail` (owner only, not in `SESSION_ALLOWLIST`, and refused when a proven session id is
attached) reads it by task id. Counts-only audit rows in `context_gateway_audit` are unchanged.

## Phase 5: helpers write notes (`context_note_write`)

A helper reads what its task names and, until this tool, could not put a result back. The rule is
the smallest that makes "critique this note" work, and it leaves the owner's text alone.

- Scope: the task's `allow_prefixes`, as for reads. A folder entry opens that folder for new notes at
  any depth. A note entry opens the folder it sits in (that folder only, never a top-of-vault note's
  "folder") for new notes and is the one note that can take an appended section.
- `create`: a note that must not exist, `.md`, no hidden path part, no protected folder (`SourceId`).
  The name is checked under the note's lock, so two helpers cannot both win it. A leading frontmatter
  block in the body is dropped, never nested. The note carries `hq_helper_task` and `hq_helper_session`.
- `append`: only to a note the scope names exactly, or one carrying this task's `hq_helper_task`. A
  dated section is added at the end; the note's text stays and its frontmatter is rewritten as for
  any append.
- Never: overwrite, replace, patch a section, delete, write outside the scope, or write for a session
  the gateway did not attest. The model cannot name a task, session or folder.
- Bounds: 40,000 characters a call, 12 new notes per task (`MAX_NEW_NOTES_PER_TASK`, counted from the
  audit table), the shared rate limit.
- Visible: provenance names the helper as the writer, `context_gateway_audit` and `_trail` get an
  `note_create` or `note_append` row, and the task thread gets one comment per write.

How a task gets scope: PR 868 marks the notes its text names (`[[link]]`, `*.md`) and its vault
links; `task_notes::named_folders` adds an existing, unprotected folder at least three levels deep
named in the text. A scope that exists is never replaced or widened. Not covered: a task whose
owner wants a helper to rewrite an existing note, which is still the owner's own `vault_*` tools.

## Phase 6: whole-note reads (`context_read` pages)

Before this, `context_read` went through the packet builder, which keeps at most 1,200 characters per
source (`EXCERPT_CHARS_CAP`, a few paragraphs chosen by query terms; with no query, the first ones that
fit), and `section` was ignored. The 12,000 in `DEFAULT_MAX_CHARS` is the total budget a multi-source
call splits, not what a read returned. The brief copies at most 12,000 characters of each named note
(`task_notes::MAX_NOTE_CHARS`), and its "the rest is readable through `context_read`" was not true.

Now a read returns the note's own text, a page at a time (`read_window.rs`):

- `max_chars` (default 20,000, clamped to 500..40,000) and `offset` (characters, the previous result's
  `window.next_offset`). A page ends on a line break when one is near. Offsets count characters.
- `section` (a heading title, whole title first then a part of it) limits the read to that heading's
  section, up to the next heading of the same or higher level. No match reads nothing and lists headings.
- Every entry carries `partial`, `total_chars`, `notice` and, for a read, `window`
  (`from`, `to`, `whole_note`, `next_offset`, `headings` with offsets and lengths). The notice says
  COMPLETE or PARTIAL in words; a partial read also adds an `OverBudget` gap.
- Search, expand, related and ask excerpts are still short, but an entry whose excerpt does not show
  every word of its note is `partial` and points at `context_read`.
- Unchanged: the grant resolves from the attested session only; scope is checked before the read and
  again on a moved note's new path; a denied read leaks no name; the rate limit (30 calls and 200,000
  characters a minute) and the audit and trail rows apply to every page.
