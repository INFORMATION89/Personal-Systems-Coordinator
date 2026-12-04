package org.psc.android

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.AtomicFile
import java.io.File
import java.io.FileNotFoundException
import java.io.InputStream
import java.security.KeyStore
import java.security.MessageDigest
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec
import org.json.JSONObject
import uniffi.psc_ffi.CredentialLookup
import uniffi.psc_ffi.GitHubCredential
import uniffi.psc_ffi.PlatformServices

/** Device-local PSC credential storage, encrypted by a non-exportable Android Keystore key. */
class KeyStoreServices(context: Context, namespace: String) : PlatformServices {
    private val app = context.applicationContext
    private val alias = "psc-${digest(namespace)}"
    private val directory = File(app.noBackupFilesDir, alias)

    override fun isOffline(): Boolean {
        val manager = app.getSystemService(ConnectivityManager::class.java) ?: return false
        val network = manager.activeNetwork ?: return true
        return manager.getNetworkCapabilities(network)
            ?.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) == false
    }

    override fun loadGithubCredential(connection: String): CredentialLookup = synchronized(storeLock) {
        try {
            val sealed = file(connection).openRead().use { readRecord(it) }
            require(sealed.size in (IV_BYTES + TAG_BYTES + 1)..MAX_RECORD_BYTES)
            require(sealed[0] == RECORD_VERSION)
            val key = key(create = false) ?: return@synchronized CredentialLookup.Unavailable
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(TAG_BYTES * 8, sealed, 1, IV_BYTES))
            cipher.updateAAD(connection.encodeToByteArray())
            val decoded = JSONObject(cipher.doFinal(sealed, 1 + IV_BYTES, sealed.size - 1 - IV_BYTES)
                .decodeToString())
            CredentialLookup.Available(GitHubCredential(
                accessToken = decoded.getString("access"),
                refreshToken = if (decoded.isNull("refresh")) null else decoded.getString("refresh"),
                expiresAt = if (decoded.isNull("expires")) null else decoded.getString("expires").toULong(),
            ))
        } catch (_: FileNotFoundException) {
            if (file(connection).baseFile.exists()) CredentialLookup.Unavailable else CredentialLookup.Missing
        } catch (_: Exception) {
            CredentialLookup.Unavailable
        }
    }

    override fun saveGithubCredential(connection: String, credential: GitHubCredential): Boolean =
        synchronized(storeLock) {
            try {
                if (!directory.isDirectory && !directory.mkdirs()) return@synchronized false
                val key = key(create = true) ?: return@synchronized false
                val cipher = Cipher.getInstance(TRANSFORMATION)
                cipher.init(Cipher.ENCRYPT_MODE, key)
                cipher.updateAAD(connection.encodeToByteArray())
                val payload = JSONObject()
                    .put("access", credential.accessToken)
                    .put("refresh", credential.refreshToken ?: JSONObject.NULL)
                    .put("expires", credential.expiresAt?.toString() ?: JSONObject.NULL)
                    .toString().encodeToByteArray()
                val sealed = byteArrayOf(RECORD_VERSION) + cipher.iv + cipher.doFinal(payload)
                if (cipher.iv.size != IV_BYTES || sealed.size > MAX_RECORD_BYTES) return@synchronized false
                val target = file(connection)
                val output = target.startWrite()
                try {
                    output.write(sealed)
                    target.finishWrite(output)
                } catch (error: Exception) {
                    target.failWrite(output)
                    throw error
                }
                target.openRead().use { readRecord(it).contentEquals(sealed) }
            } catch (_: Exception) {
                false
            }
        }

    override fun deleteGithubCredential(connection: String): Boolean = synchronized(storeLock) {
        try {
            val target = file(connection)
            target.delete()
            !target.baseFile.exists() && !File(target.baseFile.path + ".bak").exists() &&
                !File(target.baseFile.path + ".new").exists()
        } catch (_: Exception) {
            false
        }
    }

    private fun file(connection: String) = AtomicFile(File(directory, digest(connection)))

    private fun key(create: Boolean): SecretKey? {
        val store = KeyStore.getInstance(PROVIDER).apply { load(null) }
        val existing = store.getKey(alias, null) as? SecretKey
        if (existing != null || !create) return existing
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, PROVIDER).run {
            init(
                KeyGenParameterSpec.Builder(alias, KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT)
                    .setKeySize(256)
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .setRandomizedEncryptionRequired(true)
                    .build()
            )
            generateKey()
        }
    }

    private companion object {
        val storeLock = Any()
        const val PROVIDER = "AndroidKeyStore"
        const val TRANSFORMATION = "AES/GCM/NoPadding"
        const val RECORD_VERSION: Byte = 1
        const val MAX_RECORD_BYTES = 128 * 1024
        const val IV_BYTES = 12
        const val TAG_BYTES = 16

        fun readRecord(input: InputStream): ByteArray {
            val bytes = ByteArray(MAX_RECORD_BYTES + 1)
            var used = 0
            while (used < bytes.size) {
                val count = input.read(bytes, used, bytes.size - used)
                if (count < 0) break
                used += count
            }
            return bytes.copyOf(used)
        }

        fun digest(value: String): String = MessageDigest.getInstance("SHA-256")
            .digest(value.encodeToByteArray()).joinToString("") { "%02x".format(it.toInt() and 0xff) }
    }
}
