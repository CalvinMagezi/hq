**Our own test browser knows what is on screen.** With Ekyuma 0.1.10, a look on `engine: ekyuma`
marks closed menus, pop-ups and the other screen size's navigation as `hidden`, reads layouts built
with container queries, and runs pages built with Alpine, htmx or Stimulus. It now fetches a page's
stylesheets to do this, so a run uses a little more data.
