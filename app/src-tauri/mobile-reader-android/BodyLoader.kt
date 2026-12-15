package io.github.rene.chimera.debug.mobileport

import android.os.Looper
import android.webkit.WebResourceResponse
import org.json.JSONObject
import java.io.ByteArrayInputStream
import java.io.IOException
import java.io.InputStream

internal interface Transfer {
    fun submit(key: LongArray, number: Long, method: String, url: String, range: String?): Int
    fun claim(key: LongArray, number: Long): String?
    fun read(key: LongArray, number: Long, length: Int): ByteArray?
    fun finish(key: LongArray, number: Long, cancel: Boolean)
}

internal fun reject(code: Int = 403) = WebResourceResponse(
    "text/plain", "UTF-8", code, "Unavailable",
    mapOf("Cache-Control" to "no-store", "Referrer-Policy" to "no-referrer",
        "X-Content-Type-Options" to "nosniff", "Content-Security-Policy" to "default-src 'none'"),
    ByteArrayInputStream(byteArrayOf()),
)

/** 每次 Rebind 创建一份。所有等待在锁外，头与每段复制均在本次任务仍有效时交付。 */
internal class BodyLoader(
    val key: LongArray,
    val prefix: String,
    private val transfer: Transfer,
    private val observed: (LongArray, String) -> Unit,
) {
    private var sequence = 0L
    private val active = mutableSetOf<Long>()
    private var closed = false
    private var target: String? = null
    private var document = false
    private var chunks = 0

    @Synchronized fun count() = chunks

    @Synchronized fun begin(url: String): Boolean {
        if (closed || target != null || !url.startsWith(prefix)) return false
        target = url
        return true
    }

    @Synchronized fun target() = target
    @Synchronized fun loaded() = document && !closed

    // 控制从 Rust 同步进入时不能反调 JNI。对应 Source 的注销与整组 cancel 由 Rust 完成。
    @Synchronized fun retire() {
        closed = true
        active.clear()
    }

    private fun finish(number: Long, cancel: Boolean) {
        if (active.remove(number)) transfer.finish(key, number, cancel)
    }

    fun request(url: String, method: String, range: String?): WebResourceResponse {
        if (Looper.getMainLooper().isCurrentThread) return reject(503)
        if (method.length > 16 || url.length > 16640 || !url.startsWith(prefix) || (range?.length ?: 0) > 128)
            return reject()
        val number: Long
        synchronized(this) {
            if (closed || target == null || sequence == Long.MAX_VALUE) return reject()
            number = ++sequence
            val code = transfer.submit(key, number, method, url, range)
            if (code != 0) return reject(code)
            active.add(number)
        }
        val raw = transfer.claim(key, number)
        return synchronized(this) {
            if (number !in active) return reject()
            if (raw == null) {
                finish(number, true)
                return reject(503)
            }
            try {
                val head = JSONObject(raw)
                val status = head.getInt("status")
                if (status == 403) {
                    finish(number, true)
                    return reject()
                }
                val fields = head.getJSONObject("headers")
                val headers = fields.keys().asSequence().associateWith { fields.getString(it) }
                val type = headers["content-type"] ?: "text/plain"
                val mime = type.substringBefore(';')
                val charset = if (type.contains("charset=utf-8", ignoreCase = true)) "UTF-8" else null
                // Android 不提供子帧 ID。本视图只交付唯一目标的一次成功 HTML GET。
                // 嵌套 HTML 不在这个适配范围，不能用 Post 的 url 冒充实际观察。
                val html = mime == "text/html" && status == 200 && method == "GET"
                if (html) {
                    if (document || url != target || range != null) {
                        finish(number, true)
                        return reject()
                    }
                }
                val body = if (method == "HEAD" || headers["content-length"] == "0") {
                    finish(number, false)
                    ByteArrayInputStream(byteArrayOf())
                } else Body(number)
                val response = WebResourceResponse(mime, charset, status,
                    if (status == 200) "OK" else "Response", headers, body)
                if (html) {
                    document = true
                    observed(key, url)
                }
                response
            } catch (_: Exception) {
                finish(number, true)
                reject(503)
            }
        }
    }

    private inner class Body(private val number: Long) : InputStream() {
        private var eof = false

        override fun read(): Int {
            val one = ByteArray(1)
            return if (read(one) == -1) -1 else one[0].toInt() and 255
        }

        override fun read(b: ByteArray, off: Int, len: Int): Int {
            if (off < 0 || len < 0 || off > b.size - len) throw IndexOutOfBoundsException()
            if (len == 0) return 0
            synchronized(this@BodyLoader) {
                if (eof) return -1
                if (number !in active) throw IOException()
                if (Looper.getMainLooper().isCurrentThread) {
                    finish(number, true)
                    throw IOException()
                }
            }
            val size = minOf(len, 8192)
            val bytes = transfer.read(key, number, size)
            synchronized(this@BodyLoader) {
                if (number !in active) throw IOException()
                if (bytes == null || bytes.size > size) {
                    finish(number, true)
                    throw IOException()
                }
                if (bytes.isEmpty()) {
                    eof = true
                    finish(number, false)
                    return -1
                }
                bytes.copyInto(b, off)
                chunks++
                return bytes.size
            }
        }

        override fun close() = synchronized(this@BodyLoader) { finish(number, !eof) }
    }
}
