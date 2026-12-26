package example.hq.spike.talk

import example.hq.spike.data.HqClient
import okhttp3.Response
import okhttp3.WebSocket
import okhttp3.WebSocketListener

/** A talk's connection to HQ (`/api/talk/live`): lines of JSON both ways, never sound. */
class TalkSocket(client: HqClient, private val callee: TalkCallee) : WebSocketListener(), TalkCall {
    private val socket = client.openTalk(this)
    override fun send(line: String) { socket.send(line) }
    override fun close() { socket.close(NORMAL, null) }
    override fun onMessage(webSocket: WebSocket, text: String) = callee.line(text)
    override fun onClosing(webSocket: WebSocket, code: Int, reason: String) { webSocket.close(NORMAL, null) }
    override fun onClosed(webSocket: WebSocket, code: Int, reason: String) = callee.lost(0)
    override fun onFailure(webSocket: WebSocket, t: Throwable, response: Response?) = callee.lost(response?.code ?: 0)

    private companion object {
        const val NORMAL = 1000
    }
}
