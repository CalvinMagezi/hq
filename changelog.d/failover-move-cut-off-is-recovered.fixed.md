**A helper's move to another lane is no longer lost when the sweep is cut off.** When the
60-second supervisor sweep ran out of time in the middle of moving a failed helper (sign-in, quota
or sandbox failure) to the next lane, the helper was left stopped with nothing started and nothing
said. HQ now writes the move down before it begins. The next sweeps finish it: a replacement that
had already started is adopted, otherwise the move is tried again under the same replacement name,
so the same failed helper never gets two replacements. After three tries, or fifteen minutes, you
get one action item saying the move did not finish and how to start the work again.

A retry also waits for a replacement still starting on another lane instead of launching a second one, and a move that fails after its replacement exists stays open for the next sweep rather than being reported as declined.
