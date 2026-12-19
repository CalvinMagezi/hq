**A helper that runs out of quota or sign-in mid-work is handed to the next lane.** Failover only
moved a helper that had done nothing yet. A helper that hits a real usage limit or a refused sign-in
after changing files is now handed over with its branch and brief (at most twice an hour, and never
twice for the same error), and the lane it left rests until it recovers. Start choice also favours a
lane whose weekly or monthly allowance resets within a day and a half with a lot unused, since that
allowance is lost if nobody uses it.
