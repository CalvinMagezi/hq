**A message sent before the chat has loaded is kept.** A message that named no chat (the phone can send one
in the first moments, and `hq chat --server` starts that way) was answered in the main chat, but the words
you typed were never saved, and it could start a second reply beside one already running. It now joins the
main chat like any other message. "Send now" also waits behind the app lock, as stop and chat already did.
