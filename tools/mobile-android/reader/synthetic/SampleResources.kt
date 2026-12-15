package io.github.rene.chimera.debug.reader

import android.app.Application
import android.content.res.AssetManager
import android.webkit.WebResourceResponse
import org.json.JSONObject
import java.util.concurrent.TimeUnit

internal const val WAIT = "wait.htm"
internal const val PATH = "/trail.htm"

/** 同一路径的三个精确目标。上行消息只能请求当前页已有的下一条链接。 */
internal enum class Trail(val query: String?, val quote: String, val title: String) {
    FIRST(null, "松林尽头的湖泊", "01 · 林间的路"),
    SECOND("view=2&x=a%23b", "雪线下的倒影", "02 · 山脊的风"),
    THIRD("", "月光落在溪谷", "03 · 返程的灯");

    val path get() = PATH
    val stallTarget get() = WAIT
    val options get() = emptyMap<String, Trail>()
    val book get() = "合成"
    fun link(payload: JSONObject, prefix: String) = next.takeIf { matchesLink(payload, prefix) }
    val next get() = entries[(ordinal + 1) % entries.size]
    val target get() = PATH.drop(1) + (query?.let { "?$it" } ?: "")

    fun html() = """
        <!doctype html><html lang="zh"><head><script src="_chimera/bridge.js"></script>
        <meta charset="utf-8"><link rel="stylesheet" href="trail.css"><title>$title</title></head>
        <body><header><h1>山路手记 · 合成页起点</h1>
        <p>山脚的路标指向北方。沿着碎石小路往上走，过了一座木桥。</p>
        <p>这一段在命中之前。走过松林，才能看见下一处路标。</p></header>
        <section><p>路标　$quote　·　此处为目标段落</p>
        <h1>$title</h1><img src="ridge.svg" alt="图片未载入">
        <p>穿过山谷，风从水面吹来。远处的雪峰倒映在湖中。</p>
        <a href="${next.target}">前往 ${next.title} →</a><br>
        <small>合成页 · ${when (query) { null -> "无查询"; "" -> "空查询"; else -> "带转义查询" }}</small>
        </section></body></html>
    """.trimIndent()
}

internal fun Trail.matchesLink(payload: JSONObject, prefix: String) =
    payload.opt("newTab") == false && payload.opt("href") == prefix + next.target

internal val firstPage = Trail.FIRST
internal fun openSource(app: Application, page: Trail, owner: Long) =
    SampleResources(app.assets, ReaderChannel().prefix, {}, { _, _ -> })

/** 仅模拟固定响应。 */
internal class SampleResources(
    assets: AssetManager,
    prefix: String,
    pending: (Int) -> Unit,
    finished: (Int, Int) -> Unit,
    private val waitMs: Long = 2500,
) : ReaderResources(assets, ReaderChannel(prefix), pending, finished) {
    private val pageCsp = "default-src $prefix data: blob: 'unsafe-inline' 'unsafe-eval'; connect-src 'none'; " +
        "object-src 'none'; form-action 'none'; base-uri 'none'; sandbox allow-scripts; worker-src 'none'; frame-src $prefix"

    override fun request(ticket: Loading, url: String, method: String, range: String?): WebResourceResponse {
        if (method != "GET") return reject(405)
        val active = ticket.target
        if (url == prefix + WAIT && active == WAIT) {
            pending(ticket.doc)
            val cancelled = try {
                ticket.revoked.await(waitMs, TimeUnit.MILLISECONDS)
            } catch (_: InterruptedException) {
                Thread.currentThread().interrupt()
                false
            }
            val result = reject(if (cancelled) 403 else 503)
            finished(ticket.doc, result.statusCode)
            return result
        }
        val page = Trail.entries.singleOrNull { active == it.target } ?: return reject()
        fun sample(label: String, mime: String, bytes: ByteArray) = reply(ticket, label, mime, bytes, pageCsp)
        return when (url) {
            prefix + active -> sample("HTML", "text/html", page.html().toByteArray())
            prefix + "_chimera/bridge.js" -> sample("bridge", "text/javascript", asset("bridge.js"))
            prefix + "trail.css" -> sample("CSS", "text/css", asset("trail.css"))
            prefix + "ridge.svg" -> sample("SVG", "image/svg+xml", asset("ridge.svg"))
            else -> reject()
        }
    }
}
