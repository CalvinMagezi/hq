**Many agents can run browser tests at once.** A test browser in the middle of a step was left out of
the count, the list and "Stop everything", and a second request to it was told it did not exist. It is
now counted, listed and stopped like any other, and a second request waits its turn. A computer takes
24 at once instead of 8 (at most 8 of them Chromium); a phone still takes 8.
