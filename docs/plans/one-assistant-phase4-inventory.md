# Phase 4 inventory: family and guest, profiles, reset commands

Read-only inventory for Phase 4 of `docs/plans/one-assistant.md`, taken on 1 December from a
code read with nothing compiled. Paths and line numbers are approximate and will drift, so treat each
as a pointer to grep from, not an address. Classes: **delete** (serves only the retired feature),
**generalize** (shared code that stays but loses a branch), **keep** (machine grants or an unrelated
use of the word).

## Findings that change the plan

1. **Machine grants do not use the word "guest" in code.** There are no hits in `hq-mcp`,
   `hq-db/sql`, `hq-web/src/oauth`, `hq-web/src/mcp_http.rs` or `hq-tools/src/context_gateway`.
   Machine identity is `hq_db::mcp_connector` (`GrantScope`, `GrantAccess`), the oauth `guard`,
   `consent` and `token` modules, `hq-mcp/src/gateway.rs`, `AskScope` (`hq-tools/src/ask.rs`),
   `CwdBound::Connector` and `governance/taint.rs`. All of it is **keep**. The only guest code next
   to it is the `refuse_family_guest` parameter in `ask.rs`, which is a human-family branch.
2. **The restricted scope has one producer: the Discord relay.** `DisclosureScope::deny_all()` is
   built only in `RequestIdentity::from_discord` (`hq-core/src/identity.rs`). Telegram, web, CLI
   and proxy identities are always unrestricted. So `privacy.rs`, `vault/scoped.rs`,
   `tasks/scoped.rs` and most of `vault/person.rs` serve family and unknown Discord senders, not
   machine grants. One gate must stay: `acts_for_owner()` is the owner check in
   `hq-agent/builder/tools.rs`, `native_hq/ingest.rs` and `native_hq/mod.rs`.
3. **Telegram's allowed chats default to guest, against their own documentation.**
   `role_for_chat` (`hq-relay/src/telegram/access.rs`) returns Guest for any chat in
   `telegram_allowed_chat_ids`, while the config comment (`hq-core/src/config/relay.rs`) calls them
   "co-owners". Retiring guest means deciding what those chats become, owner or dropped. That is a
   behaviour change, so it needs a decision before any code moves. Checked against the source.
4. **Profiles have a platform side door.** `effective_profile` forces native Windows to Lite and a
   default-config Android build to Mobile, and Android sets `HQ_PROFILE=mobile` itself
   (`BridgeSupervisor.kt`, `HubService.java`). Retiring profiles needs a replacement for three
   behaviours: no shell sandbox, no git or self-update tools, and Lite web route gating. If the
   Windows Lite edition stays, `profile_gate.rs` stays.
5. **Relay reset commands and web `/clear` and `/topic` are different features.** The relays have
   `/reset`, `/new`, `!reset`, `!new` and `/focus` (`!focus`). They have no `/clear` or `/topic`.
   Web and Android have `/clear` and `/topic <name>`. The CLI REPL has `/new` and `/reset`. The plan
   names `/topic`; whether the relays' `/focus` retires with it is undecided.
6. **`memories.origin = 'unknown_channel'`** marks every Discord row and unknown shared channels, not
   only family. Keep the column as shared-channel provenance.

## Family and guest, by crate

| Where | Class | Note |
|---|---|---|
| `hq-core/config/relay.rs`: `TelegramUserRole`, `TelegramUserEntry`, `telegram_users`, `DiscordFamilyUser`, `discord_family_*` keys | delete | Keep `telegram_authorized_chat_id` and the pairing owner. |
| `RelayConfig::owner_name()` | generalize | Reads `telegram_users`; used for approval wording. Needs another source. |
| `hq-core/identity.rs`: `FamilyGuestInfo`, `family_guest`, `from_discord` deny-all | generalize | Keep `RequestIdentity`, `RequestSource`, `acts_for_owner`. |
| `hq-core/mailbox.rs`: `FAMILY_CONFIRM_SENDER`, `RESERVED_SENDERS` | generalize | Drop the family sender; keep the mechanism only if another reserved sender remains. |
| `hq-tool-api/family_guest.rs`, `family_confirm.rs` | delete | Also the re-exports in `hq-tools/lib.rs`, `layers.toml` and `docs/techdebt/facade-hq-tool-api-reexport.md`. |
| `hq-daemon/family_confirm.rs` | delete | With `hq-daemon/lib.rs`. |
| `hq-tools` `harness_session`, `ask.rs`, `reminders`, `background_turns` | generalize | Remove the `family_guest` / `guest` field and the refusals. The tools stay. |
| `hq-tools-web/remote_mcp.rs` | generalize | Remove the guest branch; the owner-confirm path for writes stays. |
| `hq-agent/tool_policy.rs` `telegram_guest` profile | delete | Keep `AgentProfile` and `AGENT_PROFILES.yaml`. |
| `hq-agent` builder, `native_hq`, `fold` speaker, `followup` | generalize | The owner gate stays. `fold_thread` with a speaker becomes the owner-only form. |
| `hq-memory/recall.rs` `Audience::Other` | generalize | Tests that a guest is brought nothing go with it. |
| `hq-relay/discord/family.rs`, `buttons.rs` family buttons, `poller.rs` | delete | |
| `hq-relay` Discord `mod`, `message`, `dispatch`; Telegram `access`, `caller_context`, `session`, `dispatch`, `commands`; `native_run`, `chat_commands`, `watch_scheduler`, `subagent_followup`, `relay_common` | generalize | Several of these guard **unknown** chats as well as guests (watches, `/login`, follow-ups). Keep the unknown-chat protection. |
| `hq-cli/commands/start` | generalize | Stops passing the family config to the relay. |
| `hq-db` | keep | No guest or family tables. `spaces` rows `people-*` and the `telegram_guest` rows in adoption data persist as ordinary data. |

## Dependents of the four named files

| File | Serves | What breaks if the family part goes |
|---|---|---|
| `hq-core/privacy.rs` | Family only in practice | `PersonRegistry::from_discord` takes `DiscordFamilyUser`, so the config removal breaks compilation. `DisclosureScope` can collapse to a bool or vanish. The `scope` checks in `builder/tools.rs` and `native_hq/mod.rs` lose their meaning. Decide first what an unknown Discord sender gets (dropped, as `message.rs` does, or deny-all). |
| `hq-tools/vault/scoped.rs` | Family only | Delete the file and one call site. Behaviour is unchanged with no restricted scope. |
| `hq-tools/tasks/scoped.rs` | Family only | Delete the file and one call site. Existing `people-*` spaces become ordinary spaces; cleaning them is optional. |
| `hq-tools/vault/person.rs` | Both, leaning family | `vault_person_record_fact` has an owner use and stays. Only `configured_people()` and `with_registered_people` go. It imports `Provenance`, `Fact` and `PersonId` from `privacy.rs`, which must be re-homed. |

## Profiles

| Where | Class |
|---|---|
| `hq-core/config/profile.rs` (`Profile`, `LiteConfig`, `MobileConfig`, `egress_report`, `lite_violations`) and the `profile`, `lite`, `mobile` fields in `config/mod.rs` | delete or generalize. `egress_report` also backs `hq doctor --egress`: decide whether the report survives without the Lite gate. Embedding, background-review and data-saver defaults need one non-profile value. |
| `hq-web/profile_gate.rs` and its tests | delete |
| `hq-web` `lib.rs` helpers, `vault_api`, `api`, `tasks_api`, `devices_door`, `tls`, `oauth`, `memory_api`, `note_ids`, `hello` (`edition`), `ws/mod.rs` | generalize: each loses an `is_lite()` branch (39 non-test call sites) |
| `hq-mcp/registry.rs` Lite and Mobile category lists | generalize. `ServeScope::Tasks` and scoped keys are machine grants: keep. |
| `hq-cli/commands/lite.rs` (`hq autostart`, `uninstall lite`, `lite export/import`, `doctor --windows`) | delete |
| `hq-cli` `dispatch`, `main`, `doctor`, `update`, `search`, `vault`, `web`, `start`, daemon scheduler | generalize |
| `hq-pack/policy.rs`, `hq-vault/walk.rs`, `hq-update`, `hq-tools/capabilities`, `agent_host` | generalize. Existing packs may reference `mobile.data_saver`. |
| Web edition code (`lib/edition.ts`, `routes.ts`, `hello.ts`, `settingsGroups.ts`, several components) and strings `state_lite`, `lite_*` | generalize or delete |
| Android | `HQ_PROFILE=mobile` is set in two places; two 404 handlers mention "Lite". Needs a replacement for the Mobile behaviours. |
| Packaging and docs: `packaging/*lite*`, `bucket/hq-lite.json`, `.github/workflows/windows-lite.yml`, `docs/HQ_LITE.md`, `docs/HQ_MOBILE.md`, `docs/WINDOWS.md` | delete or rewrite |
| `hq-daemon/machine_profile.rs`, `hq-host` sandbox `Profile`, `harness.profile`, `commands/profile.rs` (`hq profile generate`), `AccessProfilePicker.tsx`, `AgentProfile` | **keep**: different meanings of "profile" |

## Reset commands

| Surface | Entry points | Class |
|---|---|---|
| Web | New chat button and `startNewThread`, `/clear` and `/topic` in `runSlashCommand` and the palette, the palette entry and its chord, the `hq:new-chat` listener, strings `chat_new_chat`, `key_new_chat`, `palette_new_chat`, `chat_slash_clear`, `chat_slash_topic` | delete |
| Web server | `/reset` text filter in `ws/mod.rs` | delete |
| Web | Starting a chat from words typed in search or notes (`restoreDraft(NEW_CHAT_KEY, ...)`), `newThread`, `createThread`, first-message thread creation | generalize. Must stay until the one-thread model exists. |
| Android | `ChatsSheet`, `ChatState` slash list, `ChatViewModel` (`/clear`, `/topic`, `newChat`), strings, `ChatTimeAndContextTest` | delete |
| Desktop | "New chat" menu item and `hq:new-chat` event in `hq-desktop/menu.rs` | delete |
| CLI REPL | `/new`, `/reset` in `commands/chat/remote.rs` | delete |
| Telegram | `/new`, `/reset`, `!new`, `!reset`, command list and help; `/focus` | delete (`/focus` undecided) |
| Discord | `!reset`, `!new`, `/reset`, `!focus` | delete (`!focus` undecided) |
| Shared relay | `chat_commands::reset`, `session_info::reset_banner*` | delete |

## Relay: how unknown and family senders are treated today

- **Discord:** a sender who is neither the owner nor an authorized family user is dropped. Family users
  are admitted only inside the family channel or its threads, never by DM. Unattended turns stay out of
  family chats.
- **Telegram:** a chat that is neither the owner nor in the allowed list is dropped. With no owner, the
  relay accepts only `/start` and pairing. See finding 3 for the guest default.
- **Needed on retirement:** unknown senders refused on both relays, with a new test, as the plan says.

## Files and data outside the code

`_system/pending-family-actions.json`, `_system/discord-family-threads.txt`,
`_gateway/channels/.tg-*-intro-sent`, `Notebooks/People/<slug>/` (also used by the owner's
`vault_person_record_fact`). No migration creates guest or family tables. No code for the encrypted
archive of old threads was found, so that step is still to be built.

## Suggested order

1. **Reset commands**, only after the one-thread replacements ship (main thread, Rewind,
   `hq thread repair`, `hq erase-history`, off the record). Touches web, Android, desktop, CLI and relays.
2. **Family and guest.** Decide first what the Telegram allowed chats become, and what an unknown
   Discord sender gets. Then remove the `family_guest` plumbing and `family_confirm`, the Discord family
   code and the `telegram_guest` policy. Last, remove the scoped wrappers and `privacy.rs`, re-homing
   what `person.rs` imports.
3. **Profiles.** Decide what Windows and Android do first. Then remove `profile_gate.rs`, `lite.rs`,
   `profile.rs`, the `is_lite()` branches and the Lite packaging.

## Decisions this adds to the plan's open four

- What Telegram's `telegram_allowed_chat_ids` become when guest goes: owner, or dropped.
- What an unknown Discord sender gets: dropped, or the current deny-all answer.
- Whether the relays' `/focus` retires with `/topic`.
- Whether the Windows Lite edition stays. If it does, `profile_gate.rs` and the Lite packaging stay.
- Whether the egress report (`hq doctor --egress`) survives without the Lite gate.
