// Scratch HTTPS edge for the actual Rust companion against the already running
// Gen-Node/Mongo controllers. No service, data, CA or account is deployed.
const fs = require("node:fs"),
  path = require("node:path"),
  https = require("node:https"),
  http = require("node:http"),
  { spawn, spawnSync } = require("node:child_process"),
  assert = require("node:assert/strict"),
  crypto = require("node:crypto");
module.exports = async ({ work, base, audience, port, tool, hidden, logs }) => {
  const file = (name) => path.join(work, name),
    write = (name, value) => {
      fs.writeFileSync(file(name), value, { mode: 0o600, flag: "wx" });
      return file(name);
    };
  const tls = spawnSync(
    "/usr/bin/openssl",
    [
      "req",
      "-x509",
      "-newkey",
      "ec",
      "-pkeyopt",
      "ec_paramgen_curve:prime256v1",
      "-nodes",
      "-keyout",
      file("companion.key"),
      "-out",
      file("companion.pem"),
      "-days",
      "1",
      "-subj",
      "/CN=localhost",
      "-addext",
      "subjectAltName=DNS:localhost",
      "-addext",
      "basicConstraints=critical,CA:TRUE",
      "-addext",
      "keyUsage=critical,digitalSignature,keyCertSign",
      "-addext",
      "extendedKeyUsage=serverAuth",
    ],
    { stdio: "ignore" },
  );
  assert.equal(tls.status, 0, "fixture certificate");
  fs.chmodSync(file("companion.key"), 0o600);
  let dropWrite = false,
    dropEnrollment = false,
    forwardedRequests = 0;
  const proxy = https.createServer(
    {
      key: fs.readFileSync(file("companion.key")),
      cert: fs.readFileSync(file("companion.pem")),
      minVersion: "TLSv1.3",
      maxVersion: "TLSv1.3",
    },
    (request, response) => {
      forwardedRequests++;
      const forwarded = http.request(
        base + request.url,
        {
          method: request.method,
          headers: { ...request.headers, "x-forwarded-proto": "https" },
        },
        (incoming) => {
          if (
            ((dropWrite && request.url === "/wallet/portable") ||
              (dropEnrollment &&
                request.url === "/identity/enrollment/complete")) &&
            incoming.statusCode === 200
          ) {
            dropWrite = false;
            dropEnrollment = false;
            incoming.resume();
            incoming.on("end", () => response.destroy());
            return;
          }
          response.writeHead(incoming.statusCode, incoming.headers);
          incoming.pipe(response);
        },
      );
      forwarded.on("error", () => response.destroy());
      request.pipe(forwarded);
    },
  );
  await new Promise((r) => proxy.listen(port, "127.0.0.1", r));
  async function run(args, password, success = true) {
    fs.appendFileSync(
      file("companion-progress.log"),
      "start " + args[0] + "\n",
      { mode: 0o600 },
    );
    hidden.push(password.toString());
    const child = spawn(tool, args, { stdio: ["pipe", "pipe", "pipe"] });
    child.stdin.end(password);
    const chunks = [],
      errors = [];
    let bytes = 0;
    child.stdout.on("data", (data) => {
      bytes += data.length;
      if (bytes > 16384) child.kill("SIGKILL");
      else chunks.push(data);
    });
    child.stderr.on("data", (data) => {
      if (errors.reduce((n, b) => n + b.length, 0) < 16384) errors.push(data);
    });
    const began = Date.now();
    let signal;
    const timer = setTimeout(() => child.kill("SIGKILL"), 90000);
    const code = await new Promise((resolve, reject) => {
      child.on("error", reject);
      child.on("exit", (code, s) => {
        signal = s;
        resolve(code);
      });
    });
    clearTimeout(timer);
    const stdout = Buffer.concat(chunks),
      stderr = Buffer.concat(errors);
    logs.push(
      "companion " +
        args[0] +
        " status=" +
        code +
        " signal=" +
        signal +
        " elapsedMs=" +
        (Date.now() - began) +
        " " +
        stderr.toString(),
    );
    fs.appendFileSync(
      file("companion-progress.log"),
      "end " + args[0] + " " + code + "\n",
    );
    for (const secret of hidden)
      if (secret) {
        assert(!stdout.includes(secret), "secret stdout");
        assert(!stderr.includes(secret), "secret stderr");
      }
    assert.equal(
      code === 0,
      success,
      "Rust companion " + args[0] + " " + stderr.toString(),
    );
    return stdout;
  }
  const source = Buffer.from(
      "source-" + crypto.randomBytes(24).toString("hex"),
    ),
    destination = Buffer.from(
      "destination-" + crypto.randomBytes(24).toString("hex"),
    ),
    target = Buffer.from("target-" + crypto.randomBytes(24).toString("hex"));
  const address =
      "recover_" +
      crypto.randomBytes(6).toString("hex") +
      "@ogen-technologies.com",
    enrollAddress =
      "enroll_" +
      crypto.randomBytes(6).toString("hex") +
      "@ogen-technologies.com";
  try {
    await run(
      ["provision", file("source.img"), file("source.local-recovery")],
      source,
    );
    const alternate = spawnSync(
      "/usr/bin/openssl",
      [
        "req",
        "-x509",
        "-newkey",
        "ec",
        "-pkeyopt",
        "ec_paramgen_curve:prime256v1",
        "-nodes",
        "-keyout",
        file("untrusted.key"),
        "-out",
        file("untrusted.pem"),
        "-days",
        "1",
        "-subj",
        "/CN=untrusted-fixture",
      ],
      { stdio: "ignore" },
    );
    assert.equal(alternate.status, 0);
    fs.chmodSync(file("untrusted.key"), 0o600);
    const before = forwardedRequests;
    await run(
      [
        "cloud-sign-in",
        file("source.img"),
        audience,
        file("untrusted.pem"),
        address,
        "register",
      ],
      source,
      false,
    );
    await run(
      [
        "cloud-sign-in",
        file("source.img"),
        `https://127.0.0.1:${port}`,
        file("companion.pem"),
        address,
        "register",
      ],
      source,
      false,
    );
    assert.equal(
      forwardedRequests,
      before,
      "untrusted CA and hostname mismatch fail before application HTTP",
    );
    await run(
      [
        "cloud-sign-in",
        file("source.img"),
        audience,
        file("companion.pem"),
        address,
        "register",
      ],
      source,
    );
    const trusted = JSON.parse(
      (
        await run(
          [
            "recovery-kit-create",
            file("source.img"),
            audience,
            file("personal.ogenkit"),
            file("personal.secret"),
          ],
          source,
        )
      ).toString(),
    );
    hidden.push(fs.readFileSync(file("personal.secret"), "utf8"));
    const kit = fs.readFileSync(file("personal.ogenkit")),
      length = kit.readUInt16BE(10),
      anchor = trusted.owner_anchor;
    assert.equal(
      anchor,
      crypto
        .createHash("sha3-256")
        .update(kit.subarray(96 + length, 96 + length + 1952))
        .digest("hex"),
    );
    await run(
      [
        "cloud-sign-in",
        file("source.img"),
        audience,
        file("companion.pem"),
        address,
        "login",
      ],
      source,
    );
    // The server commits this write, but the client receives no response. A
    // separate process must resolve the exact retained journal operation.
    dropWrite = true;
    await run(
      [
        "cloud-key-create",
        file("source.img"),
        audience,
        file("companion.pem"),
        address,
        "xgen",
      ],
      source,
      false,
    );
    await run(
      [
        "cloud-retry",
        file("source.img"),
        audience,
        file("companion.pem"),
        address,
      ],
      source,
    );
    await run(
      [
        "recovery-kit-import",
        file("restored.img"),
        file("personal.ogenkit"),
        file("personal.secret"),
        audience,
        anchor,
      ],
      destination,
    );
    const restored = JSON.parse(
      (
        await run(
          [
            "cloud-recover",
            file("restored.img"),
            audience,
            file("companion.pem"),
            address,
            file("personal.ogenkit"),
            file("personal.secret"),
            anchor,
          ],
          destination,
        )
      ).toString(),
    );
    assert.equal(restored.portable_keys_restored, 1);
    assert.equal(restored.independent_remount_verified, true);
    await run(
      [
        "cloud-sign-in",
        file("source.img"),
        audience,
        file("companion.pem"),
        address,
        "login",
      ],
      source,
      false,
    );
    // A different account exercises two-profile approval without weakening the
    // six-challenges/minute per-address admission used in production.
    await run(
      ["provision", file("owner2.img"), file("owner2.local-recovery")],
      source,
    );
    await run(
      ["provision", file("target.img"), file("target.local-recovery")],
      target,
    );
    write("target.password", target);
    await run(
      [
        "cloud-sign-in",
        file("owner2.img"),
        audience,
        file("companion.pem"),
        enrollAddress,
        "register",
      ],
      source,
    );
    await run(
      [
        "cloud-key-create",
        file("owner2.img"),
        audience,
        file("companion.pem"),
        enrollAddress,
        "mldsa",
      ],
      source,
    );
    dropEnrollment = true;
    await run(
      [
        "cloud-enroll",
        file("owner2.img"),
        file("target.img"),
        audience,
        file("companion.pem"),
        enrollAddress,
        file("target.password"),
      ],
      source,
      false,
    );
    const enrollment = JSON.parse(
      (
        await run(
          [
            "cloud-enroll-resume",
            file("owner2.img"),
            file("target.img"),
            audience,
            file("companion.pem"),
            enrollAddress,
            file("target.password"),
          ],
          source,
        )
      ).toString(),
    );
    assert.equal(enrollment.device_approved, true);
    assert.equal(enrollment.portable_keys_transferred, 1);
    return {
      passed: true,
      checks: [
        "actual-rust-curl-tls13-ca",
        "untrusted-ca-and-hostname-denied",
        "personal-kit-separate-secret",
        "committed-write-response-loss",
        "durable-exact-operation-retry",
        "new-profile-recovery-admission",
        "same-fingerprint-independent-remount",
        "old-device-rejected",
        "two-profile-enrollment-and-transfer",
        "enrollment-completion-loss-explicit-resume",
      ],
      productionAdmission: false,
    };
  } finally {
    proxy.closeAllConnections();
    await new Promise((r) => proxy.close(r));
    source.fill(0);
    destination.fill(0);
    target.fill(0);
  }
};
