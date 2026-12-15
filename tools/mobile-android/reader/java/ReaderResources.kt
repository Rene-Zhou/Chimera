package io.github.rene.chimera.debug.reader

import android.content.res.AssetManager
import android.webkit.WebResourceResponse
import java.io.ByteArrayInputStream
import java.io.IOException
import java.util.concurrent.CountDownLatch

internal const val PARENT = "http://reader.localhost"
internal const val INDEX = "$PARENT/index.html"

private val headers = mapOf(
    "Cache-Control" to "no-store", "Referrer-Policy" to "no-referrer", "X-Content-Type-Options" to "nosniff",
)
private const val PARENT_CSP = "default-src 'none'; script-src 'self'; style-src 'self'; frame-src http://chm.localhost; " +
    "worker-src 'none'; base-uri 'none'; form-action 'none'; object-src 'none'; frame-ancestors 'none'"

internal fun reject(code: Int = 403) = WebResourceResponse(
    "text/plain", "UTF-8", code,
    when (code) { 405 -> "Method Not Allowed"; 503 -> "Service Unavailable"; else -> "Forbidden" },
    headers + ("Content-Security-Policy" to "default-src 'none'"), ByteArrayInputStream(byteArrayOf()),
)

/** 每轮文档独占，快照在进入拦截回调时取得，异步完成时按对象身份复核。 */
internal class Loading(val target: String?, val doc: Int, val stall: Boolean) {
    val revoked = CountDownLatch(1)
}

/** 两种验收包共用首次主帧及固定父页，正文数据源由各自的 debug 源集提供。 */
internal abstract class ReaderResources(
    private val assets: AssetManager,
    val channel: ReaderChannel,
    var pending: (Int) -> Unit = {},
    var finished: (Int, Int) -> Unit = { _, _ -> },
) {
    val prefix get() = channel.prefix
    private var initial = true
    private var loadingParent = true
    private var closed = false
    private var current = Loading(null, 0, false)
    private val served = linkedSetOf<String>()

    @Synchronized open fun counts() = served.joinToString(" · ")

    @Synchronized fun select(path: String?, doc: Int = 0, stall: Boolean = false): Boolean {
        if (closed) return false
        loadingParent = false
        current.revoked.countDown()
        stop()
        current = Loading(path, doc, stall)
        served.retainAll(setOf("主帧", "父页 JS", "父页 CSS"))
        return path == null || selectDocument(path, doc)
    }

    @Synchronized fun reload(load: Int): Boolean {
        if (closed || current.target == null || current.stall) return false
        current.revoked.countDown()
        stop()
        current = Loading(current.target, current.doc, false)
        return iframeReload(load)
    }

    @Synchronized fun close() {
        if (closed) return
        closed = true
        current.revoked.countDown()
        stop()
    }

    protected open fun selectDocument(path: String, doc: Int) = true
    protected open fun iframeReload(load: Int) = true
    protected open fun stop() {}
    open fun shutdown() {}
    open fun diagnostics(done: (String) -> Unit) {}
    protected abstract fun request(ticket: Loading, url: String, method: String, range: String?): WebResourceResponse

    @Synchronized fun allowsFrame(url: String) =
        !closed && current.target != null && url.substringBefore('#') == prefix + current.target?.substringBefore('#')

    @Synchronized protected fun snapshot() = current.takeIf { !closed && it.target != null }

    @Synchronized protected fun active(ticket: Loading) = !closed && ticket === current

    protected fun asset(name: String) = assets.open("reader/$name").use { it.readBytes() }

    protected fun reply(ticket: Loading, label: String, mime: String, bytes: ByteArray, csp: String) = synchronized(this) {
        if (!active(ticket)) return@synchronized reject()
        served.add(label)
        WebResourceResponse(mime, "UTF-8", 200, "OK", headers + ("Content-Security-Policy" to csp),
            object : ByteArrayInputStream(bytes) {
                private var stopped = false
                override fun read() = synchronized(this@ReaderResources) {
                    if (stopped || !active(ticket)) -1 else super.read()
                }
                override fun read(b: ByteArray, off: Int, len: Int) = synchronized(this@ReaderResources) {
                    if (stopped || !active(ticket)) -1 else super.read(b, off, len)
                }
                override fun close() = synchronized(this@ReaderResources) { stopped = true }
            })
    }

    fun respond(url: String, method: String, main: Boolean, range: String? = null): WebResourceResponse {
        val ticket = synchronized(this) {
            if (closed) return reject()
            if (main || loadingParent) {
                if (method != "GET") return reject(405)
                if (main) {
                    if (url != INDEX || !initial) return reject()
                    initial = false
                } else if (initial) return reject()
            } else if (current.target == null || !url.startsWith(prefix)) return reject()
            current
        }
        try {
            if (ticket.target != null) return request(ticket, url, method, range)
            return when {
                main -> reply(ticket, "主帧", "text/html", asset("index.android.html"), PARENT_CSP)
                url == "$PARENT/reader.js" -> reply(ticket, "父页 JS", "text/javascript", asset("reader.js"), PARENT_CSP)
                url == "$PARENT/reader.css" -> reply(ticket, "父页 CSS", "text/css", asset("reader.css"), PARENT_CSP)
                else -> reject()
            }
        } catch (_: IOException) {
            return reject(503)
        }
    }
}
