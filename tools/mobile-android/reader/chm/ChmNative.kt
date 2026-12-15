package io.github.rene.chimera.debug.reader

import android.app.Application
import org.json.JSONObject
import java.io.File
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.security.MessageDigest

/** Wry 已加载库。只注册这一组验收包实例方法，不为 WebView 安装接口。 */
internal object ChmNative : Transfer {
    private external fun register(): Boolean
    init { check(register()) }

    external fun open(app: Application, owner: Long, sample: Int): String?
    external override fun advance(owner: Long, href: String?, load: Int): String?
    external override fun submit(owner: Long, number: Long, method: String, url: String, range: String?): String?
    external override fun claim(owner: Long, number: Long): String?
    external override fun read(owner: Long, number: Long, length: Int): ByteArray?
    external override fun finish(owner: Long, number: Long, cancel: Boolean)
    external fun shutdown(owner: Long)
}

internal interface Transfer {
    fun advance(owner: Long, href: String?, load: Int): String?
    fun submit(owner: Long, number: Long, method: String, url: String, range: String?): String?
    fun claim(owner: Long, number: Long): String?
    fun read(owner: Long, number: Long, length: Int): ByteArray?
    fun finish(owner: Long, number: Long, cancel: Boolean)
}

internal enum class Sample(val id: Int, val file: String) {
    ReaderCss(1, "reader-css.chm"), Anchors(2, "anchors.chm"),
}

/** 只允许验收按钮或本页实际链接进入这些已知目标。恢复时只保存枚举和主题。 */
internal enum class Trail(
    val sample: Sample, val quote: String, val path: String = "/index.htm",
    val query: String? = null, private val fragment: String? = null,
) {
    CSS(Sample.ReaderCss, "Paint sample"),
    COLOR(Sample.ReaderCss, "Paint sample", query = "color=%23blue", fragment = "sample"),
    EMPTY(Sample.ReaderCss, "Paint sample", query = ""),
    ANCHORS(Sample.Anchors, "Anchors"),
    INTRO(Sample.Anchors, "Introduction", fragment = "intro"),
    CHAPTER(Sample.Anchors, "End of the chapter.", "/chapter.htm", fragment = "after-image"),
    LEGACY(Sample.Anchors, "End of the chapter.", "/chapter.htm", fragment = "legacy-name");

    val book get() = sample.name
    val target get() = path.drop(1) + (query?.let { "?$it" } ?: "") + (fragment?.let { "#$it" } ?: "")
    val stallTarget get() = target
    val options get() = mapOf("ReaderCss" to CSS, "转义查询" to COLOR, "空查询" to EMPTY, "Anchors" to ANCHORS)

    fun link(payload: JSONObject, prefix: String): Trail? {
        if (payload.opt("newTab") != false) return null
        val allowed = when (this) {
            ANCHORS, INTRO -> listOf(INTRO, CHAPTER)
            CHAPTER, LEGACY -> listOf(LEGACY)
            else -> return null
        }
        return allowed.singleOrNull { payload.opt("href") == prefix + it.target }
    }
}

internal val firstPage = Trail.CSS

/** 工作线程在旧宿主 join 后原样复制一个包内文件，源文件、目录名都不取自请求。 */
internal fun openSource(app: Application, page: Trail, owner: Long): ReaderResources {
    val dir = File(app.noBackupFilesDir, "reader-chm")
    check(dir.mkdir() || (dir.isDirectory && !Files.isSymbolicLink(dir.toPath())))
    val name = page.sample.file
    val bytes = app.assets.open("reader/$name").use { it.readBytes() }
    val hash = MessageDigest.getInstance("SHA-256").digest(bytes).joinToString("") { "%02x".format(it) }
    val temp = File.createTempFile("fixture", ".tmp", dir)
    try {
        temp.writeBytes(bytes)
        check(temp.setReadOnly())
        Files.move(temp.toPath(), File(dir, name).toPath(), StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING)
    } finally {
        temp.delete()
    }
    val text = checkNotNull(ChmNative.open(app, owner, page.sample.id))
    try {
        val mount = JSONObject(text)
        val prefix = mount.getString("prefix")
        check(mount.getString("book") == hash && prefix.startsWith("http://chm.localhost/$hash/"))
        check(mount.getString("url") == prefix + "index.htm")
        // 重建后先在新会话中解析目标，再从该 doc 开始父页握手。
        val doc = if (page.target == "index.htm") 1 else {
            val href = prefix + page.target
            val advanced = JSONObject(checkNotNull(ChmNative.advance(owner, href, 1)))
            check(advanced.getString("url") == href && advanced.getInt("load") == 1)
            advanced.getInt("doc")
        }
        return ChmResources(app.assets, ReaderChannel(prefix, mount.getString("bind"), doc), owner, page)
    } catch (error: Exception) {
        ChmNative.shutdown(owner)
        throw error
    }
}
