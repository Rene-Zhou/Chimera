package io.github.rene.chimera.debug.composition

import android.webkit.WebResourceRequest
import android.webkit.WebResourceResponse
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient

private const val SAMPLE = "http://reader.localhost/index.html"

/** 只加载固定的合成文本，不解析外部输入，也不使用主 WebView 的任何配置。 */
internal fun WebView.loadSample(ready: () -> Unit) {
    isSaveEnabled = false
    isSaveFromParentEnabled = false
    settings.apply {
        javaScriptEnabled = false
        domStorageEnabled = false
        allowFileAccess = false
        allowContentAccess = false
        blockNetworkLoads = true
        mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
        cacheMode = WebSettings.LOAD_NO_CACHE
    }
    val html = """
        <!doctype html><meta charset="utf-8">
        <meta name="viewport" content="width=device-width,initial-scale=1">
        <meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'">
        <style>
        body { margin:0; background:#f4f7f6; color:#183d45; font:18px/1.5 sans-serif }
        label { display:block; padding:14px; background:#b5dfcd }
        p { margin:0; padding:14px; border-bottom:1px solid #a8cbc0 }
        </style>
        <label><input type=checkbox> Android WebView · 合成静态页</label>
        ${(1..80).joinToString("") { "<p>$it　松林间的小径通向湖边。<br>Wind moves through the reeds.</p>" }}
    """
    webViewClient = object : WebViewClient() {
        override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest) = true

        override fun shouldInterceptRequest(view: WebView, request: WebResourceRequest): WebResourceResponse {
            if (request.isForMainFrame && request.method == "GET" && request.url.toString() == SAMPLE) {
                return WebResourceResponse("text/html", "UTF-8", 200, "OK",
                    mapOf("Cache-Control" to "no-store"), html.byteInputStream())
            }
            return WebResourceResponse("text/plain", "UTF-8", 403, "Forbidden", emptyMap(), null)
        }

        override fun onPageFinished(view: WebView, url: String) {
            if (url == SAMPLE) ready()
        }
    }
    loadUrl(SAMPLE)
}
