---
audience: build
summary: "Every board and state of the Topics web UI, mapped to a component and a test. Ticked per PR."
updated: 2026-12-04
---

# Topics web UI: delivery checklist

Source of truth for the look: the boards in the project folder `topics/design/` (`T-*.dc.html`, shared `hq-ui.css`).
Source for behaviour: the vault spec `Topics-Design-and-Build-Spec-2026-12-04` (sections 3, 6, 10, 14) and
`docs/TOPICS_CONTRACT.md`. The web app is one responsive layout: the phone boards (`T-Phone-*`) are the narrow
state of the same components, `T-Web-Main` is the wide state with the side pane.

Rules this list holds to:

* Every board state below ends ticked, or is listed under "Not done" at the bottom with the reason.
* A tick means: component built, unit test written, and (where it says "browser") seen in a real browser.
* Flat chat is byte-for-byte unchanged when topics are off or the server is old (`GET /api/topics/config`
  404 or `enabled: false`). Test: `T-OFF-1`.
* Strings only through `apps/strings/en.yaml` and `bun scripts/strings/build.ts`.
* Keys: `[x]` done, `[~]` built, test or browser check pending, `[ ]` not started.

## R1 Less clutter (needs only `meta.work`, with fallback to `meta.driver` and `meta.notice` on old rows)

| ID | Board | State or interaction | Component | Test |
|----|-------|----------------------|-----------|------|
| [x] R1-1 | T-Phone-Main, T-Web-Main, T-Rules | Helper chatter of one session or task is one live row: spinner while it runs, title, latest line, "N updates"; a tap expands the lines; consecutive messages with the same session/task key merge, also across a page boundary | `WorkRow`, `lib/workRows.ts` | `workRows.test.ts`, `workRow.test.tsx` |
| [x] R1-2 | T-Rules | A row of a finished piece of work shows a check, not a spinner | `WorkRow` | `workRows.test.ts` |
| [x] R1-3 | T-Rules | "HQ started driving..." is said once per session, then folded into the row | `lib/workRows.ts` | `workRows.test.ts` |
| [x] R1-4 | T-Rules, T-Phone-Main | One quiet footer line on replies ("3 tasks · 43 steps · sources"), none on notices | `ChatBubble`, `ToolCallBlock` (quiet line, no "3 tasks" part: no task count is on the message) | `workRow.test.tsx`, `chatAligned.test.tsx` |
| [x] R1-5 | T-Rules | Long session and task ids become short chips; the id sits behind a tap | `IdChip`, `lib/idChips.ts` | `idChips.test.ts`, `workRow.test.tsx` |
| [x] R1-6 | T-Rules | Tables open full screen from a button on the table | `MarkdownViewer` (expand sheet, `hq-table-full`) | browser (390 px) |
| [x] R1-7 | T-Rules | Latest and eye buttons move to the edge and never cover text | `chat.css`, `MessageList` (own row under the thread) | browser (390 px) |

## R2 Topics by hand (built to the contract, developed against mocked responses)

| ID | Board | State or interaction | Component | Test |
|----|-------|----------------------|-----------|------|
| [x] T-OFF-1 | T-Gaps | Topics off or old server: flat chat unchanged, no topic UI anywhere | `useTopicsConfig`, `topicsOn` | `topicsGate.test.ts` |
| [x] T-API-1 | contract | Wire types, config probe, `view=topics` fetch, item paging by cursor, actions with `client_op_id`, undo | `lib/topicsApi.ts` | `topicsApi.test.ts` |
| [x] T-API-2 | contract | Unknown item kinds and fields are skipped, never an error | `lib/topicsApi.ts` | `topicsApi.test.ts` |
| [x] T-API-3 | contract rule 4 | A drawn list never reorders under the reader: refetch on `topics:sync` and on reconnect, keep place by `item_id`, ignore frames with a `rev` not newer | `lib/topicsFeed.ts`, `useTopicsFeed` (no store: the feed is the only copy, refetched on sync) | `topicsFeed.test.ts` |
| [x] T-CARD-1 | T-Phone-Away, T-Web-Main | Folded topic card: name, line, time span, message count, tag; a button | `TopicCard` | `topicRows.test.tsx` |
| [x] T-CARD-2 | T-Phone-Away | Card that needs you: warn dot and border, state in the accessible label | `TopicCard` | `topicRows.test.tsx` |
| [x] T-CARD-3 | T-Phone-Main | Card with a running helper: running state in label | `TopicCard` | `topicRows.test.tsx` |
| [x] T-CARD-4 | T-Phone-Away | Card opens the topic (pane on wide, full view on narrow); 44 px target; colour never the only signal | `TopicCard` | `topicRows.test.tsx` |
| [x] T-MARK-1 | T-Gaps | Earlier stretch of a folded topic: one-line marker at its own time | `TopicMarker` | `topicRows.test.tsx` |
| [x] T-FOLD-1 | T-Phone-Away, T-Web-Main | Fold line "Away 1 h 04 min. Folded into 3 topics." with Undo, merged with "While you were away" into one return surface. Undo shows only when the cards carry `undo_event` (agreed with the server session, optional); browser check: line and Undo seen with mocked events | `AwayCard` (extended), `lib/awayCard.ts` | `awayCard.test.ts` |
| [x] T-FOLD-2 | T-Web-Main | Undo on the fold line undoes every fold of that return | `AwayCard`, `useTopicActions` | `topicActions.test.ts` |
| [x] T-HAND-1 | T-Phone-Fold | Fold by hand: a message action starts selection mode with checkboxes | `FoldPicker`, `MessageSheet` | `foldPicker.test.tsx` |
| [x] T-HAND-2 | T-Phone-Fold | Sheet "Fold N messages": tap to add or remove, topic name field, Fold | `FoldPicker` | `foldPicker.test.tsx` |
| [x] T-HAND-3 | T-Phone-Fold | "Add to a topic" picks an existing topic (picker lists via `GET /api/topics`) | `FoldPicker` | `foldPicker.test.tsx` |
| [x] T-HAND-4 | contract | Errors: `bad_name`, `bad_messages`, `topics_off` shown in words | `FoldPicker` | `foldPicker.test.tsx` |
| [x] T-FIX-1 | T-Phone-Fix | "Fix this topic" sheet lists Rename, Merge, Move out, Keep open, Remove | `TopicFixSheet` | `topicFix.test.tsx` |
| [x] T-FIX-2 | T-Phone-Fix | Rename (the #tag keeps working) | `TopicFixSheet` | `topicFix.test.tsx` |
| [x] T-FIX-3 | T-Phone-Fix | Merge into another topic (picker) | `TopicFixSheet` | `topicFix.test.tsx` |
| [x] T-FIX-4 | T-Phone-Fix | Move messages out (pick them, to a topic or loose) | `TopicFixSheet`, `FoldPicker` | `topicFix.test.tsx` |
| [x] T-FIX-5 | T-Phone-Fix | Keep open toggle ("Never folds or settles") | `TopicFixSheet` | `topicFix.test.tsx` |
| [x] T-FIX-6 | T-Phone-Fix | Remove the topic ("Messages stay in the chat"), asks once | `TopicFixSheet` | `topicFix.test.tsx` |
| [x] T-FIX-7 | T-Life, contract | Undo for each fix from the toast; "changed" and "already_undone" explained | `useTopicActions`, `TopicUndoToast` | `topicActions.test.ts` |
| [x] T-SUG-1 | T-Phone-Suggest | HQ suggests a fold: "New subject. Fold "X" (12 messages) into a topic?" with Fold and Not now. Read from `meta.fold_offer` (agreed with the server session, produced from R6); browser check: offer drawn in the slot above the box, Fold posts the ids | `FoldSuggestion` | `foldSuggestion.test.tsx` |
| [x] T-SUG-2 | T-Phone-Suggest | Not now remembers per topic on this device and does not ask again | `FoldSuggestion`, `lib/topicSuggest.ts` | `topicSuggest.test.ts` |

## R3 Find and open

| ID | Board | State or interaction | Component | Test |
|----|-------|----------------------|-----------|------|
| [x] T-PANE-1 | T-Web-Main | Topic in the side pane: header with name, "Return to main", close | `TopicPane` | browser (390 and 1440 px) |
| [x] T-PANE-2 | T-Phone-Thread | Topic header "Topic · 52 messages", chips (PRs, tasks, helpers), "Where it stands" card (when `summary` exists) | `TopicPane` | browser (390 and 1440 px) |
| [x] T-PANE-3 | T-Phone-Thread | Topic view lists the topic's own messages across all stretches, paged by visible items | `TopicPane`, `useTopicView` | `topicsFeed.test.ts` (paging), browser |
| [x] T-PANE-4 | T-Phone-Thread, T-Gaps | "Edit and regenerate are off inside a topic" and the buttons are gone there | `TopicPane`, `ChatBubble` | browser (390 and 1440 px) |
| [x] T-PANE-5 | T-Web-Main | Composer "Message about <topic>" sends with `topic` on the chat frame | `TopicPane` box, `useTopicSend`, `lib/topicSend.ts` | `topicSend.test.ts` |
| [x] T-PANE-6 | T-Web-Main, T-Gaps | While HQ replies in main the topic composer says "HQ is replying in main. This sends when it finishes." and queues | `useTopicSend`, `useChatOutbox` (payload keeps `topic`) | `topicSend.test.ts` |
| [x] T-PANE-7 | T-Phone-Thread | Back to main keeps the reader's place | `TopicPane`, `MessageList` | browser (390 and 1440 px) |
| [x] T-MAIN-1 | T-Gaps | Edit in main warns when later messages belong to topics (`edit-impact`, `confirm_drop`) | `EditImpactNote`, `useChatSend` | `editImpact.test.ts` |
| [~] T-LOC-1 | T-Gaps | Deep link opens the topic at that message. Done for the From chip and for a search hit that belongs to a topic (`ChatSearchResults`, browser-checked). Notification, quote, star and Shelf have no message-level link on the web today, so `topicsApi.locate` waits for them (see techdebt note) | `ChatSearchResults`, `FromChips` | `chatFindTopics.test.tsx`, `fromChips.test.tsx` |
| [x] T-SRCH-1 | T-Web-Main | Search field reads "Search this chat and its topics" | `ChatFind` | `chatFindTopics.test.tsx` |
| [x] T-SRCH-2 | T-Phone-Search | Filter chips: All and #tags | `ChatSearchResults` | `chatFindTopics.test.tsx` |
| [x] T-SRCH-3 | T-Phone-Search | Result groups: Topics (with Bring back, Show in chat) and Messages (with "#tag · date" and highlight) | `ChatSearchResults` | `chatFindTopics.test.tsx` |
| [x] T-SRCH-4 | T-Phone-Search | `#tag` typed in the field filters to that topic | `ChatFind` | `chatFindTopics.test.tsx` |

## R4 to R5 states (shown when the server sends them; built now)

| ID | Board | State or interaction | Component | Test |
|----|-------|----------------------|-----------|------|
| [x] T-ASK-1 | T-Phone-Ask | "From <topic>" chip under a reply that used another topic (`meta.from_topics`) | `FromChip` | `fromChips.test.tsx` |
| [x] T-ASK-2 | T-Phone-Ask | "Continue there" opens that topic | `FromChip` | `fromChips.test.tsx` |
| [x] T-SET-1 | T-Phone-Settled | Settled history: a #tag header above each stretch with count and "settled <date>" | `TagHeader` | `topicRows.test.tsx` |
| [x] T-SET-2 | T-Phone-Settled | "<date> · scrolled back" label while reading old history | `TagHeader` | `topicRows.test.tsx` |
| [x] T-SET-3 | T-Phone-Search | Bring back on a settled topic | `useTopicActions` | `topicActions.test.ts` |
| [x] T-SCALE-1 | T-Phone-Scale | Neighbouring quiet cards collapse to "N topics" with the names, day labels | `TopicGroupRow` | `topicRows.test.tsx` |
| [x] T-SCALE-2 | T-Phone-Scale | A card that needs you is never inside a group | server (contract); web draws what it gets | `topicRows.test.tsx` |
| [x] T-SCALE-3 | T-Phone-Scale | A tap on a group opens its topics (list of up to three; the item names no more, so the rest are found by search). Row opens a sheet listing those topics, with the search note when there are more | `TopicGroupRow` | `topicRows.test.tsx` |
| [x] T-LINE-1 | T-Phone-Away | Card line from `line`, absent before R4 | `TopicCard` | `topicRows.test.tsx` |

## Cross-cutting

| ID | Source | Item | Where | Test |
|----|--------|------|-------|------|
| [x] T-A11Y-1 | spec s10 | Cards are buttons with state in the label; targets 44 px; colour never the only signal | all topic components | per component |
| [~] T-KEEP-1 | spec s10 | Expanding a row does not move the reader. Cards do not expand (they open the pane), so only work rows can; they rely on the existing stick-to-bottom and scroll anchoring, seen holding in the R1 browser run. No new test | `useStickToBottom` | `chatKeepsPlace.test.tsx` (existing) |
| [x] T-LIFE-1 | T-Life | Settings: topics switch, fold after, settle after (read-only values from config) | `settings/TopicsSettings` | `topicsSettings.test.tsx` |
| [x] T-LIFE-2 | T-Life | Undo is offered for every fold; Settled can be brought back | `useTopicActions` | `topicActions.test.ts` |
| [x] T-COMP-1 | T-Gaps | Phone and web agree: fold state comes from the server only, no local fold state beyond "Not now" | `useTopicsFeed` (server is the only copy) | `topicsFeed.test.ts` |
| [x] T-PRIV-1 | spec s12 | Topics only for the main chat; nothing offered in Private or earlier chats | `useTopicsConfig`, `topicsOn` | `topicsGate.test.ts` |
| [x] T-STR-1 | CLAUDE.md | Every sentence in `en.yaml`, generated files current | `bun scripts/strings/build.ts --check` | CI |

## Vault V3 on the web (topics seen from the Vault)

Boards: the "HQ Surfaces" artifact page Vault (`V-Web-Home`, `V-Phone-Area`, `V-Phone-Folder`, `V-Phone-Note`,
`V-Phone-Tag`, `V-Rules`); behaviour in `docs/TOPICS_CONTRACT.md` section 10 and the vault spec
`Vault-Navigation-and-Topics-Build-Spec-2026-12-05` section 5. The phone boards are the narrow state of the same
components. Without chat (Lite), with Topics off or on an old server, none of this draws (`useVaultTopicsOn`).

| ID | Board | State or interaction | Component | Test |
|----|-------|----------------------|-----------|------|
| [x] V3-API | contract s10 | Wire: `notes` and `folders` on the topic, `/notes` paging, add, remove, bind, unbind, `POST /api/topics {name}`, `topics` on a note or folder answer; unknown fields and sources skipped | `lib/topicsApi.ts`, `lib/topicRef.ts`, `lib/vaultApi.ts` | `topicsVault.test.tsx` |
| [x] V3-1 | V-Web-Home | Topics: one row of the open topics, newest first, at most six, each with its age; no list screen | `TopicsRow` | `topicsVault.test.tsx`, browser (1280 px) |
| [x] V3-2 | V-Web-Home | Line "Quiet ones are found by #tag in search." | `TopicsRow` | `topicsVault.test.tsx` |
| [x] V3-3 | V-Phone-Area | Topic page from the Vault: name, #tag, messages, last active, where it stands, pull requests, tasks and helpers | `routes/notes/topic.$id.tsx` | browser (1280 px) |
| [x] V3-4 | V-Phone-Area | Notes list newest first, each with its folder, age and how it came in (added by you, from a task, from a folder); Show more pages the rest | `TopicNotesSection` | `topicsVault.test.tsx`, browser |
| [x] V3-5 | V-Phone-Area | Add a note by searching the Vault; take a note out (remembered by the server, with Undo) | `TopicNotesSection` | browser |
| [x] V3-6 | contract s10 | Folders: follow a folder (every note in it and below), stop following | `TopicNotesSection` | browser |
| [x] V3-7 | V-Phone-Area | "Open in chat" opens the topic beside the main chat (`/chat?topic=<id>`) | `useOpenTopicFromRoute` | browser |
| [x] V3-8 | V-Phone-Folder | Topic chips on a folder page (bound directly or through a parent) | `TopicChips`, `FolderView` | browser |
| [x] V3-9 | V-Phone-Note | Topic chips under the note's title line, each opens the topic page | `TopicChips` | browser |
| [x] V3-10 | V-Phone-Note, contract s10 | "Add to a topic" (note) and "Give this folder a topic" (folder): pick a topic or name a new one (a topic with no messages) | `TopicChips`, `TopicPicker` | browser |
| [x] V3-11 | V-Phone-Area | Notes and folders section inside the topic pane beside the chat, closed by default | `TopicPane` | browser (1280 px) |
| [x] V3-12 | V-Rules | Lite, Topics off, old server: no row, no chips, no calls beyond the config probe | `useVaultTopicsOn` | browser (mocked) |
| [x] V3-13 | V-Rules | Folders we never show (Lite hides HQ's own) never appear through a topic: the web draws only what the server returns | server | server tests (#958, #959) |
| [x] V3-14 | location bar | The topic page reads "Vault > Topics" in the location bar, not a path | `vaultLocation` | `vaultNav.test.ts` |
| [x] V3-15 | V-Web-Home | Search line says "Search your Vault, or #tag" with Topics on | `NotesHomeView` | browser |
| [x] V3-16 | V-Phone-Tag | `#tag` (alone or with words) in the search panel: one Topic card ("3 notes · 52 messages", opens the topic page), then the topic's notes, then its messages; with words, notes whose title or path holds them or that the Vault search finds | `SearchPanel`, `lib/tagSearch.ts` | `tagSearch.test.ts`, browser |
| [x] V3-17 | V-Phone-Tag | Filter chips All, Vault, Messages, Topic with counts; a new tag starts at All | `SearchPanel` | browser |
| [x] V3-18 | V-Phone-Tag | A message hit opens the topic beside the main chat at that message (`/chat?topic=&at=`) | `SearchPanel`, `useOpenTopicFromRoute` | browser |
| [x] V3-19 | V-Phone-Tag | A partly typed tag lists the matching topics; an unknown tag says so; the message search failing still shows the notes; the index still filling says so | `SearchPanel` | browser (mocked) |


## Not on the web (server or Android work, for the record)

* Fold timing, classifier, unseen-reply guard (`chat_seen`), index at the tail, summaries: server (R4).
* Presence frames for "looking" already exist (`ClientMsg::Presence`); the web keeps sending them as today.
* Android boards (`T-Phone-*`) as native screens: the Android session.

## Not done

Everything above is built. What differs from a board, or has not run against the real thing, and why:

1. **Not run against a live server.** Every state was checked in a real browser (Chromium, 390 and 1280 px) against a mocked API that follows `docs/TOPICS_CONTRACT.md`; the server routes (#907) landed while this was being finished, and a full Rust build is a long run left to CI. First use against the real server may show a field that differs from the contract.
2. **"3 tasks" in the quiet footer (R1-4).** The message carries no task count, so the footer says "43 steps · sources".
3. **Tag header text (T-SET-1).** The board draws "52 messages · settled 19 November" under the #tag; the item carries only the topic and the stretch's time, so it reads "From 12 November". Needs `message_count` and `settled_at` on the item.
4. **Group names (T-SCALE-3).** A group names at most three topics; the sheet lists those three and says the rest are found by search.
5. **Search match counts (T-SRCH-3).** The board shows "4 matches" on a topic result; the answer carries no per-topic match count, so the row shows its message count.
6. **Message deep links (T-LOC-1).** Only the From chip and a topic-search hit link to a message; notification, quote, star and Shelf have no message-level link on the web, so `GET /api/topics/locate` is in the client and unused.
7. **Expanding a row keeps the reader's place (T-KEEP-1).** Held by the existing behaviour and checked in the R1 browser run; no new test.
8. **Settings page times are read-only**, as the board says.
9. All of the above except 1 are also in `docs/techdebt/topics-web-wire-gaps.md` where the server could close them.
