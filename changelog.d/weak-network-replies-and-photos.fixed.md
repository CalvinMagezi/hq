**A reply no longer hangs when the signal drops, and photos cost less data.** An AI reply that lost
its connection part-way used to wait for bytes that never came, with the chat showing HQ typing for
many minutes. A reply that sends nothing for two minutes now ends, and one that had written nothing
yet is tried once more on a fresh connection. When a reply does fail, the chat says in plain words
what happened and what to do (connection dropped, service busy, key refused, out of credit) instead of
a raw error, and keeps what was already written. A photo sent to the model is first made smaller
(longest side 2000 pixels, as a JPEG), so a 5 MB camera photo no longer goes up over mobile data at
full size. The original stays in the chat and in the vault.
