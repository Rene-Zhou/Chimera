package io.github.rene.chimera.debug

import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import java.io.File
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** 私有 JNI。账号由 Rust 生成，包含提供方编号和 origin 摘要。异常只在 Rust 映射为固定错误码。 */
@androidx.annotation.Keep
internal class AgentKeys(private val activity: MainActivity) {
    fun perform(op: Int, account: String, input: ByteArray): ByteArray? {
        if (op == 6) return activity.noBackupFilesDir.absolutePath.toByteArray()
        if (op == 4) {
            activity.ensureLocalNetwork()
            return null
        }
        try {
            require(account.matches(Regex("[A-Za-z0-9_-]{80}")))
            val alias = "chimera.agent.$account"
            val file = AtomicFile(File(activity.noBackupFilesDir, alias))
            val store = KeyStore.getInstance("AndroidKeyStore").apply { load(null) }
            if (op == 5) {
                if (!file.baseFile.exists()) return null
                check(file.baseFile.length() in 29L..4124L && store.containsAlias(alias))
                return byteArrayOf(1)
            }
            if (op == 3) {
                file.delete()
                check(!file.baseFile.exists())
                store.deleteEntry(alias)
                return null
            }
            val cipher = Cipher.getInstance("AES/GCM/NoPadding")
            val existing = store.getKey(alias, null) as? SecretKey
            if (op == 1) {
                if (!file.baseFile.exists()) return null
                check(file.baseFile.length() in 29L..4124L)
                val bytes = file.readFully()
                cipher.init(Cipher.DECRYPT_MODE, checkNotNull(existing), GCMParameterSpec(128, bytes, 0, 12))
                cipher.updateAAD(account.toByteArray())
                return cipher.doFinal(bytes, 12, bytes.size - 12)
            }
            require(op == 2 && input.size in 1..4096)
            val key = existing ?: KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, "AndroidKeyStore").run {
                init(KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                    .setKeySize(256)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .build())
                generateKey()
            }
            cipher.init(Cipher.ENCRYPT_MODE, key)
            check(cipher.iv.size == 12)
            cipher.updateAAD(account.toByteArray())
            val encrypted = cipher.doFinal(input)
            val stream = file.startWrite()
            try {
                stream.write(cipher.iv)
                stream.write(encrypted)
                file.finishWrite(stream)
            } catch (failure: Exception) {
                file.failWrite(stream)
                throw failure
            }
            check(file.readFully().contentEquals(cipher.iv + encrypted))
            return null
        } finally {
            input.fill(0)
        }
    }
}
