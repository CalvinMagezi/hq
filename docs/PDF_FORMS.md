---
audience: owner
order: 151
summary: "Ask HQ to fill in a PDF form and put your signature on it. It all runs on your own device."
updated: 2026-12-24
---

# Filling and signing PDF forms

Send HQ a PDF form in the chat (or point it at one in your notes) and say what to do with it: "fill
this in", "fill it and sign it". HQ reads the form, asks for anything it does not know, writes a new
copy under `Exports/Forms/` and shows it under the reply. Your original is not changed.

## Signing

The first time you ask HQ to sign, a pad appears under the reply. Sign in the box, or give it a
photo of your signature on white paper. It is kept on your own HQ and used only when you ask for a
signature in a message you typed yourself. To change or remove it, ask HQ to show your signature.

No tool the model calls can set or read the signature. The picture HQ shows the model after signing
has a crossed box where the signature is, so the signature itself is not sent to the model provider.
The saved file has the real one.

This is a drawn signature, as on paper. It is not a certificate based digital signature.

## What works

- Forms with fillable fields: text, tick boxes, radio buttons, drop down lists and signature boxes.
- Flat or scanned forms with no fields: HQ writes words and ticks at places on the page.
- Accented letters and letters such as ŋ.
- Forms that already carry a digital signature are added to, not rewritten, so it stays valid.

## What does not

- Adobe XML forms (XFA only) can be filled only in Adobe's reader.
- A form that needs a password to open. Save a copy without one first.
- Files over 25 MB or 200 pages.

## How it works

| Part | Where |
|---|---|
| Reading, filling, signing and drawing pages | `crates/hq-convert/src/pdf_form/` |
| The `pdf_form` and `pdf_sign` chat tools | `crates/hq-tools/src/pdf_form.rs` |
| The saved signature (`/api/signature`, owner only) | `crates/hq-web/src/signature_api.rs`, `hq_db::owner_prefs` |
| The signature pad | `apps/hq-web/src/components/chat/SignatureCard.tsx`, `apps/android/.../ui/chat/SignatureCardView.kt` |

It is all Rust in the `hq` binary, with no outside program or service, so it runs on a phone too.
The tools are in the chat only. Helpers and MCP connections do not have them. The form's text is
outside text, like a web page: the chat that reads it treats it that way.
