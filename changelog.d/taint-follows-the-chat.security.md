**A chat stops asking before every fetch once outside text has left the model's view.** A web chat
used to stay under the stricter "read outside text" rules for the rest of its life after a single
vault search or page read, so nearly every later fetch waited for approval. Now each reply records
whether the turn that wrote it had read outside text, and a turn is held to the stricter rules only
while such a reply, a question from an MCP caller, or a summary of one is still in the model's view.
