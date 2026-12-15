package io.github.rene.chimera.debug

import android.os.Build
import android.os.ParcelFileDescriptor
import android.system.Os
import android.system.OsConstants
import androidx.annotation.Keep
import java.io.IOException

/** 在持有来源期间检查实际打开模式，不能根据提供方声明推断只读。 */
internal fun ParcelFileDescriptor.isReadOnlyBookFd(): Boolean =
    bookFlags() and OsConstants.O_ACCMODE == OsConstants.O_RDONLY

/** 只在复制期间开启非阻塞模式。提供方可能仍持有同一打开文件描述的副本。 */
internal fun ParcelFileDescriptor.withNonBlockingBookFd(copy: () -> Unit) {
    val original = bookFlags(nonBlocking = true)
    try {
        copy()
    } finally {
        if (original and OsConstants.O_NONBLOCK == 0) bookFlags(nonBlocking = false)
    }
}

// 返回变更前的状态。还原时重新读取，保留期间变化的其他标志。
private fun ParcelFileDescriptor.bookFlags(nonBlocking: Boolean? = null): Int {
    if (Build.VERSION.SDK_INT < 30) return BookFdNative.flags(fd, nonBlocking)
    val flags = Os.fcntlInt(fileDescriptor, OsConstants.F_GETFL, 0)
    val updated = when (nonBlocking) {
        null -> flags
        true -> flags or OsConstants.O_NONBLOCK
        false -> flags and OsConstants.O_NONBLOCK.inv()
    }
    if (updated != flags) Os.fcntlInt(fileDescriptor, OsConstants.F_SETFL, updated)
    return flags
}

// Wry 加载原生库。独立 SAF 验收入口也能使用，注册不依赖 AndroidFileHost.bind。
@Keep
private object BookFdNative {
    private external fun register(): Boolean
    private external fun fdFlags(fd: Int, operation: Int): Int
    private var registered = false

    @Synchronized
    fun flags(fd: Int, nonBlocking: Boolean?): Int {
        if (fd < 0) throw IOException("Invalid book descriptor")
        try {
            if (!registered) {
                if (!register()) throw IOException("Cannot register book descriptor adapter")
                registered = true
            }
            val operation = when (nonBlocking) {
                null -> 0
                true -> 1
                false -> 2
            }
            val flags = fdFlags(fd, operation)
            if (flags < 0) throw IOException("Cannot access book descriptor flags")
            return flags
        } catch (error: UnsatisfiedLinkError) {
            registered = false
            throw IOException("Book descriptor adapter unavailable", error)
        }
    }
}
