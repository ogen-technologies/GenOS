#![cfg(feature = "legacy-interop")]
use std::{path::PathBuf, process::Command};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use gen_cypher::{GenCypher, SymmetricOptions};

const NODE_BRIDGE: &str = r"
(async () => {
const pkg = require(process.env.GEN_CYPHER_JS_BUNDLE);
const GenCypherSymetric = pkg.GenCypherSymetric;
const GenCypherFile = pkg.GenCypherFile;
// Exercise real Node Buffers as well as the core Rust ownership boundary.
const fromHex = (value) => Buffer.from(value, 'hex');
const master = fromHex(process.env.GEN_CYPHER_MASTER);
const subkeys = JSON.parse(process.env.GEN_CYPHER_SUBKEYS).map(fromHex);
const salt = process.env.GEN_CYPHER_SALT ? fromHex(process.env.GEN_CYPHER_SALT) : undefined;
const pepper = process.env.GEN_CYPHER_PEPPER ? fromHex(process.env.GEN_CYPHER_PEPPER) : undefined;
const aadStatic = process.env.GEN_CYPHER_AAD_STATIC ? fromHex(process.env.GEN_CYPHER_AAD_STATIC) : undefined;
const aad = process.env.GEN_CYPHER_AAD ? fromHex(process.env.GEN_CYPHER_AAD) : undefined;
const input = new Uint8Array(Buffer.from(process.env.GEN_CYPHER_INPUT, 'base64'));
const cypher = await GenCypherSymetric.createCypher(
  master, subkeys, undefined, undefined, salt, pepper, aadStatic,
);
try {
  let output;
  if (process.env.GEN_CYPHER_MODE === 'encode') {
    output = await cypher.encode(input, aad);
  } else if (process.env.GEN_CYPHER_MODE === 'decode') {
    output = await cypher.decode(input, aad);
  } else {
    const type = process.env.GEN_CYPHER_MODE === 'file-encode' ? 'encode' : 'decode';
    const transformer = GenCypherFile.createTransformers({
      cypher,
      type,
      chunkSize: Number(process.env.GEN_CYPHER_CHUNK_SIZE),
    });
    output = await transformer.transformFile(new Blob([input]), {
      aad,
      decodeFormat: 'v3',
    });
  }
  process.stdout.write(Buffer.from(output).toString('base64'));
} finally {
  cypher.destroy();
  master.fill(0);
  subkeys.forEach((key) => key.fill(0));
}
})().catch((error) => {
  console.error(error?.stack ?? error);
  process.exitCode = 1;
});
";

const NODE_STREAM_BRIDGE: &str = r"
(async () => {
  const pkg = require(process.env.GEN_CYPHER_JS_BUNDLE);
  const fromHex = (value) => new Uint8Array(Buffer.from(value, 'hex'));
  const master = fromHex(process.env.GEN_CYPHER_MASTER);
  const subkeys = JSON.parse(process.env.GEN_CYPHER_SUBKEYS).map(fromHex);
  const salt = process.env.GEN_CYPHER_SALT ? fromHex(process.env.GEN_CYPHER_SALT) : undefined;
  const pepper = process.env.GEN_CYPHER_PEPPER ? fromHex(process.env.GEN_CYPHER_PEPPER) : undefined;
  const aadStatic = process.env.GEN_CYPHER_AAD_STATIC ? fromHex(process.env.GEN_CYPHER_AAD_STATIC) : undefined;
  const cypher = await pkg.GenCypherSymetric.createCypher(
    master, subkeys, undefined, undefined, salt, pepper, aadStatic,
  );
  try {
    const stream = pkg.GenCypherStream.createStream({
      cypher,
      type: process.env.GEN_CYPHER_MODE,
      inputFile: process.env.GEN_CYPHER_INPUT_FILE,
      outputFile: process.env.GEN_CYPHER_OUTPUT_FILE,
      chunkSize: Number(process.env.GEN_CYPHER_CHUNK_SIZE),
    });
    await stream.execute();
  } finally {
    cypher.destroy();
  }
})().catch((error) => {
  console.error(error?.stack ?? error);
  process.exitCode = 1;
});
";

const NODE_PQ_BRIDGE: &str = r"
(async () => {
  const pkg = require(process.env.GEN_CYPHER_JS_BUNDLE);
  const C = pkg.GenCypherSymetric;
  const fromB64 = (name) => new Uint8Array(Buffer.from(process.env[name] || '', 'base64'));
  const suite = process.env.GEN_CYPHER_PQ_SUITE;
  let output;
  if (process.env.GEN_CYPHER_MODE === 'keygen') {
    const helper = new URL('../__test__/helpers/deterministic.js',
      require('node:url').pathToFileURL(process.env.GEN_CYPHER_JS_BUNDLE));
    const { deterministicKeyPair } = await import(helper.href);
    const pair = deterministicKeyPair(suite, fromB64('GEN_CYPHER_SEED'));
    output = [pair.publicKey, pair.secretKey, C.postQuantumPublicKeyCommit(pair.publicKey, suite)];
  } else if (process.env.GEN_CYPHER_MODE === 'pq-wrap') {
    output = [C.wrapSymmetricKeyPostQuantum(
      fromB64('GEN_CYPHER_INPUT'),
      fromB64('GEN_CYPHER_PUBLIC_KEY'),
      { suite, aad: fromB64('GEN_CYPHER_AAD') },
    )];
  } else {
    output = [C.unwrapSymmetricKeyPostQuantum(
      fromB64('GEN_CYPHER_INPUT'),
      fromB64('GEN_CYPHER_SECRET_KEY'),
      { aad: fromB64('GEN_CYPHER_AAD') },
    )];
  }
  process.stdout.write(output.map((value) => Buffer.from(value).toString('base64')).join('\n'));
})().catch((error) => {
  console.error(error?.stack ?? error);
  process.exitCode = 1;
});
";

fn sequence(start: u8, length: usize) -> Vec<u8> {
    (0..length)
        .map(|index| start.wrapping_add(index.to_le_bytes()[0]))
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn run_javascript(
    mode: &str,
    input: &[u8],
    master: &[u8],
    subkeys: &[Vec<u8>],
    salt: &[u8],
    pepper: &[u8],
    aad_static: &[u8],
    aad: &[u8],
) -> Vec<u8> {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let bundle = manifest.join("../bin/index.cjs");
    assert!(
        bundle.is_file(),
        "build the JavaScript bundle before this test"
    );
    let subkeys_json = format!(
        "[{}]",
        subkeys
            .iter()
            .map(|key| format!("\"{}\"", hex::encode(key)))
            .collect::<Vec<_>>()
            .join(",")
    );
    let output = Command::new("node")
        .args(["--input-type=commonjs", "--eval", NODE_BRIDGE])
        .env("GEN_CYPHER_JS_BUNDLE", bundle)
        .env("GEN_CYPHER_MODE", mode)
        .env("GEN_CYPHER_INPUT", STANDARD.encode(input))
        .env("GEN_CYPHER_MASTER", hex::encode(master))
        .env("GEN_CYPHER_SUBKEYS", subkeys_json)
        .env("GEN_CYPHER_SALT", hex::encode(salt))
        .env("GEN_CYPHER_PEPPER", hex::encode(pepper))
        .env("GEN_CYPHER_AAD_STATIC", hex::encode(aad_static))
        .env("GEN_CYPHER_AAD", hex::encode(aad))
        .env("GEN_CYPHER_CHUNK_SIZE", "64")
        .output()
        .expect("Node.js must be installed for interoperability tests");
    assert!(
        output.status.success(),
        "JavaScript bridge failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    STANDARD
        .decode(output.stdout)
        .expect("JavaScript bridge must emit Base64")
}

fn run_javascript_stream(
    mode: &str,
    input: &[u8],
    master: &[u8],
    subkeys: &[Vec<u8>],
    salt: &[u8],
    pepper: &[u8],
    aad_static: &[u8],
) -> Vec<u8> {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let bundle = manifest.join("../bin/index.cjs");
    let directory = tempfile::tempdir().unwrap();
    let input_file = directory.path().join("input.bin");
    let output_file = directory.path().join("output.bin");
    std::fs::write(&input_file, input).unwrap();
    let subkeys_json = format!(
        "[{}]",
        subkeys
            .iter()
            .map(|key| format!("\"{}\"", hex::encode(key)))
            .collect::<Vec<_>>()
            .join(",")
    );
    let output = Command::new("node")
        .args(["--input-type=commonjs", "--eval", NODE_STREAM_BRIDGE])
        .env("GEN_CYPHER_JS_BUNDLE", bundle)
        .env("GEN_CYPHER_MODE", mode)
        .env("GEN_CYPHER_INPUT_FILE", &input_file)
        .env("GEN_CYPHER_OUTPUT_FILE", &output_file)
        .env("GEN_CYPHER_MASTER", hex::encode(master))
        .env("GEN_CYPHER_SUBKEYS", subkeys_json)
        .env("GEN_CYPHER_SALT", hex::encode(salt))
        .env("GEN_CYPHER_PEPPER", hex::encode(pepper))
        .env("GEN_CYPHER_AAD_STATIC", hex::encode(aad_static))
        .env("GEN_CYPHER_CHUNK_SIZE", "64")
        .output()
        .expect("Node.js must be installed for stream interoperability tests");
    assert!(
        output.status.success(),
        "JavaScript stream bridge failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    std::fs::read(output_file).unwrap()
}

#[allow(clippy::too_many_arguments)]
fn run_javascript_pq(
    mode: &str,
    suite: &str,
    input: &[u8],
    public_key: &[u8],
    secret_key: &[u8],
    seed: &[u8],
    aad: &[u8],
) -> Vec<Vec<u8>> {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let bundle = manifest.join("../bin/index.cjs");
    let output = Command::new("node")
        .args(["--input-type=commonjs", "--eval", NODE_PQ_BRIDGE])
        .env("GEN_CYPHER_JS_BUNDLE", bundle)
        .env("GEN_CYPHER_MODE", mode)
        .env("GEN_CYPHER_PQ_SUITE", suite)
        .env("GEN_CYPHER_INPUT", STANDARD.encode(input))
        .env("GEN_CYPHER_PUBLIC_KEY", STANDARD.encode(public_key))
        .env("GEN_CYPHER_SECRET_KEY", STANDARD.encode(secret_key))
        .env("GEN_CYPHER_SEED", STANDARD.encode(seed))
        .env("GEN_CYPHER_AAD", STANDARD.encode(aad))
        .output()
        .expect("Node.js must be installed for ML-KEM interoperability tests");
    assert!(
        output.status.success(),
        "JavaScript ML-KEM bridge failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| STANDARD.decode(line).unwrap())
        .collect()
}

#[test]
fn javascript_and_rust_decrypt_each_others_envelopes() {
    let master = sequence(1, 64);
    let subkeys = vec![sequence(101, 32), sequence(151, 64)];
    let salt = sequence(41, 32);
    let pepper = b"deployment pepper shared by both runtimes";
    let aad_static = b"app=gen-cypher|schema=interop-v3";
    let aad = b"tenant=42|record=7";
    let plaintext: Vec<u8> = (0usize..333)
        .map(|index| (index * 73).to_le_bytes()[0])
        .collect();
    let subkey_refs: Vec<&[u8]> = subkeys.iter().map(Vec::as_slice).collect();
    let cipher = GenCypher::new(
        &master,
        &subkey_refs,
        SymmetricOptions {
            salt: Some(&salt),
            pepper: Some(pepper),
            aad_static: Some(aad_static),
        },
    )
    .unwrap();

    let javascript_envelope = run_javascript(
        "encode", &plaintext, &master, &subkeys, &salt, pepper, aad_static, aad,
    );
    assert_eq!(
        cipher.decode(&javascript_envelope, Some(aad)).unwrap(),
        plaintext,
        "Rust must decrypt JavaScript envelopes"
    );

    let rust_envelope = cipher.encode(&plaintext, Some(aad)).unwrap();
    assert_eq!(
        run_javascript(
            "decode",
            &rust_envelope,
            &master,
            &subkeys,
            &salt,
            pepper,
            aad_static,
            aad,
        ),
        plaintext,
        "JavaScript must decrypt Rust envelopes"
    );

    // Also cover the other master-key width and every optional context omitted.
    // An empty plaintext exercises the hidden-salt and minimum-frame branches.
    let minimal_master = sequence(19, 32);
    let minimal_cipher = GenCypher::new(&minimal_master, &[], SymmetricOptions::default()).unwrap();
    let empty = Vec::new();
    let javascript_minimal =
        run_javascript("encode", &empty, &minimal_master, &[], &[], &[], &[], &[]);
    assert_eq!(
        minimal_cipher.decode(&javascript_minimal, None).unwrap(),
        empty
    );
    let rust_minimal = minimal_cipher.encode(&empty, None).unwrap();
    assert_eq!(
        run_javascript(
            "decode",
            &rust_minimal,
            &minimal_master,
            &[],
            &[],
            &[],
            &[],
            &[],
        ),
        empty
    );
}

#[test]
fn javascript_and_rust_decrypt_each_others_xgf3_files() {
    use gen_cypher::{FileCipher, FileOptions};

    let master = sequence(3, 64);
    let subkeys = Vec::new();
    let salt = sequence(71, 32);
    let pepper = b"file interop pepper";
    let aad_static = b"app=gen-cypher|container=xgf2";
    let file_aad = b"tenant=42|file=invoice.pdf";
    let plaintext: Vec<u8> = (0usize..91)
        .map(|index| (index * 29).to_le_bytes()[0])
        .collect();
    let cipher = GenCypher::new(
        &master,
        &[],
        SymmetricOptions {
            salt: Some(&salt),
            pepper: Some(pepper),
            aad_static: Some(aad_static),
        },
    )
    .unwrap();
    let files = FileCipher::new(&cipher);
    let options = FileOptions {
        chunk_size: 64,
        aad: Some(file_aad),
        ..FileOptions::default()
    };

    let javascript_file = run_javascript(
        "file-encode",
        &plaintext,
        &master,
        &subkeys,
        &salt,
        pepper,
        aad_static,
        file_aad,
    );
    assert_eq!(
        files.decode_bytes(&javascript_file, options).unwrap(),
        plaintext,
        "Rust must decode JavaScript XGF3 files"
    );

    let rust_file = files.encode_v3_bytes(&plaintext, options).unwrap();
    assert_eq!(
        run_javascript(
            "file-decode",
            &rust_file,
            &master,
            &subkeys,
            &salt,
            pepper,
            aad_static,
            file_aad,
        ),
        plaintext,
        "JavaScript must decode Rust XGF3 files"
    );
}

#[test]
fn javascript_and_rust_decrypt_each_others_legacy_streams() {
    use std::io::Cursor;

    use gen_cypher::{DecodeFormat, FileCipher, FileOptions};

    let master = sequence(5, 64);
    let subkeys = Vec::new();
    let salt = sequence(81, 32);
    let pepper = b"legacy stream pepper";
    let aad_static = b"app=gen-cypher|container=legacy-v1";
    // An exact chunk multiple exercises the mandatory empty final record.
    let plaintext: Vec<u8> = (0usize..128)
        .map(|index| (index * 11).to_le_bytes()[0])
        .collect();
    let cipher = GenCypher::new(
        &master,
        &[],
        SymmetricOptions {
            salt: Some(&salt),
            pepper: Some(pepper),
            aad_static: Some(aad_static),
        },
    )
    .unwrap();
    let files = FileCipher::new(&cipher);
    let options = FileOptions {
        chunk_size: 64,
        decode_format: DecodeFormat::LegacyV1,
        ..FileOptions::default()
    };

    let javascript_stream = run_javascript_stream(
        "encode", &plaintext, &master, &subkeys, &salt, pepper, aad_static,
    );
    assert_eq!(
        files.decode_bytes(&javascript_stream, options).unwrap(),
        plaintext,
        "Rust must decode JavaScript legacy streams"
    );

    let mut rust_stream = Vec::new();
    files
        .encode_legacy_v1(
            &mut Cursor::new(&plaintext),
            &mut rust_stream,
            plaintext.len() as u64,
            options,
        )
        .unwrap();
    assert_eq!(
        run_javascript_stream(
            "decode",
            &rust_stream,
            &master,
            &subkeys,
            &salt,
            pepper,
            aad_static,
        ),
        plaintext,
        "JavaScript must decode Rust legacy streams"
    );
}

#[test]
fn javascript_and_rust_share_ml_kem_keys_and_wrapped_envelopes() {
    use gen_cypher::{
        PostQuantumSuite, generate_post_quantum_key_pair, unwrap_symmetric_key, wrap_symmetric_key,
    };

    let symmetric_key = sequence(201, 64);
    let aad = b"purpose=symmetric-key-provisioning|tenant=42";
    for suite in [PostQuantumSuite::MlKem768, PostQuantumSuite::MlKem1024] {
        let rust_pair = generate_post_quantum_key_pair(suite).unwrap();

        let javascript_envelope = run_javascript_pq(
            "pq-wrap",
            suite.name(),
            &symmetric_key,
            &rust_pair.public_key,
            &[],
            &[],
            aad,
        )
        .remove(0);
        assert_eq!(
            unwrap_symmetric_key(&javascript_envelope, &rust_pair.secret_key, Some(aad)).unwrap(),
            symmetric_key
        );

        let rust_envelope = wrap_symmetric_key(
            &symmetric_key,
            &rust_pair.public_key,
            Some(suite),
            Some(aad),
        )
        .unwrap();
        assert_eq!(
            run_javascript_pq(
                "pq-unwrap",
                suite.name(),
                &rust_envelope,
                &[],
                &rust_pair.secret_key,
                &[],
                aad,
            )
            .remove(0),
            symmetric_key
        );
    }
}
