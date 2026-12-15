package io.github.rene.chimera.debug.reader

import org.json.JSONObject
import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/** 检查合成响应与原生端口边界。真实加载、点击和绘制在专用模拟器验收。 */
@RunWith(RobolectricTestRunner::class)
@Config(sdk = [35])
class ReaderSmokeTest {
    private val channel = ReaderChannel()
    private val prefix = channel.prefix
    private val assets = RuntimeEnvironment.getApplication().assets
    private val resources = SampleResources(assets, prefix, {}, { _, _ -> })

    @Test fun parentIsInitialMainFrameOnly() {
        assertEquals(403, resources.respond(INDEX, "GET", false).statusCode)
        assertEquals(403, resources.respond("$INDEX?", "GET", true).statusCode)
        assertEquals(403, resources.respond("$PARENT/reader.js", "GET", false).statusCode)
        val parent = resources.respond(INDEX, "GET", true)
        assertEquals(200, parent.statusCode)
        assertEquals("text/html", parent.mimeType)
        assertEquals("UTF-8", parent.encoding)
        assertEquals("no-store", parent.responseHeaders["Cache-Control"])
        assertEquals("no-referrer", parent.responseHeaders["Referrer-Policy"])
        assertEquals("nosniff", parent.responseHeaders["X-Content-Type-Options"])
        val csp = parent.responseHeaders.getValue("Content-Security-Policy")
        assertTrue(csp.contains("frame-ancestors 'none'"))
        assertTrue(csp.contains("frame-src http://chm.localhost"))
        assertTrue(parent.data.bufferedReader().use { it.readText() }.contains("src=\"reader.js\""))
        assertEquals(403, resources.respond(INDEX, "GET", true).statusCode)
        assertEquals(200, resources.respond("$PARENT/reader.js", "GET", false).statusCode)
        assertEquals(200, resources.respond("$PARENT/reader.css", "GET", false).statusCode)
        assertEquals(403, resources.respond(prefix + Trail.FIRST.target, "GET", false).statusCode)
        resources.select(Trail.FIRST.target)
        resources.select(null)
        assertEquals(403, resources.respond("$PARENT/reader.js", "GET", false).statusCode)
        assertEquals(403, resources.respond(prefix + "trail.css", "GET", false).statusCode)
    }

    @Test fun onlyBoundPageAndItsExactAssetsAreServed() {
        resources.respond(INDEX, "GET", true)
        resources.select(Trail.SECOND.target)
        val page = prefix + Trail.SECOND.target
        assertTrue(resources.allowsFrame(page))
        assertFalse(resources.allowsFrame(prefix + "trail.css"))
        assertEquals(403, resources.respond(page, "GET", true).statusCode)
        assertEquals(405, resources.respond(page, "POST", false).statusCode)
        val headers = resources.respond(page, "GET", false).responseHeaders
        val policy = headers.getValue("Content-Security-Policy")
        for (part in listOf("sandbox allow-scripts", "default-src $prefix", "frame-src $prefix",
            "connect-src 'none'", "worker-src 'none'")) assertTrue(policy.contains(part))
        assertFalse(policy.contains("allow-same-origin"))
        assertFalse(headers.containsKey("Access-Control-Allow-Origin"))
        for (file in listOf("_chimera/bridge.js", "trail.css", "ridge.svg")) {
            val response = resources.respond(prefix + file, "GET", false)
            assertEquals(200, response.statusCode)
            assertTrue(response.data.use { it.read() >= 0 })
        }
        for (url in listOf(prefix + Trail.FIRST.target, prefix + Trail.THIRD.target, "$PARENT/reader.js",
            prefix + "_chimera/test.js", prefix + "trail.css?", ReaderChannel().prefix + "trail.css",
            "https://example.invalid/", "content://sample/trail.css", "file:///android_asset/reader/trail.css")) {
            val denied = resources.respond(url, "GET", false)
            assertEquals(403, denied.statusCode)
            assertEquals("no-store", denied.responseHeaders["Cache-Control"])
            assertEquals(-1, denied.data.read())
        }
    }

    @Test fun streamsStopOnCloseReplacementAndDestruction() {
        resources.respond(INDEX, "GET", true)
        resources.select(Trail.FIRST.target)
        fun stream() = resources.respond(prefix + "trail.css", "GET", false).data
        val first = stream()
        assertTrue(first.read() >= 0)
        first.close()
        assertEquals(-1, first.read())
        val second = stream()
        resources.select(Trail.FIRST.target)
        assertEquals(-1, second.read(ByteArray(10)))
        val third = stream()
        resources.close()
        resources.close()
        assertEquals(-1, third.read())
        assertEquals(403, resources.respond(prefix + "trail.css", "GET", false).statusCode)
    }

    @Test fun pendingRequestIsCancelledBeforeBytesAreReturned() {
        val started = CountDownLatch(1)
        val slow = SampleResources(assets, prefix, { started.countDown() }, { _, _ -> })
        slow.respond(INDEX, "GET", true)
        slow.select(WAIT)
        val executor = Executors.newSingleThreadExecutor()
        try {
            val result = executor.submit<android.webkit.WebResourceResponse> {
                slow.respond(prefix + WAIT, "GET", false)
            }
            assertTrue(started.await(2, TimeUnit.SECONDS))
            slow.select(null)
            val response = result.get(2, TimeUnit.SECONDS)
            assertEquals(403, response.statusCode)
            assertEquals(-1, response.data.read())
        } finally {
            slow.close()
            executor.shutdownNow()
        }
    }

    @Test fun pendingRequestTimesOutWithoutNetworkFallback() {
        val slow = SampleResources(assets, prefix, {}, { _, _ -> }, waitMs = 1)
        slow.respond(INDEX, "GET", true)
        slow.select(WAIT)
        val response = slow.respond(prefix + WAIT, "GET", false)
        assertEquals(503, response.statusCode)
        assertEquals(-1, response.data.read())
    }

    @Test fun cancellationKeepsTheOriginalDocumentAcrossReplacement() {
        val events = mutableListOf<Pair<Int, Int>>()
        lateinit var slow: SampleResources
        slow = SampleResources(assets, prefix, { doc ->
            events.add(doc to 0)
            slow.select(WAIT, 7)
        }, { doc, status -> events.add(doc to status) })
        slow.respond(INDEX, "GET", true)
        slow.select(WAIT, 6)
        assertEquals(403, slow.respond(prefix + WAIT, "GET", false).statusCode)
        assertEquals(listOf(6 to 0, 6 to 403), events)
        slow.close()
    }

    @Test fun nativeBindingSequencesAndDocumentAreChecked() {
        val init = JSONObject(channel.init())
        assertEquals(1, init.getInt("seq"))
        assertEquals(prefix, init.getString("prefix"))
        fun event(seq: Int) = JSONObject().put("r", 1).put("bind", init.getString("bind")).put("seq", seq)
        val attached = event(1).put("kind", "attached").put("bridge", 1)
        assertNull(channel.receive(event(1).put("kind", "state").toString()))
        assertNull(ReaderChannel().receive(attached.toString()))
        assertNotNull(channel.receive(attached.toString()))
        assertNull(channel.receive(attached.toString()))
        assertEquals(2, channel.load(Trail.FIRST.target).getInt("seq"))
        val message = event(2).put("kind", "content").put("load", 1).put("doc", 1)
        assertNotNull(channel.receive(message.toString()))
        assertNull(channel.receive(message.toString()))
        channel.load(Trail.SECOND.target)
        assertNull(channel.receive(message.put("seq", 3).toString()))
        assertNull(channel.receive(message.put("doc", 2).put("load", 2).toString()))
        assertNull(channel.receive(message.put("load", 1).put("seq", "3").toString()))
        assertNotNull(channel.receive(message.put("seq", 3).toString()))
        assertNull(channel.receive(message.put("seq", 2).toString()))
    }

    @Test fun queryAndClickedLinkMustMatchExactly() {
        for (page in Trail.entries) {
            val payload = JSONObject().put("path", PATH)
            assertFalse(page.matchesReady(payload))
            for (other in Trail.entries) {
                payload.put("query", other.query ?: JSONObject.NULL)
                assertEquals(page == other, page.matchesReady(payload))
                val link = JSONObject().put("href", prefix + other.target).put("newTab", false)
                assertEquals(page.next == other, page.matchesLink(link, prefix))
                assertFalse(page.matchesLink(link, ReaderChannel().prefix))
                assertFalse(page.matchesLink(link.put("newTab", true), prefix))
            }
        }
    }
}
