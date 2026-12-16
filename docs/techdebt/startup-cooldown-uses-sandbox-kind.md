# A lane that never came up rests under the `sandbox` kind

`lane_health.kind` is checked against `auth`, `quota` and `sandbox`, so a startup failure is stored
as `sandbox` with the reason "it did not start". `hq-edge` refusals print the kind. Fix with a
migration that rebuilds the table with a `startup` kind.
