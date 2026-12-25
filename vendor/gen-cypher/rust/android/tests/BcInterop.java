// Test oracle only. Never packaged into the AAR. Inputs/outputs are disposable test material.
import java.io.*;
import java.nio.charset.StandardCharsets;
import java.security.SecureRandom;
import java.util.Base64;
import org.bouncycastle.crypto.*;
import org.bouncycastle.crypto.digests.*;
import org.bouncycastle.crypto.generators.HKDFBytesGenerator;
import org.bouncycastle.crypto.macs.KMAC;
import org.bouncycastle.crypto.params.Blake3Parameters;
import org.bouncycastle.crypto.params.HKDFParameters;
import org.bouncycastle.crypto.params.KeyParameter;
import org.bouncycastle.crypto.params.ParametersWithContext;
import org.bouncycastle.crypto.params.ParametersWithRandom;
import org.bouncycastle.jce.provider.BouncyCastleProvider;
import org.bouncycastle.pqc.crypto.mlkem.*;
import org.bouncycastle.pqc.crypto.mldsa.*;

public final class BcInterop {
    static final BufferedReader IN = new BufferedReader(new InputStreamReader(System.in, StandardCharsets.US_ASCII));
    static final SecureRandom RNG = new SecureRandom();
    static byte[] read() throws Exception { return Base64.getDecoder().decode(IN.readLine()); }
    static void out(byte[] bytes) { System.out.println(Base64.getEncoder().encodeToString(bytes)); }
    static byte[] ascii(String s) { return s.getBytes(StandardCharsets.US_ASCII); }
    static byte[] concat(byte[]... parts) throws Exception {
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        for (byte[] part : parts) out.write(part);
        return out.toByteArray();
    }
    static byte[] lp(byte[]... parts) throws Exception {
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        DataOutputStream data = new DataOutputStream(out);
        for (byte[] part : parts) { data.writeInt(part.length); data.write(part); }
        return out.toByteArray();
    }
    static byte[] sha3(byte[] input) {
        SHA3Digest d = new SHA3Digest(512); d.update(input, 0, input.length);
        byte[] result = new byte[64]; d.doFinal(result, 0); return result;
    }
    static byte[] hk(byte[] ikm, byte[] salt, byte[] info, int length) {
        HKDFBytesGenerator g = new HKDFBytesGenerator(new SHA3Digest(512));
        g.init(new HKDFParameters(ikm, salt, info)); byte[] result = new byte[length];
        g.generateBytes(result, 0, length); return result;
    }
    static byte[] bl(String ctx, byte[] input) {
        Blake3Digest g = new Blake3Digest(); g.init(Blake3Parameters.context(ascii(ctx)));
        g.update(input, 0, input.length); byte[] result = new byte[64];
        g.doFinal(result, 0, result.length); return result;
    }
    static byte[] km(byte[] key, String ctx, byte[] message, int length) {
        KMAC g = new KMAC(256, ascii(ctx)); g.init(new KeyParameter(key));
        g.update(message, 0, message.length); byte[] result = new byte[length];
        g.doFinal(result, 0, result.length); return result;
    }
    public static void main(String[] args) throws Exception {
        if (!new BouncyCastleProvider().getInfo().contains("1.85.2")) throw new AssertionError("BC 1.85.2 required");
        switch (args[0]) {
            // Mirrors the observed Quiet protocol formulas; all material here is test-only.
            case "quiet-schedule": {
                byte[] dh = read(), ss = read(), transcript = read(), header = read();
                byte[] root = hk(lp(dh, ss, transcript), sha3(ascii("quiet:ake:hybrid-key-schedule-salt:sha3-512:v1")),
                    concat(ascii("quiet:ake:hybrid-root:hkdf-sha3-512:v1:"), transcript), 64);
                String expansion = "org.ogen.quiet 2026 hybrid-ake-purpose-expansion blake3 v1";
                byte[] primary = bl(expansion, lp(root, transcript, ascii("conversation-primary")));
                byte[] exporter = bl(expansion, lp(root, transcript, ascii("verification-exporter")));
                byte[] sasMac = km(exporter, "quiet:pairing-sas:kmac256:v4",
                    ascii("quiet:pairing-sas:v3:" + Base64.getEncoder().encodeToString(transcript)), 64);
                int sas = ((sasMac[0] & 255) * 65536 + (sasMac[1] & 255) * 256 + (sasMac[2] & 255)) % 1000000;
                byte[] ratchet = hk(dh, root, ascii("quiet:triple-ratchet:classical-root-chain:hkdf-sha3-512:v1"), 128);
                byte[] control = bl(expansion, lp(root, transcript, ascii("control-authentication")));
                byte[] pq = bl("org.ogen.quiet 2026 ml-kem-c2-message-key blake3 v1", lp(primary, ss, header));
                byte[] hybrid = bl("org.ogen.quiet 2026 hybrid-message-xgen-k512 blake3 v1",
                    lp(primary, java.util.Arrays.copyOfRange(ratchet, 64, 128), pq, header));
                out(root); out(primary); out(exporter);
                out(ascii(String.format(java.util.Locale.ROOT, "%06d", sas)));
                out(java.util.Arrays.copyOf(sha3(concat(ascii("quiet:conversation-key-fingerprint:sha3-512:v1"), primary)), 32));
                out(ratchet); out(km(control, "quiet:material-authentication:kmac256:v1", header, 32));
                out(pq); out(hybrid); break;
            }
            case "kem-keygen": {
                MLKEMKeyPairGenerator g = new MLKEMKeyPairGenerator();
                g.init(new MLKEMKeyGenerationParameters(RNG, MLKEMParameters.ml_kem_768));
                MLKEMPrivateKeyParameters k = (MLKEMPrivateKeyParameters) g.generateKeyPair().getPrivate();
                out(k.getSeed()); out(k.getPublicKey()); break;
            }
            case "kem-encap": {
                SecretWithEncapsulation e = new MLKEMGenerator(RNG).generateEncapsulated(
                    new MLKEMPublicKeyParameters(MLKEMParameters.ml_kem_768, read()));
                out(e.getEncapsulation()); out(e.getSecret()); e.destroy(); break;
            }
            case "kem-decap": {
                MLKEMExtractor e = new MLKEMExtractor(new MLKEMPrivateKeyParameters(MLKEMParameters.ml_kem_768, read()));
                out(e.extractSecret(read())); break;
            }
            case "dsa-keygen": {
                MLDSAKeyPairGenerator g = new MLDSAKeyPairGenerator();
                g.init(new MLDSAKeyGenerationParameters(RNG, MLDSAParameters.ml_dsa_65));
                MLDSAPrivateKeyParameters k = (MLDSAPrivateKeyParameters) g.generateKeyPair().getPrivate();
                out(k.getSeed()); out(k.getPublicKey()); break;
            }
            case "dsa-sign": {
                MLDSAPrivateKeyParameters k = new MLDSAPrivateKeyParameters(MLDSAParameters.ml_dsa_65, read());
                byte[] m = read(), ctx = read(); MLDSASigner s = new MLDSASigner();
                s.init(true, new ParametersWithContext(new ParametersWithRandom(k, RNG), ctx));
                s.update(m, 0, m.length); out(s.generateSignature()); break;
            }
            case "dsa-verify": {
                MLDSAPublicKeyParameters k = new MLDSAPublicKeyParameters(MLDSAParameters.ml_dsa_65, read());
                byte[] m = read(), ctx = read(), sig = read(); MLDSASigner s = new MLDSASigner();
                s.init(false, new ParametersWithContext(k, ctx)); s.update(m, 0, m.length);
                out(Boolean.toString(s.verifySignature(sig)).getBytes(StandardCharsets.US_ASCII)); break;
            }
            case "hkdf": {
                byte[] ikm = read(), salt = read(), info = read();
                byte[] result = new byte[Integer.parseInt(new String(read(), StandardCharsets.US_ASCII))];
                HKDFBytesGenerator g = new HKDFBytesGenerator(new SHA3Digest(512));
                g.init(new HKDFParameters(ikm, salt, info)); g.generateBytes(result, 0, result.length); out(result); break;
            }
            case "kmac": {
                byte[] key = read(), msg = read(), ctx = read();
                byte[] result = new byte[Integer.parseInt(new String(read(), StandardCharsets.US_ASCII))];
                KMAC g = new KMAC(256, ctx); g.init(new KeyParameter(key));
                g.update(msg, 0, msg.length); g.doFinal(result, 0, result.length); out(result); break;
            }
            case "blake3": {
                byte[] ikm = read(), ctx = read();
                byte[] result = new byte[Integer.parseInt(new String(read(), StandardCharsets.US_ASCII))];
                Blake3Digest g = new Blake3Digest(); g.init(Blake3Parameters.context(ctx));
                g.update(ikm, 0, ikm.length); g.doFinal(result, 0, result.length); out(result); break;
            }
            default: throw new IllegalArgumentException("operation");
        }
    }
}
