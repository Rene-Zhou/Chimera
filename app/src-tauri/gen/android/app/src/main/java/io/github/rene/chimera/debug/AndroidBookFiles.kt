package io.github.rene.chimera.debug

import android.content.ContentResolver
import android.content.Context
import android.content.Intent
import android.content.res.AssetFileDescriptor
import android.database.sqlite.SQLiteDatabase
import android.net.Uri
import android.os.ParcelFileDescriptor
import android.os.SystemClock
import android.system.ErrnoException
import android.system.Os
import android.system.OsConstants
import android.system.StructPollfd
import java.io.File
import java.io.IOException
import java.nio.file.Files
import java.nio.file.StandardCopyOption
import java.util.UUID

/** 进程内共用一个实例。所有方法都在宿主的文件工作线程调用。 */
internal class AndroidBookFiles(
    private val resolver: ContentResolver,
    private val root: File,
    private val copyLimit: Long = 512L * 1024 * 1024,
    private val seekable: (AssetFileDescriptor) -> Boolean = { it.canReadAt() },
) : AutoCloseable {
    constructor(context: Context) : this(context.contentResolver, File(context.noBackupFilesDir, "books"))

    private val db: SQLiteDatabase

    init {
        if (!root.mkdirs() && !root.isDirectory) throw IOException("Book storage unavailable")
        db = SQLiteDatabase.openOrCreateDatabase(File(root, "sources.db"), null)
        db.execSQL(
            """CREATE TABLE IF NOT EXISTS sources (
                id TEXT PRIMARY KEY, uri TEXT, managed INTEGER NOT NULL,
                state TEXT NOT NULL CHECK(state IN ('pending','kept','dropping'))
            )"""
        )
        // 进程退出前未确认的选择、未完成的复制及回收都可重试。
        val abandoned = db.rawQuery("SELECT id FROM sources WHERE state != 'kept'", null).use {
            buildList { while (it.moveToNext()) add(it.getString(0)) }
        }
        abandoned.forEach { remove(it) }
        // 清理重开期间进程中断遗留的 .part 和旧版未登记副本，不碰已登记的私有书。
        db.rawQuery("SELECT id FROM sources WHERE uri IS NOT NULL", null).use {
            while (it.moveToNext()) {
                partial(it.getString(0)).delete()
                local(it.getString(0)).delete()
            }
        }
    }

    /** 预留来源，返回仅供宿主使用的临时句柄。只有系统选择器结果可请求持久授权。 */
    @Synchronized
    fun stage(selection: BookSelection): String {
        val uri = selection.uri
        require(uri.scheme == "content" && !uri.authority.isNullOrBlank())
        val id = UUID.randomUUID().toString()
        val direct = selection.persistable
        val owned = direct && (hasManagedReference(uri) || !hasGrant(uri))
        // 先记账再获取授权或写文件。已有的第三方授权不归这里释放。
        db.execSQL(
            "INSERT INTO sources VALUES (?, ?, ?, 'pending')",
            arrayOf<Any?>(id, if (direct) uri.toString() else null, if (owned) 1 else 0)
        )
        try {
            val persisted = direct && (hasGrant(uri) || takeGrant(uri))
            source(uri).use { asset ->
                if (!persisted || !seekable(asset)) {
                    withCopy(asset, id) { tmp ->
                        Files.move(tmp.toPath(), local(id).toPath(), StandardCopyOption.ATOMIC_MOVE)
                    }
                    if (direct) unlinkGrant(id, uri, owned)
                }
            }
            return id
        } catch (error: Exception) {
            remove(id)
            throw error
        }
    }

    /** 返回独立拥有的只读描述符。调用方负责关闭，使用 pread，不依赖共享游标。 */
    @Synchronized
    fun open(handle: String): ParcelFileDescriptor {
        val entry = lookup(handle) ?: throw IOException("Unknown book")
        val uri = entry.uri
        if (uri != null) {
            if (!hasGrant(uri)) throw IOException("Book permission expired")
            source(uri).use { asset ->
                if (seekable(asset)) return ParcelFileDescriptor.dup(asset.fileDescriptor)
                // 宿主稍后才校验内容。保留 URI 和授权，每次重开都重新读取提供方。
                return withCopy(asset, handle) { tmp ->
                    val reader = ParcelFileDescriptor.open(tmp, ParcelFileDescriptor.MODE_READ_ONLY)
                    // 在离开同步区前去掉目录项。即使宿主 detach，最后一个 fd 关闭时仍会回收。
                    if (!tmp.delete()) {
                        reader.close()
                        throw IOException("Cannot unlink temporary book")
                    }
                    reader
                }
            }
        }
        return ParcelFileDescriptor.open(local(handle), ParcelFileDescriptor.MODE_READ_ONLY)
    }

    /** 宿主校验内容哈希后确认。若随后登记失败，宿主仍需 forget。 */
    @Synchronized
    fun commit(handle: String) {
        check(lookup(handle) != null)
        db.execSQL("UPDATE sources SET state='kept' WHERE id=?", arrayOf(handle))
    }

    /** 仅撤销本次没有被接纳的选择，不能意外释放已登记句柄。 */
    @Synchronized
    fun discard(handle: String) {
        if (lookup(handle)?.pending == true) remove(handle)
    }

    /** 宿主确认句柄无在读、搜索、重加等引用后才可调用。 */
    @Synchronized
    fun forget(handle: String) = remove(handle)

    /** 仅供宿主与完整书库快照对账。查询失败向上抛出，不能当作空集合。 */
    @Synchronized
    fun keptHandles(): Array<String> =
        db.rawQuery("SELECT id FROM sources WHERE state='kept'", null).use { cursor ->
            Array(cursor.count) {
                check(cursor.moveToNext())
                cursor.getString(0)
            }
        }

    private data class Entry(val uri: Uri?, val managed: Boolean, val pending: Boolean)

    private fun lookup(id: String, includeDropping: Boolean = false): Entry? =
        db.rawQuery("SELECT uri, managed, state FROM sources WHERE id=?", arrayOf(id)).use {
            if (!it.moveToFirst() || (!includeDropping && it.getString(2) == "dropping")) null
            else Entry(it.getString(0)?.let(Uri::parse), it.getInt(1) != 0, it.getString(2) == "pending")
        }

    private fun remove(id: String) {
        val entry = lookup(id, includeDropping = true) ?: return
        db.execSQL("UPDATE sources SET state='dropping' WHERE id=?", arrayOf(id))
        for (file in listOf(partial(id), local(id))) {
            if (file.exists() && !file.delete()) throw IOException("Cannot remove book copy")
        }
        entry.uri?.let { unlinkGrant(id, it, entry.managed) }
        db.execSQL("DELETE FROM sources WHERE id=?", arrayOf(id))
    }

    private fun hasManagedReference(uri: Uri, except: String = "") =
        db.rawQuery(
            "SELECT 1 FROM sources WHERE uri=? AND managed=1 AND id!=? LIMIT 1",
            arrayOf(uri.toString(), except)
        ).use { it.moveToFirst() }

    private fun hasGrant(uri: Uri) =
        resolver.persistedUriPermissions.any { it.uri == uri && it.isReadPermission }

    private fun takeGrant(uri: Uri): Boolean = try {
        resolver.takePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
        hasGrant(uri)
    } catch (_: SecurityException) {
        false
    }

    private fun unlinkGrant(id: String, uri: Uri, managed: Boolean) {
        if (managed) {
            // 旧的外部授权失效后由我们重获时，先把归属移交给同源的其余句柄。
            db.execSQL("UPDATE sources SET managed=1 WHERE uri=? AND id!=?", arrayOf(uri.toString(), id))
        }
        if (managed && !hasManagedReference(uri, id) && hasGrant(uri)) {
            try {
                resolver.releasePersistableUriPermission(uri, Intent.FLAG_GRANT_READ_URI_PERMISSION)
            } catch (error: SecurityException) {
                if (hasGrant(uri)) throw error
            }
        }
        db.execSQL("UPDATE sources SET uri=NULL, managed=0 WHERE id=?", arrayOf(id))
    }

    private fun source(uri: Uri) = resolver.openAssetFileDescriptor(uri, "r")
        ?: throw IOException("Book provider unavailable")

    private fun local(id: String) = File(root, "$id.chm")
    private fun partial(id: String) = File(root, "$id.part")

    // stage 和 open 串行写入同一句柄的临时路径。交给调用方前必须改名或解除链接。
    private fun <T> withCopy(asset: AssetFileDescriptor, id: String, finish: (File) -> T): T {
        val tmp = partial(id)
        try {
            val expected = asset.declaredLength
            if (expected > copyLimit) throw IOException("Book too large")
            asset.withBookReader(copyLimit) { read ->
                tmp.outputStream().use { output ->
                    val buffer = ByteArray(64 * 1024)
                    var size = 0L
                    while (true) {
                        val count = read(buffer)
                        if (count < 0) break
                        if (count == 0 || count > copyLimit - size) throw IOException("Invalid book size")
                        output.write(buffer, 0, count)
                        size += count
                    }
                    if (size == 0L || (expected >= 0 && size != expected)) throw IOException("Short book")
                    output.fd.sync()
                }
            }
            return finish(tmp)
        } finally {
            tmp.delete()
        }
    }

    @Synchronized
    override fun close() = db.close()
}

private const val STREAM_IDLE_MS = 30_000L

// 普通文件继续由 Android 处理切片。管道和套接字不能在 poll 后做阻塞读取，
// 就绪状态可能在 read 前改变。全程复用文件工作线程，异常沿原路径关闭 asset。
private fun AssetFileDescriptor.withBookReader(limit: Long, copy: ((ByteArray) -> Int) -> Unit) {
    val fd = fileDescriptor
    try {
        val mode = Os.fstat(fd).st_mode
        if (!OsConstants.S_ISFIFO(mode) && !OsConstants.S_ISSOCK(mode)) {
            createInputStream().use { copy(it::read) }
            return
        }
        val flags = Os.fcntlInt(fd, OsConstants.F_GETFL, 0)
        val blocking = flags and OsConstants.O_NONBLOCK == 0
        if (blocking) Os.fcntlInt(fd, OsConstants.F_SETFL, flags or OsConstants.O_NONBLOCK)
        try {
            if (startOffset !in 0..limit) throw IOException("Invalid book offset")
            copy(BookStream(this)::read)
        } finally {
            // 提供方可能仍持有同一个打开文件描述的副本。
            if (blocking) Os.fcntlInt(fd, OsConstants.F_SETFL, flags)
        }
    } catch (error: ErrnoException) {
        throw IOException("Cannot read book", error)
    }
}

private class BookStream(private val asset: AssetFileDescriptor) {
    private val item = StructPollfd().apply {
        fd = asset.fileDescriptor
        events = OsConstants.POLLIN.toShort()
    }
    private val pollSet = arrayOf(item)

    private var skip = asset.startOffset
    private var remaining = asset.declaredLength

    // 原始描述符包含整个资源，必须自行跳过前缀并在切片末尾停止。
    fun read(buffer: ByteArray): Int {
        while (skip > 0) {
            val count = readSome(buffer, minOf(skip, buffer.size.toLong()).toInt())
            if (count < 0) throw IOException("Short book offset")
            skip -= count
        }
        if (remaining == 0L) return -1
        val length = if (remaining < 0) buffer.size else minOf(remaining, buffer.size.toLong()).toInt()
        val count = readSome(buffer, length)
        if (remaining > 0 && count > 0) remaining -= count
        return count
    }

    private fun readSome(buffer: ByteArray, length: Int): Int {
        val start = SystemClock.elapsedRealtime()
        while (true) {
            val wait = STREAM_IDLE_MS - (SystemClock.elapsedRealtime() - start)
            if (wait <= 0) throw IOException("Book stream timed out")
            try {
                if (Os.poll(pollSet, wait.toInt()) == 0 || SystemClock.elapsedRealtime() - start >= STREAM_IDLE_MS) {
                    throw IOException("Book stream timed out")
                }
                val events = item.revents.toInt()
                if (events and (OsConstants.POLLERR or OsConstants.POLLNVAL) != 0) {
                    throw IOException("Book stream failed")
                }
                // HUP 也可能有未读的数据，读到 EOF 时再检查可靠管道的错误。
                val count = Os.read(item.fd, buffer, 0, length)
                if (count > 0) return count
                val descriptor = asset.parcelFileDescriptor
                if (descriptor.canDetectErrors()) descriptor.checkError()
                return -1
            } catch (error: ErrnoException) {
                if (error.errno != OsConstants.EINTR && error.errno != OsConstants.EAGAIN) throw error
            }
        }
    }
}

/** 只接受完整、只读、支持定位读取的文件，绝不把分段资源的底层文件交给宿主。 */
private fun AssetFileDescriptor.canReadAt(): Boolean {
    if (startOffset != 0L) return false
    val fd = fileDescriptor
    return try {
        val stat = Os.fstat(fd)
        val mode = Os.fcntlInt(fd, OsConstants.F_GETFL, 0) and OsConstants.O_ACCMODE
        OsConstants.S_ISREG(stat.st_mode) && mode == OsConstants.O_RDONLY && stat.st_size > 0 &&
            (declaredLength < 0 || declaredLength == stat.st_size) &&
            Os.pread(fd, ByteArray(1), 0, 1, stat.st_size - 1) == 1
    } catch (_: ErrnoException) {
        false
    }
}
