package com.ogentechnologies.gencypher.v3

import java.io.File
import java.security.GeneralSecurityException
import java.util.concurrent.atomic.AtomicLong

/** Options copied into a native v3 session. Secret values are never included in [toString]. */
class GenCypherV3Options @JvmOverloads constructor(
    val salt: ByteArray? = null,
    val pepper: ByteArray? = null,
    val staticAad: ByteArray? = null,
    /** Erase caller-owned master/subkey/pepper arrays after native construction, even on failure. */
    val eraseInputSecrets: Boolean = true,
) {
    override fun toString(): String =
        "GenCypherV3Options(salt=${salt?.size}, pepper=${pepper?.size}, " +
            "staticAad=${staticAad?.size}, eraseInputSecrets=$eraseInputSecrets)"
}

enum class GenCypherV3ErrorCode {
    AUTHENTICATION,
    INVALID_ARGUMENT,
    INVALID_KEY,
    HANDLE_CLOSED,
    HANDLE_USAGE,
    LIMIT,
    IO,
    CRYPTO,
    SESSION_CLOSED,
    SESSION_LIMIT,
    OUTPUT_EXISTS,
    RANDOM,
    JNI,
    INTERNAL,
    UNKNOWN,
}

/** Sanitized failure: implementation details are omitted from both the message and the cause. */
class GenCypherV3Exception internal constructor(
    val code: GenCypherV3ErrorCode,
) : GeneralSecurityException("Gen Cypher v3 failed: ${code.name}")

enum class GenCypherV3DecodeFormat(internal val nativeValue: Int) {
    AUTO(0),
    LEGACY_V1(1),
    V3(3),
}

data class GenCypherV3FileStats(
    val inputBytes: Long,
    val outputBytes: Long,
    val records: Long,
    val fileFormatVersion: Int,
    val plaintextChunkSize: Int?,
)

/**
 * An opaque native cipher session.
 *
 * All methods ending in `Blocking` perform CPU or file I/O and must run on a worker thread.
 * Call [close] from the owning lifecycle (`use`, ViewModel cleanup, or TurboModule.invalidate).
 */
class GenCypherV3Session internal constructor(
    nativeHandle: Long,
    val cipherWidth: Int,
) : AutoCloseable {
    private val handle = AtomicLong(nativeHandle)

    val isClosed: Boolean
        get() = handle.get() == CLOSED_HANDLE

    @Throws(GenCypherV3Exception::class)
    fun encodeBlocking(plaintext: ByteArray, aad: ByteArray? = null): ByteArray =
        nativeCall {
            GenCypherV3Native.nativeEncode(openHandle(), plaintext, aad)
        }

    @Throws(GenCypherV3Exception::class)
    fun decodeBlocking(envelope: ByteArray, aad: ByteArray? = null): ByteArray =
        nativeCall {
            GenCypherV3Native.nativeDecode(openHandle(), envelope, aad)
        }

    /**
     * Writes a new authenticated XGF3 v3 file transactionally.
     * The destination must not exist; a failed operation removes its private temporary output.
     */
    @JvmOverloads
    @Throws(GenCypherV3Exception::class)
    fun encodeFileBlocking(
        input: File,
        output: File,
        aad: ByteArray? = null,
        chunkSize: Int = DEFAULT_FILE_CHUNK_SIZE,
        maxOutputBytes: Long = Long.MAX_VALUE,
    ): GenCypherV3FileStats =
        nativeCall {
            requireFiles(input, output, maxOutputBytes)
            GenCypherV3Native.nativeEncodeFile(
                openHandle(),
                input.absolutePath,
                output.absolutePath,
                chunkSize,
                aad,
                maxOutputBytes,
            ).toFileStats()
        }

    /**
     * Authenticates into a private temporary file and publishes the plaintext only on success.
     * [maxOutputBytes] is mandatory so attacker-controlled metadata cannot exhaust storage.
     */
    @JvmOverloads
    @Throws(GenCypherV3Exception::class)
    fun decodeFileBlocking(
        input: File,
        output: File,
        maxOutputBytes: Long,
        aad: ByteArray? = null,
        format: GenCypherV3DecodeFormat = GenCypherV3DecodeFormat.V3,
    ): GenCypherV3FileStats =
        nativeCall {
            requireFiles(input, output, maxOutputBytes)
            GenCypherV3Native.nativeDecodeFile(
                openHandle(),
                input.absolutePath,
                output.absolutePath,
                DEFAULT_FILE_CHUNK_SIZE,
                aad,
                maxOutputBytes,
                format.nativeValue,
            ).toFileStats()
        }

    override fun close() {
        val previous = handle.getAndSet(CLOSED_HANDLE)
        if (previous != CLOSED_HANDLE) {
            nativeCall { GenCypherV3Native.nativeDestroy(previous) }
        }
    }

    private fun openHandle(): Long =
        handle.get().takeUnless { it == CLOSED_HANDLE }
            ?: throw GenCypherV3Exception(GenCypherV3ErrorCode.SESSION_CLOSED)

    companion object {
        const val API_VERSION: Int = 3
        const val DEFAULT_FILE_CHUNK_SIZE: Int = 2 * 1024
        const val MAX_MESSAGE_BYTES: Int = 16 * 1024 * 1024
        const val MAX_AAD_BYTES: Int = 64 * 1024
        private const val CLOSED_HANDLE: Long = 0L

        /**
         * Builds a native session. With the secure default, the supplied master key, subkeys and
         * pepper are erased in the JVM immediately after Rust has copied them into zeroizing memory.
         */
        @JvmStatic
        @JvmOverloads
        @Throws(GenCypherV3Exception::class)
        fun openBlocking(
            masterKey: ByteArray,
            subkeys: List<ByteArray> = emptyList(),
            options: GenCypherV3Options = GenCypherV3Options(),
        ): GenCypherV3Session {
            val nativeSubkeys = subkeys.toTypedArray()
            try {
                require(masterKey.size == 32 || masterKey.size == 64) {
                    "masterKey must contain exactly 32 or 64 bytes"
                }
                require(nativeSubkeys.size <= 64) { "at most 64 subkeys are accepted" }
                val nativeHandle = nativeCall {
                    GenCypherV3Native.nativeCreate(
                        masterKey,
                        nativeSubkeys,
                        options.salt,
                        options.pepper,
                        options.staticAad,
                    )
                }
                try {
                    val width = nativeCall { GenCypherV3Native.nativeCipherWidth(nativeHandle) }
                    return GenCypherV3Session(nativeHandle, width)
                } catch (failure: Throwable) {
                    runCatching { GenCypherV3Native.nativeDestroy(nativeHandle) }
                    throw failure
                }
            } finally {
                if (options.eraseInputSecrets) {
                    masterKey.fill(0)
                    nativeSubkeys.forEach { it.fill(0) }
                    options.pepper?.fill(0)
                }
            }
        }
    }
}

private fun requireFiles(input: File, output: File, maxOutputBytes: Long) {
    require(input.isFile) { "input must be an existing regular file" }
    require(!output.exists()) { "output must not already exist" }
    require(input.absoluteFile != output.absoluteFile) { "input and output must differ" }
    require(maxOutputBytes >= 0) { "maxOutputBytes must be non-negative" }
}

private fun LongArray.toFileStats(): GenCypherV3FileStats {
    if (size != 5) {
        throw GenCypherV3Exception(GenCypherV3ErrorCode.INTERNAL)
    }
    return GenCypherV3FileStats(
        inputBytes = this[0],
        outputBytes = this[1],
        records = this[2],
        fileFormatVersion = this[3].toInt(),
        plaintextChunkSize = this[4].takeIf { it > 0 }?.toInt(),
    )
}

internal inline fun <T> nativeCall(block: () -> T): T =
    try {
        block()
    } catch (error: GenCypherV3Exception) {
        throw error
    } catch (error: RuntimeException) {
        val marker = error.message?.substringAfter("GEN_CYPHER_V3:", missingDelimiterValue = "")
        val code = when (marker) {
            "E_AUTHENTICATION" -> GenCypherV3ErrorCode.AUTHENTICATION
            "E_INVALID_ARGUMENT" -> GenCypherV3ErrorCode.INVALID_ARGUMENT
            "E_INVALID_KEY" -> GenCypherV3ErrorCode.INVALID_KEY
            "E_HANDLE_CLOSED" -> GenCypherV3ErrorCode.HANDLE_CLOSED
            "E_HANDLE_USAGE" -> GenCypherV3ErrorCode.HANDLE_USAGE
            "E_LIMIT" -> GenCypherV3ErrorCode.LIMIT
            "E_IO" -> GenCypherV3ErrorCode.IO
            "E_CRYPTO" -> GenCypherV3ErrorCode.CRYPTO
            "E_SESSION_CLOSED" -> GenCypherV3ErrorCode.SESSION_CLOSED
            "E_SESSION_LIMIT" -> GenCypherV3ErrorCode.SESSION_LIMIT
            "E_OUTPUT_EXISTS" -> GenCypherV3ErrorCode.OUTPUT_EXISTS
            "E_RANDOM" -> GenCypherV3ErrorCode.RANDOM
            "E_JNI" -> GenCypherV3ErrorCode.JNI
            "E_INTERNAL" -> GenCypherV3ErrorCode.INTERNAL
            else -> if (error is IllegalArgumentException) {
                GenCypherV3ErrorCode.INVALID_ARGUMENT
            } else {
                GenCypherV3ErrorCode.UNKNOWN
            }
        }
        throw GenCypherV3Exception(code)
    }
