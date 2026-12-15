package io.github.rene.chimera.debug.reader

import android.content.res.AssetManager
import android.webkit.WebResourceResponse
import java.io.ByteArrayInputStream
import java.io.IOException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

internal const val PARENT = "http://reader.localhost"
internal const val INDEX = "$PARENT/index.html"
internal const val WAIT = "wait.htm"
internal const val PATH = "/trail.htm"

/** 同一路径的三个精确目标。上行消息只能请求当前页已有的下一条链接。 */
internal enum class Trail(val query: String?, val quote: String, val title: String) {
    FIRST(null, "松林尽头的湖泊", "01 · 林间的路"),
    SECOND("view=2&x=a%23b", "雪线下的倒影", "02 · 山脊的风"),
    THIRD("", "月光落在溪谷", "03 · 返程的灯");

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

/** 仅模拟固定响应。每轮文档有独立的撤销信号，旧流不能借新一轮的授权继续读取。 */
internal class SampleResources(
    private val assets: AssetManager,
    val prefix: String,
    private val pending: (Int) -> Unit,
    private val finished: (Int, Int) -> Unit,
    private val waitMs: Long = 2500,
) {
    private val headers = mapOf(
        "Cache-Control" to "no-store", "Referrer-Policy" to "no-referrer", "X-Content-Type-Options" to "nosniff",
    )
    private val parentCsp = "default-src 'none'; script-src 'self'; style-src 'self'; frame-src http://chm.localhost; " +
        "worker-src 'none'; base-uri 'none'; form-action 'none'; object-src 'none'; frame-ancestors 'none'"
    private val pageCsp = "default-src $prefix data: blob: 'unsafe-inline' 'unsafe-eval'; connect-src 'none'; " +
        "object-src 'none'; form-action 'none'; base-uri 'none'; sandbox allow-scripts; worker-src 'none'; frame-src $prefix"
    private var initial = true
    private var loadingParent = true
    private var closed = false
    private var target: String? = null
    private var document = 0
    private var revoked = CountDownLatch(1)
    private val served = linkedSetOf<String>()

    @Synchronized fun counts() = served.joinToString(" · ")

    @Synchronized fun select(path: String?, doc: Int = 0) {
        if (closed) return
        loadingParent = false
        revoked.countDown()
        revoked = CountDownLatch(1)
        target = path
        document = doc
        served.retainAll(setOf("主帧", "父页 JS", "父页 CSS"))
    }

    @Synchronized fun close() {
        closed = true
        revoked.countDown()
    }

    @Synchronized fun allowsFrame(url: String) = !closed && target != null && url == prefix + target

    private fun reject(code: Int = 403) = WebResourceResponse(
        "text/plain", "UTF-8", code,
        when (code) { 405 -> "Method Not Allowed"; 503 -> "Service Unavailable"; else -> "Forbidden" },
        headers + ("Content-Security-Policy" to "default-src 'none'"), ByteArrayInputStream(byteArrayOf()),
    )

    private fun asset(name: String) = assets.open("reader/$name").use { it.readBytes() }

    // shouldInterceptRequest 在非 UI 线程调用。只在模拟慢响应时限时等待，不持有锁。
    fun respond(url: String, method: String, main: Boolean): WebResourceResponse {
        if (method != "GET") return reject(405)
        val ticket = synchronized(this) {
            if (closed) return reject()
            if (main) {
                if (url != INDEX || !initial) return reject()
                initial = false
            } else if (initial) return reject()
            revoked
        }

        fun reply(label: String, mime: String, bytes: ByteArray) = synchronized(this) {
            if (closed || revoked !== ticket) return@synchronized reject()
            served.add(label)
            val csp = if (url.startsWith(prefix)) pageCsp else parentCsp
            WebResourceResponse(mime, "UTF-8", 200, "OK", headers + ("Content-Security-Policy" to csp),
                object : ByteArrayInputStream(bytes) {
                    private var stopped = false
                    override fun read() = synchronized(this@SampleResources) {
                        if (stopped || closed || revoked !== ticket) -1 else super.read()
                    }
                    override fun read(b: ByteArray, off: Int, len: Int) = synchronized(this@SampleResources) {
                        if (stopped || closed || revoked !== ticket) -1 else super.read(b, off, len)
                    }
                    override fun close() = synchronized(this@SampleResources) { stopped = true }
                })
        }
        try {
            if (main) return reply("主帧", "text/html", asset("index.android.html"))
            val active = synchronized(this) {
                if (closed || revoked !== ticket || (!loadingParent && target == null)) return reject()
                target
            }
            if (active == null) return when (url) {
                "$PARENT/reader.js" -> reply("父页 JS", "text/javascript", asset("reader.js"))
                "$PARENT/reader.css" -> reply("父页 CSS", "text/css", asset("reader.css"))
                else -> reject()
            }
            if (url == prefix + WAIT && active == WAIT) {
                val doc = synchronized(this) {
                    if (closed || revoked !== ticket) return reject()
                    document
                }
                pending(doc)
                val cancelled = try {
                    ticket.await(waitMs, TimeUnit.MILLISECONDS)
                } catch (_: InterruptedException) {
                    Thread.currentThread().interrupt()
                    false
                }
                val result = reject(if (cancelled) 403 else 503)
                finished(doc, result.statusCode)
                return result
            }
            val page = Trail.entries.singleOrNull { active == it.target } ?: return reject()
            return when (url) {
                prefix + active -> reply("HTML", "text/html", page.html().toByteArray())
                prefix + "_chimera/bridge.js" -> reply("bridge", "text/javascript", asset("bridge.js"))
                prefix + "trail.css" -> reply("CSS", "text/css", asset("trail.css"))
                prefix + "ridge.svg" -> reply("SVG", "image/svg+xml", asset("ridge.svg"))
                else -> reject()
            }
        } catch (_: IOException) {
            return reject(503)
        }
    }
}
