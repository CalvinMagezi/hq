**The database gives space back.** The weekly clean-up freed one 4 KB page each time it ran, so
`vault.db` never got smaller after notes, chats or logs were deleted. It now frees up to 80 MB a run
in short steps, and the write-ahead file beside it is cut back after a large write.
