# DeepSeek peak rate ignores Chinese public holidays

`peak_multiplier` in `crates/hq-llm/src/models.rs` charges the peak rate on every weekday. DeepSeek bills holidays at the off-peak rate, so HQ over-reports on those days. There is no holiday calendar in HQ.
