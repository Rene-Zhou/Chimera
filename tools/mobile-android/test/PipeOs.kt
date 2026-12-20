package io.github.rene.chimera.debug

import android.os.Build
import android.system.Os
import android.system.OsConstants
import android.system.StructPollfd
import android.system.StructStat
import org.robolectric.annotation.Implementation
import org.robolectric.annotation.Implements
import java.io.FileDescriptor

/** 只替换合成管道的系统调用，按脚本推进单调时钟，不用真实时间等完整超时。 */
@Implements(Os::class)
class PipeOs {
    companion object {
        lateinit var pipe: FileDescriptor
        var flags = 0
        var mode = OsConstants.S_IFIFO
        var fileSize = 0L
        var probes = 0
        var onPoll: (Int) -> Int = { 0 }
        var onRead: (ByteArray, Int) -> Int = { _, _ -> error("unexpected read") }

        @JvmStatic @Implementation
        fun fstat(fd: FileDescriptor): StructStat {
            val type = if (::pipe.isInitialized && fd === pipe) mode else OsConstants.S_IFREG
            return StructStat(0, 0, type, 1, 0, 0, 0, fileSize, 0L, 0L, 0L, 0, 0)
        }

        @JvmStatic @Implementation
        fun pread(fd: FileDescriptor, bytes: ByteArray, offset: Int, count: Int, position: Long): Int {
            check(fd === pipe && count == 1 && position == fileSize - 1)
            probes++
            bytes[offset] = 1
            return 1
        }

        @JvmStatic @Implementation
        fun fcntlInt(fd: FileDescriptor, cmd: Int, arg: Int): Int {
            check(Build.VERSION.SDK_INT >= 30) { "fcntlInt requires Android 11" }
            check(fd === pipe)
            return when (cmd) {
                OsConstants.F_GETFL -> flags
                OsConstants.F_SETFL -> { flags = arg; 0 }
                else -> error("unexpected fcntl")
            }
        }

        @JvmStatic @Implementation
        fun poll(fds: Array<StructPollfd>, timeoutMs: Int): Int {
            val item = fds.single()
            check(item.fd === pipe && timeoutMs > 0)
            val events = onPoll(timeoutMs)
            item.revents = events.toShort()
            return if (events == 0) 0 else 1
        }

        @JvmStatic @Implementation
        fun read(fd: FileDescriptor, bytes: ByteArray, offset: Int, length: Int): Int {
            check(fd === pipe && offset == 0 && flags and OsConstants.O_NONBLOCK != 0)
            return onRead(bytes, length)
        }
    }
}

/** API 29 只替换两个 native 方法。注册、错误转换和恢复路径使用产品代码。 */
@Implements(className = "io.github.rene.chimera.debug.BookFdNative", isInAndroidSdk = false)
class LegacyFdShadow {
    companion object {
        var missing = false
        var refuseRegistration = false
        var failOperation: Int? = null
    }

    @Implementation fun register(): Boolean {
        check(Build.VERSION.SDK_INT == 29)
        return !refuseRegistration
    }

    @Implementation fun fdFlags(fd: Int, operation: Int): Int {
        check(Build.VERSION.SDK_INT == 29 && fd >= 0)
        if (missing) throw UnsatisfiedLinkError()
        if (operation == failOperation) return -1
        val before = PipeOs.flags
        PipeOs.flags = when (operation) {
            0 -> before
            1 -> before or OsConstants.O_NONBLOCK
            2 -> before and OsConstants.O_NONBLOCK.inv()
            else -> error("unexpected operation")
        }
        return before
    }
}
