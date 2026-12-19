**Queued tasks wait while the computer is swamped.** The host now reports its load and free memory in
its status. When a queued task is about to start a helper on a computer whose load is about 2.5 times
its cores, or whose memory is nearly gone, HQ holds it and starts it by itself when the computer
eases. Reviews, fixes and an agent you name yourself are never held. Turn it off with
`agent_host.spawn_limits.hold_when_busy: false`, or change `busy_load_per_core` and
`busy_memory_free_percent`.
