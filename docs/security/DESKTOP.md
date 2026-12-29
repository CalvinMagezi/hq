# Desktop app threat model (macOS)

Companion to [docs/DESKTOP.md](../DESKTOP.md) and the Native Bridge sprint plan
([workstream W5](../plans/native-bridge-sprint.md)). It covers `apps/desktop` (the Tauri shell)
and `crates/hq-desktop` (everything the shell calls). Pairing's own protocol, attacks and limits
are in [PAIRING.md](PAIRING.md) and are not repeated here; this page is about what the app adds
around it.

## 1. What is protected

| Asset | Why it matters |
|---|---|
| A1. HQ's web token and API | The web app can do anything the owner can. The app holds this machine's token to sign its own window in to a local HQ. A hub's token is never held by the app: the person signs in to the hub in the window |
| A2. The paired list and the bridge key | Whoever is on the list can open streams to this machine's bridge service |
| A3. The person's attention at the digits | Six digits typed by hand are the only thing between a stranger who has seen the QR code and the paired list |
| A4. Processes the owner runs | The app starts and stops one host. It must never stop anything else |
| A5. The laptop's host gate | A paired device that reaches the `gate` service can start coding agents on this machine. Only paired devices get that far, and the service leads to one fixed loopback address chosen here |

## 2. Listeners

Nothing in the app listens when it opens. Each row below exists only after the named action and
ends when the app quits (or earlier, as noted).

| Listener | Starts when | Binds | Accepts |
|---|---|---|---|
| The app's local web address (TCP, `proxy_port`, default 47474) | **Open HQ** | `127.0.0.1` only; any other address is refused at start | HTTP and the chat socket from this machine, only with this address as `Host`; forwards to one loopback upstream: HQ's web server on this machine, or the forward to a paired hub's web app when the config has one |
| Pairing endpoint (UDP, `bridge_port`, default 47475) | **Switch on** (also **Show pairing code**) until **Switch off** or quit | Every interface | `hq/bridge/1` from devices on the paired list; everyone else is closed at the handshake |
| One temporary pairing endpoint (UDP, random port) | **Show pairing code**, until the code is used, expires (10 min), is cancelled or replaced | Every interface | `hq/pair/<v>` from anyone holding the code, with the limits in PAIRING.md |
| Forwards (TCP, each `bridge.forwards` entry, for example `127.0.0.1:47480` to a phone's `web`) | **Switch on**, until **Switch off** or quit | Loopback only, checked when the config is read. A port another process already holds is not bound and is shown as "running elsewhere" | Connections from this machine; each becomes one stream to the named service of one paired device. Nothing else is reachable through it |
| Services (over the pairing endpoint, `hq/svc/1`, each `bridge.services` entry such as `gate`) | **Switch on**, until **Switch off** or quit | No new socket: they ride the pairing endpoint above | A paired device names a service and the app connects to the loopback port or socket the config gives that name. The device never names an address, and a service may not lead to HQ's own web port |
| The host (`hq start all` or, when this machine serves a hub, `hq host serve`; a child process) | **Start host**, or the launch setting | `hq start all`: whatever HQ's `web_bind` says. `hq host serve`: a private unix socket in the host directory, and the gate if `agent_host.gate_listen` is set | The host's own listeners; documented elsewhere. The app talks to `hq start all` over loopback only and refuses to run against a `web_bind` that is one non-loopback address. For `hq host serve` it only opens and closes a connection on the control socket to see that it is up |

The pairing endpoints use UDP on all interfaces because a phone has to find the Mac on the local
network. macOS asks the person for Local Network access the first time
(`NSLocalNetworkUsageDescription` in `Info.plist`); without it recent macOS drops that traffic
silently.

A program run in **Terminals** that records (the voice input in Claude Code, for one) is charged by macOS
to AgentHQ, so the app declares the microphone for it (`NSMicrophoneUsageDescription`, and the
`audio-input` entitlement when signed with a certificate). macOS asks the person the first time, and
refusing leaves everything else working. Once allowed, as in any terminal app, every program started
from a pane can record. The permission is the Mac's to take back, under System Settings, Privacy &
Security, Microphone.

The app registers no login item and no launch agent, and has no plugin that could
(a test reads `Cargo.toml` and the sources for it).

**Sleep and wake** (`hq_desktop::reachable`, macOS). While the switch is on, which it is from the
start, the app runs `/usr/bin/caffeinate -i -w <its own pid>` as a child, so the hold ends when the
app does, and reads `pmset -g` to decide and to show the state. Nothing runs as root unless the
person presses **Set up…**: then `osascript` shows macOS's password dialog and runs
`/usr/bin/pmset -a acwake 1 disablesleep 0`. The command is fixed text, so nothing from a file, the
network or a model reaches the root shell, and the app never sees the password. Only the control
window has these commands.

## 3. The two windows

| | Control window | HQ window |
|---|---|---|
| Shows | Files bundled in the app (`tauri://localhost`) | HQ's web app from `http://127.0.0.1:<proxy_port>` |
| Can call the app | Yes: 20 named commands (`capabilities/control.json`) | No. No capability names it, and Tauri refuses app commands from a non-bundled origin without one |
| CSP | `default-src 'self'; script-src 'self'; style-src 'self'; connect-src ipc: http://ipc.localhost; object-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'`. No inline script or style, no `eval`, no `https:`/`ws:`/`data:`/`blob:` | HQ's own policy (hashes for its bootstrap scripts, `connect-src 'self' blob:` plus this host's `ws://`) **and** a second one added by the proxy to every response: `connect-src 'self' blob: ws://127.0.0.1:<port>; frame-ancestors 'none'; object-src 'none'; base-uri 'self'; form-action 'self'`. A browser enforces both, so the second can only narrow |
| Navigation | Only its own bundled page (`window::app_page_allowed`) | Only `http://127.0.0.1:<proxy_port>` (`window::main_page_allowed`: scheme, host and port compared after parsing, so `:474741`, `:47474.evil.com`, userinfo tricks and `https` are refused) |
| New windows | Denied | Denied |
| Reaches over the network | Nothing | The proxy and nothing else: a link to another site does nothing, a script's `fetch` or socket to another host is blocked by the CSP, and the window cannot be navigated there |

Text that comes from outside (a device's name, a note from HQ) is put into the control window with
`textContent` only; a test fails if the script gains `innerHTML`, `eval`, `fetch`, `WebSocket` or an
inline script. The QR code is a matrix drawn on a canvas, never markup built from the link.

The control window's commands are listed three times and a test requires the three to agree:
`build.rs` (the app manifest, which makes Tauri demand a permission for every command),
`capabilities/control.json`, and the handler in `commands.rs`. Tauri 2.12.4 rejects an app command
from a webview whose URL is not local unless a capability grants it (`webview/mod.rs`:
`(plugin_command || has_app_acl_manifest || !is_local) && acl.is_none()` rejects), and no
capability names the HQ window or any remote URL. That rule is read from the Tauri source and
guarded by the configuration test; it was not exercised with a real web view in this change.

## 4. The proxy

A reverse proxy to one upstream on loopback (`proxy.rs`): HQ's web server on this machine, or the
forward to a paired hub's web app. It is the origin the HQ window uses. The Connect Claude screen
and its commands are gone, so nothing in the app opens the consent page or mints a sign-in link
any more; the proxy's routes and checks are unchanged.

| Rule | Why |
|---|---|
| Listens on, and forwards to, loopback only; checked before it binds | A proxy that listens elsewhere is a door onto the machine; one that forwards elsewhere is an open proxy |
| `Host` must be `127.0.0.1:<port>` (421 otherwise). `localhost` is not accepted | A rebound DNS name makes a hostile page same-origin with the proxy. HQ's own Host check only applies when no token is set. `localhost` can resolve to `::1`, where another program could be listening, and the app only hands out `127.0.0.1` |
| An `Origin` header must be the proxy's own (403) | A page on another site cannot make the browser POST through it. `null` is refused |
| A cross-site or same-site browser fetch that is not a page navigation is refused (403) | The consent page is opened by a redirect from Claude, which is a navigation and passes; scripts on other sites are not |
| Absolute-form targets and `CONNECT` are refused (400) | It never fetches other URLs for a client |
| A path with `.` or `..` segments, an encoded dot, slash or backslash, a backslash, or an empty segment is refused (400) | The path is judged as written but forwarded through a URL parser that resolves dot segments, so `/x/../mcp` would pass the next rule and arrive as `/mcp`. HQ's own pages use none of these |
| `/mcp`, `/oauth/token`, `/oauth/revoke`, `/.well-known/*` answer 404 | Those belong to the public machine door, not this one |
| The chat socket is proxied only on `/ws` | No other upgrade is carried |
| Stopping the proxy waits two seconds for open responses, then drops them | An event stream never ends by itself; waiting for it would hang the app's quit |
| **No credential is ever added.** `Host`, `Authorization`, `Cookie` and `X-HQ-Client` go through as the client sent them, on the chat socket too | A proxy that signed requests in would hand the whole API to any local process that can reach it. HQ accepts the window's `Origin` because it matches the `Host` the proxy passes on, so the socket carries the client's `Host` as well. Consent therefore needs the browser to be signed in to HQ, like any other browser |
| `Access-Control-*` response headers are dropped; a second CSP, `nosniff`, `Referrer-Policy: no-referrer` and `Cross-Origin-Resource-Policy: same-origin` are added | Same-origin for its clients, nothing wider |
| `Set-Cookie` passes through unchanged | See the open item in section 6 |

## 5. Other design choices

- **The expected digits never reach the window.** The pairing snapshot has no field for them; the
  window sends what the person typed and Rust compares (constant time). Three wrong tries decline
  the device. A test serialises the snapshot and fails if the digits appear in it.
- **Revoking goes through the one running bridge**, because only it holds the connections a revoke
  has to close. Revoking in the database alone leaves open connections working.
- **The app only stops what it started.** The host is a child in its own process group; stop sends
  the group a TERM and, once the 12-second grace is over, a KILL to whatever is left of the group,
  including members that ignored the TERM after the leader exited. Start and stop run one at a
  time, so two clicks cannot make two hosts. The app never runs `hq stop` (it kills by
  name and by port) and never signals a pid it did not spawn. If something already answers the
  host's probe (`/health` for `hq start all`, the control socket for `hq host serve`) and is not
  the child, start and stop both refuse.
- **Quitting closes everything, and is held until it has.** Closing the last window, SIGTERM and
  ctrl-c close the host, the proxy and the pairing endpoints side by side, each with its own bound, so an open event stream or a slow relay cannot keep the host from being
  stopped. A second quit while that runs is held, not let through. On macOS Cmd-Q and logout end the event
  loop without asking first (the app delegate only implements `applicationWillTerminate:`), so the
  same close also runs on the final exit event, with the windows already gone. After the final
  stop nothing can start a host.
- **For a local HQ, the token reaches the HQ window in the URL fragment** (`/#token=…`); a paired
  hub gets no token from the app. It is built in process: it never
  passes through argv, the environment, a log, or the proxy (a fragment is not sent). HQ's web app
  moves it into the window's local storage and removes it from the address bar. The fragment is
  added only when the server on HQ's port has just proved it holds that token, without the token
  being sent (`host::proves_hq`, "Proving the server is HQ" in `docs/security/WEB_AUTH.md`):
  another program can listen on the port while HQ is not running, and the page it served would
  read the fragment. Without the proof the window opens signed out.
- **The control window never receives the web token, the bridge key or the expected pairing
  digits**; they stay in Rust. It does show the pairing link, which is meant to be shown and is
  single use.
- **The agents list only reads.** To show the host's coding agents, Rust connects to the host's
  control socket with the operator token, through `hq_host::Client`, which refuses a host
  directory or token file that others can read or write. The one method the app calls is
  `agent.list`, with a two-second limit. The window gets names, kinds, states, titles and folders,
  never the token. It cannot answer an agent or send it input, and it sends no notice: alerts stay
  in the owner's inbox. (Agents in the owner's own terminals are the exception, section 11.)
- **Settings are owner-only, unknown keys are refused, and a corrupt file is an error**, not a
  silent reset.

## 6. Open items

- **The web token is at rest in the HQ window's storage** (WebKit's data store for the app's
  identifier), like a signed-in browser. An XSS in HQ's web app would reach it; HQ's CSP is the
  defense. Helpers HQ starts cannot read that folder (`crates/hq-host/src/guarded_files.rs`).
- **Cookies are not scoped to a port.** A cookie HQ sets for `127.0.0.1` (the consent request's
  binder) is also sent to any other local service on another port. It is `HttpOnly`, short lived and
  useless without the request id, but it is shared with whatever else listens on this machine.
- **A host the app started survives a crash of the app** (its own process group). A clean quit
  stops it. A later launch shows it as "Running elsewhere", which cannot be stopped from the app.
- **Downloads in the HQ window** (exports) are not handled; WebKit's default applies.
- **The pairing endpoint is on every interface** while switched on. Only paired keys get past the
  handshake, and the service behind it is an echo until the host gate is built on it, but a
  stranger who learned this Mac's id costs it a handshake and a database read per attempt
  (NATIVE-BRIDGE-010).
- **Not verified:** no UI of the built app was driven (screen access was not granted), and the
  HQ window was never loaded through the proxy against the real web app (the tests use a fake
  HQ), so HQ's own CSP together with the proxy's second policy, the chat socket and event streams
  through the proxy, and whether the path rule meets any real request are untested at runtime.
  The built app was launched with an isolated HOME: it opened no socket while idle and ended on
  SIGTERM; quitting with a host running, and Cmd-Q, were not exercised. The IPC isolation of the
  HQ window is from the Tauri source and the configuration test, not from a running attack. The
  real-camera `hqpair://` hand-off is W4's.

## 7. Attack notes

| # | Attacker | Tries | Result | Guard (test) |
|---|---|---|---|---|
| 1 | A web page in the owner's browser | Reaches the proxy through a rebound DNS name | 421 before HQ sees it | `judge`, Host (`a_request_for_another_host_never_reaches_hq`) |
| 2 | The same | A cross-origin POST or fetch to the consent API | 403; HQ's `X-HQ-Client` rule is a second layer | Origin and Sec-Fetch rules (`another_sites_origin_is_refused_before_hq_sees_it`, `a_cross_site_fetch_is_refused_but_a_cross_site_navigation_is_not`) |
| 3 | A local client | Uses the proxy to fetch another URL, or `CONNECT` | 400 | `it_does_not_fetch_other_urls_for_a_client` |
| 4 | Anyone on the network | Reaches the proxy | It is not bound there; a non-loopback address is refused before bind | `only_loopback_ends_are_accepted`, `a_second_proxy_on_a_taken_port_says_so_and_a_non_loopback_one_never_binds` |
| 5 | A local client | Uses the proxy to reach `/mcp` or the OAuth token routes | 404, HQ never sees the call | `the_machine_endpoints_are_not_served_here` |
| 6 | A local client | Counts on the proxy to sign its requests | It adds nothing | `a_request_is_forwarded_with_its_own_host_and_credentials_and_none_added` |
| 7 | Script in the HQ window | Calls the app's commands | Refused by Tauri: no capability names that window | `only_the_control_window_has_a_capability_and_it_grants_exactly_the_app_commands` (config); the rule itself is from the Tauri source |
| 8 | A link or script in HQ's pages | Moves a window elsewhere or opens another | Refused | `the_web_window_stays_on_the_proxy_origin`, `the_control_window_stays_on_its_bundled_page`, `both_windows_are_made_in_code_with_a_navigation_guard_and_no_new_windows` |
| 9 | A device with a hostile name | Script or markup in the control window | `textContent` only; control characters and look-alike overrides are replaced first | `the_control_window_loads_nothing_from_outside`, `printable` in hq-bridge |
| 10 | The window or a script in it | Reads the expected digits | There is no field for them | `the_screen_never_gets_the_digits_it_has_to_compare` |
| 11 | A habitual click | Pairs a device without typing | There is no accept button; declining and wrong digits pair nobody | `wrong_digits_decline_after_the_allowed_tries_and_pair_nobody`, `declining_pairs_nobody` |
| 12 | A slow person | Answers after the device left | Nothing paired | `a_late_answer_pairs_nobody` |
| 13 | A revoked device | Keeps its connection | Closed at once; a new one gets no request through | `a_device_pairs_when_the_digits_are_typed_connects_and_is_cut_by_a_revoke` |
| 14 | A mistaken stop | Kills a daemon or session the app did not start | Refused; the process is untouched | `a_host_this_app_did_not_start_is_reported_and_never_stopped` |
| 15 | A stop of the host | Leaves its children running | The whole process group gets the signal | `start_runs_the_child_and_stop_ends_its_whole_group` |
| 16 | A future change | Adds a login item, a plugin, a remote URL or a looser CSP | The configuration tests fail | `shell_config.rs` |
| 17 | A settings file | Carries an unknown key or a port clash | Refused | `unknown_keys_are_refused`, `ports_and_relays_are_checked` |
| 18 | A raw-socket local client | Reaches `/mcp` or the token route through `/x/../mcp`, `/%2e/mcp`, `//mcp` | 400 before HQ sees it | `a_path_two_parsers_could_read_differently_is_refused`, `paths_that_a_url_parser_would_resolve_to_a_machine_endpoint_never_reach_hq` |
| 19 | An open event stream | Keeps the proxy, and so the quit, waiting | The proxy stops after two seconds; the host is stopped in parallel | `stopping_the_proxy_does_not_wait_for_a_stream_that_never_ends` |
| 20 | A double click, or a launch-time start plus a click | Starts two hosts, one untracked | Start and stop run one at a time | `two_starts_at_once_make_one_host` |
| 21 | A host process that ignores the polite signal | Survives a stop after its leader exited | The group is killed at the end of the grace period | `stop_kills_group_members_that_ignore_the_polite_signal` |
| 22 | The macOS quit command | Ends the app without the exit request, leaving the host running | The close also runs on the exit event | read from the tao and Tauri sources; not exercised (see section 6) |
| 23 | A host that crashed | Leaves group members behind and a status poll has already reaped the leader | The group is remembered until it is empty, and a stop still reaches it | `stop_reaches_group_members_after_a_status_poll_reaped_the_leader` |
| 24 | A launch-time start, or a click, during quit | Starts a host that nothing will stop | The final stop closes the door under the same gate | `nothing_starts_after_the_final_stop` |
| 25 | A slow relay or revoke | Freezes the screen's refresh | The refresh reads a cached card, not the bridge lock | `the_screen_refresh_does_not_wait_for_the_bridge_lock` |
| 26 | A paired device | Asks for a service by a name that leads to HQ's own web port, or names an address | The config is refused at start; the device only names a service | `a_service_may_not_lead_to_the_main_web_port`, `the_app_offers_its_gate_and_opens_forwards_and_reports_a_port_taken_elsewhere` |
| 27 | Another process on this machine | Holds a forward's port | The bridge still starts and the forward is shown as running elsewhere; stopping frees only the ports the app opened | `the_app_offers_its_gate_and_opens_forwards_and_reports_a_port_taken_elsewhere` |
| 28 | A socket host this app did not start | Is stopped from the app | Start and stop refuse | `a_socket_host_this_app_did_not_start_is_reported_and_never_stopped` |
| 29 | Another process on this machine, a helper agent included | Holds a paired hub's web forward port (for example in the seconds HQ's bridge service takes to restart) so the HQ window's sign-in reaches it | Open HQ and the proxy use a port the app did not open only when HQ's own bridge holds it: `hq bridge serve` records its pid and the ports it bound in `~/.hq/run/bridge.json` (0600 in a 0700 folder, read without following links, owned by this user and writable by no one else; agents HQ launches cannot write under `~/.hq`), that process must have started before the record was written (a reused pid did not), and `/usr/sbin/lsof` must show that pid listening on exactly that address. The process is re-checked on every request and the listener every second; a lookup slower than 2 seconds, or anything that cannot be checked, is a no. Off macOS nothing is trusted this way | `hqs_bridge_is_trusted_only_when_every_rule_holds`, `a_record_others_could_write_is_not_trusted`, `a_cached_yes_ends_with_the_process`, `the_real_lookup_finds_a_listener_this_process_holds`, `a_record_is_read_back_only_while_this_user_alone_can_write_it`, `a_symlinked_record_is_refused` |

## 8. Guard checks

Each guard below was broken one at a time and `cargo test -p hq-desktop` run; every break made at least the tests named fail. `python3 scripts/check-desktop-guards.py` repeats the run (about half an hour, so a pre-release check rather than part of CI).

| Guard removed or broken | Tests that failed |
|---|---|
| Digits compare forced true | `a_wrong_try_then_the_right_digits_still_pairs`, `only_equal_digits_match`, `wrong_digits_decline_after_the_allowed_tries_and_pair_nobody` |
| Revoke through the database instead of the running bridge | `a_device_pairs_when_the_digits_are_typed_connects_and_is_cut_by_a_revoke` |
| Expected digits written into the request view | `the_screen_never_gets_the_digits_it_has_to_compare` |
| Unlimited digit tries | `wrong_digits_decline_after_the_allowed_tries_and_pair_nobody` |
| Proxy Host check removed | `a_request_for_another_host_never_reaches_hq`, `the_proxys_own_names_pass_and_every_other_host_does_not` |
| Non-loopback bind allowed | `a_second_proxy_on_a_taken_port_says_so_and_a_non_loopback_one_never_binds`, `only_loopback_ends_are_accepted` |
| Non-loopback upstream allowed | `only_loopback_ends_are_accepted` |
| Absolute-form and CONNECT allowed | `it_does_not_fetch_other_urls_for_a_client`, `it_never_acts_as_a_forward_proxy` |
| Origin check removed | `another_sites_origin_is_refused_before_hq_sees_it`, `a_foreign_or_null_origin_is_refused_and_the_proxys_own_passes`, `the_chat_socket_passes_through_and_other_upgrades_do_not` |
| Cross-site fetch allowed | `a_cross_site_fetch_is_refused_but_a_cross_site_navigation_is_not` |
| Machine endpoints served | `the_machine_endpoints_stay_off_this_door`, `the_machine_endpoints_are_not_served_here` |
| Proxy adds a credential | `a_request_is_forwarded_with_its_own_host_and_credentials_and_none_added` |
| Any websocket path carried | `the_chat_socket_passes_through_and_other_upgrades_do_not` |
| Second CSP not added | `responses_gain_a_second_policy_and_lose_cross_origin_grants` |
| CORS grants kept | `responses_gain_a_second_policy_and_lose_cross_origin_grants` |
| Web window origin compared as a prefix | `the_web_window_stays_on_the_proxy_origin` |
| Stopping a host the app did not start is allowed | `a_host_this_app_did_not_start_is_reported_and_never_stopped` |
| Starting over a host that is already running is allowed | `a_host_this_app_did_not_start_is_reported_and_never_stopped` |
| Stop signals the child, not its group | `start_runs_the_child_and_stop_ends_its_whole_group` |
| Unknown settings keys accepted | `unknown_keys_are_refused` |
| Host starts at launch whatever the setting says | `opening_the_app_starts_nothing_and_saves_nothing_it_was_not_told_to` |
| CSP allows inline scripts | `the_csp_is_strict_and_names_no_remote_origin` |
| CSP allows any https connection | `the_csp_is_strict_and_names_no_remote_origin` |
| Global Tauri object on | `the_web_view_is_locked_down` |
| A remote URL granted app commands | `only_the_control_window_has_a_capability_and_it_grants_exactly_the_app_commands` |
| A command granted that is not in the manifest | `only_the_control_window_has_a_capability_and_it_grants_exactly_the_app_commands` |
| An updater plugin added | `the_shell_has_no_plugin_and_so_no_login_item_shell_access_or_updater` |
| InnerHTML in the control window script | `the_control_window_loads_nothing_from_outside` |
| A window without a navigation guard | `both_windows_are_made_in_code_with_a_navigation_guard_and_no_new_windows` |
| Ambiguous paths allowed | `paths_that_a_url_parser_would_resolve_to_a_machine_endpoint_never_reach_hq`, `a_path_two_parsers_could_read_differently_is_refused` |
| Proxy stop waits for streams that never end | `stopping_the_proxy_does_not_wait_for_a_stream_that_never_ends` |
| Two starts can race | `two_starts_at_once_make_one_host` |
| Group members that ignore the polite signal are left alone | `stop_kills_group_members_that_ignore_the_polite_signal` |
| Localhost accepted as the proxy's name | `a_request_for_another_host_never_reaches_hq`, `a_foreign_or_null_origin_is_refused_and_the_proxys_own_passes`, `the_proxys_own_name_passes_and_every_other_host_does_not` |
| IPv6 loopback accepted as HQ's web bind | `the_app_reaches_hq_over_loopback_or_not_at_all` |
| A host's leftover group members are forgotten once the leader is reaped | `stop_reaches_group_members_after_a_status_poll_reaped_the_leader` |
| A host can start after the final stop | `nothing_starts_after_the_final_stop` |
| A host that ignores the polite signal is never killed | `stop_kills_a_host_that_ignores_the_polite_signal`, `stop_kills_group_members_that_ignore_the_polite_signal` |
| The screen refresh waits on the bridge lock | `the_screen_refresh_does_not_wait_for_the_bridge_lock` |

40 guards, 40 caught. The script edits the source, runs the tests and restores the file; it covers the proxy, the host, the pairing controller, settings, the navigation allow-lists and the shell's configuration files.

## 9. Hub commands (wave 3)

- New control commands: `host_log` (the last 200 lines of the host log with secret-looking values replaced by `[hidden]`), `host_unlock` (runs `hq host unlock` and nothing else) and `pick_program`. They are in `build.rs`, the handler list and the capability, and `shell_config.rs` fails if the three disagree.
- `pick_program` takes either an `NSOpenPanel` choice or a pasted path. Both go through `chooser::check_program`: a path that is, or sits under, a world-writable directory is refused before anything runs, then the file must answer `--version` with `hq <version>` within five seconds.
- `open_main_window(path)` accepts only `/`, `/chat`, `/settings/devices`, `/helpers/<id>` and `/inbox/<id>` with an id of letters, digits, `_` and `-` (at most 64). Anything with a query or fragment is refused before the proxy starts.
- The app posts no system notice for an HQ helper. A helper that needs the owner reaches them through HQ (its chat, the inbox, web push), never by a notice that names a helper. The agents in the owner's own terminals have notices of their own, and so does an approval that waits for the owner in HQ itself (section 11).
- The rename rewrite touches only Claude Desktop entries named `hq` or `hq-<hub>` whose args are exactly `mcp-serve --remote <hub>` and whose command is the old `HQ.app` path. It writes a temp file, renames it over the original and keeps a dated backup.
- Adoption and usage data stay on the device: the start times and last runs are in memory or in `settings.json`, never sent anywhere.

## 10. Helpers tab (wave 3)

- New control commands: `helpers_list`, `helpers_check`, `helper_try`, `helper_try_stop`, `helper_connect`, `helper_disconnect`, `helper_restore` and `helper_signin`. They are in `build.rs`, the handler list and the control capability only; `claude_status` and `claude_change` are gone.
- Listing runs nothing. A check reads `package.json` next to the resolved program first; otherwise it runs `<program> --version` once under `sandbox-exec` (macOS) or `bwrap` (Linux) with no network, stdin closed, a two-second limit and the process group killed. With no sandbox the version is unknown, never an unsandboxed run. At most two checks run at once and answers are cached by path, size and modified time.
- A program that is, or sits under, a world-writable directory is not run.
- Try it goes through the host with the same sandbox plan real work uses, in a fixed folder that must not be world-writable or a symlink, and sends no keys except where the helper's table says the host answers a trust question. General helpers need a yes, and a lockdown refuses Try it.
- The sign-in link is taken from the helper's screen in Rust and held in memory. The page only learns that one is ready. Opening requires `https`, no user info, and a host equal to or under the helper's own sign-in sites; copying and opening use `/usr/bin/pbcopy` and `/usr/bin/open` with fixed arguments.
- Undo keeps whole copies of the connection files for ten minutes and restores them only if they are byte-identical to what the removal left. Otherwise nothing is written.
- The "is a newer version out" check asks the npm registry for the package name only, and only when `look_for_helper_updates` is on.
- Adoption and usage data stay on the device.

## 11. The Terminals window

The app is one window holding three web views: the Terminals page (bundled `terminals.html`, one
script, the same CSP), the control page and HQ's web app. The last two are made when first shown and
cover the part of the window right of the sidebar, one at a time. Each keeps the limits it had as a window
of its own: a capability names a web view, not the window (`webviews`, never `windows`, a test checks it), so
the Terminals page calls only the commands `terminals.json` lists, the control page its own, and the web app none, and
`control.json` and `terminals.json` share no command. Each view has its own navigation guard and denies new
windows. They include `workspace_show`, which takes `terminals`, `hub` or `web:<path>` and refuses
anything else (the web paths are the ones a card or link may already open). The page's own text
goes into the page as text, never markup; the guard test bans `innerHTML`, `eval`, `fetch` and
sockets in its sources. What a terminal, a folder name or the host sends goes into the page as text, never markup;
the guard test bans `innerHTML`, `eval`, `fetch` and sockets in its sources.

What is new here is that the window can run commands as you, which is what a terminal is.

- **Notices for what waits in HQ.** From this computer's own HQ every six seconds, or from a paired hub when it
  says something changed and otherwise every thirty (section 12, "What waits"). A pending item that holds work up
  and is under fifteen minutes old gets a macOS notice, once, if HQ's window does not have the keyboard and the
  owner has not turned notices off. The words are HQ's fixed label for the kind of ask and its risk ("Delete a
  task", "Needs your OK, High risk") or words for its kind ("A helper is paused"), never the request's
  arguments, a path or any word a model wrote (`hq_desktop::approval_notices`, tested for that). Three or more at
  once are one line with a count and no button.
  The buttons are HQ's decision for this computer (`reach.places.desktop`, see `docs/security/OWNER_APPROVAL.md`,
  "Where an approval can be answered"): Allow and Decline, Decline alone, or none. Allow needs the Mac
  unlocked. A press answers only the item that notice named, and only for a notice posted since the app
  started; an older one just opens what waits. When the item is answered anywhere, the notice is taken away.
  The menu bar item lists the same items in the same words; it opens them and answers nothing. The desk
  bar can be set to show itself for something new (off unless turned on there), without taking the
  keyboard. Not tried on a Mac yet.
- **Notices for agents in the terminals.** When an agent in one of the owner's own terminals is
  blocked on a question, or ends a stretch of work of at least fifteen seconds, and the owner is not
  looking at that pane, the app runs `osascript` to show a macOS notice. The words are the agent's kind
  and the space's name, passed as arguments (never put in the script), and nothing the agent printed. It
  is the owner's own machine telling the owner about the owner's own shells; nothing goes to HQ, a
  phone or the network.

- **Where the shells run.** In `hq host serve --allow-unsandboxed` on `~/.hq/desktop/terminals` (mode
  0700, operator token 0600), a host separate from the one that runs HQ's helpers. The flag lifts the
  sandbox requirement for the whole host, so it is never set on the helper host; the terminals host has
  no HQ session, no MCP address and no helper profile. The host's environment filter still drops
  credential variables and agent markers from each shell (`SSH_AUTH_SOCK` is passed on on purpose);
  your own profile adds what you set there.
- **Who may ask it.** Only a process that can read the operator token, which is you. The socket is in a
  private folder the host checks at every connection.
- **What the page can do.** Start a shell in an absolute folder that exists, type into a shell it has
  opened, resize it, stop it, and edit the layout. It cannot run a program of its choosing: the command
  of a pane is your login shell, taken from `$SHELL` when that is an absolute path.
- **Desktop mods.** Two commands, `mods_view` and `mods_set`, read `~/.hq/desktop/mods/` and record
  the owner's Turn on, Turn off or Not now in `state.json` there (0600). A mod is data checked by
  `hq-mods`: no script, markup, style sheet or address. The page paints a theme as CSS custom
  properties (CSSOM, so the CSP is unchanged) and types an action's command into one of the owner's
  terminals only when the owner presses its button or key, which is what the owner could type. Nothing
  applies before Turn on; the yes is bound to the file's digest and the actions it held, so a new or
  changed command waits for another yes. Links, folders and other files in the folder are not read as
  mods. See `docs/DESKTOP_MODS.md`.
- **Survival.** The host is started in its own process group and the app never signals it. That is the
  point (a terminal that dies with the window is not one), and also the cost: shells keep running until
  you close their panes, `hq host stop --dir ~/.hq/desktop/terminals`, or restart the computer.

## 12. Reading HQ from the window

The Terminals window shows a few things only HQ knows (what waits in Sign-off, each desk's spend and cap,
the shift report, which machines are awake). It reads them through one command, `hub_read`
(`crates/hq-desktop/src/hub_read.rs`), with these limits:

- The page names a read from a closed list (`HubRead`); the path is chosen in Rust. A page cannot ask for
  any other route, add a query beyond the typed fields, or send a body.
- Every read is a GET. Anything that changes state (answering a Sign-off item, raising a cap) stays in
  HQ's own web pages, behind HQ's own checks.
- The request goes to HQ's port on this machine with this machine's web token, and only after the server
  there has proved it holds that token (`host::proves_hq`), so another program on the port learns nothing.
  The page's commands never read a paired hub: its token is not on this machine's disk.
- Redirects are not followed, proxies are not used, a read times out after 5 seconds, and an answer over
  2 MB is refused.
- The token never reaches the page. The page gets HQ's JSON for that one read.
- The Building window (the bundled control page) may call it too, to show whether each paired computer is
  awake, asleep or offline. It is the only command both windows share, which `shell_config` checks.

### Asking HQ about a desk

The one write the window can make to HQ is `hub_ask` (`hub_read::ask`): "Ask HQ" in a pane header sends
one question, the desk's name and the desk's visible text (the screen and up to 200 lines of scrollback,
capped at 64 KB for the whole request) to `POST /api/desks/ask` and shows the text that comes back.

- It reaches that one route only, under the same checks as a read: this machine's own HQ, its web token,
  the server proved to hold it, no redirects, no proxy. A paired hub is refused.
- It waits up to 90 seconds, because HQ runs a model turn.
- HQ treats the screen as untrusted terminal output (data, never instructions) and answers in read-only
  mode. The answer is shown as plain text.
- It never reaches a desk: the route does not use the harness session tools, so nothing is typed into the
  terminal, and the page has no command that does so from this path.

### What waits, for notices and the menu bar

The app itself (no page, no command) reads the pending list for its notices and menu bar item
(`crates/hq-desktop/src/waiting.rs`). From this computer's own HQ it is the same read as above. With a
paired hub (HQ on the phone) there is no token on disk, so the app uses the one the window signs in with:

- The loopback proxy notes the `Authorization: Bearer` token of a request the hub accepted on a route it
  never answers without one (`/api/notifications`, `/api/ws-ticket`), in memory only
  (`hub_session.rs`). It is never written to disk or logged, its `Debug` output hides it, and a refusal
  by the hub (401) or a sign-out in the window forgets it.
- It is sent only to the hub's forward, and only while this app, or the bridge this machine trusts,
  holds that port: the same rule under which the proxy passes the window's own requests.
- With it the app does three things: reads the pending list, keeps one live socket (a single-use ticket
  from `POST /api/ws-ticket`) to hear that the list changed, and sends the owner's Allow or Decline from
  a notice (`POST /api/notifications/<id>/action`, `from: "desktop"`). HQ checks `from: "desktop"` against
  the same rule that decided the buttons.
- A program on this computer that can reach the proxy and already holds a valid token gains nothing by
  this. One without a token cannot set it.
- To have a sign-in to use, the app loads HQ's web page out of sight after a launch, when the window is
  open and the page was not the one in front.

This widens what the desktop app holds: before, a paired hub's token lived only in the web view.

## 13. Pairing requests in the Sign-off list

- The desktop may tell HQ that a device waits for its six digits with `POST /api/desktop/pairing-pending`, an owner-authenticated route that takes only `{name, expires_at}` (Unix seconds, within 15 minutes; the name is 1 to 64 printable characters; any other field is refused). A new call replaces the earlier pending item.
- The item informs and nothing more. Its only answer is Clear; its one button opens `hq-desktop://pairing`, the desktop app's pairing screen. The notification route refuses every other action on it, and no route in HQ completes or approves a pairing: the digits are compared in the desktop app (section 5).
- Guards: `only_dismiss_is_allowed_on_a_pairing_item` and `a_new_request_replaces_the_old_and_shows_only_a_link_and_dismiss` in `crates/hq-web/src/pairing_pending.rs`.

## 14. The desk bar

A 680 by 190 panel on the screen with the mouse, over other apps, summoned with Option-Space or the
App menu's Show desk bar. It shows the oldest request that waits for you, a line of what it wants, the
safe answer and the other one, and a box that sends a message to HQ's chat.

- **The hotkey reads nothing else.** It is registered with Carbon's `RegisterEventHotKey`
  (`apps/desktop/src-tauri/src/hotkeys.rs`), which the system delivers only when exactly that
  combination is pressed and only to this app. There is no event tap, no key monitor and no
  Accessibility permission to grant, and the app never sees another key you type in another program.
  If another program holds Option-Space the registration fails, a line is printed, and the menu item
  still works (while HQ is in front).
- **One page, the same way in.** The window is an `External` web view of the loopback proxy at `/bar`
  and nowhere else (`hq_desktop::deskbar::navigation_allowed`: the proxy's origin and exactly that path;
  any other page, a lookalike origin, a new window and a download are refused). It is signed in the same
  way as the main window's web view, by `Desktop::desk_bar_url`, which adds the `#token=` fragment only for a
  server that has just proved it is HQ. It gets no token the main window's web view does not get, and no
  new credential path: the page uses the web app's own approvals and chat requests.
- **It can call nothing in the app.** No capability file names the window and it adds no command
  (`tests/shell_config.rs`). The only thing the page can ask for is to be hidden: it moves to
  `hq-desktop://deskbar-hide`, which the shell never follows, and hides the window. Nothing about what
  was answered or typed goes with it.
- **Enter takes only the safe answer.** Enter on the request is Decline, exactly as on the chat's approval
  card (`approvalKeyAction`); allowing takes a click or Cmd or Ctrl Enter. Enter in the message box
  sends the message and never answers a request.
- **The bar never approves pairing.** It leads only with a plain approval of a tool call. A request
  that only the owner may decide (`owner_only`: a pairing, a sign-in, a connector, a block that would
  lose work), a sandbox grant and an agent's dialog never appear in it; they wait in Needs you.
- **Corners and focus.** The panel is rounded by clipping its content layer (a transparent window would
  need `macOSPrivateApi`, which stays off). Losing the keyboard, which a click outside does, hides it.
  Putting it away with a key gives the keyboard back to the program it came up over: the shell keeps that program's
  process number from the moment the bar opens until it goes, and reads nothing else about it.

## 15. Agent allowance in the signal bar

The signal bar shows what is left of the focused agent's plan (`agent_usage`, `crates/hq-desktop/src/terminals/usage.rs`).

- The page names an agent kind. Rust folds it to one of five lanes (`claude`, `codex`, `copilot`, `agy`, `cursor`) and refuses anything else, so the page chooses no command, path or host method.
- It asks this computer's terminal host (`host.quota`, the readers in `crates/hq-host/src/quota/`), which reads the agent's own login on this machine. The credential stays in the host: the page gets windows, a percentage, a reset time and the plan name, and Rust drops every other field.
- The host's only network call is the one `hq quota` already makes: Claude Code's login to Anthropic's usage endpoint, `gh` to GitHub for Copilot. Codex is read from its own local session logs, Antigravity and Cursor from their own CLIs. Nothing goes to HQ, a model provider or any other service.
- The window asks at most once every two minutes for the focused agent (five minutes after a failure), the host caches a reading for a minute on top of that, and nothing is asked while the window is hidden.
- A failure shows the last numbers marked stale, or "usage not read". It is never shown as zero.
- Guards: `lane_of` and `reading` tests in `usage.rs`, the command lists in `crates/hq-desktop/tests/shell_config.rs`, `usage.test.ts`.

## 16. The talk window

A small window that stays on top while you talk with HQ (`docs/LIVE_TALK.md`), opened with Option
Shift Space or from the app menu. Its key is registered like the desk bar's and reads nothing else.

- **The microphone is on only in a talk.** Opening the window does not start it: a press of Start
  does. It is opened by `hq-voice`, a program inside the app that runs for one talk; ending the talk,
  closing the window or quitting ends it, and so does the app going away, because its input closes.
- **Sound cannot leave.** `hq-voice` has no network code and writes no file. It takes commands on its
  standard input and gives words on its standard output (`hq_talk::wire`), with an almost empty
  environment. The words go to the model on this computer and to HQ.
- **The model is on this computer.** The app asks only a loopback address, never through a proxy, and
  skips a model that Ollama says runs elsewhere (`talk/model.rs`).
- **The parts are checked.** Speech models are fetched on a press, from the projects that publish
  them, and used only when their SHA-256 is the one in `talk/parts.rs`. They are data that
  `hq-voice` reads; the app never runs them as programs.
- **The page is bundled** and has the control window's policy. Its capability (`talk.json`) names its
  eight commands and event listening. What anybody said is put in with `textContent`.
- **The quick model decides little.** It can say something, ask HQ to look something up (read only),
  or have a line handed over. HQ is given that line as it was saved, word for word, so a model that
  was talked into something by what it read cannot write the request. The
  lines before it go along so HQ knows what was meant, but what HQ itself said after reading
  something from outside is left out of them.
- **A spoken yes is not an approval.** No route of `/api/talk` can allow a request, a test reads the
  code for it, and "yes, approve it" gets the answer that it needs your tap. A request can be turned
  down by voice. A question of HQ's can be answered by voice when it comes from the main chat, has one
  part and one choice, and is rated easy to undo; the server matches the owner's saved line to a
  choice, and the model has no say in which (`docs/LIVE_TALK.md`, "What a spoken word may settle"). Work handed over in a talk asks
  for the same approvals as work typed in the chat.
- **Off the record** lines never leave the app's memory, and nothing can be handed over from them.
- **Lending the model to the phone is a switch, off at first** ("Talks on your phone" in the talk
  window). While it is on and the app is open, the bridge passes one connection at a time from this
  Mac's own hub, and from no other peer, to the app (`hq_bridge::share`). The hub can ask for words
  and nothing else: it does not pick the model, list others, or reach Ollama
  (`hq_talk::loan`). The app keeps nothing of what it is asked. Turning it off ends a talk under way
  that uses it. This is apart from `bridge.share_model`, which it neither needs nor turns on.
- **A provider's model in a talk is a switch of its own, off at first** (`talk.cloud`, on the phone's
  talk screen). `config_edit` does not list it, so no chat and no approval card can turn it on. It is
  used only when no computer lends a model, by one provider and never the next in the chain, and the
  screen names that provider throughout. Words go, never sound. Notes pass `egress.rules` for that
  provider and are recorded like the chat's; private notes are left out (`talk_api/cloud.rs`).
