**A turn that ends behind the transcript viewer is noticed.** Opening an agent's transcript (or its
model menu) over a working agent made its state "unknown", and a turn that finished before the viewer
was closed was never reported as done. The state now stays what it was until the agent's own screen is
back.

**Open agent terminals cost less while they sit still.** The host reads a screen again only when
something was written to it. With 24 idle Claude terminals that is about 0.1% of one core instead of
1.5%.
