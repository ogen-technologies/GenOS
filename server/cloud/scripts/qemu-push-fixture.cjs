// Disposable Gen-Node/Mongo/Redis peer for the production QEMU Push owner.
// Caller supplies a fresh certificate directory and a verified installed app id.
const fs = require("node:fs"),
  path = require("node:path"),
  http = require("node:http"),
  https = require("node:https"),
  crypto = require("node:crypto"),
  assert = require("node:assert/strict");
const root = path.resolve(__dirname, ".."),
  infraFile = process.argv[2],
  work = path.resolve(process.argv[3] ?? ""),
  port = Number(process.argv[4]),
  application = process.argv[5];
if (
  !infraFile ||
  fs.statSync(infraFile).mode & 0o077 ||
  !fs.statSync(work).isDirectory() ||
  !Number.isInteger(port) ||
  port < 1 ||
  port > 65535 ||
  !/^[a-f0-9]{64}$/.test(application ?? "") ||
  /^0{62}/.test(application)
)
  throw Error("push_fixture_arguments");
const infra = JSON.parse(fs.readFileSync(infraFile, "utf8"));
if (infra.env.MONGO_CLOUD_HOST !== "127.0.0.1")
  throw Error("push_fixture_loopback_required");
const original = { log: console.log, warn: console.warn, error: console.error },
  logs = [];
for (const k of Object.keys(original))
  console[k] = (...args) => logs.push(args.map((v) => String(v)).join(" "));
const write = (name, value) => {
  const file = path.join(work, name);
  fs.writeFileSync(file, value, { mode: 0o600, flag: "wx" });
  return file;
};
let Gen,
  edge,
  transport,
  vault,
  stopped = false;
const stop = async () => {
  if (stopped) return;
  stopped = true;
  await transport?.stop();
  if (edge) {
    edge.closeAllConnections();
    await new Promise((r) => edge.close(r));
  }
  await Gen?.shutdown("disposable_push_fixture");
  vault?.destroy();
};
(async () => {
  const probe = http.createServer();
  await new Promise((r) => probe.listen(0, "127.0.0.1", r));
  const internalPort = probe.address().port;
  await new Promise((r) => probe.close(r));
  const base = `http://127.0.0.1:${internalPort}`,
    audience = `https://cloud.ogen.test:${port}`,
    suffix = crypto.randomBytes(8).toString("hex");
  const cypher = await import("@ogen-technologies/gen-cypher/wasm");
  await cypher.initGenCypherWasm({
    moduleOrPath: fs.readFileSync(
      require.resolve("@ogen-technologies/gen-cypher/wasm/gen_cypher_wasm_bg.wasm"),
    ),
  });
  vault = new cypher.GenCypherVaultWasm();
  const producer = vault.generate(cypher.MaterialUsage.MlDsa65Private),
    producerPublic = Buffer.from(
      vault.publicKey(producer, cypher.MaterialUsage.MlDsa65Private),
    );
  const producerFile = write(
    "push-producers.json",
    JSON.stringify([
      { application, publicKey: producerPublic.toString("base64") },
    ]),
  );
  Object.assign(process.env, infra.env, {
    NODE_ENV: "development",
    PWD: work,
    PORT: String(internalPort),
    CLOUD_PUBLIC_URL: audience,
    CLOUD_REGISTRATION_MODE: "device-key",
    CLOUD_PUSH_PUBLISHERS_FILE: producerFile,
    GEN_NODE_INSTANCE_KEY: "cloud-push-qemu-" + suffix,
    MONGO_CORE_NAME: "ogen_push_qemu_control_" + suffix,
    MONGO_CLOUD_NAME: "ogen_push_qemu_data_" + suffix,
    GEN_NODE_STATE_KEY: crypto.randomBytes(32).toString("hex"),
  });
  write(
    "tsconfig.json",
    JSON.stringify({ compilerOptions: { outDir: "dist" } }),
  );
  write(
    "gen-config.js",
    `const c=require(${JSON.stringify(path.join(root, "gen-config.js"))});c.GEN_NODE={...c.GEN_NODE,registryDriven:false,localStatePath:${JSON.stringify(path.join(work, "node-state.json"))},publicBaseUrl:${JSON.stringify(base)},allowLoopbackPublicBaseUrl:true,allowInsecureHttpPublicBaseUrl:true,integrity:{mode:'observe'},compatibility:{mode:'observe'}};module.exports=c;`,
  );
  process.chdir(work);
  Gen = require("@ogen-technologies/gen-node").default;
  Gen.setNamespace("@ogen-os/cloud");
  Gen.utils.requireDotEnv();
  const config = require(path.join(work, "gen-config.js")),
    modules = {};
  for (const name of ["identity", "wallet", "push"])
    modules[name] = require(
      path.join(root, "dist/src/core", name, name + ".module.js"),
    ).default;
  modules.applications =
    require("@ogen-technologies/gen-node/applications").ApplicationsModule;
  await Gen.init({
    basePath: path.relative(work, path.join(root, "dist")),
    behavior: Gen.SERVER_TYPES.MONOLITH,
    port: String(internalPort),
    trustProxy: "loopback",
    security: {
      hideConsoleDatas: true,
      dev: { bypassUnknownMiddlewares: false },
    },
    engines: { router: Gen.ROUTER_TYPES.EXPRESS },
    databases: {
      gen_core: require(path.join(root, "dist/src/databases/gen_core.db.js"))
        .default,
      cloud: require(path.join(root, "dist/src/databases/cloud.db.js")).default,
    },
    modules,
    redis: {
      security: require(path.join(root, "dist/src/redis/security.js")).default,
    },
    sockets: {},
    node: config.GEN_NODE,
    admin: config.GEN_ADMIN,
    applications: config.GEN_APPLICATIONS,
    roles: config.GEN_ROLES,
  });
  assert.equal(
    (await fetch(base + "/_gen-node/ready")).status,
    200,
    "native dependency readiness",
  );
  const { digest, stable } = require(
    path.join(root, "dist/src/services/validation.js"),
  );
  const control = crypto.randomBytes(32).toString("hex");
  // Test-only transport boundaries. These counters never retain a request,
  // header, address, token, payload or close reason.
  const counters = {
    tcpAccepted: 0,
    tcpOpen: 0,
    tlsSecure: 0,
    tlsErrors: 0,
    httpRequests: 0,
    upgradeReceived: 0,
    wsAuthStarted: 0,
    wsAuthorized: 0,
    wsRejected: 0,
    hellos: 0,
    creditedHellos: 0,
    wsSendCalls: 0,
    wsSendErrors: 0,
    closeCodes: {
      1000: 0,
      1001: 0,
      1003: 0,
      1006: 0,
      1008: 0,
      1011: 0,
      1012: 0,
      1013: 0,
      4003: 0,
      4004: 0,
      other: 0,
    },
  };
  const pushService = Gen.node.push.service,
    authenticateSocket = pushService.authenticateSocket,
    receive = pushService.receive;
  pushService.authenticateSocket = async (request, socket) => {
    counters.wsAuthStarted++;
    const send = socket.send;
    socket.send = (...args) => {
      counters.wsSendCalls++;
      try {
        return send.apply(socket, args);
      } catch (error) {
        counters.wsSendErrors++;
        throw error;
      }
    };
    socket.once("close", (code) => {
      const key = Object.hasOwn(counters.closeCodes, code) ? code : "other";
      counters.closeCodes[key]++;
    });
    try {
      const accepted = await authenticateSocket.call(
        pushService,
        request,
        socket,
      );
      if (accepted) counters.wsAuthorized++;
      else counters.wsRejected++;
      return accepted;
    } catch (error) {
      counters.wsRejected++;
      throw error;
    }
  };
  pushService.receive = (socket, type, input) => {
    if (type === "push.hello") {
      counters.hellos++;
      if (input?.credit === 1) counters.creditedHellos++;
    }
    return receive.call(pushService, socket, type, input);
  };
  let sourceSequence = 1000n;
  const publication = async () => {
    // This is test-owned lookup of registered public material, not a business
    // bypass: the actual write still authenticates a signed approved producer.
    const native = Gen.node.push.service.repository.native;
    const receiver = await native
      .findOne({
        kind: "push-receiver",
        "payload.active": true,
        "payload.subscriptions.application": application,
      })
      .sort({ updatedAt: -1 })
      .lean()
      .maxTimeMS(5000)
      .exec();
    if (!receiver) throw Error("push_receiver_not_registered");
    const binding = receiver.payload,
      subscription = binding.subscriptions.find(
        (s) => s.application === application,
      );
    if (!subscription) throw Error("push_channel_not_subscribed");
    const publicKey = Buffer.from(binding.publicKey, "base64"),
      scope = Buffer.from(binding.scope, "hex"),
      deliveryId = crypto.randomBytes(32).toString("hex"),
      sequence = String(++sourceSequence);
    const title = Buffer.from("QEMU private push title"),
      body = Buffer.from("QEMU private push body"),
      clear = Buffer.alloc(26 + title.length + body.length);
    clear.write("OGNP");
    clear[4] = 2;
    clear[5] = 4;
    clear.writeUInt16LE(subscription.channel, 6);
    clear.writeBigUInt64LE(BigInt(subscription.generation), 8);
    clear.writeBigUInt64LE(BigInt(sequence), 16);
    clear[24] = title.length;
    clear[25] = body.length;
    title.copy(clear, 26);
    body.copy(clear, 26 + title.length);
    const kem = vault.encapsulate(publicKey),
      header = Buffer.alloc(80);
    header.write("OGSR");
    header[4] = 1;
    scope.copy(header, 8);
    Buffer.from(binding.keyId, "hex").copy(header, 40);
    header.writeUInt32LE(clear.length, 72);
    header.writeUInt32LE(1088, 76);
    const aad = Buffer.concat([
        Buffer.from("ogen.receipt.mlkem.xgen.v1"),
        scope,
        Buffer.from(deliveryId, "hex"),
        header,
      ]),
      key = vault.hkdfSha3_512(
        [kem.secret],
        scope,
        aad,
        cypher.MaterialUsage.XgenK512,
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
      receiverId: binding.receiverId,
      application,
      channel: subscription.channel,
      generation: subscription.generation,
      publisherSequence: sequence,
      deliveryId,
      expiresAt: Math.floor(Date.now() / 1000) + 86400,
      keyId: binding.keyId,
    };
    const signed = Buffer.from(
      stable({
        purpose: "ogen.push.publish.v1",
        ...metadata,
        sealedDigest: digest(Buffer.from(sealed, "base64")),
      }),
    );
    return Gen.node.push.service.publishEnvelope({
      ...metadata,
      sealed,
      signature: Buffer.from(
        vault.sign(producer, signed, Buffer.from("ogen.push.publish.v1")),
      ).toString("base64"),
    });
  };
  edge = https.createServer(
    {
      key: fs.readFileSync(path.join(work, "server.key")),
      cert: fs.readFileSync(path.join(work, "server.pem")),
      minVersion: "TLSv1.3",
      maxVersion: "TLSv1.3",
      ecdhCurve: "prime256v1",
      ciphers: "TLS_AES_128_GCM_SHA256",
    },
    (request, response) => {
      counters.httpRequests++;
      if (request.url === "/fixture/publish") {
        if (
          request.method !== "POST" ||
          request.headers["x-fixture"] !== control
        ) {
          response.writeHead(403).end();
          return;
        }
        request.resume();
        void publication().then(
          (result) => {
            const body = JSON.stringify({
              committed: true,
              sequence: result.sequence,
            });
            response
              .writeHead(200, {
                "content-type": "application/json",
                "content-length": Buffer.byteLength(body),
              })
              .end(body);
          },
          () => response.writeHead(409).end(),
        );
        return;
      }
      if (request.url === "/fixture/state") {
        if (request.headers["x-fixture"] !== control) {
          response.writeHead(403).end();
          return;
        }
        void (async () => {
          const native = Gen.node.push.service.repository.native;
          const receivers = await native
            .countDocuments({ kind: "push-receiver", "payload.active": true })
            .maxTimeMS(5000)
            .exec();
          const queued = await native
            .countDocuments({ kind: "push-event", "payload.active": true })
            .maxTimeMS(5000)
            .exec();
          const acknowledged = await native
            .countDocuments({ kind: "push-event", "payload.active": false })
            .maxTimeMS(5000)
            .exec();
          const body = JSON.stringify({
            receivers,
            queued,
            acknowledged,
            transport: counters,
          });
          response
            .writeHead(200, {
              "content-type": "application/json",
              "content-length": Buffer.byteLength(body),
            })
            .end(body);
        })().catch(() => response.writeHead(503).end());
        return;
      }
      const forwarded = http.request(
        base + request.url,
        {
          method: request.method,
          headers: { ...request.headers, "x-forwarded-proto": "https" },
        },
        (incoming) => {
          response.writeHead(incoming.statusCode, incoming.headers);
          incoming.pipe(response);
        },
      );
      forwarded.on("error", () => response.destroy());
      request.pipe(forwarded);
    },
  );
  edge.on("connection", (socket) => {
    counters.tcpAccepted++;
    counters.tcpOpen++;
    socket.once("close", () => counters.tcpOpen--);
  });
  edge.on("secureConnection", () => counters.tlsSecure++);
  edge.on("tlsClientError", () => counters.tlsErrors++);
  edge.on("upgrade", () => counters.upgradeReceived++);
  transport = require(
    path.join(root, "dist/src/sockets/push/index.js"),
  ).createPushSocket();
  assert.equal(transport.name, "push", "native transport name");
  transport.start({ gen: Gen.node, http: edge });
  // Exclude our own counting listener: the public factory must attach its
  // actual native upgrade listener to this TLS edge as well.
  assert(edge.listenerCount("upgrade") > 1, "native upgrade listener attached");
  await new Promise((r) => edge.listen(port, "127.0.0.1", r));
  write(
    "push-control.json",
    JSON.stringify({
      schema: 1,
      audience,
      port,
      controlToken: control,
      publish: `https://127.0.0.1:${port}/fixture/publish`,
      state: `https://127.0.0.1:${port}/fixture/state`,
      host: "cloud.ogen.test",
      ca: path.join(work, "ca.der"),
    }),
  );
  original.log("CLOUD_PUSH_NATIVE_READY");
  await new Promise((resolve) => {
    process.once("SIGTERM", resolve);
    process.once("SIGINT", resolve);
  });
})()
  .then(stop)
  .catch(async (error) => {
    write("push-error.log", String(error?.stack ?? error));
    original.error(
      "CLOUD_PUSH_NATIVE_FAILED " +
        String(error?.code ?? error?.name ?? "Error"),
    );
    process.exitCode = 1;
    try {
      await stop();
    } catch {}
  });
