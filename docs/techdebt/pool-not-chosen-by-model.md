# Quota pools are not matched to the model a start uses

A lane with several model pools (Antigravity) stays open while any pool has room. HQ does not know
which pool a model draws from, so a start can still land on the spent one and fail, which then rests
the lane. Fix by mapping models to pools once the host reader reports which models each pool meters.
