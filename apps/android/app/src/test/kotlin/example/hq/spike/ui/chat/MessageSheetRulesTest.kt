package example.hq.spike.ui.chat

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class MessageSheetRulesTest {
    private val saved = UiMessage("m1", Speaker.User, "hello")
    private val notSent = UiMessage("local-1", Speaker.User, "hello", notSent = true)
    private val sending = UiMessage("local-2", Speaker.User, "hello", sending = true)
    private val reply = UiMessage("m2", Speaker.Reply, "hi")

    @Test fun `a saved question can be edited`() {
        assertTrue(MessageSheetRules.canEdit(saved, running = false, inTopic = false))
    }

    @Test fun `a question that never reached HQ has nothing to replace`() {
        assertFalse(MessageSheetRules.canEdit(notSent, running = false, inTopic = false))
        assertFalse(MessageSheetRules.canEdit(sending, running = false, inTopic = false))
    }

    @Test fun `no edit while a reply runs or inside a topic page`() {
        assertFalse(MessageSheetRules.canEdit(saved, running = true, inTopic = false))
        assertFalse(MessageSheetRules.canEdit(saved, running = false, inTopic = true))
    }

    @Test fun `a reply is never edited`() {
        assertFalse(MessageSheetRules.canEdit(reply, running = false, inTopic = false))
    }

    @Test fun `only the last reply runs again`() {
        assertTrue(MessageSheetRules.canRegenerate(reply, reply, running = false, inTopic = false))
        assertFalse(MessageSheetRules.canRegenerate(reply, saved, running = false, inTopic = false))
        assertFalse(MessageSheetRules.canRegenerate(saved, saved, running = false, inTopic = false))
        assertFalse(MessageSheetRules.canRegenerate(reply, reply, running = true, inTopic = false))
    }
}
