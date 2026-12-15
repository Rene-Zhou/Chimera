package io.github.rene.chimera.debug.reader

import android.util.Base64
import org.json.JSONException
import org.json.JSONObject
import java.security.SecureRandom

/** 每个原生 WebView 单独分配，所有操作限主线程。只接受固定父页的当前文档首次加载。 */
internal class ReaderChannel {
    private fun token() = Base64.encodeToString(
        ByteArray(32).also { SecureRandom().nextBytes(it) },
        Base64.NO_WRAP or Base64.NO_PADDING or Base64.URL_SAFE,
    )
    val prefix = "http://chm.localhost/" + "a".repeat(64) + "/" + token() + "/"
    private val binding = token()
    private var sent = 0L
    private var received = 0L
    var doc = 0
        private set
    var attached = false
        private set

    fun init() = envelope("init").put("prefix", prefix).put("label", "合成书页").toString()

    private fun envelope(kind: String) = JSONObject()
        .put("r", 1).put("bind", binding).put("seq", ++sent).put("kind", kind)

    fun load(target: String) = envelope("load").put("doc", ++doc).put("url", prefix + target)
    fun theme() = envelope("theme").put("doc", doc)
    fun unload(capture: Boolean) = envelope("unload").put("doc", doc).put("capture", capture)

    fun receive(text: String?): JSONObject? {
        if (text == null || text.length !in 2..65536) return null
        val msg = try { JSONObject(text) } catch (_: JSONException) { return null }
        if (msg.opt("r") != 1 || msg.opt("bind") != binding) return null
        val sequence = msg.opt("seq")
        if (sequence !is Int && sequence !is Long) return null
        val next = msg.optLong("seq")
        if (next <= received || next > 9007199254740991L) return null
        if (!attached) {
            if (next != 1L || msg.opt("kind") != "attached" || msg.opt("bridge") != 1) return null
            attached = true
        } else {
            if (doc == 0 || msg.opt("doc") != doc) return null
            when (msg.opt("kind")) {
                "content" -> if (msg.opt("load") != 1) return null
                "state" -> if (msg.has("load") && msg.opt("load") != 1) return null
                else -> return null
            }
        }
        received = next
        return msg
    }
}

internal fun Trail.matchesReady(payload: JSONObject) =
    payload.opt("path") == PATH && payload.has("query") &&
        (if (query == null) payload.isNull("query") else payload.opt("query") == query)

internal fun Trail.matchesLink(payload: JSONObject, prefix: String) =
    payload.opt("newTab") == false && payload.opt("href") == prefix + next.target
