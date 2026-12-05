---
audience: build
summary: "Every board and state of the Topics Android UI, mapped to a composable and a test. Ticked per PR."
updated: 2026-12-05
---

# Topics Android UI: delivery checklist

Same list as the web one (`docs/plans/topics-ui-checklist.md`), for the phone boards `T-Phone-*` in the project
folder `topics/design/` (shared `hq-ui.css`; rules in `T-Life`, `T-Rules`, `T-Gaps`). Behaviour comes from the vault spec
`Topics-Design-and-Build-Spec-2026-12-04` and `docs/TOPICS_CONTRACT.md`. All paths below are under
`apps/android/app/src/main/kotlin/example/hq/spike/` (tests under `.../src/test/kotlin/...`).

Rules this list holds to:

* Every board state ends ticked, or is listed under "Not done" at the bottom with the reason.
* A tick means: composable built, the logic under it has a unit test, and CI (`android-app.yml`: assembleDebug,
  testDebugUnitTest, lintDebug, R8) is green. **Nothing here has been seen on a phone yet.** See "Not done".
* The chat is exactly today's flat chat when topics are off or the HQ is old (`GET /api/topics/config` 404 or
  `enabled: false`). Test: `T-OFF-1`.
* Strings only through `apps/strings/en.yaml` and `bun scripts/strings/build.ts`; no literal words in `Text` (lint `HqInlineText`).
* Cards are buttons with their state in the label, targets 44 dp or more, colour never the only signal.
* Low-end 32-bit phones: the list is the same `LazyColumn` as before, topic items add no images and no extra layers.
* Keys: `[x]` done, `[~]` built, check pending, `[ ]` not started.

PRs: R1 and wire layer #905, PR A (cards, page), PR B (fold, fix, suggest), PR C (search, From, links, settings).

## R1 Less clutter

| ID | Board | State or interaction | Composable | Test |
|----|-------|----------------------|------------|------|
| [x] R1-1 | T-Phone-Main, T-Rules | Helper chatter of one session or task is one row: spinner while it runs, title, latest line, "N updates"; a tap opens the lines; consecutive messages of one key merge | `ui/chat/WorkRowViews.kt`, `WorkRows.kt` | `WorkRowsTest` |
| [x] R1-2 | T-Rules | A finished piece of work shows a check, not a spinner | `WorkRowViews.kt` | `WorkRowsTest` |
| [x] R1-3 | T-Rules | "HQ started driving..." said once per session, then folded into the row | `WorkRows.build` | `WorkRowsTest` |
| [x] R1-4 | T-Rules, T-Phone-Main | One quiet footer line on replies; none on notices | `ui/chat/Bubbles.kt` | `WorkRowsTest`, `ReplyUsageTest` |
| [x] R1-5 | T-Rules | Long session and task ids become short chips | `WorkRowViews.kt` (id chips) | `WorkRowsTest` |
| [x] R1-7 | T-Rules | Latest button in its own row under the list, never over a message | `ChatScreen.kt` (`LatestPill`) | none (layout) |

## Wire and gate

| ID | Board | State or interaction | Code | Test |
|----|-------|----------------------|------|------|
| [x] T-API-1 | contract | Config probe, `view=topics`, topic messages, cursors, actions with `client_op_id`, undo, locate, detail | `data/Topics.kt`, `data/HqClientTopics.kt` | `TopicsWireTest` |
| [x] T-API-2 | contract | Unknown item kinds and fields are skipped, never an error | `data/Topics.kt` | `TopicsWireTest` |
| [x] T-API-3 | contract rule 4 | A drawn list never reorders under the reader: refetch only when a `topics:sync` carries a newer `rev`; the refetch asks for as many items as are held | `ui/chat/TopicsController.kt` | `TopicsWireTest` (frame), `TopicItemsTest` (merge) |
| [x] T-OFF-1 | T-Gaps | Topics off or old HQ: no topic item, no day label, no page; the list is `WorkRows.build` as before | `TopicItems.build`, `TopicsController.probe` | `TopicItemsTest` (`noItemsIsTheFlatChatExactly`) |
| [x] T-PRIV-1 | spec s12 | Topics only for the main chat (`feeds`); earlier chats and Private are read flat | `TopicsController.feeds` | none (one line, read in review) |

## PR A Cards, groups, settled, page

| ID | Board | State or interaction | Composable | Test |
|----|-------|----------------------|------------|------|
| [x] T-CARD-1 | T-Phone-Main, T-Phone-Away | Folded topic card: name, where it stands, time span, message count; one button | `ui/chat/TopicRowViews.kt` `TopicCardView` | `TopicItemsTest` |
| [x] T-CARD-2 | T-Phone-Away | A card that needs you: amber border and dot plus the words "Needs you", state in the label | `TopicCardView` | none (draw) |
| [x] T-CARD-3 | T-Phone-Main | A card with a running helper: spinner plus "Running", state in the label | `TopicCardView` | none (draw) |
| [x] T-CARD-4 | T-Phone-Away | A card opens the topic page at its first message; 44 dp | `TopicCardView`, `TopicsController.openTopic` | `TopicPagesTest` |
| [x] T-LINE-1 | T-Phone-Away | Card line from `line`, absent before R4 | `TopicCardView` | none (draw) |
| [x] T-MARK-1 | T-Gaps | Earlier stretch of a folded topic: one small line, opens the topic | `TopicMarkerView` | `TopicItemsTest` |
| [x] T-DAY-1 | T-Phone-Away | Day label above the first card or group of a day ("Today", "Yesterday", weekday, "12 November") | `DayLabelView`, `TopicItems.build`, `TopicWords.dayLabel` | `TopicItemsTest`, `TopicWordsTest` |
| [x] T-SCALE-1 | T-Phone-Scale | Quiet neighbouring cards in one row: "5 topics", newest names, part of the day | `TopicGroupView`, `TopicWords.dayPart` | `TopicWordsTest` |
| [x] T-SCALE-3 | T-Phone-Scale | A tap on a group lists its topics (up to three) in a sheet, with the search note when there are more | `TopicGroupSheet` (hoisted to `ChatOverlays`) | none (draw) |
| [x] T-SET-1 | T-Phone-Settled | Settled history: `#tag` header with "Settled 19 November · 52 messages", the tag opens the topic | `TagHeaderView` | `TopicsWireTest` (`message_count`, `settled_at`) |
| [x] T-SET-2 | T-Phone-Settled | "12 November · scrolled back" label while reading an earlier day; a screen reader skips it | `ScrolledBackLabel`, `ChatScreen.Conversation` | `TopicWordsTest` |
| [x] T-PAGE-1 | T-Phone-Thread | Topic page over the chat: header with back, name, "Topic · 52 messages" | `ui/chat/TopicPageView.kt` | none (draw) |
| [x] T-PAGE-2 | T-Phone-Thread | Chips (PRs, tasks, helpers) as facts, "Where it stands" card when `summary` exists | `TopicPageView` (`TopicTop`) | `TopicPagesTest` (`chipCounts` via detail) |
| [x] T-PAGE-3 | T-Phone-Thread | The topic's own messages across every stretch, paged both ways by cursor | `TopicsController.pageOlder/pageNewer` | `TopicItemsTest` (merge) |
| [x] T-PAGE-4 | T-Phone-Thread, T-Gaps | "Edit and regenerate are off inside a topic": the note shown, the two rows gone from the message sheet | `TopicPageView`, `MessageActionsSheet` | none (draw) |
| [x] T-PAGE-5 | T-Phone-Thread | Composer reads "Message about <topic>" and sends with `topic` on the chat frame | `Composer.kt`, `ChatViewModel.submit` | `ChatOutboxTest` (`topic` survives a restart) |
| [x] T-PAGE-6 | T-Phone-Thread, T-Gaps | While HQ replies in main the page says "HQ is replying in main. This sends when it finishes." and the message waits (kept with its topic) | `QueueNote`, `ChatOutbox.Entry.topic` | `TopicPagesTest` (`tail`), `ChatOutboxTest` |
| [x] T-PAGE-7 | T-Phone-Thread | Back (button and system Back) returns to the main chat at the same place: the chat stays composed under the page | `ChatScreen`, `TopicPageView` (`BackHandler`) | none (behaviour) |
| [x] T-PAGE-8 | T-Phone-Thread | A question and its reply sent on the page stay on it until the page is read again | `TopicPages.tail`, `anchor` | `TopicPagesTest` |
| [x] T-PAGE-9 | contract | A page that fails says so with Try again; a topic that is gone says so | `TopicPageView`, `TopicsController.retryPage` | none (draw) |
| [x] T-A11Y-1 | spec s10 | Cards are buttons with state in the label; targets 44 dp; the chat under the open page is hidden from a screen reader | all of the above, `ChatScreen` (`clearAndSetSemantics`) | none |

## PR B Fold, fix, suggest

| ID | Board | State or interaction | Composable | Test |
|----|-------|----------------------|------------|------|
| [x] T-FOLD-1 | T-Phone-Away | Fold line "Away 1 h 04 min. Folded into 3 topics." with Undo, joined with "While you were away" | `FoldLineView` (`TopicRowViews`), `TopicAway`; drawn inline under the newest card folded while away | `TopicAwayTest` |
| [x] T-FOLD-2 | T-Phone-Away | Undo undoes every fold of that return; shown only while the cards carry `undo_event` | `TopicActions.undoFolds`, `TopicAway` (Undo only when every fold carries `undo_event`) | `TopicAwayTest` |
| [x] T-HAND-1 | T-Phone-Fold | A message action starts selection mode with checkboxes | Message sheet row "Fold into a topic" (`ComposerSheets`), `PickableMessage`, `FoldBar` | `TopicPicksTest` |
| [x] T-HAND-2 | T-Phone-Fold | Sheet "Fold N messages": topic name field, Fold | `FoldBar`: name field and Fold | `TopicPicksTest` |
| [x] T-HAND-3 | T-Phone-Fold | "Add to a topic" picks an existing topic | `TopicChooserSheet` (`ChoosePurpose.FoldInto`) | none (draw) |
| [x] T-HAND-4 | contract | Errors `bad_name`, `bad_messages`, `topics_off` in words | `TopicActions.errorWords` | `TopicActionsTest` |
| [x] T-FIX-1 | T-Phone-Fix | "Fix this topic" sheet: Rename, Merge, Move out, Keep open, Remove | `TopicFixSheet`, opened by a long press on a card or the icon on a topic page | none (draw) |
| [x] T-FIX-2 | T-Phone-Fix | Rename (the #tag keeps working) | `TopicEdits.rename` | none (calls `renameTopic`) |
| [x] T-FIX-3 | T-Phone-Fix | Merge into another topic | `TopicEdits.choice` with `ChoosePurpose.MergeInto` | none (calls `mergeTopic`) |
| [x] T-FIX-4 | T-Phone-Fix | Move messages out (to a topic or loose) | `MoveBar`, `TopicEdits.startMove/move` | `TopicPicksTest` |
| [x] T-FIX-5 | T-Phone-Fix | Keep open ("Never folds or settles") | `KeepOpenRow`, `TopicEdits.keepOpen` | none (calls `keepTopicOpen`) |
| [x] T-FIX-6 | T-Phone-Fix | Remove the topic ("Messages stay in the chat"), asks once | `TopicFixSheet` (`FixStep.Remove`, asks once), `TopicEdits.remove` | none (calls `removeTopic`) |
| [x] T-FIX-7 | T-Life, contract | Undo for each fix from the line at the bottom; "changed" and "already_undone" explained | `Notice.undoTopic`, `TopicActions.undo`, error words for `changed` and `already_undone` | `TopicActionsTest` |
| [x] T-SUG-1 | T-Phone-Suggest | HQ suggests a fold from `meta.fold_offer`: Fold and Not now | `FoldSuggestionView`, `TopicsSuggestion.offer` | `TopicPicksTest`, `TopicsWireTest` (`FoldOffer`) |
| [x] T-SUG-2 | T-Phone-Suggest | Not now is remembered per topic name on this phone | `FoldDeclineStore` (this phone only, by name) | `TopicPicksTest` |

## PR C Find, open, From, settings

| ID | Board | State or interaction | Composable | Test |
|----|-------|----------------------|------------|------|
| [x] T-SRCH-1 | T-Phone-Search | Search reads "Search this chat and its topics" | `SearchWords.field` (placeholder in the Chats scope while topics are on) | `TopicSearchWordsTest` |
| [x] T-SRCH-2 | T-Phone-Search | Filter chips: All and #tags | `TopicChips` (All and the tags of the topics found), `SearchViewModel.topicTag` | `TopicSearchWordsTest` (`topicChips`) |
| [x] T-SRCH-3 | T-Phone-Search | Result groups: Topics (Bring back, Show in chat) and Messages | `TopicHitRow` (Bring back only when settled, Show in chat), message rows with "#tag · date" | `TopicSearchWordsTest`, `MessageSearchWireTest` |
| [x] T-SRCH-4 | T-Phone-Search | `#tag` typed in the field filters to that topic | `searchMessages(topic=)`; a `#tag` typed in the words is read by HQ itself | `MessageSearchWireTest` |
| [x] T-SET-3 | T-Phone-Search | Bring back on a settled topic | `ChatViewModel.bringBack` (card at the latest place, line with Undo) | none (calls `bringTopicBack`) |
| [x] T-ASK-1 | T-Phone-Ask | "From <topic>" chip under a reply that used another topic (`meta.from_topics`) | `FromTopicChips` under a reply (`WorkMeta.fromTopics`), only while topics are on | `TopicsWireTest` (`from_topics`) |
| [x] T-ASK-2 | T-Phone-Ask | "Continue there" opens that topic | `FromTopicChips` ("Continue there" with one source: opens the topic and focuses the box) | none (draw) |
| [x] T-MAIN-1 | T-Gaps | Edit in main warns when later messages belong to topics (`edit-impact`, `confirm_drop`) | `EditDropBar`, `ChatViewModel.submit` (asks `edit-impact` first, sends with `confirm_drop`), `TopicWords.rejectionRes` | `TopicSearchWordsTest` (words), `TopicsWireTest` (`EditImpact`) |
| [x] T-LOC-1 | T-Gaps | A message link opens at the card or the message (`locate`, `item_id`) | `ChatViewModel.openAt` (a search result opens at the card or the message through `locate`); no notification or link on the phone carries a message id | none (behaviour) |
| [x] T-LIFE-1 | T-Life | Settings: topics switch, fold after, settle after (read-only values) | `TopicsPage` (Settings, Chats and devices): switch through `setTopicsEnabled`, fold and settle times read-only | `TopicSearchWordsTest` (`foldAfter`, `settleAfter`), `SettingsPlacementTest` |

## Vault V3 (phone): topics in the Vault

Boards `V-Phone-Home`, `V-Phone-Folder`, `V-Phone-Note`, `V-Phone-Area`, `V-Phone-Pins` of the "HQ Surfaces" artifact; spec `Vault-Navigation-and-Topics-Build-Spec-2026-12-05` section 5; wire `docs/TOPICS_CONTRACT.md` section 10 and `docs/PINNED_NOTES.md`. Same key and tick rules as above.

| ID | Board | State or interaction | Composable | Test |
|----|-------|----------------------|------------|------|
| [x] V-PIN-1 | V-Phone-Pins | All pinned page: "HQ reads" on each pin HQ loads, one line with the cap, and "HQ also reads" for pins in HQ's own folders | `PinsPage`, `PinnedWire` | `TopicNotesWireTest` |
| [x] V-PIN-2 | V-Phone-Home | The pinned card says "HQ reads" | `PinnedCard` (`NotesHome`) | none (draw) |
| [x] V-HOME-1 | V-Phone-Home | One row of the open topics under the folder chips, no list screen; nothing while Topics is off | `NotesHome` row, `NotesTopics.loadRow` | `AreaRulesTest` (`noTopics`) |
| [x] V-NOTE-1 | V-Phone-Note | Topic chips beside Ask HQ and the tags; a chip opens the topic's page | `TopicChip`, `ReaderHeader` | `TopicNotesWireTest` (`topicsOf`) |
| [x] V-FOLD-1 | V-Phone-Folder | The folder's topic chips under its path; the Vault root has none | `FolderTopicChips`, `NotesViewModel.loadFolder` | `TopicNotesWireTest` |
| [x] V-AREA-1 | V-Phone-Area | A topic's page: where it stands, notes with how each got in (task, folder, you), folders, Open in Chat | `AreaPage` | `TopicNotesWireTest` |
| [x] V-AREA-2 | contract s10 | More notes a page at a time; a note index still filling is said | `NotesTopics.more`, `AreaPage` | `AreaRulesTest` (`append`) |
| [x] V-ADD-1 | contract s10 | Add a note, or bind a folder, to an open topic or a new one | `TopicPickSheet`, `NotesTopics.pick/choose/create` | `AreaRulesTest` (`nameOk`) |
| [x] V-ADD-2 | contract s10 | Remove a note, stop a folder, each with Undo | `AreaPage`, `PendingUndo.TopicChange` | none (calls the routes) |
| [x] V-TAG-1 | spec 5.5, board V-Phone-Tag | `#tag` in Search: the topic row (counts, Open) above the topic's notes; words after the tag narrow them; unknown tag falls back to plain search | `SearchMatch.tagQuery`, `SearchViewModel.inTopic`, `TagTopicRow` | `TagSearchTest` (rules and words only) |

Not done here: the Work row and Related on the topic page (the board has them; tasks and helpers are reached through Open in Chat), and "Not opened in 14 days, unpin?" on the pins page (needs device-only open tracking). Nothing above was seen on a phone.

## Not done

1. **Not seen on a phone.** The Android build has no compiler in this environment; CI compiles it and runs the unit tests. No row above was looked at on a device or an emulator, and the real server was not talked to. First use may show a field that differs from the contract.
2. **Composables without a test.** The tests cover the logic under the screens (list building, day words, page tail, wire, outbox). A draw, a layout and a tap have no test on this project's Android side, so rows that say "none (draw)" were read, not run.
3. **No rows are open.** Rows that say "none (calls ...)" check only that the route is called; the route's own answer is covered by the wire tests.
4. **Fold line placement.** The board draws the fold line inside the "While you were away" card. Here it sits inline under the newest card folded while away, and the Inbox card is not changed.
5. **Search is the phone's one Search screen.** The topic filter and the Topics group sit in its Chats scope, not in a search inside the chat. The "Settled 19 Nov" line counts the topic's messages, as the web does, not its matches.
6. **The edit guard is not unit tested.** `ChatViewModel.submit` needs a running view model; the words and the wire are tested, the held edit and Go ahead were only read.
7. **fold and settle times are shown, not changed.** They are set on the HQ machine, as the board has them.
