package io.github.rene.chimera.debug.mobileport

import android.view.View
import android.view.View.MeasureSpec
import android.webkit.WebResourceResponse
import android.widget.FrameLayout
import io.github.rene.chimera.debug.composition.ReaderLayer
import io.github.rene.chimera.debug.readerport.BackListener
import org.json.JSONObject
import org.junit.After
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import java.io.IOException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.ExecutionException
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class RuntimePortTest {
    private val worker = Executors.newSingleThreadExecutor()
    private val key = longArrayOf(7, 0, 3, 1, 1)
    private val prefix = "http://chm.localhost/synthetic/"
    private val page = prefix + "chapter.htm?a=+%2B"
    private val html = """{"status":200,"headers":{"content-type":"text/html; charset=utf-8"}}"""
    private val observed = mutableListOf<Pair<LongArray, String>>()
    private val finished = mutableListOf<Boolean>()
    private var header: () -> String? = { html }
    private var read: (Int) -> ByteArray? = { null }
    private var submits = 0
    private val transfer = object : Transfer {
        override fun submit(key: LongArray, number: Long, method: String, url: String, range: String?): Int {
            assertSame(this@RuntimePortTest.key, key)
            submits++
            assertEquals(submits.toLong(), number)
            return 0
        }
        override fun claim(key: LongArray, number: Long) = header()
        override fun read(key: LongArray, number: Long, length: Int) = read(length)
        override fun finish(key: LongArray, number: Long, cancel: Boolean) { finished.add(cancel) }
    }
    private val loader = BodyLoader(key, prefix, transfer) { original, url -> observed.add(original to url) }
    private fun request(url: String = page, method: String = "GET") =
        worker.submit<WebResourceResponse> { loader.request(url, method, null) }

    @After fun close() {
        loader.retire()
        worker.shutdownNow()
    }

    @Test fun actualHtmlIsObservedOnceWithOriginalKeyAndUnmodifiedQuery() {
        assertTrue(loader.begin(page))
        assertFalse(loader.begin(prefix + "other.htm"))
        assertEquals(403, request(prefix + "chapter.htm?").get().statusCode)
        assertEquals(403, request(prefix + "chapter.htm").get().statusCode)
        assertTrue(observed.isEmpty())
        val response = request().get()
        assertEquals(200, response.statusCode)
        assertEquals("UTF-8", response.encoding)
        assertEquals(key to page, observed.single())
        assertEquals(403, request().get().statusCode)
        response.data.close()
        assertEquals(1, observed.size)
    }

    @Test fun fullHtmlResponseIgnoresRangeButStillRequiresFirstExactTarget() {
        check(loader.begin(page))
        fun ranged(url: String) = worker.submit<WebResourceResponse> {
            loader.request(url, "GET", "bytes=1-2")
        }.get()
        assertEquals(403, ranged(prefix + "other.htm").statusCode)
        assertTrue(observed.isEmpty())
        val bytes = "<p>Full page</p>".toByteArray()
        var sent = false
        read = { if (sent) byteArrayOf() else bytes.also { sent = true } }
        val response = ranged(page)
        assertEquals(200, response.statusCode)
        assertArrayEquals(bytes, worker.submit<ByteArray> { response.data.use { it.readBytes() } }.get())
        assertEquals(403, ranged(page).statusCode)
        assertEquals(key to page, observed.single())
    }

    @Test fun successfulPollRestoresBackWithoutReplayingTimedOutGesture() {
        var callback: (() -> Unit)? = null
        var installs = 0
        var gestures = 0
        val back = BackListener({ handler ->
            callback = handler
            if (handler != null) installs++
        }, { gestures++ })
        back.polled()
        callback!!.invoke()
        back.disconnect()
        assertNull(callback)
        back.polled()
        back.polled()
        assertEquals(1, gestures)
        assertEquals(2, installs)
        callback!!.invoke()
        assertEquals(2, gestures)
    }

    @Test fun wrongPrefixOverLimitAndUiWaitNeverSubmit() {
        assertTrue(loader.begin(page))
        assertEquals(403, request("file:///a.htm").get().statusCode)
        assertEquals(403, request(prefix + "x".repeat(16641)).get().statusCode)
        assertEquals(503, loader.request(page, "GET", null).statusCode)
        assertEquals(0, submits)
    }

    @Test fun timeoutAndStreamCloseCancelExactlyOnce() {
        loader.begin(page)
        header = { null }
        assertEquals(503, request().get().statusCode)
        header = { html }
        val stream = request().get().data
        stream.close()
        stream.close()
        assertEquals(listOf(true, true), finished)
    }

    @Test fun disconnectedBeforeClaimReturnsEmptyForbiddenAndDoesNotObservePage() {
        loader.begin(page)
        header = { """{"status":403,"headers":{}}""" }
        val denied = request().get()
        assertEquals(403, denied.statusCode)
        assertEquals(-1, denied.data.read())
        assertTrue(observed.isEmpty())
        assertEquals(listOf(true), finished)
    }

    @Test fun uiCannotReadAndBackgroundAbortIsNotEof() {
        loader.begin(page)
        header = { """{"status":200,"headers":{"content-type":"image/png"}}""" }
        var calls = 0
        read = { calls++; null }
        val ui = request(prefix + "tall.png").get().data
        assertThrows(IOException::class.java) { ui.read() }
        assertEquals(0, calls)
        val body = request(prefix + "tall.png").get().data
        worker.submit { assertThrows(IOException::class.java) { body.read() } }.get()
        assertEquals(1, calls)
        assertEquals(listOf(true, true), finished)
    }

    @Test fun backgroundWaitDoesNotHoldGateDuringRevocation() {
        loader.begin(page)
        val started = CountDownLatch(1)
        val go = CountDownLatch(1)
        header = { started.countDown(); check(go.await(3, TimeUnit.SECONDS)); html }
        val result = request()
        assertTrue(started.await(3, TimeUnit.SECONDS))
        loader.retire()
        go.countDown()
        assertEquals(403, result.get().statusCode)
        assertTrue(observed.isEmpty())
        assertTrue(finished.isEmpty()) // 整组撤销由 Rust 负责，不能在同步控制内重入。
    }

    @Test fun streamRetiredAfterReadDoesNotCopyOrSignalEof() {
        loader.begin(page)
        val response = request().get()
        val started = CountDownLatch(1)
        val go = CountDownLatch(1)
        val target = ByteArray(4)
        read = { started.countDown(); check(go.await(3, TimeUnit.SECONDS)); byteArrayOf(42) }
        val result = worker.submit<Int> { response.data.read(target) }
        assertTrue(started.await(3, TimeUnit.SECONDS))
        loader.retire()
        go.countDown()
        assertTrue(assertThrows(ExecutionException::class.java) { result.get() }.cause is IOException)
        assertArrayEquals(ByteArray(4), target)
    }

    @Test fun rangePullIsBoundedDemandDrivenAndHeadHasNoBody() {
        loader.begin(page)
        header = { """{"status":206,"headers":{"content-type":"image/png","content-range":"bytes 0-2/2427"}}""" }
        var reads = 0
        read = { size ->
            assertTrue(size <= 8192)
            if (++reads == 1) byteArrayOf(5, 6, 7) else byteArrayOf()
        }
        val response = request(prefix + "tall.png").get()
        assertEquals(0, reads)
        assertEquals("bytes 0-2/2427", response.responseHeaders["content-range"])
        worker.submit {
            response.data.use {
                val bytes = ByteArray(16384)
                assertEquals(3, it.read(bytes))
                assertEquals(-1, it.read())
            }
        }.get()
        assertEquals(-1, request(prefix + "tall.png", "HEAD").get().data.read())
        assertEquals(2, reads)
        assertEquals(listOf(false, false), finished)
        assertTrue(observed.isEmpty())
    }

    @Test fun prepareAndApplyRespectOffsetClippingAndStaleSequence() {
        val context = RuntimeEnvironment.getApplication()
        val host = FrameLayout(context)
        val main = View(context)
        host.addView(main)
        val reader = View(context)
        val layer = ReaderLayer(main, reader) {}
        val p = Placement(main, layer)
        host.measure(MeasureSpec.makeMeasureSpec(400, MeasureSpec.EXACTLY),
            MeasureSpec.makeMeasureSpec(600, MeasureSpec.EXACTLY))
        host.layout(0, 0, 400, 600)
        val layout = JSONObject("""{"viewport":{"x":10,"y":15,"width":200,"height":300},
            "rect":{"x":10,"y":15,"width":200,"height":300},
            "overlays":[{"x":10,"y":15,"width":200,"height":40}],"visible":true}""")
        p.prepare(4, layout)
        assertEquals(0, reader.height)
        assertEquals(View.INVISIBLE, layer.visibility)
        p.hide()
        assertFalse(p.apply(4, layout))
        p.prepare(5, layout)
        assertTrue(p.apply(5, layout))
        assertEquals(80, layer.top)
        assertEquals(520, layer.height)
        assertEquals(600, reader.height)
        assertEquals(View.VISIBLE, layer.visibility)
        assertTrue(p.hide())
        assertEquals(View.IMPORTANT_FOR_ACCESSIBILITY_NO_HIDE_DESCENDANTS, layer.importantForAccessibility)
        assertFalse(p.apply(5, layout))
        layer.destroy()
    }
}
