**A reply that gets cut off carries on.** When the connection drops in the middle of a reply, or the
model reaches its output limit, HQ asks for the rest and the two parts become one text. Before, the
reply ended there. Claude models were also held to 4,096 tokens per answer, so long replies and long
files stopped in the middle without a word; they now get the room the model has.

A tool call whose details arrived cut or garbled is no longer run as if it had none. A blank answer is
asked again without showing an error, a run that keeps making the same call for the same answer is told
so and in the end stopped, and a reply that runs out of time keeps what was already written.
