**A browser test now runs the page's own scripts.** In HQ's own engine a test with no saved login
used to run none, so a page built by its scripts looked blank, with no error to say why. It now
behaves like Chromium and like a helper's test. The card still asks, and says so.
