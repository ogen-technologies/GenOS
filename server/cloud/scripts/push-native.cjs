// Disposable, real native RFC6455 + TLS + Mongo replica-set integration.
// No production bootstrap, registry, account or personal vault is modified.
const fs = require("node:fs"),
  os = require("node:os"),
  path = require("node:path"),
  https = require("node:https"),
  assert = require("node:assert/strict"),
  crypto = require("node:crypto");
const { spawnSync } = require("node:child_process");
const root = path.resolve(__dirname, "..");
const infra = JSON.parse(fs.readFileSync(process.argv[2], "utf8"));
const work = fs.mkdtempSync(path.join(os.tmpdir(), "ogen-push-native-"));
fs.chmodSync(work, 0o700);
const report = path.resolve(process.argv[3]);
const serve = process.argv.includes("--serve");
const captured = [];
const original = { log: console.log, warn: console.warn, error: console.error };
for (const key of Object.keys(original))
  console[key] = (...args) =>
    captured.push(args.map((v) => String(v)).join(" "));
let database,
  server,
  transport,
  replicaA,
  replicaB,
  verifier,
  vault,
  controller;
const clients = [];
const secrets = [infra.env.MONGO_CLOUD_PASSWORD];
const result = {
  schema: 1,
  framework: "2.7.1",
  mongo: true,
  tls: true,
  checks: [],
};
const check = (name) => result.checks.push(name);
function write(name, bytes) {
  const file = path.join(work, name);
  fs.writeFileSync(file, bytes, { mode: 0o600, flag: "wx" });
  return file;
}
function openssl(args) {
  const r = spawnSync("openssl", args, { cwd: work, stdio: "pipe" });
  if (r.status !== 0) throw Error("push_fixture_certificate_failed");
}
const timeout = (promise, label, ms = 10000) =>
  Promise.race([
    promise,
    new Promise((_, reject) => {
      const t = setTimeout(() => reject(Error(label)), ms);
      t.unref();
    }),
  ]);
async function cleanup() {
  controller?.abort();
  for (const c of clients) c.terminate();
  await transport?.stop();
  await replicaA?.shutdown();
  await replicaB?.shutdown();
  if (server) await new Promise((r) => server.close(r));
  await verifier?.close();
  vault?.destroy();
  await database?.disconnect();
}
(async () => {
  Object.assign(process.env, infra.env, { NODE_ENV: "production" });
  const Gen = require("@ogen-technologies/gen-node").default;
  const { DatabaseMongoDB } = require("@ogen-technologies/gen-node/databases");
  const {
    IdentityService,
  } = require("../dist/src/core/identity/identity.service");
  const { PushService } = require("../dist/src/core/push/push.service");
  const { PushRepository } = require("../dist/src/core/push/push.repository");
  const { WasmVerifier } = require("../dist/src/services/crypto/verifier");
  const { digest, stable } = require("../dist/src/services/validation");
  const { createPushSocket } = require("../dist/src/sockets/push");
  const model = require("../dist/src/services/persistence/model").default;
  const Wasm = await import("@ogen-technologies/gen-cypher/wasm");
  await Wasm.initGenCypherWasm({
    moduleOrPath: fs.readFileSync(
      require.resolve("@ogen-technologies/gen-cypher/wasm/gen_cypher_wasm_bg.wasm"),
    ),
  });
  vault = new Wasm.GenCypherVaultWasm();
  verifier = new WasmVerifier();
  await verifier.ready;
  database = new DatabaseMongoDB({
    name: "push-native",
    type: Gen.DATABASE_TYPES.MONGODB,
    host: infra.env.MONGO_CLOUD_HOST,
    port: infra.env.MONGO_CLOUD_PORT,
    username: infra.env.MONGO_CLOUD_USERNAME,
    password: infra.env.MONGO_CLOUD_PASSWORD,
    database: "ogen_push_validation_" + crypto.randomBytes(5).toString("hex"),
  });
  assert(database.connect());
  await database.ready();
  const publicRepository = database.createRepository("PushNativeRecord", model);
  const repositoryA = new PushRepository(publicRepository),
    repositoryB = new PushRepository(publicRepository);
  let now = Math.floor(Date.now() / 1000);
  const identity = new IdentityService(
    repositoryA,
    verifier,
    async () => false,
    "https://cloud.ogen.test",
    () => now,
    "device-key",
  );
  const auth = vault.generate(Wasm.MaterialUsage.MlDsa65Private),
    publicAuth = Buffer.from(
      vault.publicKey(auth, Wasm.MaterialUsage.MlDsa65Private),
    );
  const deviceId = digest(publicAuth);
  const challenge = await identity.challenge(
    {
      purpose: "register",
      address:
        "push" +
        crypto.randomBytes(3).toString("hex") +
        "@ogen-technologies.com",
      deviceId,
      operationId: crypto.randomBytes(32).toString("hex"),
      publicKey: publicAuth.toString("base64"),
    },
    "push-native-loopback",
  );
  const signature = Buffer.from(
    vault.sign(
      auth,
      Buffer.from(challenge.message, "base64"),
      Buffer.from("ogen.cloud.authentication.v1"),
    ),
  ).toString("base64");
  const session = await identity.complete(challenge.challengeId, signature);
  secrets.push(session.sessionToken);
  const proof = await identity.authenticate(session.sessionToken);
  const producer = vault.generate(Wasm.MaterialUsage.MlDsa65Private),
    publicProducer = Buffer.from(
      vault.publicKey(producer, Wasm.MaterialUsage.MlDsa65Private),
    ),
    application = digest(publicProducer);
  const approved = new Map([[application, publicProducer]]);
  replicaA = new PushService(repositoryA, identity, approved, () => now);
  replicaB = new PushService(repositoryB, identity, approved, () => now);
  controller = new AbortController();
  await replicaA.start(controller.signal);
  await replicaB.start(controller.signal);
  check("two_native_mongo_watchers_ready");
  const receiving = vault.generate(Wasm.MaterialUsage.MlKem768Private),
    publicKey = Buffer.from(
      vault.publicKey(receiving, Wasm.MaterialUsage.MlKem768Private),
    );
  const scope = crypto.randomBytes(32),
    keyId = digest(publicKey);
  const registration = await replicaA.registerReceiver(proof, {
    scope: scope.toString("hex"),
    keyId,
    publicKey: publicKey.toString("base64"),
    subscriptions: [{ application, channel: 1, generation: "1" }],
  });
  await assert.rejects(identity.authenticate(registration.token));
  secrets.push(registration.token);
  let sequence = 0;
  const publication = () => {
    sequence++;
    const title = Buffer.from("Private push title"),
      body = Buffer.from("Private push body"),
      clear = Buffer.alloc(26 + title.length + body.length);
    clear.write("OGNP");
    clear[4] = 2;
    clear[5] = 4;
    clear.writeUInt16LE(1, 6);
    clear.writeBigUInt64LE(1n, 8);
    clear.writeBigUInt64LE(BigInt(sequence), 16);
    clear[24] = title.length;
    clear[25] = body.length;
    title.copy(clear, 26);
    body.copy(clear, 26 + title.length);
    const deliveryId = crypto.randomBytes(32).toString("hex"),
      kem = vault.encapsulate(publicKey),
      header = Buffer.alloc(80);
    header.write("OGSR");
    header[4] = 1;
    scope.copy(header, 8);
    Buffer.from(keyId, "hex").copy(header, 40);
    header.writeUInt32LE(clear.length, 72);
    header.writeUInt32LE(1088, 76);
    const aad = Buffer.concat([
      Buffer.from("ogen.receipt.mlkem.xgen.v1"),
      scope,
      Buffer.from(deliveryId, "hex"),
      header,
    ]);
    const key = vault.hkdfSha3_512(
        [kem.secret],
        scope,
        aad,
        Wasm.MaterialUsage.XgenK512,
      ),
      cipher = vault.openCipher(key);
    let encrypted;
    try {
      encrypted = Buffer.from(cipher.encode(clear, aad));
    } finally {
      cipher.destroy();
      vault.destroyHandle(key);
      vault.destroyHandle(kem.secret);
      clear.fill(0);
    }
    const sealed = Buffer.concat([
      header,
      Buffer.from(kem.ciphertext),
      encrypted,
    ]).toString("base64");
    const metadata = {
      receiverId: registration.receiverId,
      application,
      channel: 1,
      generation: "1",
      publisherSequence: String(sequence),
      deliveryId,
      expiresAt: now + 86400,
      keyId,
    };
    const signed = Buffer.from(
      stable({
        purpose: "ogen.push.publish.v1",
        ...metadata,
        sealedDigest: digest(Buffer.from(sealed, "base64")),
      }),
    );
    return {
      ...metadata,
      sealed,
      signature: Buffer.from(
        vault.sign(producer, signed, Buffer.from("ogen.push.publish.v1")),
      ).toString("base64"),
    };
  };
  openssl([
    "req",
    "-x509",
    "-newkey",
    "ec",
    "-pkeyopt",
    "ec_paramgen_curve:prime256v1",
    "-sha256",
    "-nodes",
    "-days",
    "2",
    "-subj",
    "/CN=OGEN Push Disposable CA",
    "-addext",
    "basicConstraints=critical,CA:TRUE",
    "-addext",
    "keyUsage=critical,keyCertSign,cRLSign",
    "-addext",
    "subjectKeyIdentifier=hash",
    "-keyout",
    "ca.key",
    "-out",
    "ca.pem",
  ]);
  openssl([
    "req",
    "-newkey",
    "ec",
    "-pkeyopt",
    "ec_paramgen_curve:prime256v1",
    "-nodes",
    "-subj",
    "/CN=cloud.ogen.test",
    "-keyout",
    "server.key",
    "-out",
    "server.csr",
  ]);
  write(
    "server.ext",
    "basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\nsubjectAltName=DNS:cloud.ogen.test,IP:127.0.0.1\n",
  );
  openssl([
    "x509",
    "-req",
    "-sha256",
    "-days",
    "2",
    "-in",
    "server.csr",
    "-CA",
    "ca.pem",
    "-CAkey",
    "ca.key",
    "-CAcreateserial",
    "-extfile",
    "server.ext",
    "-out",
    "server.pem",
  ]);
  openssl(["x509", "-in", "ca.pem", "-outform", "DER", "-out", "ca.der"]);
  const control = crypto.randomBytes(32).toString("hex");
  secrets.push(control);
  server = https.createServer(
    {
      key: fs.readFileSync(path.join(work, "server.key")),
      cert: fs.readFileSync(path.join(work, "server.pem")),
      minVersion: "TLSv1.3",
      maxVersion: "TLSv1.3",
      ecdhCurve: "prime256v1",
      ciphers: "TLS_AES_128_GCM_SHA256",
    },
    async (req, res) => {
      if (
        req.method !== "POST" ||
        req.url !== "/fixture/publish" ||
        req.headers["x-fixture"] !== control
      ) {
        res.writeHead(404).end();
        return;
      }
      try {
        await replicaA.publishEnvelope(publication());
        res.writeHead(204).end();
      } catch {
        res.writeHead(503).end();
      }
    },
  );
  const gen = {
    push: { service: replicaB },
    config: { security: { hideConsoleDatas: true }, trustProxy: false },
  };
  transport = createPushSocket();
  assert.equal(transport.name, "push");
  transport.start({ gen, http: server });
  await new Promise((r) => server.listen(0, "127.0.0.1", r));
  const port = server.address().port,
    url = `wss://127.0.0.1:${port}/sockets/push`,
    ca = fs.readFileSync(path.join(work, "ca.pem"));
  const WebSocket = require("ws");
  function connect(
    token = registration.token,
    origin = "https://ogen.os",
    suffix = "/sockets/push",
  ) {
    const socket = new WebSocket(`wss://127.0.0.1:${port}${suffix}`, {
      ca,
      headers: {
        ...(origin ? { Origin: origin } : {}),
        Authorization: `Bearer ${token}`,
      },
      perMessageDeflate: false,
    });
    clients.push(socket);
    const messages = [],
      waiters = [];
    socket.on("message", (raw) => {
      const value = JSON.parse(String(raw));
      const waiter = waiters.find((w) => w.type === value.type);
      if (waiter) {
        waiters.splice(waiters.indexOf(waiter), 1);
        waiter.resolve(value.data);
      } else messages.push(value);
    });
    socket.on("error", () => {});
    const closed = new Promise((resolve) =>
      socket.once("close", (code) => resolve(code)),
    );
    return {
      socket,
      closed,
      open: timeout(
        new Promise((resolve, reject) => {
          socket.once("open", resolve);
          socket.once("error", reject);
        }),
        "push_client_open",
      ),
      message: (type) =>
        timeout(
          new Promise((resolve) => {
            const value = messages.find((m) => m.type === type);
            if (value) {
              messages.splice(messages.indexOf(value), 1);
              resolve(value.data);
            } else waiters.push({ type, resolve });
          }),
          "push_message_" + type,
        ),
      hello: () =>
        socket.send(
          JSON.stringify({
            type: "push.hello",
            data: {
              v: 1,
              receiverId: registration.receiverId,
              cursor: "18446744073709551615",
              credit: 1,
            },
          }),
        ),
    };
  }
  if (serve) {
    const fixture = {
      schema: 1,
      url,
      host: "cloud.ogen.test",
      address: "127.0.0.1",
      port,
      ca: path.join(work, "ca.der"),
      caPem: path.join(work, "ca.pem"),
      token: registration.token,
      receiverId: registration.receiverId,
      keyId,
      utc: now,
      controlToken: control,
      publish: `https://127.0.0.1:${port}/fixture/publish`,
    };
    fs.writeFileSync(report, JSON.stringify(fixture), {
      mode: 0o600,
      flag: "wx",
    });
    original.log("PUSH_NATIVE_READY " + report);
    await new Promise((resolve) => {
      process.once("SIGTERM", resolve);
      process.once("SIGINT", resolve);
    });
  } else {
    for (const [token, origin, suffix] of [
      [session.sessionToken, "https://ogen.os", "/sockets/push"],
      [registration.token, undefined, "/sockets/push"],
      [registration.token, "https://hostile.test", "/sockets/push"],
      [registration.token, "https://ogen.os", "/push"],
      [registration.token, "https://ogen.os", "/sockets/push?token=anything"],
    ]) {
      const c = connect(token, origin ?? "", suffix);
      await c.open;
      assert.equal(await timeout(c.closed, "push_denial"), 4003);
    }
    check("receive_only_origin_path_and_session_separation");
    let c = connect();
    await c.open;
    c.hello();
    await c.message("push.ready");
    const payload = publication();
    await replicaA.publishEnvelope(payload);
    let event = await c.message("push.event");
    assert.equal(event.deliveryId, payload.deliveryId);
    assert(!JSON.stringify(event).includes("Private push"));
    check("cross_replica_delivery_is_sealed_and_native_watch_driven");
    const close = c.closed;
    c.socket.close();
    await close;
    c = connect();
    await c.open;
    c.hello();
    await c.message("push.ready");
    const replay = await c.message("push.event");
    assert.equal(replay.deliveryId, event.deliveryId);
    assert.equal(replay.sequence, event.sequence);
    check("reconnect_ignores_uncommitted_client_cursor");
    c.socket.send(
      JSON.stringify({
        type: "push.ack",
        data: {
          v: 1,
          deliveryId: replay.deliveryId,
          sequence: replay.sequence,
          digest: replay.digest,
        },
      }),
    );
    await timeout(
      (async () => {
        for (let i = 0; i < 30; i++) {
          const rows = await repositoryA.run((tx) =>
            tx.page("push-event", registration.receiverId, "", 128),
          );
          if (rows.every((r) => !r.payload.active)) return;
          await new Promise((r) => setTimeout(r, 10));
        }
        throw Error("push_ack_not_committed");
      })(),
      "push_ack_commit",
    );
    assert.equal((await replicaA.publishEnvelope(payload)).duplicate, true);
    check("ack_is_durable_and_publication_idempotent");
    const bad = {
      ...publication(),
      application: crypto.randomBytes(32).toString("hex"),
    };
    await assert.rejects(replicaA.publishEnvelope(bad));
    check("source_identity_cannot_be_spoofed");
    c.socket.close();
    await c.closed;
    for (const [wire, code] of [
      [Buffer.from("{}"), 1003],
      [
        '{"type":"push.flow","type":"push.flow","data":{"v":1,"credit":1}}',
        1008,
      ],
      [JSON.stringify({ type: "toString", data: { v: 1 } }), 4004],
    ]) {
      const x = connect();
      await x.open;
      x.hello();
      await x.message("push.ready");
      x.socket.send(wire);
      assert.equal(await timeout(x.closed, "push_protocol_close"), code);
    }
    check("binary_duplicates_and_inherited_event_names_rejected");
    c = connect();
    await c.open;
    c.hello();
    await c.message("push.ready");
    now += 72001;
    c.socket.send(JSON.stringify({ type: "push.renew", data: { v: 1 } }));
    const renewed = await c.message("push.credential");
    assert.equal(renewed.expiresAt - renewed.renewAt, 14400);
    secrets.push(renewed.token);
    registration.token = renewed.token;
    check("receive_renews_after_cloud_session_expiry");
    await repositoryA.run(async (tx) => {
      const row = await tx.read(`device:${deviceId}`);
      await tx.replace(
        {
          ...row,
          revision: row.revision + 1,
          payload: {
            ...row.payload,
            active: false,
            epoch: row.payload.epoch + 1,
          },
        },
        row.revision,
      );
    });
    assert.equal(await timeout(c.closed, "push_revocation_watch"), 4003);
    check("device_revocation_closes_idle_connection");
    assert(
      secrets.every(
        (secret) => !captured.some((line) => secret && line.includes(secret)),
      ),
      "fixture logs cannot contain credentials",
    );
    fs.writeFileSync(
      report,
      JSON.stringify({ ...result, pass: true }, null, 2) + "\n",
    );
    original.log(
      JSON.stringify({ pass: true, checks: result.checks.length, report }),
    );
  }
})()
  .then(cleanup)
  .catch(async (error) => {
    try {
      await cleanup();
    } catch {}
    write("error.log", String(error?.stack ?? error));
    fs.writeFileSync(
      report,
      JSON.stringify(
        {
          ...result,
          pass: false,
          error: String(error?.code ?? error?.name ?? "Error"),
          diagnostic: path.join(work, "error.log"),
        },
        null,
        2,
      ) + "\n",
    );
    original.error("PUSH_NATIVE_FAILED " + String(error?.name ?? "Error"));
    process.exitCode = 1;
  });
