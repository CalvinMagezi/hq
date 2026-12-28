---
audience: owner
order: 152
summary: "Use your own ChatGPT plan as HQ's model: how to sign in, what it sends and how to stop."
updated: 2026-12-28
---
# Answer with a ChatGPT plan

HQ can use your own ChatGPT plan as its model, through OpenAI's
[Sign in with ChatGPT](https://developers.openai.com/siwc/token-sharing-open-source) for
open-source and locally hosted apps. There is no key to type.

## Connect

| Where | How |
|-------|-----|
| Phone | First setup, or Settings, ChatGPT |
| Web | Setup page, or Settings, AI service and keys |
| Terminal | `hq chatgpt signin` |

ChatGPT sends the browser back to `127.0.0.1` on the device that shows it.

- Browser on HQ's computer: the sign-in finishes by itself.
- HQ's phone app, with HQ on the phone or elsewhere: the app listens on the phone and hands the
  address to HQ.
- Any other browser: the last page does not load. Copy its address and paste it into the same screen
  or terminal. The address holds a one-use code that is worthless without the secret HQ keeps.

The web page and the phone need HQ's web token. A server with none uses the terminal.

## What it changes

- A backend named `chatgpt` joins `backends:`. With "Answer with ChatGPT" on, it becomes the
  primary and the old primary is the first fallback.
- The model is `gpt-6-luna` when the account lists it. Change it in the same card, or with
  `hq chatgpt model <name>`.
- "Also for work HQ does on its own" is `chatgpt.background` in the config. Off, routines, titles,
  tidy-ups and daemon work use the next model in the chain, or wait if there is none. Summaries
  that are part of a chat you are in still use the plan.
- Signing out removes the backend and hands back to the model before it.

## What you see

- The model list has a "ChatGPT plan models" group, and every model says whose it is. Copilot can
  offer a model of the same name, which stays a separate choice.
- With ChatGPT first, the top bar shows the tokens HQ used on the plan today. OpenAI does not tell
  apps how much of a plan is left, so HQ cannot show it. When OpenAI says the limit is reached, the
  top bar says so.
- The usage sheet and Spending show today's and this week's tokens, with a link to ChatGPT's own
  usage page.

## Limits

OpenAI allows only you to use your plan. HQ never lends it to another person or device, and it is
not offered when HQ shares model access. Each device signs in for itself. The sign-in is in
`chatgpt-plan.json` beside `config.yaml`, readable only by you, hidden from helpers, and not part of
backups or a standby's copy, so a restored or moved HQ signs in again.

OpenAI's service takes no temperature or output limit, stores nothing (`store: false`) and streams
every answer. Usage and limits are at <https://chatgpt.com/settings/usage>.

## Where it lives

`crates/hq-llm/src/chatgpt/` (sign-in, tokens, requests), `crates/hq-tools/src/model_control/chatgpt.rs`
(config changes), `crates/hq-web/src/chatgpt_signin_api.rs` (routes), `crates/hq-cli/src/commands/chatgpt.rs`,
`ChatgptConnect.tsx` (web), `ChatgptSignIn.kt` and `ChatgptStep.kt` (phone).
