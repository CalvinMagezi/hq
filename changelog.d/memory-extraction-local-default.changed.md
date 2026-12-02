**Saving a memory from a chat no longer sends your words to a model.** `daemon.memory_extraction`
now defaults to `local`: each turn is saved on the device from your own sentences, and the optional
decision gate in front of it is skipped. A fact that follows a greeting or a question is kept, where
the on-device extractor used to keep only the first sentence. Set `daemon.memory_extraction: llm` to
have a model write the summaries again. Consolidation of saved memories still uses a model.
