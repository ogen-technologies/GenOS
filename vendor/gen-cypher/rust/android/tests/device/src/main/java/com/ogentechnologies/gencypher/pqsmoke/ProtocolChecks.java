package com.ogentechnologies.gencypher.pqsmoke;

import android.content.Context;
import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.util.Arrays;
import java.util.List;
import java.util.Collections;
import org.json.JSONObject;
import com.ogentechnologies.gencypher.v3.*;
import static com.ogentechnologies.gencypher.pqsmoke.SmokeActivity.*;

/** Only frozen, disposable test secrets. All cryptography is executed through the AAR. */
final class ProtocolChecks {
    static byte[] hex(String text) {
        byte[] result = new byte[text.length() / 2];
        for (int i = 0; i < result.length; i++) result[i] = (byte)Integer.parseInt(text.substring(2*i, 2*i+2), 16);
        return result;
    }
    static void expected(JSONObject fixture, String name, byte[] actual) throws Exception {
        check(Arrays.equals(actual, hex(fixture.getJSONObject("expected").getString(name))));
    }
    static GenCypherKdfPart s(GenCypherKdfInput value) { return new GenCypherKdfPart.Secret(value); }
    static GenCypherKdfPart p(byte[] value) { return new GenCypherKdfPart.Public(value); }
    static byte[] concat(byte[] a, byte[] b) {
        byte[] out = Arrays.copyOf(a, a.length + b.length); System.arraycopy(b, 0, out, a.length, b.length); return out;
    }
    static void run(Context context) throws Exception {
        JSONObject f;
        try (InputStream input = context.getAssets().open("quiet-protocol.json"); ByteArrayOutputStream out = new ByteArrayOutputStream()) {
            byte[] buffer = new byte[4096]; int count;
            while ((count = input.read(buffer)) != -1) out.write(buffer, 0, count);
            f = new JSONObject(out.toString("UTF-8"));
        }
        JSONObject in = f.getJSONObject("inputs");
        byte[] dhBytes = hex(in.getString("ecdh")), ssBytes = hex(in.getString("mlkem"));
        byte[] transcript = hex(in.getString("transcript")), header = hex(in.getString("header"));
        byte[] salt = hex(f.getJSONObject("publicParameters").getString("scheduleSalt"));
        GenCypherKdfEncoding lp = GenCypherKdfEncoding.LENGTH_PREFIXED_BE32;
        String expansion = "org.ogen.quiet 2026 hybrid-ake-purpose-expansion blake3 v1";
        byte[] ratchetInfo = bytes("quiet:triple-ratchet:classical-root-chain:hkdf-sha3-512:v1");
        try (GenCypherSharedSecret dh = GenCypherPq.importSharedSecretBlocking(dhBytes);
             GenCypherSharedSecret ss = GenCypherPq.importSharedSecretBlocking(ssBytes);
             GenCypherKdfSecret root = GenCypherPq.hkdfSha3_512ComposedBlocking(Arrays.asList(s(dh), s(ss), p(transcript)),
                 salt, concat(bytes("quiet:ake:hybrid-root:hkdf-sha3-512:v1:"), transcript), GenCypherMaterialType.KDF_SECRET, lp);
             GenCypherKdfSecret primary = GenCypherPq.blake3DeriveKeyComposedBlocking(Arrays.asList(s(root), p(transcript), p(bytes("conversation-primary"))),
                 expansion, GenCypherMaterialType.KDF_SECRET, lp);
             GenCypherSasKey exporter = GenCypherPq.blake3DeriveKeyComposedBlocking(Arrays.asList(s(root), p(transcript), p(bytes("verification-exporter"))),
                 expansion, GenCypherMaterialType.SAS_KEY, lp);
             GenCypherMacKey control = GenCypherPq.blake3DeriveKeyComposedBlocking(Arrays.asList(s(root), p(transcript), p(bytes("control-authentication"))),
                 expansion, GenCypherMaterialType.MAC_KEY, lp);
             GenCypherDerivedPair<GenCypherKdfSecret, GenCypherKdfSecret> pair = GenCypherPq.hkdfSha3_512PairBlocking(
                 Collections.singletonList(s(dh)), new GenCypherKdfSalt.Secret(root), ratchetInfo,
                 GenCypherMaterialType.KDF_SECRET, GenCypherMaterialType.KDF_SECRET);
             GenCypherKdfSecret single = GenCypherPq.hkdfSha3_512ComposedWithSaltBlocking(Collections.singletonList(s(dh)), root,
                 ratchetInfo, GenCypherMaterialType.KDF_SECRET);
             GenCypherKdfSecret pq = GenCypherPq.blake3DeriveKeyComposedBlocking(Arrays.asList(s(primary), s(ss), p(header)),
                 "org.ogen.quiet 2026 ml-kem-c2-message-key blake3 v1", GenCypherMaterialType.KDF_SECRET, lp);
             GenCypherXgenK512 hybrid = GenCypherPq.blake3DeriveKeyComposedBlocking(Arrays.asList(s(primary), s(pair.getSecond()), s(pq), p(header)),
                 "org.ogen.quiet 2026 hybrid-message-xgen-k512 blake3 v1", GenCypherMaterialType.XGEN_K512, lp);
             GenCypherV3Session cipher = hybrid.openSessionBlocking(null, header)) {
            check(Arrays.equals(dhBytes, new byte[32])); check(Arrays.equals(ssBytes, new byte[32]));
            expected(f, "fingerprint", primary.quietFingerprintBlocking());
            expected(f, "ratchetFirstFingerprint", pair.getFirst().quietFingerprintBlocking());
            expected(f, "ratchetFirstFingerprint", single.quietFingerprintBlocking());
            expected(f, "ratchetSecondFingerprint", pair.getSecond().quietFingerprintBlocking());
            expected(f, "hybridFingerprint", hybrid.quietFingerprintBlocking());
            check(exporter.quietPairingSasBlocking(transcript).equals(f.getJSONObject("expected").getString("sas")));
            byte[] customization = bytes("quiet:material-authentication:kmac256:v1");
            byte[] tag = control.tagBlocking(header, customization, 32); expected(f, "mac", tag);
            check(control.verifyBlocking(header, customization, tag)); tag[0] ^= 1;
            check(!control.verifyBlocking(header, customization, tag));
            fails(GenCypherV3ErrorCode.INVALID_ARGUMENT, () -> control.tagBlocking(header, customization, 129));
            byte[] ct = cipher.encodeBlocking(bytes("Quiet complete protocol"), transcript);
            byte[] clear = cipher.decodeBlocking(ct, transcript);
            check(Arrays.equals(clear, bytes("Quiet complete protocol"))); Arrays.fill(clear, (byte)0);
            fails(GenCypherV3ErrorCode.LIMIT, () -> GenCypherPq.blake3DeriveKeyComposedBlocking(Collections.singletonList(p(header)), expansion, GenCypherMaterialType.KDF_SECRET));
            fails(GenCypherV3ErrorCode.LIMIT, () -> GenCypherPq.blake3DeriveKeyComposedBlocking(Arrays.asList(s(root), p(new byte[65536]), p(new byte[1])), expansion, GenCypherMaterialType.KDF_SECRET));
            try (GenCypherKdfSecret kmac = GenCypherPq.kmac256ComposedBlocking(Arrays.asList(s(root), p(header)), header, customization, GenCypherMaterialType.KDF_SECRET, lp);
                 GenCypherXgenK512 bound = primary.bindXgenK512Blocking();
                 GenCypherMacKey mac = kmac.bindMacKeyBlocking();
                 GenCypherSealingKey seal = GenCypherPq.generateSealingKeyBlocking();
                 GenCypherMacKey restored = GenCypherPq.restoreBlocking(mac.sealBlocking(seal, header), seal, header, GenCypherMaterialType.MAC_KEY)) {
                expected(f, "fingerprint", bound.quietFingerprintBlocking());
                check(Arrays.equals(mac.tagBlocking(header, customization), restored.tagBlocking(header, customization)));
            }
        }
        importAndBindingChecks(f);
    }
    static void importAndBindingChecks(JSONObject f) throws Exception {
        for (int size : new int[] { 31, 65 }) {
            byte[] invalid = new byte[size]; Arrays.fill(invalid, (byte)7);
            fails(size == 31 ? GenCypherV3ErrorCode.INVALID_ARGUMENT : GenCypherV3ErrorCode.LIMIT,
                () -> GenCypherPq.importSharedSecretBlocking(invalid));
            check(Arrays.equals(invalid, new byte[size]));
        }
        fails(GenCypherV3ErrorCode.INVALID_KEY, () -> GenCypherPq.importSharedSecretBlocking(new byte[32]));
        byte[] kdf32 = new byte[32]; Arrays.fill(kdf32, (byte)5);
        byte[] exporterBytes = hex(f.getJSONObject("leadingZeroSas").getString("key"));
        try (GenCypherKdfSecret32 input = GenCypherPq.importKdfSecret32Blocking(kdf32);
             GenCypherSealingKey sealing = input.bindSealingKeyBlocking();
             GenCypherKdfSecret kdf = GenCypherPq.importKdfSecretBlocking(exporterBytes);
             GenCypherSasKey sas = kdf.bindSasKeyBlocking();
             GenCypherSasKey restored = GenCypherPq.restoreBlocking(sas.sealBlocking(sealing, new byte[0]), sealing, new byte[0], GenCypherMaterialType.SAS_KEY)) {
            check(Arrays.equals(kdf32, new byte[32])); check(Arrays.equals(exporterBytes, new byte[64]));
            kdf.close(); // The bound use owns an independent native copy.
            check(restored.quietPairingSasBlocking(new byte[32]).equals(f.getJSONObject("leadingZeroSas").getString("expected")));
            check(sas.quietPairingSasBlocking(new byte[32]).equals(restored.quietPairingSasBlocking(new byte[32])));
        }
    }
}
