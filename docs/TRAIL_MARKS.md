---
audience: build
order: 42
summary: "One-line warnings coding helpers leave for the next one in the same repository."
updated: 2026-12-24
---

# Trail marks

A trail mark is one line an agent leaves about a repository: a command that fails, a flaky test, a
dead end, what works instead. The next helper started in that repository is shown the marks that
still stand. Nothing calls a model and nothing leaves the machine.

## Why

A helper starts with no memory of what the one before it ran into. Task checkpoints hand over one
job; skills and instruction files are written slowly and on purpose. Between the two there was no
place for "this trap is here", so each new helper paid for it again.

The design borrows from how ants use trails (they coordinate through marks in the place where the
work is, with no one in charge):

| Ants | Trail marks |
|------|-------------|
| A trail that is not walked evaporates | Every mark expires. A tip lasts 7 days, a warning 14 |
| Pharaoh's ants lay a "no entry" scent on unrewarding branches, and its effect lasts longer than the attracting one ([Robinson et al.](https://eprints.whiterose.ac.uk/46214/1/RobinsonPheromoneDecayInsSoc.pdf)) | A warning lasts twice as long as a tip and is shown first |
| A trail grows stronger when more ants succeed on it | `confirm` by another agent extends the life, up to 60 days. Saying it again yourself only keeps it alive |
| A trail is read where the choice is made | Marks are added to the first prompt of a helper in that repository, at most 6 |

One thing ants do not need and agents do: a wrong mark has to go. When as many agents call a mark
`wrong` as stand behind it, it stops being shown. Its author calling it wrong removes it.

Simulations of language-model agents suggest shared traces help mostly when many agents work in one
space, and that stale ones can hurt ([arXiv 2512.10166](https://arxiv.org/abs/2512.10166)). Expiry,
the cap of 6 and the `wrong` vote are there for that. Whether marks help in HQ is not yet measured.

## Using them

- `trail_marks` with `list`, `mark`, `confirm`, `wrong` or `remove`.
- `report_done` takes `traps` (up to 3 new warnings), `marks_helped` and `marks_wrong`.
- A place is a repository's folder name, so it matches across computers. A helper's own worktree
  counts as the repository it came from. A mark with no place applies everywhere.

## Who may do what

| Caller | Read | Mark, confirm, wrong | Remove |
|--------|------|----------------------|--------|
| A helper HQ started | yes | yes | no |
| An agent with its own key | yes | yes | no |
| A claude.ai connector | yes | no | no |
| The owner's chat | yes | no (`wrong` removes) | yes |

A mark is text one agent puts into another agent's prompt, so it is treated as a claim. It is shown
under a heading that says so, it is one line of at most 240 characters, anything that looks like a
secret is refused, one author may add 12 a day and a place holds 100. The owner's chat may have read
outside text, so it does not write marks.

## Seeing whether it works

`list` shows `shown_to_helpers` and `confirmed` for each mark. Marks that are shown often and never
confirmed are the sign that the idea is not paying for its tokens.
