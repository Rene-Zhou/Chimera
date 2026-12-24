package io.github.rene.chimera.debug.mobileport

import android.net.Uri
import android.os.Handler
import android.os.Looper
import android.view.View
import android.webkit.*
import androidx.annotation.Keep
import androidx.webkit.ProxyConfig
import androidx.webkit.ProxyController
import androidx.webkit.WebViewCompat
import androidx.webkit.WebViewFeature
import io.github.rene.chimera.debug.composition.ReaderLayer
import org.json.JSONObject
import java.io.IOException
import java.util.concurrent.atomic.AtomicBoolean

private const val PARENT = "http://reader.localhost"
private const val INDEX = "$PARENT/index.html"
private const val CSP = "default-src 'none'; script-src 'self'; style-src 'self'; frame-src http://chm.localhost; " +
    "worker-src 'none'; base-uri 'none'; form-action 'none'; object-src 'none'; frame-ancestors 'none'"

private const val LOST = 0
private const val RECEIVE = 1
private const val LAYOUT_READY = 2
private const val DESTROYED = 3
private const val NAVIGATING = 4
private const val OBSERVED = 5
private const val REMOVAL_READY = 6

/** Wry 的同级原生视图。只由主线程调用，资源等待在 WebView 拦截线程。 */
@Keep
internal class AndroidPort(
    private val owner: Long,
    private val main: View,
    private val onSystem: (String) -> Unit,
) : Transfer {
    private val ui = Handler(Looper.getMainLooper())
    private val assets = main.context.applicationContext.assets
    private var surface: Surface? = null
    private var dispatching = false
    private var running = false
    private var proxyReady = false

    /** 每个阅读视图先注册全帧脚本。首次预检还须等进程内 WebView 代理设置生效。 */
    private fun secure(reader: WebView, offline: String, ready: Runnable) {
        check(WebViewFeature.isFeatureSupported(WebViewFeature.DOCUMENT_START_SCRIPT))
        check(WebViewFeature.isFeatureSupported(WebViewFeature.PROXY_OVERRIDE))
        WebViewCompat.addDocumentStartJavaScript(reader, offline, setOf("*"))
        if (proxyReady) {
            ready.run()
            return
        }
        // 不提供 DIRECT 或隐式回环例外。端口 0 不对应可用代理，无需启动本地服务。
        // ProxyController 只影响 WebView，问答走 Rust 网络客户端。
        val config = ProxyConfig.Builder().addProxyRule("http://127.0.0.1:0")
            .removeImplicitRules().build()
        ProxyController.getInstance().setProxyOverride(config, main.context.mainExecutor) {
            proxyReady = true
            ready.run()
        }
    }

    private val timer = object : Runnable {
        override fun run() {
            if (!running) return
            clock(owner)
            ui.postDelayed(this, 40)
        }
    }

    private external fun callback(key: LongArray, kind: Int, seq: Int, value: String?)
    private external fun clock(owner: Long)
    private external fun focus(owner: Long, focused: Boolean)
    private external fun back(owner: Long)
    private external fun save(owner: Long)
    private external fun trim_memory(owner: Long)
    private external fun activity_destroyed(owner: Long)
    external override fun submit(key: LongArray, number: Long, method: String, url: String, range: String?): Int
    external override fun claim(key: LongArray, number: Long): String?
    external override fun read(key: LongArray, number: Long, length: Int): ByteArray?
    external override fun finish(key: LongArray, number: Long, cancel: Boolean)

    fun begin() {
        if (running) return
        running = true
        ui.post(timer)
    }

    fun end() {
        running = false
        ui.removeCallbacks(timer)
    }

    /** Activity 先销毁时没有下一次 clock。先停用所有回调、移除视图，再按原 owner 释放宿主。 */
    fun activityDestroyed() {
        if (!running) return
        end()
        fun detach() {
            try {
                surface?.destroy()
            } finally {
                surface = null
                activity_destroyed(owner)
            }
        }
        // WebView 回调可能同步触发生命周期事件，不在 Rust deliver 中重入。
        if (dispatching) ui.post { detach() } else detach()
    }

    fun focusChanged(value: Boolean) {
        focus(owner, value)
        if (value) surface?.let { later(it.loader.key, REMOVAL_READY) }
    }
    fun systemBack() = back(owner)
    fun saveState() = save(owner)
    /** 系统内存回调仅交给仍在运行的主线程宿主。 */
    fun trimMemory() {
        if (ui.looper.isCurrentThread && running) trim_memory(owner)
    }

    fun loader() = surface?.loader
    fun lost(original: LongArray) = later(original, LOST)

    private fun later(key: LongArray, kind: Int, seq: Int = 0, value: String? = null) {
        ui.post { if (running) callback(key, kind, seq, value) }
    }

    @Suppress("unused")
    private fun system(key: LongArray, result: String): Boolean =
        ui.post { if (running && key.size == 2 && key[0] == owner) onSystem(result) }

    // deliver 不得直接回 Rust。只有 text 进入父页，布局、观察地址、身份和系统回执留在原生侧。
    @Suppress("unused")
    private fun deliver(key: LongArray, serialized: String): Boolean {
        if (!running || !ui.looper.isCurrentThread || dispatching || key.size != 5 || key[0] != owner) return false
        dispatching = true
        return try {
            applyControl(key, JSONObject(serialized))
        } finally {
            dispatching = false
        }
    }

    private fun applyControl(key: LongArray, control: JSONObject): Boolean {
        val kind = control.getString("kind")
        val view = surface
        if (kind == "init") {
            if (view != null) return false
            val offline = control.optString("offline")
            if (offline.isBlank()) return false
            val fresh = Surface(key, control.getString("prefix"))
            surface = fresh
            return try {
                fresh.open(control.getString("text"), offline)
                true
            } catch (_: RuntimeException) {
                // 不具备隔离功能时拒绝 Init，由既有 Hide / Destroy 收尾。
                false
            }
        }
        if (kind == "rebind") {
            if (view == null || view.loader.key[1] != key[1] || view.loader.key[2] != key[2]) return false
            return view.rebind(key)
        }
        if (view != null && !view.loader.key.contentEquals(key)) return false
        if (kind == "destroy") {
            view?.destroy()
            surface = null
            later(key, DESTROYED)
            return true
        }
        if (view == null) return kind == "hide"
        return when (kind) {
            "hide" -> view.placement.hide()
            "prepare" -> {
                val seq = control.getInt("seq")
                view.placement.prepare(seq, control.optJSONObject("layout"))
                later(key, LAYOUT_READY, seq)
                true
            }
            "apply" -> view.placement.apply(control.getInt("seq"), control.optJSONObject("layout"))
            "post" -> view.send(control)
            else -> false
        }
    }

    private fun source(key: LongArray, prefix: String) = BodyLoader(key, prefix, this) { original, url ->
        later(original, OBSERVED, value = url)
    }

    private inner class Surface(first: LongArray, private val prefix: String) {
        @Volatile var loader = source(first, prefix)
            private set
        private val reader = WebView(main.context)
        private val layer = ReaderLayer(main, reader) { reader.destroy() }
        val placement = Placement(main, layer)
        private var port: WebMessagePort? = null
        private val initial = AtomicBoolean(true)
        @Volatile private var closed = false
        @Volatile private var booting = true

        fun open(init: String, offline: String) {
            reader.apply {
                isSaveEnabled = false
                isSaveFromParentEnabled = false
                settings.apply {
                    allowFileAccess = false
                    allowContentAccess = false
                    domStorageEnabled = false
                    blockNetworkLoads = true
                    cacheMode = WebSettings.LOAD_NO_CACHE
                    mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
                    javaScriptCanOpenWindowsAutomatically = false
                    setSupportMultipleWindows(true)
                    setGeolocationEnabled(false)
                    javaScriptEnabled = true
                }
                setDownloadListener { _, _, _, _, _ -> }
                webChromeClient = object : WebChromeClient() {
                    override fun onPermissionRequest(request: PermissionRequest) = request.deny()
                    override fun onShowFileChooser(view: WebView, reply: ValueCallback<Array<Uri>>, params: FileChooserParams): Boolean {
                        reply.onReceiveValue(null)
                        return true
                    }
                    override fun onConsoleMessage(message: ConsoleMessage) = true
                }
                webViewClient = Client(init)
                secure(this, offline) {
                    if (!closed) loadUrl(INDEX)
                }
            }
        }

        private fun listen(local: WebMessagePort, original: LongArray) {
            local.setWebMessageCallback(object : WebMessagePort.WebMessageCallback() {
                override fun onMessage(source: WebMessagePort, message: WebMessage) {
                    if (closed || source !== port || surface !== this@Surface) return
                    val raw = message.data
                    if (reader.url != INDEX || raw == null || raw.length > 65536 || !message.ports.isNullOrEmpty()) {
                        lost(original)
                    } else {
                        later(original, RECEIVE, value = raw)
                    }
                }
            }, ui)
        }

        fun rebind(key: LongArray): Boolean {
            val local = port ?: return false
            val old = loader
            val fresh = source(key, prefix)
            if (old.key[3] == key[3] && !fresh.begin(old.target() ?: return false)) return false
            listen(local, key)
            old.retire()
            loader = fresh
            return true
        }

        fun send(control: JSONObject): Boolean {
            val local = port ?: return false
            if (closed || reader.url != INDEX) return false
            if (control.has("url") && !loader.begin(control.getString("url"))) return false
            local.postMessage(WebMessage(control.getString("text")))
            return true
        }

        fun destroy() {
            closed = true
            loader.retire()
            port?.close()
            port = null
            reader.webViewClient = WebViewClient()
            reader.webChromeClient = null
            reader.setDownloadListener(null)
            layer.destroy()
            check(reader.parent == null && layer.parent == null)
        }

        private inner class Client(private val init: String) : WebViewClient() {
            override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
                val original = loader
                if (view !== reader || closed || request.isForMainFrame || request.method != "GET") return true
                val url = request.url.toString()
                if (url != original.target()) return true
                if (original.loaded()) {
                    // 此回调由 WebView 在 UI 线程派发。返回放行之前必须已换绑。
                    if (dispatching) return true
                    callback(original.key, NAVIGATING, 0, url)
                    return closed || original === loader
                }
                return false
            }

            override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse {
                val original = loader
                if (view !== reader || closed || ui.looper.isCurrentThread) return reject()
                val url = request.url.toString()
                if (request.isForMainFrame || booting) {
                    if (request.method != "GET") return reject(405)
                    val (name, mime) = when {
                        request.isForMainFrame && url == INDEX && initial.compareAndSet(true, false) ->
                            "index.android.html" to "text/html"
                        request.isForMainFrame || initial.get() -> return reject()
                        url == "$PARENT/reader.js" -> "reader.js" to "text/javascript"
                        url == "$PARENT/reader.css" -> "reader.css" to "text/css"
                        else -> return reject()
                    }
                    return try {
                        val data = assets.open("reader/$name")
                        WebResourceResponse(mime, "UTF-8", 200, "OK", mapOf(
                            "Cache-Control" to "no-store", "Content-Security-Policy" to CSP,
                            "Referrer-Policy" to "no-referrer", "X-Content-Type-Options" to "nosniff"), data)
                    } catch (_: IOException) { reject(503) }
                }
                return original.request(url, request.method,
                    request.requestHeaders.entries.firstOrNull { it.key.equals("Range", true) }?.value)
            }

            override fun onPageFinished(view: WebView, url: String) {
                if (closed || view !== reader || port != null) return
                val original = loader.key
                if (url != INDEX || view.url != INDEX || initial.get()) return lost(original)
                try {
                    booting = false
                    val (local, remote) = reader.createWebMessageChannel()
                    port = local
                    listen(local, original)
                    reader.postWebMessage(WebMessage(init, arrayOf(remote)), Uri.parse(PARENT))
                } catch (_: RuntimeException) {
                    lost(original)
                }
            }

            override fun onReceivedError(view: WebView, request: WebResourceRequest, error: WebResourceError) {
                if (view === reader && request.isForMainFrame) lost(loader.key)
            }

            override fun onRenderProcessGone(view: WebView, detail: RenderProcessGoneDetail): Boolean {
                if (view === reader) lost(loader.key)
                return true
            }
        }
    }
}
