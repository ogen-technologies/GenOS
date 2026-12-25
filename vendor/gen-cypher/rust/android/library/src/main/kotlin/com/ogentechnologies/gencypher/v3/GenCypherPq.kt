package com.ogentechnologies.gencypher.v3

import java.nio.ByteBuffer
import java.nio.ByteOrder
import java.util.concurrent.atomic.AtomicLong

/** Process-local Rust material. Never serialize this object. Always close it (prefer `use`). */
sealed class GenCypherMaterial protected constructor(nativeHandle: Long) : AutoCloseable {
    private val handle = AtomicLong(nativeHandle)
    val isClosed: Boolean get() = handle.get() == 0L
    internal fun openHandle(): Long = handle.get().takeUnless { it == 0L }
        ?: throw GenCypherV3Exception(GenCypherV3ErrorCode.HANDLE_CLOSED)

    /** GCSL v3 authenticated export. AAD is mandatory, including when explicitly empty. */
    @Throws(GenCypherV3Exception::class)
    fun sealBlocking(sealingKey: GenCypherSealingKey, aad: ByteArray): ByteArray = nativeCall {
        GenCypherV3Native.nativeSeal(openHandle(), sealingKey.openHandle(), aad)
    }

    @Throws(GenCypherV3Exception::class)
    final override fun close() {
        val previous = handle.getAndSet(0L)
        if (previous != 0L) nativeCall { GenCypherV3Native.nativeDestroyMaterial(previous) }
    }

    final override fun toString(): String = "GenCypherMaterial(closed=$isClosed)"
}

/** Only a shared secret or an intermediate KDF secret can enter a derivation. */
sealed class GenCypherKdfInput protected constructor(handle: Long) : GenCypherMaterial(handle)
class GenCypherSharedSecret internal constructor(handle: Long) : GenCypherKdfInput(handle)
class GenCypherKdfSecret internal constructor(handle: Long) : GenCypherKdfInput(handle) {
    @Throws(GenCypherV3Exception::class)
    fun quietFingerprintBlocking(): ByteArray = materialFingerprint(this)
    /** Same bytes, narrower use and independent lifetime. These methods do not derive a new key. */
    @Throws(GenCypherV3Exception::class)
    fun bindMacKeyBlocking(): GenCypherMacKey = bindMaterial(this, GenCypherMaterialType.MAC_KEY)
    @Throws(GenCypherV3Exception::class)
    fun bindSasKeyBlocking(): GenCypherSasKey = bindMaterial(this, GenCypherMaterialType.SAS_KEY)
    @Throws(GenCypherV3Exception::class)
    fun bindXgenK512Blocking(): GenCypherXgenK512 = bindMaterial(this, GenCypherMaterialType.XGEN_K512)
}
class GenCypherKdfSecret32 internal constructor(handle: Long) : GenCypherKdfInput(handle) {
    @Throws(GenCypherV3Exception::class)
    fun quietFingerprintBlocking(): ByteArray = materialFingerprint(this)
    @Throws(GenCypherV3Exception::class)
    fun bindSealingKeyBlocking(): GenCypherSealingKey = bindMaterial(this, GenCypherMaterialType.SEALING_KEY)
}
class GenCypherSealingKey internal constructor(handle: Long) : GenCypherMaterial(handle)

class GenCypherMacKey internal constructor(handle: Long) : GenCypherMaterial(handle) {
    /** Standard KMAC256 tag, 16..128 bytes. The length is bound by right_encode(L). */
    @JvmOverloads @Throws(GenCypherV3Exception::class)
    fun tagBlocking(message: ByteArray, customization: ByteArray, outputBytes: Int = 64): ByteArray = nativeCall {
        GenCypherV3Native.nativeProtocolOutput(1, openHandle(), message, customization, outputBytes)
    }
    @Throws(GenCypherV3Exception::class)
    fun verifyBlocking(message: ByteArray, customization: ByteArray, tag: ByteArray): Boolean = nativeCall {
        GenCypherV3Native.nativeVerifyMac(openHandle(), message, customization, tag)
    }
}

class GenCypherSasKey internal constructor(handle: Long) : GenCypherMaterial(handle) {
    /** Quiet pairing SAS calculated/formatted in Rust. Input is the raw 32-byte transcript hash. */
    @Throws(GenCypherV3Exception::class)
    fun quietPairingSasBlocking(transcriptHash: ByteArray): String = nativeCall {
        GenCypherV3Native.nativeProtocolOutput(2, openHandle(), transcriptHash, byteArrayOf(), 0)
            .toString(Charsets.US_ASCII)
    }
}

private fun materialFingerprint(material: GenCypherMaterial): ByteArray = nativeCall {
    GenCypherV3Native.nativeProtocolOutput(3, material.openHandle(), byteArrayOf(), byteArrayOf(), 0)
}

private fun <T : GenCypherMaterial> bindMaterial(source: GenCypherKdfInput, type: GenCypherMaterialType<T>): T = nativeCall {
    val token = GenCypherV3Native.nativeBindSecret(source.openHandle(), type.tag)
    try { type.wrap(token) }
    catch (failure: Throwable) {
        runCatching { GenCypherV3Native.nativeDestroyMaterial(token) }
        throw failure
    }
}

/** Exact ordered KDF input; protocol framing is supplied as public bytes. */
sealed class GenCypherKdfPart {
    class Secret(val material: GenCypherKdfInput) : GenCypherKdfPart()
    class Public(val bytes: ByteArray) : GenCypherKdfPart()
}

enum class GenCypherKdfEncoding(internal val id: Int) { CONCAT(0), LENGTH_PREFIXED_BE32(1) }

sealed class GenCypherKdfSalt {
    class Public(val bytes: ByteArray) : GenCypherKdfSalt()
    class Secret(val material: GenCypherKdfInput) : GenCypherKdfSalt()
}

class GenCypherDerivedPair<A : GenCypherMaterial, B : GenCypherMaterial> internal constructor(
    val first: A, val second: B,
) : AutoCloseable {
    override fun close() { try { first.close() } finally { second.close() } }
}

class GenCypherMlKem768Private internal constructor(handle: Long) : GenCypherMaterial(handle) {
    @Throws(GenCypherV3Exception::class)
    fun publicKeyBlocking(): ByteArray = nativeCall { GenCypherV3Native.nativePublicKey(openHandle(), 1) }
    /** Fixed-size invalid ciphertexts use FIPS implicit rejection; authenticate the next message. */
    @Throws(GenCypherV3Exception::class)
    fun decapsulateBlocking(ciphertext: ByteArray): GenCypherSharedSecret = nativeCall {
        GenCypherSharedSecret(GenCypherV3Native.nativeDecapsulate(openHandle(), ciphertext))
    }
}

class GenCypherMlDsa65Private internal constructor(handle: Long) : GenCypherMaterial(handle) {
    @Throws(GenCypherV3Exception::class)
    fun publicKeyBlocking(): ByteArray = nativeCall { GenCypherV3Native.nativePublicKey(openHandle(), 2) }
    /** Pure ML-DSA with OS randomness, no prehash. Context is at most 255 bytes. */
    @JvmOverloads
    @Throws(GenCypherV3Exception::class)
    fun signBlocking(message: ByteArray, context: ByteArray = byteArrayOf()): ByteArray = nativeCall {
        GenCypherV3Native.nativeSign(openHandle(), message, context)
    }
}

class GenCypherXgenK512 internal constructor(handle: Long) : GenCypherMaterial(handle) {
    @Throws(GenCypherV3Exception::class)
    fun quietFingerprintBlocking(): ByteArray = materialFingerprint(this)
    /** Creates an independently owned existing XGEN v3 session; no secret crosses JNI. */
    @JvmOverloads
    @Throws(GenCypherV3Exception::class)
    fun openSessionBlocking(salt: ByteArray? = null, staticAad: ByteArray? = null): GenCypherV3Session = nativeCall {
        val nativeHandle = GenCypherV3Native.nativeOpenXgen(openHandle(), salt, staticAad)
        try {
            GenCypherV3Session(nativeHandle, GenCypherV3Native.nativeCipherWidth(nativeHandle))
        } catch (failure: Throwable) {
            runCatching { GenCypherV3Native.nativeDestroy(nativeHandle) }
            throw failure
        }
    }
}

/** Expected authenticated material type for restore. No caller-defined tags are accepted. */
open class GenCypherMaterialType<T : GenCypherMaterial> internal constructor(
    internal val tag: Int,
    internal val wrap: (Long) -> T,
) {
    companion object {
        @JvmField val ML_KEM_768 = GenCypherMaterialType(1, ::GenCypherMlKem768Private)
        @JvmField val ML_DSA_65 = GenCypherMaterialType(2, ::GenCypherMlDsa65Private)
        @JvmField val SHARED_SECRET = GenCypherMaterialType(3, ::GenCypherSharedSecret)
        @JvmField val KDF_SECRET = GenCypherDerivationType(4, ::GenCypherKdfSecret)
        @JvmField val XGEN_K512 = GenCypherDerivationType(5, ::GenCypherXgenK512)
        @JvmField val SEALING_KEY = GenCypherDerivationType(6, ::GenCypherSealingKey)
        @JvmField val KDF_SECRET_32 = GenCypherDerivationType(7, ::GenCypherKdfSecret32)
        @JvmField val MAC_KEY = GenCypherDerivationType(8, ::GenCypherMacKey)
        @JvmField val SAS_KEY = GenCypherDerivationType(9, ::GenCypherSasKey)
    }
}

class GenCypherDerivationType<T : GenCypherMaterial> internal constructor(tag: Int, wrap: (Long) -> T) :
    GenCypherMaterialType<T>(tag, wrap)

/** Only public ciphertext and an opaque shared-secret object. Close [sharedSecret] after use. */
class GenCypherEncapsulation internal constructor(val ciphertext: ByteArray, val sharedSecret: GenCypherSharedSecret)

data class GenCypherCapabilities(
    val pqApiVersion: Int,
    val xgenFormatVersion: Int,
    val mlKem768PublicKeyBytes: Int,
    val mlKem768CiphertextBytes: Int,
    val mlDsa65PublicKeyBytes: Int,
    val mlDsa65SignatureBytes: Int,
    val maxSignatureContextBytes: Int,
    val maxMaterialHandles: Int,
    val maxStoredSecretBytes: Int,
    val maxKdfInputs: Int,
    val maxParameterBytes: Int,
    val maxMessageBytes: Int,
    val maxSealedBytes: Int,
    val sealingFormatVersion: Int,
    /** Bits 0..5: PQ/KDF/sealing; 6..12: import, composition, HKDF salt/pair, MAC, SAS, fingerprint, binding.
     * See QUIET_INTEGRATION.md for the stable bit positions and exact contracts. */
    val algorithmFlags: Long,
    val maxKdfParts: Int,
    val maxMacBytes: Int,
)

/** Native PQ API, extension 3 of JNI ABI 3. All Blocking methods belong on a worker thread. */
object GenCypherPq {
    @JvmField val capabilities: GenCypherCapabilities = nativeCall {
        val v = GenCypherV3Native.nativeCapabilities()
        if (v.size != 17 || v[0] != 3L) throw LinkageError("Unsupported Gen Cypher PQ API")
        GenCypherCapabilities(v[0].toInt(), v[1].toInt(), v[2].toInt(), v[3].toInt(), v[4].toInt(),
            v[5].toInt(), v[6].toInt(), v[7].toInt(), v[8].toInt(), v[9].toInt(), v[10].toInt(),
            v[11].toInt(), v[12].toInt(), v[13].toInt(), v[14], v[15].toInt(), v[16].toInt())
    }

    @Throws(GenCypherV3Exception::class)
    @JvmStatic fun generateMlKem768Blocking(): GenCypherMlKem768Private = nativeCall {
        GenCypherMlKem768Private(GenCypherV3Native.nativeGenerateMaterial(1))
    }
    @Throws(GenCypherV3Exception::class)
    @JvmStatic fun generateMlDsa65Blocking(): GenCypherMlDsa65Private = nativeCall {
        GenCypherMlDsa65Private(GenCypherV3Native.nativeGenerateMaterial(2))
    }
    @Throws(GenCypherV3Exception::class)
    @JvmStatic fun generateKdfSecretBlocking(): GenCypherKdfSecret = nativeCall {
        GenCypherKdfSecret(GenCypherV3Native.nativeGenerateMaterial(4))
    }
    @Throws(GenCypherV3Exception::class)
    @JvmStatic fun generateSealingKeyBlocking(): GenCypherSealingKey = nativeCall {
        GenCypherSealingKey(GenCypherV3Native.nativeGenerateMaterial(6))
    }

    /** Inbound 32-byte high-entropy recovery root, never a password. Erased even on failure. */
    @Throws(GenCypherV3Exception::class)
    @JvmStatic fun importRecoveryKeyBlocking(bytes: ByteArray): GenCypherSealingKey = try {
        nativeCall { GenCypherSealingKey(GenCypherV3Native.nativeImportRecoveryKey(bytes)) }
    } finally { bytes.fill(0) }

    /** Inbound established 32-byte ECDH secret. The producer must validate the peer key.
     * Rejects all-zero input. Always consumes and wipes bytes, even on failure. */
    @Throws(GenCypherV3Exception::class)
    @JvmStatic fun importSharedSecretBlocking(bytes: ByteArray): GenCypherSharedSecret =
        importSecret(bytes, GenCypherMaterialType.SHARED_SECRET)

    /** Inbound 64-byte KDF output. Always consumes and wipes bytes, even on failure. */
    @Throws(GenCypherV3Exception::class)
    @JvmStatic fun importKdfSecretBlocking(bytes: ByteArray): GenCypherKdfSecret =
        importSecret(bytes, GenCypherMaterialType.KDF_SECRET)

    /** Inbound 32-byte KDF output, including a completed password KDF. Wipes bytes on every outcome. */
    @Throws(GenCypherV3Exception::class)
    @JvmStatic fun importKdfSecret32Blocking(bytes: ByteArray): GenCypherKdfSecret32 =
        importSecret(bytes, GenCypherMaterialType.KDF_SECRET_32)

    private fun <T : GenCypherMaterial> importSecret(bytes: ByteArray, type: GenCypherMaterialType<T>): T = try {
        nativeCall {
            val token = GenCypherV3Native.nativeImportSecret(bytes, type.tag)
            try { type.wrap(token) }
            catch (failure: Throwable) {
                runCatching { GenCypherV3Native.nativeDestroyMaterial(token) }
                throw failure
            }
        }
    } finally { bytes.fill(0) }

    @Throws(GenCypherV3Exception::class)
    @JvmStatic fun validateMlKem768PublicKeyBlocking(publicKey: ByteArray) = nativeCall {
        GenCypherV3Native.nativeValidateKemPublicKey(publicKey)
    }

    @Throws(GenCypherV3Exception::class)
    @JvmStatic fun encapsulateMlKem768Blocking(publicKey: ByteArray): GenCypherEncapsulation = nativeCall {
        val response = GenCypherV3Native.nativeEncapsulate(publicKey)
        if (response.size != 1096) throw GenCypherV3Exception(GenCypherV3ErrorCode.INTERNAL)
        val token = ByteBuffer.wrap(response, 0, 8).order(ByteOrder.LITTLE_ENDIAN).long
        try {
            GenCypherEncapsulation(response.copyOfRange(8, response.size), GenCypherSharedSecret(token))
        } catch (failure: Throwable) {
            runCatching { GenCypherV3Native.nativeDestroyMaterial(token) }
            throw failure
        }
    }

    @JvmStatic @JvmOverloads
    @Throws(GenCypherV3Exception::class)
    fun verifyMlDsa65Blocking(publicKey: ByteArray, message: ByteArray, signature: ByteArray,
        context: ByteArray = byteArrayOf()): Boolean = nativeCall {
        GenCypherV3Native.nativeVerify(publicKey, message, context, signature)
    }

    @Throws(GenCypherV3Exception::class)
    @JvmStatic fun <T : GenCypherMaterial> hkdfSha3_512Blocking(inputs: List<GenCypherKdfInput>,
        salt: ByteArray, info: ByteArray, output: GenCypherDerivationType<T>): T =
        derive(1, inputs, salt, info, output)

    @Throws(GenCypherV3Exception::class)
    @JvmStatic fun <T : GenCypherMaterial> kmac256Blocking(inputs: List<GenCypherKdfInput>,
        message: ByteArray, customization: ByteArray, output: GenCypherDerivationType<T>): T =
        derive(2, inputs, message, customization, output)

    @Throws(GenCypherV3Exception::class)
    @JvmStatic fun <T : GenCypherMaterial> blake3DeriveKeyBlocking(inputs: List<GenCypherKdfInput>,
        context: String, output: GenCypherDerivationType<T>): T =
        derive(3, inputs, context.toByteArray(Charsets.UTF_8), byteArrayOf(), output)

    @Throws(GenCypherV3Exception::class)
    @JvmStatic fun <T : GenCypherMaterial> restoreBlocking(blob: ByteArray, sealingKey: GenCypherSealingKey,
        aad: ByteArray, expected: GenCypherMaterialType<T>): T = nativeCall {
        expected.wrap(GenCypherV3Native.nativeUnseal(blob, sealingKey.openHandle(), aad, expected.tag))
    }

    /** IKM uses the selected framing; no implicit label or prehash. */
    @JvmOverloads
    @Throws(GenCypherV3Exception::class)
    @JvmStatic fun <T : GenCypherMaterial> hkdfSha3_512ComposedBlocking(parts: List<GenCypherKdfPart>,
        salt: ByteArray, info: ByteArray, output: GenCypherDerivationType<T>,
        encoding: GenCypherKdfEncoding = GenCypherKdfEncoding.CONCAT): T =
        deriveComposed(1, parts, salt, info, output, encoding)

    @JvmOverloads
    @Throws(GenCypherV3Exception::class)
    @JvmStatic fun <T : GenCypherMaterial> hkdfSha3_512ComposedWithSaltBlocking(parts: List<GenCypherKdfPart>,
        salt: GenCypherKdfInput, info: ByteArray, output: GenCypherDerivationType<T>,
        encoding: GenCypherKdfEncoding = GenCypherKdfEncoding.CONCAT): T =
        deriveComposed(1, parts, byteArrayOf(), info, output, encoding, salt.openHandle())

    /** K uses the selected framing; message and customization retain their standard meaning. */
    @JvmOverloads
    @Throws(GenCypherV3Exception::class)
    @JvmStatic fun <T : GenCypherMaterial> kmac256ComposedBlocking(parts: List<GenCypherKdfPart>,
        message: ByteArray, customization: ByteArray, output: GenCypherDerivationType<T>,
        encoding: GenCypherKdfEncoding = GenCypherKdfEncoding.CONCAT): T =
        deriveComposed(2, parts, message, customization, output, encoding)

    /** Key material uses the selected framing. Context remains the BLAKE3 domain. */
    @JvmOverloads
    @Throws(GenCypherV3Exception::class)
    @JvmStatic fun <T : GenCypherMaterial> blake3DeriveKeyComposedBlocking(parts: List<GenCypherKdfPart>,
        context: String, output: GenCypherDerivationType<T>,
        encoding: GenCypherKdfEncoding = GenCypherKdfEncoding.CONCAT): T =
        deriveComposed(3, parts, context.toByteArray(Charsets.UTF_8), byteArrayOf(), output, encoding)

    /** One HKDF-Expand, then two consecutive typed handles. Use the pair with `use`. */
    @JvmOverloads
    @Throws(GenCypherV3Exception::class)
    @JvmStatic fun <A : GenCypherMaterial, B : GenCypherMaterial> hkdfSha3_512PairBlocking(
        parts: List<GenCypherKdfPart>, salt: GenCypherKdfSalt, info: ByteArray,
        first: GenCypherDerivationType<A>, second: GenCypherDerivationType<B>,
        encoding: GenCypherKdfEncoding = GenCypherKdfEncoding.CONCAT,
    ): GenCypherDerivedPair<A, B> = nativeCall {
        val (handles, public) = partsArguments(parts)
        val saltHandle = if (salt is GenCypherKdfSalt.Secret) salt.material.openHandle() else 0L
        val saltBytes = if (salt is GenCypherKdfSalt.Public) salt.bytes else byteArrayOf()
        val tokens = GenCypherV3Native.nativeHkdfPair(encoding.id, handles, public, saltHandle,
            saltBytes, info, first.tag, second.tag)
        try {
            if (tokens.size != 2) throw GenCypherV3Exception(GenCypherV3ErrorCode.INTERNAL)
            GenCypherDerivedPair(first.wrap(tokens[0]), second.wrap(tokens[1]))
        } catch (failure: Throwable) {
            for (token in tokens) runCatching { GenCypherV3Native.nativeDestroyMaterial(token) }
            throw failure
        }
    }

    private fun <T : GenCypherMaterial> deriveComposed(algorithm: Int, parts: List<GenCypherKdfPart>,
        first: ByteArray, second: ByteArray, output: GenCypherDerivationType<T>, encoding: GenCypherKdfEncoding,
        saltHandle: Long = 0L): T = nativeCall {
        val (handles, public) = partsArguments(parts)
        val token = GenCypherV3Native.nativeDeriveComposed(algorithm, encoding.id, handles, public,
            saltHandle, first, second, output.tag)
        try { output.wrap(token) }
        catch (failure: Throwable) {
            runCatching { GenCypherV3Native.nativeDestroyMaterial(token) }
            throw failure
        }
    }

    private fun partsArguments(parts: List<GenCypherKdfPart>): Pair<LongArray, Array<ByteArray?>> {
        if (parts.isEmpty() || parts.size > capabilities.maxKdfParts) throw GenCypherV3Exception(GenCypherV3ErrorCode.LIMIT)
        val handles = LongArray(parts.size)
        val public = arrayOfNulls<ByteArray>(parts.size)
        for ((index, part) in parts.withIndex()) when (part) {
            is GenCypherKdfPart.Secret -> handles[index] = part.material.openHandle()
            is GenCypherKdfPart.Public -> public[index] = part.bytes
        }
        return handles to public
    }

    private fun <T : GenCypherMaterial> derive(algorithm: Int, inputs: List<GenCypherKdfInput>, first: ByteArray,
        second: ByteArray, output: GenCypherDerivationType<T>): T = nativeCall {
        if (inputs.isEmpty() || inputs.size > capabilities.maxKdfInputs) {
            throw GenCypherV3Exception(GenCypherV3ErrorCode.LIMIT)
        }
        val handles = LongArray(inputs.size) { inputs[it].openHandle() }
        output.wrap(GenCypherV3Native.nativeDerive(algorithm, handles, first, second, output.tag))
    }
}
