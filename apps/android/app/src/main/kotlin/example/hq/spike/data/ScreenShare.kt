package example.hq.spike.data

/**
 * Words another app drew on the screen, shared by the owner for one question: the app's name and its text. HQ reads them as
 * someone else's words (never as the owner's), and they are never written to disk on the phone or kept with the message.
 */
data class ScreenShare(val app: String, val text: String)
