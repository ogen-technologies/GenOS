package com.ogentechnologies.gencypher.v3

import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyInfo
import android.security.keystore.KeyProperties
import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.security.KeyStore
import javax.crypto.AEADBadTagException
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKeyFactory
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/** Serialized, authenticated ciphertext safe to persist outside Android Keystore. */
class GenCypherV3WrappedKey private constructor(
    private val iv: ByteArray,
    private val ciphertext: ByteArray,
    internal val requireStrongBox: Boolean,
) {
    fun encode(): ByteArray =
        ByteBuffer.allocate(HEADER_BYTES + iv.size + ciphertext.size)
            .order(ByteOrder.BIG_ENDIAN)
            .put(MAGIC)
            .put(FORMAT_VERSION)
            .put(if (requireStrongBox) FLAG_STRONGBOX else 0.toByte())
            .put(iv.size.toByte())
            .putInt(ciphertext.size)
            .put(iv)
            .put(ciphertext)
            .array()

    override fun toString(): String =
        "GenCypherV3WrappedKey(iv=${iv.size} bytes, ciphertext=${ciphertext.size} bytes, " +
            "requireStrongBox=$requireStrongBox)"

    internal fun ivCopy(): ByteArray = iv.copyOf()

    internal fun ciphertextCopy(): ByteArray = ciphertext.copyOf()

    companion object {
        private val MAGIC = byteArrayOf('G'.code.toByte(), 'C'.code.toByte(), 'K'.code.toByte(), '3'.code.toByte())
        private const val FORMAT_VERSION: Byte = 3
        private const val FLAG_STRONGBOX: Byte = 1
        private const val FLAGS_MASK: Int = 1
        private const val HEADER_BYTES = 11
        private const val MIN_IV_BYTES = 12
        private const val MAX_IV_BYTES = 32
        private const val MIN_CIPHERTEXT_BYTES = 32 + 16
        private const val MAX_CIPHERTEXT_BYTES = 64 + 16

        @JvmStatic
        fun decode(encoded: ByteArray): GenCypherV3WrappedKey {
            require(encoded.size >= HEADER_BYTES + MIN_IV_BYTES + MIN_CIPHERTEXT_BYTES) {
                "wrapped key is truncated"
            }
            val input = ByteBuffer.wrap(encoded).order(ByteOrder.BIG_ENDIAN)
            val magic = ByteArray(MAGIC.size).also(input::get)
            require(magic.contentEquals(MAGIC)) { "wrapped key has invalid magic" }
            require(input.get() == FORMAT_VERSION) { "unsupported wrapped-key version" }
            val flags = input.get().toInt() and 0xff
            require(flags and FLAGS_MASK.inv() == 0) { "wrapped key has unsupported flags" }
            val ivLength = input.get().toInt() and 0xff
            val ciphertextLength = input.int
            require(ivLength in MIN_IV_BYTES..MAX_IV_BYTES) { "wrapped key has invalid IV length" }
            require(ciphertextLength in MIN_CIPHERTEXT_BYTES..MAX_CIPHERTEXT_BYTES) {
                "wrapped key has invalid ciphertext length"
            }
            require(input.remaining() == ivLength + ciphertextLength) {
                "wrapped key has inconsistent length"
            }
            val iv = ByteArray(ivLength).also(input::get)
            val ciphertext = ByteArray(ciphertextLength).also(input::get)
            return GenCypherV3WrappedKey(iv, ciphertext, flags and FLAG_STRONGBOX.toInt() != 0)
        }

        internal fun create(
            iv: ByteArray,
            ciphertext: ByteArray,
            requireStrongBox: Boolean,
        ): GenCypherV3WrappedKey =
            GenCypherV3WrappedKey(iv.copyOf(), ciphertext.copyOf(), requireStrongBox)
    }
}

/**
 * Protects persisted Gen Cypher master keys with a non-exportable AES-256-GCM Android Keystore key.
 * Calls are blocking. A StrongBox requirement never silently falls back to a weaker backend.
 */
object GenCypherV3KeyStore {
    private const val PROVIDER = "AndroidKeyStore"
    private const val TRANSFORMATION = "AES/GCM/NoPadding"
    private const val TAG_BITS = 128
    private const val MAX_ALIAS_LENGTH = 96
    private const val DEFAULT_SUFFIX = ".gen-cypher-v3.default"
    private const val STRONGBOX_SUFFIX = ".gen-cypher-v3.strongbox"
    private val aadDomain = "gen-cypher:v3:android-keystore-wrap".toByteArray(Charsets.UTF_8)

    @JvmStatic
    @JvmOverloads
    @Synchronized
    fun wrapBlocking(
        alias: String,
        masterKey: ByteArray,
        requireStrongBox: Boolean = false,
        eraseInput: Boolean = true,
    ): GenCypherV3WrappedKey {
        try {
            validateAlias(alias)
            require(masterKey.size == 32 || masterKey.size == 64) {
                "masterKey must contain exactly 32 or 64 bytes"
            }
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.ENCRYPT_MODE, getOrCreateKey(storageAlias(alias, requireStrongBox), requireStrongBox))
            cipher.updateAAD(aadForAlias(alias, requireStrongBox))
            val ciphertext = cipher.doFinal(masterKey)
            return GenCypherV3WrappedKey.create(cipher.iv, ciphertext, requireStrongBox)
        } catch (error: IllegalArgumentException) {
            throw error
        } catch (error: GenCypherV3Exception) {
            throw error
        } catch (_: Exception) {
            throw GenCypherV3Exception(GenCypherV3ErrorCode.CRYPTO)
        } finally {
            if (eraseInput) masterKey.fill(0)
        }
    }

    @JvmStatic
    @Synchronized
    fun unwrapBlocking(alias: String, wrappedKey: GenCypherV3WrappedKey): ByteArray {
        validateAlias(alias)
        val iv = wrappedKey.ivCopy()
        val ciphertext = wrappedKey.ciphertextCopy()
        try {
            val requireStrongBox = wrappedKey.requireStrongBox
            val key = existingKey(storageAlias(alias, requireStrongBox), requireStrongBox)
                ?: throw GenCypherV3Exception(GenCypherV3ErrorCode.CRYPTO)
            val cipher = Cipher.getInstance(TRANSFORMATION)
            cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(TAG_BITS, iv))
            cipher.updateAAD(aadForAlias(alias, requireStrongBox))
            val plaintext = cipher.doFinal(ciphertext)
            if (plaintext.size != 32 && plaintext.size != 64) {
                plaintext.fill(0)
                throw GenCypherV3Exception(GenCypherV3ErrorCode.AUTHENTICATION)
            }
            return plaintext
        } catch (_: AEADBadTagException) {
            throw GenCypherV3Exception(GenCypherV3ErrorCode.AUTHENTICATION)
        } catch (error: GenCypherV3Exception) {
            throw error
        } catch (_: Exception) {
            throw GenCypherV3Exception(GenCypherV3ErrorCode.CRYPTO)
        } finally {
            iv.fill(0)
            ciphertext.fill(0)
        }
    }

    @JvmStatic
    @Synchronized
    @Throws(GenCypherV3Exception::class)
    fun deleteBlocking(alias: String) {
        try {
            validateAlias(alias)
            val store = keyStore()
            listOf(storageAlias(alias, false), storageAlias(alias, true)).forEach { storageAlias ->
                if (store.containsAlias(storageAlias)) store.deleteEntry(storageAlias)
            }
        } catch (error: IllegalArgumentException) {
            throw error
        } catch (error: GenCypherV3Exception) {
            throw error
        } catch (_: Exception) {
            throw GenCypherV3Exception(GenCypherV3ErrorCode.CRYPTO)
        }
    }

    private fun getOrCreateKey(alias: String, requireStrongBox: Boolean): SecretKey {
        existingKey(alias, requireStrongBox)?.let { return it }
        if (requireStrongBox && Build.VERSION.SDK_INT < Build.VERSION_CODES.P) {
            throw GenCypherV3Exception(GenCypherV3ErrorCode.CRYPTO)
        }
        val builder = KeyGenParameterSpec.Builder(
            alias,
            KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
        )
            .setKeySize(256)
            .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
            .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
            .setRandomizedEncryptionRequired(true)
        if (requireStrongBox && Build.VERSION.SDK_INT >= Build.VERSION_CODES.P) {
            builder.setIsStrongBoxBacked(true)
        }
        return KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, PROVIDER).run {
            init(builder.build())
            generateKey()
        }
    }

    private fun existingKey(alias: String, requireStrongBox: Boolean): SecretKey? {
        val entry = keyStore().getEntry(alias, null) ?: return null
        val key = (entry as? KeyStore.SecretKeyEntry)?.secretKey
            ?: throw GenCypherV3Exception(GenCypherV3ErrorCode.CRYPTO)
        if (requireStrongBox && Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            val factory = SecretKeyFactory.getInstance(key.algorithm, PROVIDER)
            val info = factory.getKeySpec(key, KeyInfo::class.java) as KeyInfo
            if (securityLevel(info) != KeyProperties.SECURITY_LEVEL_STRONGBOX) {
                throw GenCypherV3Exception(GenCypherV3ErrorCode.CRYPTO)
            }
        }
        return key
    }

    /**
     * Kept behind the API-31 runtime guard in [existingKey]. Reflection avoids an Android Gradle
     * built-in-Kotlin symbol-resolution bug for KeyInfo#getSecurityLevel while preserving the
     * mandatory post-generation StrongBox verification.
     */
    private fun securityLevel(info: KeyInfo): Int =
        try {
            KeyInfo::class.java.getMethod("getSecurityLevel").invoke(info) as Int
        } catch (_: ReflectiveOperationException) {
            throw GenCypherV3Exception(GenCypherV3ErrorCode.CRYPTO)
        }

    private fun keyStore(): KeyStore =
        KeyStore.getInstance(PROVIDER).apply { load(null) }

    private fun validateAlias(alias: String) {
        require(alias.isNotBlank() && alias.length <= MAX_ALIAS_LENGTH && '\u0000' !in alias) {
            "alias must contain 1..$MAX_ALIAS_LENGTH non-NUL characters"
        }
    }

    private fun storageAlias(alias: String, requireStrongBox: Boolean): String =
        alias + if (requireStrongBox) STRONGBOX_SUFFIX else DEFAULT_SUFFIX

    private fun aadForAlias(alias: String, requireStrongBox: Boolean): ByteArray =
        aadDomain +
            byteArrayOf(0, (if (requireStrongBox) 1 else 0).toByte()) +
            alias.toByteArray(Charsets.UTF_8)
}
