// Real published Gen-Node + consumer modules, native TOTP, Mongo/Redis and browser.
// Only disposable databases/configuration are used; no production admission claim.
const fs = require("node:fs"),
  os = require("node:os"),
  path = require("node:path"),
  http = require("node:http"),
  crypto = require("node:crypto"),
  { spawnSync } = require("node:child_process"),
  assert = require("node:assert/strict");
const storeRoot = path.resolve(__dirname, ".."),
  repo = path.resolve(storeRoot, "../..");
const infra = JSON.parse(fs.readFileSync(process.argv[2], "utf8"));
const { chromium } = require(process.argv[3]);
const work = fs.mkdtempSync(path.join(os.tmpdir(), "ogen-store-native-"));
fs.chmodSync(work, 0o700);
const secrets = [];
let Gen, browser, report, error;
const ownedDatabasesRemoved = [],
  cleanupFailures = [];
const write = (name, data) => {
  const file = path.join(work, name);
  fs.mkdirSync(path.dirname(file), { recursive: true, mode: 0o700 });
  fs.writeFileSync(file, data, { mode: 0o600, flag: "wx" });
  return file;
};
const logs = [];
const original = { log: console.log, warn: console.warn, error: console.error };
for (const key of ["log", "warn", "error"])
  console[key] = (...args) =>
    logs.push(
      args
        .map((v) => (typeof v === "string" ? v : JSON.stringify(v)))
        .join(" "),
    );
function command(args) {
  const p = spawnSync(path.join(repo, "target/debug/gen-app-tool"), args, {
    encoding: "utf8",
  });
  if (p.status !== 0) throw Error("Rust fixture tool failed: " + args[0]);
}
function elf(machine) {
  const b = Buffer.alloc(8192);
  Buffer.from([127, 69, 76, 70, 2, 1, 1]).copy(b);
  b.writeUInt16LE(2, 16);
  b.writeUInt16LE(machine, 18);
  b.writeUInt32LE(1, 20);
  b.writeBigUInt64LE(0x50000000n, 24);
  b.writeBigUInt64LE(64n, 32);
  b.writeUInt16LE(64, 52);
  b.writeUInt16LE(56, 54);
  b.writeUInt16LE(1, 56);
  b.writeUInt32LE(1, 64);
  b.writeUInt32LE(5, 68);
  for (const [at, n] of [
    [72, 4096n],
    [80, 0x50000000n],
    [88, 0x50000000n],
    [96, 4096n],
    [104, 4096n],
    [112, 4096n],
  ])
    b.writeBigUInt64LE(n, at);
  return b;
}
function totp(secret) {
  const alphabet = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
  let bits = 0,
    value = 0;
  const out = [];
  for (const c of secret) {
    value = (value << 5) | alphabet.indexOf(c);
    bits += 5;
    if (bits >= 8) {
      bits -= 8;
      out.push((value >> bits) & 255);
    }
  }
  const counter = Buffer.alloc(8);
  counter.writeBigUInt64BE(BigInt(Math.floor(Date.now() / 30000)));
  const mac = crypto
    .createHmac("sha1", Buffer.from(out))
    .update(counter)
    .digest();
  const at = mac[19] & 15;
  return ((mac.readUInt32BE(at) & 0x7fffffff) % 1000000)
    .toString()
    .padStart(6, "0");
}
(async () => {
  const tmp = http.createServer();
  await new Promise((resolve) => tmp.listen(0, "127.0.0.1", resolve));
  const port = tmp.address().port;
  await new Promise((resolve) => tmp.close(resolve));
  const origin = `http://127.0.0.1:${port}`;
  Object.assign(process.env, infra.env, {
    NODE_ENV: "development",
    PORT: String(port),
    PWD: work,
    STORE_PUBLIC_URL: origin,
    STORE_OBJECTS_DIR: path.join(work, "objects"),
    OGEN_CONTRACT_VALIDATOR: path.join(repo, "target/debug/gen-app-tool"),
    GEN_NODE_INSTANCE_KEY:
      "store-native-" + crypto.randomBytes(6).toString("hex"),
    MONGO_CORE_NAME:
      "ogen_store_native_control_" + crypto.randomBytes(6).toString("hex"),
    MONGO_STORE_NAME:
      "ogen_store_native_data_" + crypto.randomBytes(6).toString("hex"),
  });
  for (const name of [
    "GEN_ADMIN_SETUP_TOKEN",
    "GEN_ADMIN_MFA_ENROLLMENT_TOKEN",
    "GEN_NODE_STATE_KEY",
  ]) {
    process.env[name] = crypto.randomBytes(32).toString("hex");
    secrets.push(process.env[name]);
  }
  process.env.STORE_KEY_FILE = write("store.key", crypto.randomBytes(64));
  write(
    "tsconfig.json",
    JSON.stringify({ compilerOptions: { outDir: "dist" } }),
  );
  write(
    "gen-config.js",
    `const c=require(${JSON.stringify(path.join(storeRoot, "gen-config.js"))});c.GEN_NODE={...c.GEN_NODE,registryDriven:false,localStatePath:${JSON.stringify(path.join(work, "node-state.json"))},publicBaseUrl:${JSON.stringify(origin)},allowLoopbackPublicBaseUrl:true,allowInsecureHttpPublicBaseUrl:true,integrity:{mode:'observe'},compatibility:{mode:'observe'}};c.GEN_ADMIN={...c.GEN_ADMIN,auth:{...c.GEN_ADMIN.auth,mfa:{...c.GEN_ADMIN.auth.mfa,window:0}}};module.exports=c;`,
  );
  process.chdir(work);
  Gen = require("@ogen-technologies/gen-node").default;
  Gen.setNamespace("@ogen-os/store");
  Gen.utils.requireDotEnv();
  const config = require(path.join(work, "gen-config.js"));
  const modules = {};
  for (const name of [
    "catalog",
    "legacy",
    "publishers",
    "reviews",
    "system",
    "publishing",
  ])
    modules[name] = require(
      path.join(storeRoot, "dist/src/core", name, name + ".module.js"),
    ).default;
  modules.applications =
    require("@ogen-technologies/gen-node/applications").ApplicationsModule;
  modules.roles = require("@ogen-technologies/gen-node/roles").RolesModule;
  const ownedDatabases = {
    gen_core: process.env.MONGO_CORE_NAME,
    store: process.env.MONGO_STORE_NAME,
  };
  Gen.registerShutdownHook(async () => {
    const { defineModel } = require("@ogen-technologies/gen-node/model");
    const definition = defineModel({
      name: "FixtureCleanup",
      collection: "fixture_cleanup",
      fields: { marker: { type: "string" } },
      admin: { read: false, write: false },
    });
    for (const [key, name] of Object.entries(ownedDatabases)) {
      try {
        assert(/^ogen_store_native_(control|data)_[a-f0-9]{12}$/.test(name));
        const database = Gen.databases[key];
        if (!database) continue;
        const model = database.createModel("FixtureCleanup", definition);
        assert.equal(model.db.name, name);
        await model.db.dropDatabase();
        ownedDatabasesRemoved.push(name);
      } catch {
        cleanupFailures.push(key);
      }
    }
  });
  const databases = {
    gen_core: require(path.join(storeRoot, "dist/src/databases/gen_core.db.js"))
      .default,
    store: require(path.join(storeRoot, "dist/src/databases/store.db.js"))
      .default,
  };
  await Gen.init({
    basePath: path.relative(work, path.join(storeRoot, "dist")),
    behavior: Gen.SERVER_TYPES.MONOLITH,
    port: String(port),
    trustProxy: "loopback",
    security: {
      hideConsoleDatas: true,
      dev: { bypassUnknownMiddlewares: false },
    },
    engines: { router: Gen.ROUTER_TYPES.EXPRESS },
    databases,
    modules,
    redis: {
      security: require(path.join(storeRoot, "dist/src/redis/security.js"))
        .default,
    },
    sockets: {},
    node: config.GEN_NODE,
    admin: config.GEN_ADMIN,
    applications: config.GEN_APPLICATIONS,
    roles: config.GEN_ROLES,
  });
  const readiness = await fetch(origin + "/_gen-node/ready");
  assert.equal(readiness.status, 200, "standalone dependencies must be ready");
  browser = await chromium.launch({
    headless: true,
    executablePath: process.argv[4],
    args: ["--no-sandbox"],
  });
  const context = await browser.newContext();
  const page = await context.newPage();
  await page.goto(origin + "/_gen-admin/auth/login");
  await page.waitForURL(/state=/);
  const state = new URL(page.url()).searchParams.get("state");
  assert(state);
  const api = async (url, body, app = "ogen-store-admin-v1") =>
    page.evaluate(
      async ({ url, body, app }) => {
        const r = await fetch(url, {
          method: "POST",
          credentials: "same-origin",
          headers: { "content-type": "application/json", "x-app": app },
          body: JSON.stringify(body),
        });
        return { status: r.status, body: await r.json() };
      },
      { url, body, app },
    );
  const account = "reviewer@example.test",
    password = "Native-Fixture!" + crypto.randomBytes(16).toString("hex");
  secrets.push(password);
  const identifier = await api("/_gen-admin/auth/identifier", {
    identifier: account,
    state,
  });
  assert.equal(identifier.status, 200);
  const registration = await api(
    "/_gen-admin/auth/default/registration/request",
    {
      payload: identifier.body.payload,
      password,
      setupToken: process.env.GEN_ADMIN_SETUP_TOKEN,
      state,
      nickname: "Reviewer fixture",
    },
  );
  assert.equal(registration.status, 200);
  assert(registration.body.mfaEnrollmentRequired);
  const enrollment = registration.body.enrollment;
  secrets.push(enrollment.secret, enrollment.payload);
  const before = await api("/reviews/session", {}, "ogen-store-reviewer-v1");
  assert.equal(before.status, 401);
  const proof = totp(enrollment.secret);
  const loginBody = {
    payload: registration.body.payload,
    password,
    mfaProof: proof,
    mfaEnrollmentPayload: enrollment.payload,
    state,
  };
  const login = await api("/_gen-admin/auth/default/login", loginBody);
  assert.equal(login.status, 200);
  assert.equal(login.body.success, true);
  const replay = await api("/_gen-admin/auth/default/login", loginBody);
  assert.equal(replay.status, 401);
  await page.goto(origin + "/store-review/");
  await page.waitForFunction(() =>
    document.querySelector("#identity").textContent.includes("Administrateur"),
  );
  const session = await api("/reviews/session", {}, "ogen-store-reviewer-v1");
  assert.equal(session.status, 200);
  const sessionData = session.body.data ?? session.body;
  assert(sessionData.canApprove);
  const publisher = path.join(work, "publisher.sealed"),
    recovery = path.join(work, "publisher.key");
  command(["keygen", publisher, recovery]);
  const packages = [];
  for (const [architecture, machine] of [
    ["aarch64", 183],
    ["x86_64", 62],
  ]) {
    const manifest = {
      bundle: "org.example.native-review",
      name: "Native review fixture",
      description: "Disposable",
      version: 1,
      abi: 5,
      permissions: [],
      dataSchema: 1,
      iconColor: 0,
      fields: [],
      target: {
        architecture,
        surfaces: ["compact", "windowed"],
        viewport: {
          minWidth: 240,
          minHeight: 220,
          maxWidth: 1600,
          maxHeight: 1200,
        },
        requiredInputs: [],
      },
    };
    const m = write(architecture + ".json", JSON.stringify(manifest)),
      e = write(architecture + ".elf", elf(machine)),
      out = path.join(work, architecture + ".ogenapp");
    command(["pack", m, e, publisher, recovery, out]);
    packages.push(fs.readFileSync(out));
  }
  const services = require(
    path.join(storeRoot, "dist/src/services/index.js"),
  ).getStoreServices();
  const verified = await services.crypto.verify(packages[0]);
  // Seed only the input to the new reviewer UI in this owned scratch database.
  // Cloud ownership/proof/grants have their separate native HTTP evidence.
  await Gen.node.publishers.service.repository.create({
    fingerprint: verified.publisher,
    publicKey: verified.publicKey,
    label: "Native pending publisher",
    ownerAccount: "41".repeat(32),
    ownerKeyId: "42".repeat(32),
    ownerKeyVersion: 1,
    enabled: false,
    approvalState: "pending",
  });
  await page.getByRole("button", { name: "Vérifier la connexion" }).click();
  await page
    .getByRole("button", { name: "Native pending publisher", exact: true })
    .click();
  await page.locator("#publisher-confirm").fill("ff".repeat(32));
  assert(await page.locator("#publisher-approve").isDisabled());
  await page.locator("#publisher-confirm").fill(verified.publisher);
  await page.locator("#publisher-approve").click();
  await page.getByText("Aucun éditeur en attente.", { exact: true }).waitFor();
  assert.equal(
    (
      await Gen.node.publishers.service.repository.findOne({
        fingerprint: verified.publisher,
      })
    ).approvalState,
    "approved",
  );
  const approved = await api(
    "/publishers/approve",
    { publicKey: verified.publicKey, label: "Fixture publisher" },
    "ogen-store-reviewer-v1",
  );
  assert.equal(approved.status, 200);
  const artifacts = [];
  for (const bytes of packages) {
    const r = await api(
      "/catalog/draft",
      { package: bytes.toString("base64") },
      "ogen-store-reviewer-v1",
    );
    assert.equal(r.status, 200);
    artifacts.push((r.body.data ?? r.body).artifact);
  }
  const submission = await api(
    "/reviews/submit",
    { artifacts },
    "ogen-store-reviewer-v1",
  );
  assert.equal(submission.status, 200);
  await page.getByRole("button", { name: "Vérifier la connexion" }).click();
  await page.getByRole("button", { name: "Native review fixture" }).click();
  await page
    .getByLabel("Motif de la décision")
    .fill("Verified real Mongo and signed ISA pair");
  await page.locator("#confirm").check();
  await page.getByRole("button", { name: "Approuver cette version" }).click();
  await page.getByText("Aucune soumission dans cette sélection.").waitFor();
  const detail = await api(
    "/reviews/detail",
    { artifact: artifacts[0] },
    "ogen-store-reviewer-v1",
  );
  assert.equal(detail.status, 200);
  assert.equal((detail.body.data ?? detail.body).state, "approved");
  const wrongOrigin = await fetch(origin + "/reviews/session", {
    method: "POST",
    headers: {
      origin: "https://hostile.test",
      "x-app": "ogen-store-reviewer-v1",
      "content-type": "application/json",
    },
    body: "{}",
  });
  assert.equal(wrongOrigin.status, 403);
  const downloaded = await page.evaluate(
    async ({ artifact }) => {
      const r = await fetch("/catalog/artifact?artifact=" + artifact, {
        headers: { "x-app": "ogen-os-store-v1" },
      });
      return r.status;
    },
    { artifact: artifacts[0] },
  );
  assert.equal(downloaded, 403); // Same-origin GET has no Origin; the native OS sends its explicit context.
  const selected = await fetch(
    origin +
      "/catalog/v1?architecture=x86_64&sceneAbi=5&surface=windowed&width=800&height=600&inputs=6",
    { headers: { Origin: origin, "x-app": "ogen-os-store-v1" } },
  );
  assert.equal(selected.status, 200);
  const catalogue = await selected.json();
  assert.equal(
    (catalogue.data ?? catalogue).items[0].compatibility.architecture,
    "x86_64",
  );
  await page.goto(origin + "/_gen-admin/");
  const factor = await page.evaluate(async () => {
    const r = await fetch("/_gen-admin/auth/totp/status", {
      headers: { "x-app": "ogen-store-admin-v1" },
    });
    return { status: r.status, body: await r.json() };
  });
  assert.equal(factor.status, 200);
  await new Promise((resolve) =>
    setTimeout(resolve, 30100 - (Date.now() % 30000)),
  );
  const revoked = await api("/_gen-admin/auth/totp/revoke", {
    password,
    mfaProof: totp(enrollment.secret),
    factorUid: factor.body.factorUid,
  });
  assert.equal(revoked.status, 200);
  const after = await api("/reviews/session", {}, "ogen-store-reviewer-v1");
  assert.equal(after.status, 401);
  assert.equal(
    (await api("/publishers/pending", {}, "ogen-store-reviewer-v1")).status,
    401,
  );
  assert.equal(
    (
      await api(
        "/publishers/approve",
        { publicKey: verified.publicKey, label: "Revoked session" },
        "ogen-store-reviewer-v1",
      )
    ).status,
    401,
  );
  report = {
    schema: "ogen.store.publisher-reviewer.native.v1",
    passed: true,
    profile: "disposable-standalone-observe",
    genNode: Gen.VERSION,
    checks: [
      "native-enrollment-and-totp",
      "native-pending-publisher-confirmation",
      "native-publisher-approval",
      "publisher-factor-revocation-denied",
      "pending-enrollment-denied",
      "proof-replay-denied",
      "real-consumer-role-contracts",
      "signed-dual-isa-family",
      "browser-approval-mongo-cas",
      "public-native-context-catalogue",
      "foreign-origin-denied",
      "factor-revocation-denies-session",
    ],
    productionAdmission: false,
    directory: work,
  };
})()
  .catch((e) => {
    error = e;
  })
  .finally(async () => {
    await browser?.close();
    if (Gen) await Gen.shutdown("test_complete").catch(() => {});
    if (!error && cleanupFailures.length)
      error = Error("owned_database_cleanup_failed");
    if (report) report.ownedDatabasesRemoved = ownedDatabasesRemoved.length;
    let log = logs.join("\n");
    for (const secret of secrets)
      if (secret) log = log.split(secret).join("[redacted]");
    write("runtime.log", log);
    for (const entry of fs.readdirSync(work))
      if (entry !== "runtime.log")
        fs.rmSync(path.join(work, entry), { recursive: true, force: true });
    for (const key of ["log", "warn", "error"]) console[key] = original[key];
    if (error) {
      console.error(
        "Native reviewer test failed:",
        error.message,
        "Private diagnostics:",
        work,
      );
      process.exitCode = 1;
    } else console.log(JSON.stringify(report));
    process.exit(process.exitCode || 0);
  });
