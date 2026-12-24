**Helpers warn each other.** A helper can leave a one-line trail mark about a repository (a command
that fails, a flaky test, what works instead), and the next helper started there is shown the ones
that still stand. Marks fade by themselves, last longer when another agent confirms them and go when
agents call them wrong. Agents that connect to HQ are also told to check the work board and the
marks before starting something nobody gave them. See `docs/TRAIL_MARKS.md`.
