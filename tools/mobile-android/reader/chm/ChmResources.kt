package io.github.rene.chimera.debug.reader

import android.content.res.AssetManager
import android.os.Looper
import android.webkit.WebResourceResponse
import org.json.JSONObject
import java.io.ByteArrayInputStream
import java.io.IOException
import java.io.InputStream
import java.security.MessageDigest
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread

/** 请求号在整个视图期间不复用。等待期间不持有交付锁，撤销可同步取消等待中的请求。 */
internal class ChmResources(
    assets: AssetManager, channel: ReaderChannel, private val owner: Long, private val initial: Trail,
    private val transfer: Transfer = ChmNative,
) : ReaderResources(assets, channel) {
    private val firstDoc = channel.doc + 1
    private var sequence = 0L
    private val live = mutableSetOf<Long>()
    private val served = linkedSetOf<String>()
    private var chunks = 0
    private val checking = AtomicBoolean()

    @Synchronized override fun counts() = served.joinToString(" · ") + " · WebView 读取 $chunks 段"

    override fun selectDocument(path: String, doc: Int): Boolean {
        served.clear()
        chunks = 0
        if (doc == firstDoc) return path == initial.target
        return advance(prefix + path, doc, 1)
    }

    override fun iframeReload(load: Int) = advance(null, channel.doc, load)

    private fun advance(href: String?, doc: Int, load: Int): Boolean {
        val result = JSONObject(transfer.advance(owner, href, load) ?: return false)
        return result.opt("doc") == doc && result.opt("load") == load &&
            (if (href == null) result.isNull("url") else result.opt("url") == href)
    }

    override fun stop() {
        for (number in live) transfer.finish(owner, number, true)
        live.clear()
    }

    override fun shutdown() = ChmNative.shutdown(owner)

    private fun finish(number: Long, cancel: Boolean) {
        if (live.remove(number)) transfer.finish(owner, number, cancel)
    }

    override fun request(ticket: Loading, url: String, method: String, range: String?) =
        exchange(ticket, url, method, range, web = true)

    private fun exchange(
        ticket: Loading, url: String, method: String, range: String?, web: Boolean,
    ): WebResourceResponse {
        if (Looper.myLooper() == Looper.getMainLooper()) return reject(503)
        if (method.length > 16 || url.length > prefix.length + 16384 || (range?.length ?: 0) > 128) return reject(503)
        val name = url.removePrefix(prefix)
        val label = when (name) {
            // WebView 可保留原始片段。只接受精确目标或去掉片段的同一请求。
            ticket.target, ticket.target?.substringBefore('#') -> "HTML"
            "reader.css" -> if (initial.sample == Sample.ReaderCss) "CSS" else return reject()
            "_chimera/bridge.js" -> "bridge"
            "tall.png" -> "PNG"
            else -> return reject()
        }

        val number: Long
        val submitted: String
        synchronized(this) {
            if (!active(ticket) || sequence == Long.MAX_VALUE) return reject()
            number = ++sequence
            submitted = transfer.submit(owner, number, method, url, range) ?: return reject(503)
            if (submitted == "pending") live.add(number)
        }
        // 真实任务登记后延后领取，等主线程触发 unload。不得预取或返回任何该页字节。
        if (ticket.stall && label == "HTML" && submitted == "pending") {
            pending(ticket.doc)
            try {
                ticket.revoked.await(2500, TimeUnit.MILLISECONDS)
            } catch (_: InterruptedException) {
                Thread.currentThread().interrupt()
            }
            val result = synchronized(this) {
                finish(number, true)
                reject(if (active(ticket)) 503 else 403)
            }
            finished(ticket.doc, result.statusCode)
            return result
        }
        val text = if (submitted == "pending") transfer.claim(owner, number) else submitted
        return synchronized(this) {
            if (!active(ticket)) return reject()
            if (text == null) {
                finish(number, true)
                return reject(503)
            }
            val head = JSONObject(text)
            val status = head.getInt("status")
            val fields = head.getJSONObject("headers")
            val headers = fields.keys().asSequence().associateWith { fields.getString(it) }
            val content = headers["content-type"] ?: "text/plain"
            val mime = content.substringBefore(';')
            val encoding = if (content.contains("charset=utf-8", ignoreCase = true)) "UTF-8" else null
            val reason = when (status) {
                200 -> "OK"
                206 -> "Partial Content"
                403 -> "Forbidden"
                404 -> "Not Found"
                405 -> "Method Not Allowed"
                416 -> "Range Not Satisfiable"
                else -> "Request Failed"
            }
            val body = if (method == "HEAD" || number !in live || headers["content-length"] == "0") {
                finish(number, false)
                ByteArrayInputStream(byteArrayOf())
            } else Stream(ticket, number, if (web && status in 200..299) label else null)
            WebResourceResponse(mime, encoding, status, reason, headers, body)
        }
    }

    private inner class Stream(val ticket: Loading, val number: Long, val label: String?) : InputStream() {
        private var eof = false

        override fun read(): Int {
            val byte = ByteArray(1)
            return if (read(byte) == -1) -1 else byte[0].toInt() and 255
        }

        override fun read(b: ByteArray, off: Int, len: Int): Int {
            if (off < 0 || len < 0 || off > b.size - len) throw IndexOutOfBoundsException()
            if (len == 0) return 0
            val source = this@ChmResources
            synchronized(source) {
                if (eof) return -1
                if (!active(ticket) || number !in live) throw IOException()
                if (Looper.myLooper() == Looper.getMainLooper()) {
                    finish(number, true)
                    throw IOException()
                }
            }
            // 特意用较小的上限，让公开图片和 bridge 的真实读取也跨段。
            val size = minOf(len, 1024)
            val bytes = transfer.read(owner, number, size)
            synchronized(source) {
                if (!active(ticket) || number !in live) throw IOException()
                if (bytes == null || bytes.size > size) {
                    finish(number, true)
                    throw IOException()
                }
                if (bytes.isEmpty()) {
                    eof = true
                    finish(number, false)
                    return -1
                }
                bytes.copyInto(b, destinationOffset = off)
                if (label != null) {
                    chunks++
                    served.add(label)
                }
                return bytes.size
            }
        }

        override fun close() = synchronized(this@ChmResources) { finish(number, false) }
    }

    // 与 WebView 统计分开。由原生按钮经同一个适配器发请求，校验 A 层图片指定区间。
    override fun diagnostics(done: (String) -> Unit) {
        val ticket = snapshot() ?: return
        if (!checking.compareAndSet(false, true)) return
        thread(name = "reader-range") {
            val result = try {
                rangeTest(ticket)
            } catch (_: Exception) {
                "Range 校验失败"
            } finally {
                checking.set(false)
            }
            done(result)
        }
    }

    private fun rangeTest(ticket: Loading): String {
        fun image(method: String, range: String) = exchange(ticket, prefix + "tall.png", method, range, web = false)
        val get = image("GET", "bytes=7-789")
        val digest = MessageDigest.getInstance("SHA-256")
        var reads = 0
        var total = 0
        get.data.use { stream ->
            check(get.statusCode == 206 && get.mimeType == "image/png" && get.encoding == null)
            check(get.responseHeaders["content-range"] == "bytes 7-789/2427")
            check(get.responseHeaders["accept-ranges"] == "bytes" && get.responseHeaders["content-length"] == "783")
            val buffer = ByteArray(193)
            while (true) {
                val n = stream.read(buffer)
                if (n == -1) break
                digest.update(buffer, 0, n)
                reads++
                total += n
            }
        }
        check(reads == 5 && total == 783)
        check(digest.digest().joinToString("") { "%02x".format(it) } ==
            "12551e94a6d01867878f6ba1c5d22bacdf585af823cf7131397027e5929d4721")
        val head = image("HEAD", "bytes=7-789")
        head.data.use { check(head.statusCode == 206 && head.responseHeaders == get.responseHeaders && it.read() == -1) }
        val invalid = image("GET", "bytes=9-2")
        invalid.data.use {
            check(invalid.statusCode == 416 && invalid.responseHeaders["content-range"] == "bytes */2427" && it.read() == -1)
        }
        return "原生 Range 206 · $reads 段 / $total B · SHA-256 ✓ · HEAD 206 · 416"
    }
}
