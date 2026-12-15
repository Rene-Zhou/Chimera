package io.github.rene.chimera.debug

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
        var onPoll: (Int) -> Int = { 0 }
        var onRead: (ByteArray, Int) -> Int = { _, _ -> error("unexpected read") }

        @JvmStatic @Implementation
        fun fstat(fd: FileDescriptor): StructStat {
            val type = if (::pipe.isInitialized && fd === pipe) mode else OsConstants.S_IFREG
            return StructStat(0, 0, type, 1, 0, 0, 0, 0, 0L, 0L, 0L, 0, 0)
        }

        @JvmStatic @Implementation
        fun fcntlInt(fd: FileDescriptor, cmd: Int, arg: Int): Int {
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
