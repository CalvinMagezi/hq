---
audience: start
order: 10
summary: "Connect HQ to an AI service with one key, from the web app, with no terminal."
updated: 2026-12-03
---

# First run: connecting a model

A new HQ server needs one model API key before it can chat. If you set HQ up on a server you cannot easily type into (the [Hetzner deploy](HETZNER.md), a VPS you only reach through the browser), the web app asks for that key itself, so you never need a terminal for it.

![The Connect a model screen: a provider choice, an API key field and a Test connection and open HQ button](media/first-run-screen.png)

## When you see it

Open HQ in the browser the first time, using the sign-in link your setup printed. If the server has no model key yet, the app sends you to **Connect a model** (`/setup`). You see it once per page load, only when all of these are true:

- no model key exists in the config or in the usual provider environment variables (`OPENROUTER_API_KEY`, `ANTHROPIC_API_KEY`, `GOOGLE_AI_API_KEY`, `GEMINI_API_KEY`);
- the server has a web token, which every server set up from a sign-in link has;
- you are running a release that includes the screen (stable from `v0.9.1-main.99` on).

## What to do

1. Pick a provider and create a key for it:
   - **OpenRouter** (<https://openrouter.ai/keys>): one key reaches many models. The default model is `openai/gpt-6-luna`.
   - **Anthropic** (<https://console.anthropic.com/settings/keys>): Claude models directly. The default model is `anthropic/claude-haiku-5.5`.
   - **Google AI** (<https://aistudio.google.com/apikey>): Gemini models directly. The default model is `google/gemini-2.5-flash`.

   The account needs a little credit. A spending cap or an expiry on the key is a sensible precaution.
2. Paste the key into the field and click **Test connection and open HQ**.
3. HQ opens the chat. Send a message to confirm it answers.

## What the button does

1. **Tests the key.** The server sends one tiny request (one output token, 15 second limit) to the chosen provider with your key. If the provider refuses it, you see the provider's own message, for example `auth error (401): Unauthorized`, and nothing is saved.
2. **Saves it.** On success the server writes the key to its config file (`/opt/hq/config.yaml` on a server install, `~/.hq/config.yaml` otherwise, mode 600). It also sets the default model to that provider's low-cost model (see above), but only if the config still has the stock default (`relay`) or a local `ollama/` model. A model you chose on purpose is kept. Local-only mode is switched off so the key is used.
3. **Needs no restart.** HQ reads its config on every chat turn, so the next message uses the new key.

## What protects the key

- The key is sent only to your own HQ server over your tailnet or HTTPS, and from there only to the chosen provider's fixed address. It is never returned by the API, never written to logs, and scrubbed from any error text.
- The setup endpoints refuse to run on a server without a web token. They do not make an exception for requests that look local, because behind a proxy or `tailscale serve` every request looks local.
- They refuse once any key exists (`409`), so the screen cannot be used to swap keys later. Replace or add a key from **Settings**, **Provider keys** instead (see below), or with `hq env` on the server.
- Like other changes from the web app, the requests need the `X-HQ-Client` header, which a page on another site cannot add.

## Set up by someone you trust

A model key needs an account with a provider, and most providers take only a card in dollars. Someone who has one (a relative, a friend, a teacher, an organisation) can hand your HQ model access in person, so you never need a card or a key of your own.

On their computer, with their key in an environment variable or ready to paste:

```bash
hq provision give --provider openrouter --key-from-env SPONSORED_KEY
```

It tests the key, then shows a QR code and a link that work once, for five minutes (`--ttl` to change). On yours:

```bash
hq provision receive 'hqpair://ticket/...'
```

Your screen shows six digits. Read them out; they type them on theirs. Only then is the key sent, and your HQ tests it before it stores it, the same way the setup screen does. Restart HQ if it is running.

- **Give a key made for this person, with a spending limit.** Use is billed to whoever owns the key. On OpenRouter, make a separate key for each person and set its credit limit; the cap at the provider is what stops a runaway bill, and revoking that one key ends their access without touching yours (see [Spending limits](SPENDING_LIMITS.md), "At the service").
- **The two machines must reach each other.** With no relay (the default) they need to be on the same network, or one must be reachable from the other. `--relay default` on both sides goes through n0's public relays instead.
- **It never replaces a key.** An HQ that already has one refuses, and nothing changes. A key that fails the test is not stored.
- **What the other side sees.** The receiver sees the name of the giver's machine (`--name` to change it). The key is never printed on either screen, never logged, and scrubbed from error text.
- `--model` picks the model the person starts on; without it they start on the provider's low-cost model.

**On the phone app**, the first-run screen "Your AI model" has a button "Someone is giving me access". Scan the giver's code with the camera, or paste their link, then read them the six digits. The key is tested, sealed on the phone like a typed key, and HQ starts on the giver's model. A code opened from the stock camera goes to the same screen. The phone uses its bridge relay setting (none by default), so the giver is on the same Wi-Fi, or both use the same relay.

The web setup screen cannot receive model access this way yet; on a computer, the person runs `hq provision receive`.

## Connect GitHub Copilot

If you have a GitHub Copilot seat, a personal plan or one your organization gives you, you do not need a key at all. HQ signs in to GitHub with a short code and uses the seat as its AI.

- **Phone:** first run, "Your AI model", **Connect GitHub Copilot**. Settings has the same row under the AI service. HQ shows a code and **Open GitHub**; type the code there and approve. HQ checks the seat, seals the sign-in on the phone and starts on a model your plan offers.
- **Web app:** the Connect a model screen and Settings have the same button.
- **Terminal:** `hq copilot signin`, `hq copilot signout`, `hq copilot status`.

**Organizations.** Most organizations on github.com need nothing extra. If yours signs in at its own address (GitHub Enterprise Cloud with data residency, `name.ghe.com`), open "My company has its own GitHub address" and type it, or run `hq copilot signin --host name.ghe.com`. The address is kept in `github_copilot.host`.

**Where the sign-in lives.** On the phone it is sealed in the key store under `COPILOT_GITHUB_TOKEN`. On a computer or server it is a file named `copilot-token` (mode 600) beside `config.yaml`. It is never written to the config, never returned by any API and never logged. `COPILOT_GITHUB_TOKEN` in the environment, or `gh auth token`, still wins where set. Only GitHub and Copilot are contacted.

**What HQ picks.** The first usable chat model from your live Copilot list, in the order of `github_copilot.model_preference`, else the cheapest. If a Copilot model is already your primary, it is kept. Your old primary stays as the first fallback.

**If it does not work.** Every failure says what happened and what to do next, and changes nothing:

| What it says | What to do |
|---|---|
| Not a GitHub address HQ can sign in to | Leave the address empty for github.com, or use `name.ghe.com`. |
| No Copilot seat on this account | Sign in with the account that has the seat, or ask the organization to assign one. |
| The organization has Copilot turned off for this use | An organization owner turns on Copilot for you and allows third-party clients in the Copilot policies. |
| The organization needs a one-time approval | Open the link shown and approve (single sign-on), then start again. |
| Signing in with a code is not allowed | An admin allows device sign-in, or use the company address. |
| Signed in, but no chat model is on | An owner enables a chat model for the seat in the Copilot policies. |
| Could not reach GitHub, code ran out, cancelled on GitHub | Check the connection and start again. |

**A restored backup.** A backup never carries sign-ins, which are sealed per phone. After a restore on a phone with none, first run lands on "Your AI model" with a note, so one tap connects Copilot again.

This uses the sign-in GitHub's own Copilot tools use, not a public API. If GitHub changes it, the failure says so and a key still works. The documented route for a machine with `gh` is `hq copilot link`.

## Changing the model later

Once a key is set, **Settings**, **AI service** has a picker (on the phone the row is "Choose which AI HQ uses"). It lists the GitHub Copilot models your account can use right now, 1M-context variants included, and the other AI services you have set up. HQ keeps your pick, so every chat and task uses it from the next message, and the chat, Settings and the picker name the same model. The Copilot list is read from Copilot and saved for six hours, so it still opens offline. If the picker says the HQ is older than the app and cannot switch models yet, update that HQ. For one terminal chat only, `hq chat -m <model>` names a model without changing your pick.

## When it does not appear

- **A key already exists.** Open **Settings**, **Provider keys**. **Replace** or **Add** tests the new key the same way and saves it only if it works. It leaves the model choice alone, except that a first key ever moves a stock default onto that provider's low-cost model, as setup does. A provider whose key comes from the server's environment (`HQ_OPENROUTER_API_KEY`, `OPENROUTER_API_KEY`, `HQ_ANTHROPIC_API_KEY`, `ANTHROPIC_API_KEY`, `HQ_GOOGLE_AI_API_KEY` or `GEMINI_API_KEY`) shows as set by the environment and is refused (`409`), because a config write could not override it. Change those where they are set and restart. Like setup, this needs a web token.
- **Local use without a web token.** On `localhost` with no token the screen is unavailable by design (`403`: "first-run setup needs a web token"). Run `hq env`, or `hq env set <provider>` from a script or an agent (it reads the key from standard input or `--from-env VAR`), or add the key to `~/.hq/config.yaml`. `hq doctor` sends the default model a one-token test request and says whether it answered.
- **An older release.** Servers that installed before the screen shipped have no `/setup`. Update with `hq update --apply`, or follow the terminal route.

## Problems and fixes

| What you see | Cause and fix |
|---|---|
| `auth error (401): Unauthorized` | The provider rejected the key. Check for a stray character, an expired key or a key from another service. |
| `rate limited` or `provider overloaded` | The provider is busy or the key hit its cap. Try again or raise the cap. |
| `the provider did not answer in time` | No answer within 15 seconds. Check that the server can reach the internet, then retry. |
| `that does not look like an API key` | The field is empty, longer than 512 characters or contains a space. Paste only the key. |
| `a model key is already configured` (`409`) | Someone, or an environment variable, already set a key. Reload the page. |
| The page loads but every panel shows `401` | The browser did not keep the sign-in token. Open the sign-in link again in a fresh tab. |
| Chat says no provider is available | The server runs an older release, from before Anthropic and Google keys in the config file reached the chat router. Update with `hq update --apply`, or use an OpenRouter key. |

## Which models a direct key serves

A direct Anthropic key serves `anthropic/claude-haiku-5.5` (the default), `anthropic/claude-sonnet-5.5` and `anthropic/claude-opus-5.5`. A direct Google key serves `google/gemini-2.5-flash` (the default) and `google/gemini-2.5-pro`. Any other model id is not pinned to those keys: it goes to whichever configured provider accepts it, which is OpenRouter if you have a key for it. To use another Gemini model with a Google key, set the model to `gemini/<model id>`.

## Using other providers

The screen offers the three providers above because their keys go straight into the config fields the chat router reads (`openrouter_api_key`, `anthropic_api_key`, `google_ai_api_key`). For DeepSeek, OpenAI, Groq, Cerebras, Kimi or local models, see **Configuration** in the [README](../README.md#configuration) and the `backends:` section.
