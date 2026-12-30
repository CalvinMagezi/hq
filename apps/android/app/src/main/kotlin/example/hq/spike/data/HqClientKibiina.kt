package example.hq.spike.data

import org.json.JSONObject

// The words of a Kibiina circle HQ just started. HQ holds them in memory for a while; the phone asks for them only when the owner
// taps to see them, and keeps them nowhere.

/** Words that wait to be written down: which circle, and the computer that started it. Never the words. */
data class KibiinaWaiting(val circle: String, val computer: String)

suspend fun HqClient.kibiinaWaiting(): KibiinaWaiting? =
    send(authed("/api/kibiina/words").build()) { text ->
        JSONObject(text).optJSONObject("waiting")?.let { KibiinaWaiting(it.optString("circle", ""), it.optString("computer", "")) }
    }

suspend fun HqClient.kibiinaWords(): List<String> =
    send(authed("/api/kibiina/words/show").post(HqClient.EMPTY_JSON).build()) { JSONObject(it).optJSONArray("words").strings() }

suspend fun HqClient.forgetKibiinaWords() {
    send(authed("/api/kibiina/words/done").post(HqClient.EMPTY_JSON).build()) { }
}
