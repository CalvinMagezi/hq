**An outside agent's machine overview no longer carries machine state.** Battery, disk and running
programs reach an outside agent only through `device_state`, after your card, as intended. The read-only
host tools now run through `hq_read`, so an agent can find your computers without a write.
