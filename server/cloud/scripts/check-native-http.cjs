// Real published Gen-Node middleware/controllers + disposable Mongo/Redis.
// This standalone development-observe fixture never admits production code.
const fs = require("node:fs"),
  os = require("node:os"),
  path = require("node:path"),
  http = require("node:http"),
  crypto = require("node:crypto"),
  assert = require("node:assert/strict");
const root = path.resolve(__dirname, ".."),
  file = process.argv[2],
  companionTool = process.argv[3] ? path.resolve(process.argv[3]) : undefined;
if (!file || fs.statSync(file).mode & 0o077)
  throw Error("private_fixture_configuration_required");
const infra = JSON.parse(fs.readFileSync(file, "utf8"));
if (infra.env.MONGO_CLOUD_HOST !== "127.0.0.1")
  throw Error("loopback_fixture_only");
const work = fs.mkdtempSync(path.join(os.tmpdir(), "ogen-cloud-native-"));
fs.chmodSync(work, 0o700);
const logs = [],
  hidden = [],
  output = { log: console.log, warn: console.warn, error: console.error };
for (const k of Object.keys(output))
  console[k] = (...args) =>
    logs.push(
      args
        .map((v) => (typeof v === "string" ? v : JSON.stringify(v)))
        .join(" "),
    );
const write = (name, value) =>
  fs.writeFileSync(path.join(work, name), value, { flag: "wx", mode: 0o600 });
let Gen, vault, report, failure;
const cleanupFailures = [],
  removedDatabases = [];
(async () => {
  const probe = http.createServer();
  await new Promise((r) => probe.listen(0, "127.0.0.1", r));
  const port = probe.address().port;
  await new Promise((r) => probe.close(r));
  let companionPort;
  if (process.argv[3]) {
    const probe = http.createServer();
    await new Promise((r) => probe.listen(0, "127.0.0.1", r));
    companionPort = probe.address().port;
    await new Promise((r) => probe.close(r));
  }
  const base = `http://127.0.0.1:${port}`,
    audience = companionPort
      ? `https://localhost:${companionPort}`
      : "https://cloud.ogen.test",
    suffix = crypto.randomBytes(8).toString("hex");
  const storePair = crypto.generateKeyPairSync("ed25519"),
    storeSecurity = {
      type: "ed25519",
      keyId: "fixture-store",
      privateKey: storePair.privateKey
        .export({ type: "pkcs8", format: "pem" })
        .toString(),
      publicKey: storePair.publicKey
        .export({ type: "spki", format: "pem" })
        .toString(),
    };
  hidden.push(storeSecurity.privateKey);
  Object.assign(process.env, infra.env, {
    NODE_ENV: "development",
    PWD: work,
    PORT: String(port),
    CLOUD_PUBLIC_URL: audience,
    CLOUD_REGISTRATION_MODE: "device-key",
    CLOUD_STORE_PUBLIC_URL: "https://store.ogen.test",
    CLOUD_STORE_CALLERS: JSON.stringify(["ogen-store"]),
    GEN_NODE_INSTANCE_KEY: "cloud-native-" + suffix,
    MONGO_CORE_NAME: "ogen_cloud_native_control_" + suffix,
    MONGO_CLOUD_NAME: "ogen_cloud_native_data_" + suffix,
    GEN_NODE_STATE_KEY: crypto.randomBytes(32).toString("hex"),
  });
  hidden.push(
    process.env.GEN_NODE_STATE_KEY,
    ...Object.values(infra.env).filter((_, i) =>
      Object.keys(infra.env)[i].includes("PASSWORD"),
    ),
  );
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
  for (const name of ["identity", "wallet", "push", "publishing"])
    modules[name] = require(
      path.join(root, "dist/src/core", name, name + ".module.js"),
    ).default;
  modules.applications =
    require("@ogen-technologies/gen-node/applications").ApplicationsModule;
  const owned = {
    cloud: process.env.MONGO_CLOUD_NAME,
    gen_core: process.env.MONGO_CORE_NAME,
  };
  // Registered before module bootstraps: reverse-order shutdown first retires
  // watchers/workers and the registry, then drops only these exact scratch DBs,
  // and finally closes the framework-owned connections. No second driver.
  Gen.registerShutdownHook(async () => {
    const { defineModel } = require("@ogen-technologies/gen-node/model");
    const definition = defineModel({
      name: "FixtureCleanup",
      collection: "fixture_cleanup",
      fields: { marker: { type: "string" } },
      admin: { read: false, write: false },
    });
    for (const [key, name] of Object.entries(owned)) {
      try {
        assert(/^ogen_cloud_native_(control|data)_[a-f0-9]{16}$/.test(name));
        const database = Gen.databases[key];
        if (!database) continue;
        const native = database.createModel("FixtureCleanup", definition);
        assert.equal(
          native.db.name,
          name,
          "only this process's scratch database may be dropped",
        );
        await native.db.dropDatabase();
        removedDatabases.push(key);
      } catch {
        cleanupFailures.push(key);
      }
    }
  });
  await Gen.init({
    basePath: path.relative(work, path.join(root, "dist")),
    behavior: Gen.SERVER_TYPES.MONOLITH,
    port: String(port),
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
    node: {
      ...config.GEN_NODE,
      accessPolicies: {
        mode: "strict",
        policies: [
          {
            key: "fixture-store-publishing",
            sourceKey: "ogen-store",
            targetKey: "ogen-cloud",
            effect: "allow",
            enabled: true,
            operations: [
              {
                type: "endpoint",
                method: "POST",
                path: "/publishing/introspect",
                endpointKey: "publisherIntrospect",
              },
              {
                type: "endpoint",
                method: "POST",
                path: "/publishing/admit",
                endpointKey: "publisherAdmit",
              },
            ],
          },
        ],
      },
    },
    microservices: {
      "ogen-store": {
        baseUrl: base,
        incoming: {
          enabled: true,
          security: {
            type: "ed25519",
            keyId: storeSecurity.keyId,
            publicKey: storeSecurity.publicKey,
          },
        },
      },
    },
    admin: config.GEN_ADMIN,
    applications: config.GEN_APPLICATIONS,
    roles: config.GEN_ROLES,
  });
  assert.equal(
    (await fetch(base + "/_gen-node/ready")).status,
    200,
    "disposable runtime readiness",
  );
  const cypher = await import("@ogen-technologies/gen-cypher/wasm");
  await cypher.initGenCypherWasm({
    moduleOrPath: fs.readFileSync(
      require.resolve("@ogen-technologies/gen-cypher/wasm/gen_cypher_wasm_bg.wasm"),
    ),
  });
  vault = new cypher.GenCypherVaultWasm();
  const signing = vault.generate(cypher.MaterialUsage.MlDsa65Private),
    publicKey = Buffer.from(
      vault.publicKey(signing, cypher.MaterialUsage.MlDsa65Private),
    ).toString("base64"),
    deviceId = crypto
      .createHash("sha3-256")
      .update(Buffer.from(publicKey, "base64"))
      .digest("hex"),
    address = "http_" + suffix + "@ogen-technologies.com",
    operationId = crypto.randomBytes(32).toString("hex");
  const api = async (route, body, token, context = true, origin = audience) => {
    const headers = {
      "content-type": "application/json",
      "x-forwarded-proto": "https",
    };
    if (context)
      Object.assign(headers, { "x-app": "ogen-os-cloud-v1", origin });
    if (token) headers.authorization = "Bearer " + token;
    const response = await fetch(base + route, {
      method: body === undefined ? "GET" : "POST",
      headers,
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    const bytes = await response.text();
    let value;
    try {
      value = JSON.parse(bytes);
    } catch {
      throw Error("json_response_required_" + route + "_" + response.status);
    }
    if (value.data?.sessionToken) hidden.push(value.data.sessionToken);
    return { response, value: value.data ?? value };
  };
  const request = {
    purpose: "register",
    address,
    operationId,
    deviceId,
    publicKey,
  };
  assert.equal(
    (await api("/identity/challenge", request, undefined, false)).response
      .status,
    403,
  );
  assert.equal(
    (
      await api(
        "/identity/challenge",
        request,
        undefined,
        true,
        "https://foreign.ogen.test",
      )
    ).response.status,
    403,
  );
  const challenge = await api("/identity/challenge", request);
  assert.equal(challenge.response.status, 200);
  const signature = Buffer.from(
    vault.sign(
      signing,
      Buffer.from(challenge.value.message, "base64"),
      Buffer.from("ogen.cloud.authentication.v1"),
    ),
  ).toString("base64");
  const complete = await api("/identity/complete", {
    challengeId: challenge.value.challengeId,
    signature,
  });
  assert.equal(complete.response.status, 200);
  const token = complete.value.sessionToken;
  assert.equal(typeof token, "string");
  hidden.push(token);
  assert.equal(
    (
      await api("/identity/complete", {
        challengeId: challenge.value.challengeId,
        signature,
      })
    ).response.status,
    401,
  );
  assert.equal((await api("/wallet/keys")).response.status, 401);
  const receiver = vault.generate(cypher.MaterialUsage.MlKem768Private),
    receivingPublic = Buffer.from(
      vault.publicKey(receiver, cypher.MaterialUsage.MlKem768Private),
    ).toString("base64"),
    { portableFixture } = require(
      path.join(root, "dist/tests/support/portable.js"),
    ),
    portable = portableFixture(
      { vault, crypto: cypher, material: signing, publicKey },
      complete.value.accountId,
      "3".repeat(64),
      [{ id: deviceId, publicKey: receivingPublic }],
    );
  const body = {
    operationId: "4".repeat(64),
    expectedRevision: 0,
    mode: "create",
    envelope: portable.encoded,
    label: "Native HTTP fixture",
    notBefore: 0,
    expiresAt: 0,
    receivingPublic,
  };
  const created = await api("/wallet/portable", body, token);
  assert.equal(created.response.status, 200);
  assert.equal(created.value.revision, 1);
  const repeated = await api("/wallet/portable", body, token);
  assert.equal(repeated.response.status, 200);
  assert.equal(repeated.value.revision, 1);
  const page = await api("/wallet/keys", undefined, token);
  assert.equal(page.response.status, 200);
  assert.equal(page.value.items.length, 1);
  assert.equal(page.value.items[0].materialVersion, 1);
  const devices = await api("/identity/devices/page", {}, token);
  assert.equal(devices.response.status, 200);
  assert.equal(devices.value.items[0].current, true);
  const pairing = await require("./pairing-fixture.cjs")({
    root,
    audience,
    api,
    vault,
    cypher,
    signing,
    publicKey,
    deviceId,
    address,
    token,
    accountId: complete.value.accountId,
    receivingPublic,
    deviceEpoch: complete.value.deviceEpoch,
    hidden,
  });
  const publishing = await require("./publishing-fixture.cjs")({
    root,
    api,
    vault,
    cypher,
    signing,
    publicKey,
    deviceId,
    token,
    accountId: complete.value.accountId,
    hidden,
    receivingPublic,
    base,
    storeSecurity,
  });
  assert.equal((await api("/identity/logout", {}, token)).response.status, 200);
  assert.equal(
    (await api("/wallet/keys", undefined, token)).response.status,
    401,
  );
  let companion;
  if (companionPort)
    companion = await require("./companion-fixture.cjs")({
      root,
      work,
      base,
      audience,
      port: companionPort,
      tool: companionTool,
      hidden,
      logs,
    });
  report = {
    schema: "ogen.cloud.native-http.v2",
    passed: true,
    framework: Gen.VERSION,
    profile: "disposable-standalone-observe",
    productionAdmission: false,
    checks: [
      "real-preload-origin-context",
      "foreign-origin-denied",
      "missing-context-denied",
      "ml-dsa-registration",
      "proof-replay-denied",
      "real-bearer-controller",
      "portable-put-idempotence",
      "device-metadata",
      "logout-denies-bearer",
    ],
    directory: work,
    companion,
    pairing,
    publishing,
  };
})()
  .catch((error) => {
    failure = error;
  })
  .finally(async () => {
    vault?.destroy();
    if (Gen) await Gen.shutdown("test_complete").catch(() => {});
    if (!failure && cleanupFailures.length)
      failure = new Error("owned_database_cleanup_failed");
    if (report) report.ownedDatabasesRemoved = removedDatabases.length;
    let text = logs.join("\n");
    for (const secret of hidden)
      if (secret) text = text.split(secret).join("[redacted]");
    write("runtime.log", text);
    // Keep redacted diagnostics only, never the generated dummy secrets,
    // service identity, certificates' private keys or encrypted test profiles.
    for (const entry of fs.readdirSync(work))
      if (!["runtime.log", "companion-progress.log"].includes(entry))
        fs.rmSync(path.join(work, entry), { recursive: true, force: true });
    for (const key of Object.keys(output)) console[key] = output[key];
    if (failure) {
      console.error(
        "Native Cloud HTTP failed:",
        failure.message,
        "Private diagnostics:",
        work,
      );
      process.exitCode = 1;
    } else console.log(JSON.stringify(report));
    process.exit(process.exitCode || 0);
  });
