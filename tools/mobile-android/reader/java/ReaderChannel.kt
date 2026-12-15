package io.github.rene.chimera.debug.reader

import android.util.Base64
import org.json.JSONException
import org.json.JSONObject
import java.security.SecureRandom

private fun token() = Base64.encodeToString(
    ByteArray(32).also { SecureRandom().nextBytes(it) },
    Base64.NO_WRAP or Base64.NO_PADDING or Base64.URL_SAFE,
)

/** 每个原生 WebView 单独分配，所有操作限主线程。 */
internal class ReaderChannel(
    val prefix: String = "http://chm.localhost/" + "a".repeat(64) + "/" + token() + "/",
    private val binding: String = token(),
    initialDoc: Int = 1,
) {
    private var sent = 0L
    private var received = 0L
    private var started = false
    private var unloadLoad: Int? = null
    private var active = false
    var doc = initialDoc - 1
        private set
    var load = 0
        private set
    var attached = false
        private set

    fun init() = envelope("init").put("prefix", prefix).put("label", "合成书页").toString()

    private fun envelope(kind: String) = JSONObject()
        .put("r", 1).put("bind", binding).put("seq", ++sent).put("kind", kind)

    fun load(target: String): JSONObject {
        started = false
        unloadLoad = null
        active = true
        load = 1
        return envelope("load").put("doc", ++doc).put("url", prefix + target)
    }

    fun theme() = envelope("theme").put("doc", doc)
    fun confirm() = envelope("confirm").put("doc", doc).put("load", load)
    fun unload(capture: Boolean): JSONObject {
        unloadLoad = load
        return envelope("unload").put("doc", doc).put("capture", capture)
    }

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
            if (!active || msg.opt("doc") != doc) return null
            val number = msg.opt("load")
            val retiring = unloadLoad
            when (msg.opt("kind")) {
                "content" -> {
                    if (number != load) return null
                    if (retiring != null && (retiring != load ||
                            msg.optJSONObject("message")?.opt("type") != "position")) return null
                }
                "state" -> when (msg.opt("phase")) {
                    "loading" -> when {
                        retiring != null -> {
                            // 父页可能先重载、后收到卸载。仅推进收尾代次，不换绑资源或重新显示。
                            if (started && retiring < Int.MAX_VALUE && number == retiring + 1) {
                                unloadLoad = retiring + 1
                                received = next
                            }
                            return null
                        }
                        !started && !msg.has("load") -> started = true
                        started && load < Int.MAX_VALUE && number == load + 1 -> load++
                        else -> return null
                    }
                    "failed", "unloaded" -> {
                        // 首次 iframe load 前的失败和卸载没有 load 字段。
                        val expected = retiring ?: load
                        if (number != expected && (msg.has("load") || expected != 1)) return null
                        active = false
                    }
                    "ready", "shown", "degraded" -> if (number != load || retiring != null) return null
                    else -> return null
                }
                else -> return null
            }
        }
        received = next
        return msg
    }
}

internal fun Trail.matchesReady(payload: JSONObject) =
    payload.opt("path") == path && payload.has("query") &&
        (if (query == null) payload.isNull("query") else payload.opt("query") == query)
