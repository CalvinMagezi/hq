package example.hq.spike.data

import example.hq.spike.ui.firstrun.FirstRunLogic
import example.hq.spike.ui.firstrun.Step
import org.json.JSONObject
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner

@RunWith(RobolectricTestRunner::class)
class ChatgptWireTest {
    private fun request(line: String, host: String) = "$line\r\nHost: $host\r\nAccept: */*\r\n\r\n"

    @Test
    fun onlyTheSignInComingBackToThisListenerCounts() {
        val ours = request("GET /auth/callback?code=c&state=s HTTP/1.1", "127.0.0.1:4321")
        assertEquals("http://127.0.0.1:4321/auth/callback?code=c&state=s", ChatgptWire.callback(ours, 4321))
        assertNull(ChatgptWire.callback(request("GET /auth/callback?code=c HTTP/1.1", "evil.example.com:4321"), 4321))
        assertNull(ChatgptWire.callback(request("POST /auth/callback?code=c HTTP/1.1", "127.0.0.1:4321"), 4321))
        assertNull(ChatgptWire.callback(request("GET /favicon.ico HTTP/1.1", "127.0.0.1:4321"), 4321))
    }

    @Test
    fun aRequestCutShortIsNotRead() {
        assertNull(ChatgptWire.head("GET /auth/callback".byteInputStream()))
        assertEquals("GET / HTTP/1.1\r\n\r\n", ChatgptWire.head("GET / HTTP/1.1\r\n\r\nrest".byteInputStream()))
    }

    @Test
    fun hqsAnswersBecomeScreens() {
        val waiting = ChatgptWire.state(JSONObject("""{"phase":"waiting","authorize_url":"https://example.com/a"}"""))
        assertEquals(ChatgptState.Waiting("https://example.com/a"), waiting)
        val done = ChatgptWire.state(JSONObject("""{"phase":"done","connected":true,"email":null,"model":"gpt-6-luna","answering":true,"background":false}"""))
        assertEquals(ChatgptState.Connected("", "gpt-6-luna", answering = true, background = false), done)
        assertEquals(ChatgptState.Idle, ChatgptWire.state(JSONObject("""{"phase":"idle","connected":false}""")))
        val failed = ChatgptWire.state(JSONObject("""{"phase":"failed","message":"No.","next":"Start again."}"""))
        assertEquals(ChatgptState.Failed("No.", "Start again."), failed)
    }

    @Test
    fun theFirstRunStepLeadsOnAndBack() {
        assertEquals(Step.Start, FirstRunLogic.next(Step.Chatgpt))
        assertEquals(Step.Model, FirstRunLogic.back(Step.Chatgpt))
        assertEquals(Step.Chatgpt, FirstRunLogic.decide(done = false, saved = Step.Chatgpt, hasModelKey = false, heardHqBefore = false))
    }
}
