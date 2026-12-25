package com.ogentechnologies.gencypher.pqsmoke;

import android.app.Activity;
import android.os.Bundle;
import android.util.Log;
import android.widget.TextView;
import java.io.File;
import java.io.FileOutputStream;
import java.nio.charset.StandardCharsets;
import java.util.Arrays;
import java.util.Collections;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.atomic.AtomicReference;
import com.ogentechnologies.gencypher.v3.*;

public final class SmokeActivity extends Activity {
    static byte[] bytes(String s) { return s.getBytes(StandardCharsets.UTF_8); }
    static void check(boolean valid) { if (!valid) throw new AssertionError(); }
    interface Checked { void run() throws Exception; }
    static void fails(GenCypherV3ErrorCode code, Checked block) throws Exception {
        try { block.run(); throw new AssertionError("failure expected"); }
        catch (GenCypherV3Exception e) { check(e.getCode() == code); check(e.getCause() == null); }
    }
    @Override public void onCreate(Bundle saved) {
        super.onCreate(saved);
        TextView text = new TextView(this); text.setText("Running native PQ validation…"); setContentView(text);
        new Thread(() -> {
            String result;
            try { runTests(); ProtocolChecks.run(this); result = "PASS:pq3+imports+composition+secret-salt+split+mac+sas+fingerprint+xgen-v3+seal+race+r8"; }
            catch (Throwable e) { Log.e("GenCypherPqTest", "failure", e); result = "FAIL:" + e; }
            try (FileOutputStream output = new FileOutputStream(new File(getFilesDir(), "result.txt"))) {
                output.write(bytes(result));
            } catch (Exception e) { Log.e("GenCypherPqTest", "result write failed", e); }
            Log.i("GenCypherPqTest", result);
            final String shown = result; runOnUiThread(() -> text.setText(shown));
        }, "pq-validation").start();
    }
    static void runTests() throws Exception {
        check(GenCypherPq.capabilities.getPqApiVersion() == 3);
        check(GenCypherPq.capabilities.getXgenFormatVersion() == 3);
        check(GenCypherPq.capabilities.getSealingFormatVersion() == 3);
        check(GenCypherPq.capabilities.getAlgorithmFlags() == 8191);
        check(GenCypherPq.capabilities.getMaxKdfParts() == 32);
        check(GenCypherPq.capabilities.getMaxMacBytes() == 128);
        byte[] aad = bytes("account=42|revision=1");
        try (GenCypherMlKem768Private recipient = GenCypherPq.generateMlKem768Blocking();
             GenCypherSealingKey root = GenCypherPq.generateSealingKeyBlocking()) {
            byte[] pk = recipient.publicKeyBlocking(); check(pk.length == 1184);
            GenCypherPq.validateMlKem768PublicKeyBlocking(pk);
            byte[] bad = pk.clone(); Arrays.fill(bad, 0, 3, (byte)255);
            fails(GenCypherV3ErrorCode.INVALID_KEY, () -> GenCypherPq.validateMlKem768PublicKeyBlocking(bad));
            GenCypherEncapsulation sent = GenCypherPq.encapsulateMlKem768Blocking(pk);
            try (GenCypherSharedSecret sender = sent.getSharedSecret();
                 GenCypherSharedSecret receiver = recipient.decapsulateBlocking(sent.getCiphertext());
                 GenCypherKdfSecret intermediate = GenCypherPq.kmac256Blocking(Collections.singletonList(sender), aad,
                     bytes("test intermediate"), GenCypherMaterialType.KDF_SECRET);
                 GenCypherSealingKey derivedSeal = GenCypherPq.blake3DeriveKeyBlocking(Collections.singletonList(intermediate),
                     "Quiet device test sealing 32", GenCypherMaterialType.SEALING_KEY);
                 GenCypherXgenK512 send = GenCypherPq.hkdfSha3_512Blocking(Collections.singletonList(sender), aad,
                     bytes("Quiet device test K512"), GenCypherMaterialType.XGEN_K512);
                 GenCypherXgenK512 receive = GenCypherPq.hkdfSha3_512Blocking(Collections.singletonList(receiver), aad,
                     bytes("Quiet device test K512"), GenCypherMaterialType.XGEN_K512)) {
                byte[] sealed = send.sealBlocking(derivedSeal, aad);
                try (GenCypherXgenK512 restored = GenCypherPq.restoreBlocking(sealed, derivedSeal, aad, GenCypherMaterialType.XGEN_K512);
                     GenCypherV3Session encryptor = restored.openSessionBlocking(null, aad);
                     GenCypherV3Session decryptor = receive.openSessionBlocking(null, aad)) {
                    // K512 is the key size; the native schedule without subkeys has width 256.
                    check(encryptor.getCipherWidth() == 256);
                    byte[] ct = encryptor.encodeBlocking(bytes("Quiet Android"), aad);
                    byte[] clear = decryptor.decodeBlocking(ct, aad);
                    check(Arrays.equals(clear, bytes("Quiet Android"))); Arrays.fill(clear, (byte)0);
                    fails(GenCypherV3ErrorCode.AUTHENTICATION, () -> decryptor.decodeBlocking(ct, bytes("wrong")));
                }
                sealed[40] ^= 1;
                fails(GenCypherV3ErrorCode.AUTHENTICATION, () -> GenCypherPq.restoreBlocking(sealed, derivedSeal, aad, GenCypherMaterialType.XGEN_K512));
                fails(GenCypherV3ErrorCode.LIMIT, () -> GenCypherPq.hkdfSha3_512Blocking(Collections.nCopies(17, sender), aad, aad, GenCypherMaterialType.XGEN_K512));
            }
            byte[] saved = recipient.sealBlocking(root, aad);
            try (GenCypherMlKem768Private restored = GenCypherPq.restoreBlocking(saved, root, aad, GenCypherMaterialType.ML_KEM_768)) {
                check(Arrays.equals(pk, restored.publicKeyBlocking()));
            }
            fails(GenCypherV3ErrorCode.AUTHENTICATION, () -> GenCypherPq.restoreBlocking(saved, root, bytes("wrong"), GenCypherMaterialType.ML_KEM_768));
            fails(GenCypherV3ErrorCode.AUTHENTICATION, () -> GenCypherPq.restoreBlocking(saved, root, aad, GenCypherMaterialType.XGEN_K512));
        }
        try (GenCypherMlDsa65Private signing = GenCypherPq.generateMlDsa65Blocking()) {
            byte[] pk = signing.publicKeyBlocking(), msg = bytes("Quiet pure"); check(pk.length == 1952);
            for (byte[] ctx : new byte[][] { new byte[0], new byte[255] }) {
                byte[] sig = signing.signBlocking(msg, ctx); check(sig.length == 3309);
                check(GenCypherPq.verifyMlDsa65Blocking(pk, msg, sig, ctx));
                check(!Arrays.equals(sig, signing.signBlocking(msg, ctx)));
                sig[32] ^= 1; check(!GenCypherPq.verifyMlDsa65Blocking(pk, msg, sig, ctx));
            }
            fails(GenCypherV3ErrorCode.LIMIT, () -> signing.signBlocking(msg, new byte[256]));
        }
        byte[] invalidRoot = new byte[31]; Arrays.fill(invalidRoot, (byte)7);
        fails(GenCypherV3ErrorCode.INVALID_ARGUMENT, () -> GenCypherPq.importRecoveryKeyBlocking(invalidRoot));
        check(Arrays.equals(invalidRoot, new byte[31]));
        try (GenCypherMlDsa65Private closed = GenCypherPq.generateMlDsa65Blocking()) {
            closed.close(); closed.close(); fails(GenCypherV3ErrorCode.HANDLE_CLOSED, closed::publicKeyBlocking);
        }
        // Race close against an in-flight native operation: success or typed closure, never UAF.
        GenCypherMlDsa65Private raced = GenCypherPq.generateMlDsa65Blocking();
        CountDownLatch start = new CountDownLatch(1); AtomicReference<Throwable> failure = new AtomicReference<>();
        Thread worker = new Thread(() -> {
            try { start.await(); raced.signBlocking(new byte[1024 * 1024]); }
            catch (GenCypherV3Exception e) { if (e.getCode() != GenCypherV3ErrorCode.HANDLE_CLOSED) failure.set(e); }
            catch (Throwable e) { failure.set(e); }
        });
        worker.start(); start.countDown(); raced.close(); worker.join(); check(failure.get() == null);
        // The existing K256 constructor and wire format still work.
        byte[] master = new byte[32]; Arrays.fill(master, (byte)19);
        try (GenCypherV3Session legacy = GenCypherV3Session.openBlocking(master)) {
            byte[] ct = legacy.encodeBlocking(bytes("K256"), aad);
            check(Arrays.equals(legacy.decodeBlocking(ct, aad), bytes("K256")));
        }
        check(Arrays.equals(master, new byte[32]));
    }
}
