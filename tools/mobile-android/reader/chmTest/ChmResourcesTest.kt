package io.github.rene.chimera.debug.reader

import android.webkit.WebResourceResponse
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
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/** JVM 验证平台交付时序。替身不打开书，真实 JNI 和 WebView 另在 Android 验收。 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ChmResourcesTest {
    private val channel = ReaderChannel()
    private val prefix = channel.prefix
    private val transfer = FakeTransfer()
    private val resources = ChmResources(RuntimeEnvironment.getApplication().assets, channel, 1, Trail.CSS, transfer)
    private val executor = Executors.newSingleThreadExecutor()
    private val page = prefix + "index.htm"

    private class FakeTransfer : Transfer {
        val finished = mutableListOf<Pair<Long, Boolean>>()
        val requests = mutableListOf<String>()
        var reads = 0
        var advances = 0
        var pull: (Int) -> ByteArray? = { byteArrayOf(1, 2, 3).copyOf(minOf(it, 3)) }
        var wait: () -> String? = {
            """{"status":206,"headers":{"content-type":"image/png","content-length":"3","content-range":"bytes 0-2/2427"}}"""
        }

        override fun advance(owner: Long, href: String?, load: Int): String {
            advances++
            return JSONObject().put("doc", if (href == null) 1 else 2)
                .put("load", load).put("url", href ?: JSONObject.NULL).toString()
        }

        override fun submit(owner: Long, number: Long, method: String, url: String, range: String?): String {
            requests.add("$method $url $range")
            return "pending"
        }

        override fun claim(owner: Long, number: Long) = wait()
        override fun read(owner: Long, number: Long, length: Int): ByteArray? {
            reads++
            return pull(length)
        }
        override fun finish(owner: Long, number: Long, cancel: Boolean) { finished.add(number to cancel) }
    }

    private fun start() {
        assertEquals(200, resources.respond(INDEX, "GET", true).statusCode)
        channel.load(Trail.CSS.target)
        assertTrue(resources.select(Trail.CSS.target, 1))
    }

    private fun get(url: String = prefix + "tall.png", method: String = "GET", range: String? = null) =
        executor.submit<WebResourceResponse> { resources.respond(url, method, false, range) }.get(3, TimeUnit.SECONDS)

    @After fun close() {
        resources.close()
        executor.shutdownNow()
    }

    @Test fun onlyActivePageAndFixedResourcesReachTransfer() {
        start()
        for (url in listOf(page + "?", page + "#x", ReaderChannel().prefix + "index.htm",
            "$PARENT/reader.js", "file:///android_asset/reader/anchors.chm", prefix + "_chimera/private")) {
            assertEquals(403, get(url).statusCode)
        }
        assertEquals(503, get(page, range = "x".repeat(129)).statusCode)
        assertEquals(503, resources.respond(page, "GET", false).statusCode)
        assertEquals(403, resources.respond(page, "GET", true).statusCode)
        assertTrue(transfer.requests.isEmpty())
        val href = prefix + Trail.COLOR.target
        assertTrue(resources.select(Trail.COLOR.target, 2))
        for (url in listOf(href, href.substringBefore('#'))) {
            assertTrue(resources.allowsFrame(url))
            get(url).data.close()
        }
        assertEquals(listOf("GET $href null", "GET ${href.substringBefore('#')} null"), transfer.requests)
    }

    @Test fun rangeAndHeadDoNotReadAheadAndEofReleasesOnce() {
        start()
        val response = get(range = "bytes=0-2")
        assertEquals("GET ${prefix}tall.png bytes=0-2", transfer.requests.single())
        assertEquals(206, response.statusCode)
        assertEquals("image/png", response.mimeType)
        assertNull(response.encoding)
        assertEquals("bytes 0-2/2427", response.responseHeaders["content-range"])
        assertEquals(0, transfer.reads)
        val result = ByteArray(7)
        executor.submit {
            response.data.use {
                assertEquals(0, it.read(result, 2, 0))
                assertEquals(3, it.read(result, 2, 3))
                transfer.pull = { byteArrayOf() }
                assertEquals(-1, it.read())
                assertEquals(-1, it.read())
            }
        }.get()
        assertArrayEquals(byteArrayOf(0, 0, 1, 2, 3, 0, 0), result)
        assertEquals(-1, get(method = "HEAD", range = "bytes=0-2").data.read())
        assertEquals(2, transfer.reads)
        assertEquals(listOf(1L to false, 2L to false), transfer.finished)
    }

    @Test fun revokedWhileWaitingForHeadReturnsEmptyForbidden() {
        start()
        val waiting = CountDownLatch(1)
        val resume = CountDownLatch(1)
        val head = transfer.wait
        transfer.wait = { waiting.countDown(); resume.await(2, TimeUnit.SECONDS); head() }
        val result = executor.submit<WebResourceResponse> { resources.respond(page, "GET", false) }
        assertTrue(waiting.await(2, TimeUnit.SECONDS))
        resources.select(null)
        resume.countDown()
        val response = result.get()
        assertEquals(403, response.statusCode)
        assertEquals(-1, response.data.read())
        assertEquals(listOf(1L to true), transfer.finished)
    }

    @Test fun sameDocumentReloadDropsAlreadyCopiedBytesAndCancelsStream() {
        start()
        val stream = get().data
        val waiting = CountDownLatch(1)
        val resume = CountDownLatch(1)
        transfer.pull = { waiting.countDown(); resume.await(2, TimeUnit.SECONDS); byteArrayOf(1) }
        val result = ByteArray(1)
        val read = executor.submit { assertThrows(IOException::class.java) { stream.read(result) } }
        assertTrue(waiting.await(2, TimeUnit.SECONDS))
        assertTrue(resources.reload(2))
        resume.countDown()
        read.get()
        assertEquals(1, transfer.advances)
        assertArrayEquals(byteArrayOf(0), result)
        stream.close()
        assertEquals(listOf(1L to true), transfer.finished)
    }

    @Test fun timeoutAndInterruptedReadCancelExactlyOnce() {
        start()
        transfer.pull = { null }
        val stream = get().data
        executor.submit { assertThrows(IOException::class.java) { stream.read() } }.get()
        stream.close()
        transfer.wait = { null }
        assertEquals(503, get().statusCode)
        assertEquals(listOf(1L to true, 2L to true), transfer.finished)
    }

    @Test fun queryAndLinkChecksPreserveOriginalEscapesAndBook() {
        val payload = JSONObject().put("path", "/index.htm")
        for (page in listOf(Trail.CSS, Trail.COLOR, Trail.EMPTY)) {
            assertFalse(page.matchesReady(JSONObject().put("path", page.path)))
            for (query in listOf(null, "", "color=%23blue", "color=#blue")) {
                assertEquals(query == page.query, page.matchesReady(payload.put("query", query ?: JSONObject.NULL)))
            }
        }
        val link = JSONObject().put("href", prefix + Trail.CHAPTER.target).put("newTab", false)
        assertEquals(Trail.CHAPTER, Trail.ANCHORS.link(link, prefix))
        assertNull(Trail.CSS.link(link, prefix))
        assertNull(Trail.ANCHORS.link(link, ReaderChannel().prefix))
        assertNull(Trail.ANCHORS.link(link.put("newTab", true), prefix))
    }
}
