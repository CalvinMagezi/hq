# Job card sweep gives up after a week

The expiry sweep looks back `LOOK_BACK_SECS` (7 days) for helpers of ended cards. A helper it could not
stop for longer than that (its computer stayed unreachable) is not tried again. It holds no
pre-approval by then, and Stop everything still stops it. Fix: keep the link until a stop succeeds.
