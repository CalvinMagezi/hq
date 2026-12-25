package example.hq.spike.notifs

/**
 * A door for one reader on this phone: the watches the owner turned on (`watches/MessageWatch.kt`). A reader is asked about the app
 * first and sees words only for an app it names, after the same deny and mute rules as everything else here. Nothing is held here.
 */
object NotifTap {
    interface Reader {
        /** Whether this app's next notification is wanted. [label] is the app's own name, when the notification carries it. */
        fun wants(pkg: String, label: String?): Boolean

        fun posted(key: String, pkg: String, label: String?, title: String?, text: String?)
    }

    @Volatile var reader: Reader? = null
}
