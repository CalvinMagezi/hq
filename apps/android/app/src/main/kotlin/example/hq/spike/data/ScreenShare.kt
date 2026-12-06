package example.hq.spike.data

import example.hq.spike.ui.chat.blocks.Attachment

/**
 * What another app drew on the screen, shared for one question: the app's name, its words, a picture of it, or both. HQ reads all of
 * it as someone else's content (never as the owner's words). The words are never written to disk on the phone or kept with the
 * message; the picture is sent as an ordinary upload [picture] and shows in the chat as an attachment, so the owner sees what HQ got.
 */
data class ScreenShare(val app: String, val text: String = "", val picture: Attachment? = null)
