A "Steady tool list" switch (`context_fold.stable_tools`, off by default) keeps the chat in the
provider's cache when HQ looks up a tool in the middle of a reply. Before, each look-up made the
provider read the whole chat again at full price.
