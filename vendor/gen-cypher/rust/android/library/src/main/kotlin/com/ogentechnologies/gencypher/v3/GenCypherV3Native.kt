package com.ogentechnologies.gencypher.v3

internal object GenCypherV3Native {
    const val EXPECTED_API_VERSION: Int = 3

    init {
        System.loadLibrary("gen_cypher_android_v3")
        val actual = nativeApiVersion()
        if (actual != EXPECTED_API_VERSION) {
            throw LinkageError(
                "Gen Cypher Android ABI mismatch: expected v$EXPECTED_API_VERSION, loaded v$actual",
            )
        }
    }

    private external fun nativeApiVersion(): Int

    external fun nativeCapabilities(): LongArray
    external fun nativeGenerateMaterial(usage: Int): Long
    external fun nativeDestroyMaterial(handle: Long)
    external fun nativeImportRecoveryKey(bytes: ByteArray): Long
    external fun nativeImportSecret(bytes: ByteArray, usage: Int): Long
    external fun nativeBindSecret(source: Long, usage: Int): Long
    external fun nativePublicKey(handle: Long, usage: Int): ByteArray
    external fun nativeValidateKemPublicKey(publicKey: ByteArray)
    external fun nativeEncapsulate(publicKey: ByteArray): ByteArray
    external fun nativeDecapsulate(handle: Long, ciphertext: ByteArray): Long
    external fun nativeSign(handle: Long, message: ByteArray, context: ByteArray): ByteArray
    external fun nativeVerify(publicKey: ByteArray, message: ByteArray, context: ByteArray, signature: ByteArray): Boolean
    external fun nativeDerive(algorithm: Int, handles: LongArray, first: ByteArray, second: ByteArray, usage: Int): Long
    external fun nativeDeriveComposed(algorithm: Int, framing: Int, handles: LongArray,
        publicParts: Array<ByteArray?>, saltHandle: Long, first: ByteArray, second: ByteArray, usage: Int): Long
    external fun nativeHkdfPair(framing: Int, handles: LongArray, publicParts: Array<ByteArray?>,
        saltHandle: Long, salt: ByteArray, info: ByteArray, firstUsage: Int, secondUsage: Int): LongArray
    external fun nativeProtocolOutput(operation: Int, handle: Long, message: ByteArray,
        customization: ByteArray, length: Int): ByteArray
    external fun nativeVerifyMac(handle: Long, message: ByteArray, customization: ByteArray, tag: ByteArray): Boolean
    external fun nativeOpenXgen(handle: Long, salt: ByteArray?, staticAad: ByteArray?): Long
    external fun nativeSeal(handle: Long, sealing: Long, aad: ByteArray): ByteArray
    external fun nativeUnseal(blob: ByteArray, sealing: Long, aad: ByteArray, usage: Int): Long

    external fun nativeCreate(
        masterKey: ByteArray,
        subkeys: Array<ByteArray>,
        salt: ByteArray?,
        pepper: ByteArray?,
        staticAad: ByteArray?,
    ): Long

    external fun nativeDestroy(handle: Long)

    external fun nativeCipherWidth(handle: Long): Int

    external fun nativeEncode(handle: Long, plaintext: ByteArray, aad: ByteArray?): ByteArray

    external fun nativeDecode(handle: Long, envelope: ByteArray, aad: ByteArray?): ByteArray

    external fun nativeEncodeFile(
        handle: Long,
        inputPath: String,
        outputPath: String,
        chunkSize: Int,
        aad: ByteArray?,
        maxOutputBytes: Long,
    ): LongArray

    external fun nativeDecodeFile(
        handle: Long,
        inputPath: String,
        outputPath: String,
        chunkSize: Int,
        aad: ByteArray?,
        maxOutputBytes: Long,
        decodeFormat: Int,
    ): LongArray
}
