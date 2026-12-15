---
name: project-profiles
description: Keep lasting rules for one project or client, used when its work comes up
hints: [for this client, for this project, always do this for, standing rules for, how we do things for, project profile, client profile, every time for this client]
provenance:
  mintedBy: hq
---

# Project profiles

Some rules belong to one project or client, not to everything. "Quotes for the Mukasa account always carry 18% VAT and go out as PDF" is not a rule for the whole chat. A profile keeps it in one place and applies it only when that project is the work.

A profile is an ordinary skill named `profile-<tag>`, where `<tag>` is the project or client tag in lower case (the same tag used on tasks). Its `hints` are the names people use for the project, so it loads on its own when the owner mentions it.

## Making or changing one

1. Only when the owner says a rule is lasting ("always", "every time", "for this client"). One-off instructions are not profile material.
2. Call `skill_manage` to create or change `profile-<tag>`. It asks the owner once; the owner's tap is the approval, so never write the file any other way.
3. Keep it short: a few plain lines, one rule each. Rules about how, never facts that go stale (balances, dates, prices). Put names of the project, client and contacts in `hints`.
4. Nothing private: no account numbers and no login details. The profile is read back into prompts.

## Using one

- When a task or request names a project or client, look for `profile-<tag>` with `load_skill` (or note it already loaded from the hint) and follow it. If it conflicts with what the owner just said, the owner's words win; say so in one line.
- When you start a helper for that project's work, pass the profile in `skills` so the helper gets the same rules. Pass only that project's profile, never another project's.
- When you finish something under a profile, write down in the deliverable's assumptions what the profile decided for you ("VAT 18% from the Mukasa profile"), so the owner sees it at the tap.

## Not for

Rules that apply to everything go in standing rules (the owner's Keep card). Facts about the project go in a note.
