// Browser interaction evidence only. Authentication/roles are fixture inputs;
// the separate native test exercises the actual Gen-Node/TOTP/Mongo boundary.
const { createServer } = require("node:http"),
  { once } = require("node:events"),
  assert = require("node:assert/strict"),
  { reviewerPortal } = require("../dist/src/core/reviews/portal"),
  { chromium } = require(process.argv[2]);
(async () => {
  let origin,
    canManage = false,
    canRead = false,
    revoked = false,
    pending = true,
    approved = 0,
    origins = 0;
  const publisher = {
    fingerprint: "ab".repeat(32),
    publicKey: "fixture-public-key",
    label: "Publisher <img src=x onerror=alert(1)>",
    ownerAccount: "12".repeat(32),
    ownerKeyId: "34".repeat(32),
    ownerKeyVersion: 1,
  };
  const server = createServer(async (request, response) => {
    if (request.url === "/store-review/") {
      const page = reviewerPortal({
        origin,
        applicationUid: "ogen-store-reviewer-v1",
        authPath: "/_gen-admin/auth",
      });
      response.writeHead(200, {
        "content-type": "text/html",
        "content-security-policy": page.csp,
        "cache-control": "no-store",
      });
      return response.end(page.html);
    }
    response.setHeader("content-type", "application/json");
    if (
      request.method !== "POST" ||
      request.headers.origin !== origin ||
      request.headers["x-app"] !== "ogen-store-reviewer-v1"
    ) {
      response.statusCode = 403;
      return response.end("{}");
    }
    origins++;
    let raw = "";
    for await (const part of request) {
      raw += part;
      if (raw.length > 4096) {
        response.statusCode = 413;
        return response.end("{}");
      }
    }
    const body = JSON.parse(raw);
    if (revoked) {
      response.statusCode = 401;
      return response.end("{}");
    }
    if (request.url === "/reviews/session")
      return response.end(
        JSON.stringify({
          data: {
            actor: "native-session-fixture",
            canRead,
            canApprove: false,
            canReject: false,
            canManagePublishers: canManage,
          },
        }),
      );
    if (request.url === "/publishers/pending") {
      if (!canManage) {
        response.statusCode = 403;
        return response.end("{}");
      }
      return response.end(
        JSON.stringify({
          data: { items: pending ? [publisher] : [], next: null },
        }),
      );
    }
    if (request.url === "/publishers/approve") {
      if (!canManage) {
        response.statusCode = 403;
        return response.end("{}");
      }
      assert.equal(body.publicKey, publisher.publicKey);
      assert.equal(body.label, publisher.label);
      pending = false;
      approved++;
      return response.end(
        JSON.stringify({
          data: { fingerprint: publisher.fingerprint, label: publisher.label },
        }),
      );
    }
    if (request.url === "/reviews/query" && canRead)
      return response.end(JSON.stringify({ data: { items: [], next: null } }));
    response.statusCode = 404;
    response.end("{}");
  });
  server.listen(0, "127.0.0.1");
  await once(server, "listening");
  origin = `http://127.0.0.1:${server.address().port}`;
  let browser;
  try {
    browser = await chromium.launch({
      headless: true,
      executablePath: process.argv[3],
      args: ["--no-sandbox"],
    });
    const page = await browser.newPage({
        viewport: { width: 1200, height: 850 },
      }),
      errors = [];
    page.on("pageerror", (error) => errors.push(error.message));
    await page.goto(origin + "/store-review/");
    await page.getByRole("alert").filter({ hasText: "Aucun rôle" }).waitFor();
    assert(await page.locator("#publishers").isHidden());
    canManage = true;
    await page.getByRole("button", { name: "Vérifier la connexion" }).click();
    await page
      .getByRole("button", { name: publisher.label, exact: true })
      .click();
    assert(
      await page.locator("#reviews-grid").isHidden(),
      "publisher-only role remains usable",
    );
    assert.equal(await page.locator("#publisher-detail img").count(), 0);
    await page.locator("#publisher-confirm").fill("ff".repeat(32));
    assert(await page.locator("#publisher-approve").isDisabled());
    await page.locator("#publisher-confirm").fill(publisher.fingerprint);
    assert(await page.locator("#publisher-approve").isEnabled());
    canManage = false;
    await page.locator("#publisher-approve").click();
    await page.getByRole("alert").filter({ hasText: "Accès refusé" }).waitFor();
    assert.equal(approved, 0);
    assert.equal(await page.locator("#publisher-detail").textContent(), "");
    assert(await page.locator("#publishers").isHidden());
    canManage = true;
    await page.getByRole("button", { name: "Vérifier la connexion" }).click();
    await page
      .getByRole("button", { name: publisher.label, exact: true })
      .click();
    await page.locator("#publisher-confirm").fill(publisher.fingerprint);
    await page.locator("#publisher-approve").click();
    await page
      .getByText("Aucun éditeur en attente.", { exact: true })
      .waitFor();
    assert.equal(approved, 1);
    pending = true;
    await page.getByRole("button", { name: "Vérifier la connexion" }).click();
    await page
      .getByRole("button", { name: publisher.label, exact: true })
      .click();
    await page.locator("#publisher-confirm").fill(publisher.fingerprint);
    revoked = true;
    await page.locator("#publisher-approve").click();
    await page
      .getByRole("alert")
      .filter({ hasText: "Connexion administrateur" })
      .waitFor();
    assert.equal(approved, 1);
    assert.equal(await page.locator("#publisher-detail").textContent(), "");
    await page.setViewportSize({ width: 390, height: 844 });
    assert(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= window.innerWidth,
      ),
    );
    assert.deepEqual(errors, []);
    assert(origins >= 8);
    console.log(
      JSON.stringify({
        schema: "ogen.store.publisher-reviewer.browser.v1",
        passed: true,
        checks: [
          "publisher-only-role",
          "exact-fingerprint-confirmation",
          "actual-post-origin",
          "inert-publisher-metadata",
          "role-denial-clears-private",
          "approval-once",
          "session-revocation-clears-private",
          "responsive",
        ],
        nativeMongoTotp: "not-exercised-fixture-only",
      }),
    );
  } finally {
    await browser?.close();
    await new Promise((resolve) => server.close(resolve));
  }
})().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
