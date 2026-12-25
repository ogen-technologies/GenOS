// A real browser checks the consumer UI and actual browser Origin behavior.
// Authentication is a controlled fixture, not production Mongo/TOTP evidence.
const { createServer } = require("node:http");
const assert = require("node:assert/strict");
const { once } = require("node:events");
const { reviewerPortal } = require("../dist/src/core/reviews/portal");
const { chromium } = require(process.argv[2]);
const hex = (n) => n.toString(16).padStart(64, "0");
(async () => {
  let authenticated = false,
    revoked = false,
    state = "pending",
    decisions = 0,
    origins = 0;
  let origin;
  const summary = () => ({
    family: hex(8),
    id: hex(1),
    artifact: hex(2),
    publisher: hex(4),
    version: "1",
    name: "App <img src=x onerror=alert(1)>",
    state,
    revision: 1,
    setDigest: hex(7),
    artifacts: [
      {
        artifact: hex(2),
        bytes: 128,
        compatibility: { architecture: "aarch64" },
      },
    ],
  });
  const server = createServer(async (req, res) => {
    if (req.url === "/store-review/") {
      const p = reviewerPortal({
        origin,
        applicationUid: "ogen-store-reviewer-v1",
        authPath: "/_gen-admin/auth",
      });
      res.writeHead(200, {
        "content-type": "text/html",
        "content-security-policy": p.csp,
        "cache-control": "no-store",
      });
      return res.end(p.html);
    }
    if (req.url === "/_gen-admin/auth/login") {
      res.writeHead(200, { "content-type": "text/html" });
      return res.end(
        "<title>Native login fixture</title>Native login boundary only.",
      );
    }
    res.setHeader("content-type", "application/json");
    if (
      req.method !== "POST" ||
      req.headers.origin !== origin ||
      req.headers["x-app"] !== "ogen-store-reviewer-v1"
    ) {
      res.statusCode = 403;
      return res.end("{}");
    }
    origins++;
    let raw = "";
    for await (const chunk of req) {
      raw += chunk;
      if (raw.length > 2048) {
        res.statusCode = 413;
        return res.end("{}");
      }
    }
    const body = JSON.parse(raw);
    if (!authenticated || revoked) {
      res.statusCode = authenticated ? 403 : 401;
      return res.end("{}");
    }
    let result;
    if (req.url === "/reviews/session")
      result = {
        actor: "fixture-admin",
        canRead: true,
        canApprove: true,
        canReject: true,
      };
    else if (req.url === "/reviews/query")
      result = {
        version: 1,
        items: body.state && body.state !== state ? [] : [summary()],
        next: null,
      };
    else if (req.url === "/reviews/detail") result = summary();
    else if (req.url === "/reviews/decide") {
      assert.equal(body.artifact, hex(2));
      assert.equal(body.revision, 1);
      assert.equal(body.decision, "approve");
      assert(body.reason.length > 0);
      decisions++;
      state = "approved";
      result = summary();
    } else {
      res.statusCode = 404;
      return res.end("{}");
    }
    res.end(JSON.stringify({ data: result }));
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
    const context = await browser.newContext({
      viewport: { width: 1200, height: 850 },
    });
    const page = await context.newPage();
    const errors = [];
    page.on("pageerror", (e) => errors.push(e.message));
    await page.goto(origin + "/store-review/");
    await page
      .getByRole("alert")
      .filter({ hasText: "Connexion administrateur requise" })
      .waitFor();
    const popupEvent = context.waitForEvent("page");
    await page
      .getByRole("button", { name: "Connexion administrateur" })
      .click();
    const popup = await popupEvent;
    await popup.waitForLoadState();
    assert.equal(popup.url(), origin + "/_gen-admin/auth/login");
    authenticated = true;
    await popup.close();
    await page.bringToFront();
    await page.getByRole("button", { name: "Vérifier la connexion" }).click();
    await page.getByRole("button", { name: "App <img" }).click();
    await page.getByText("Empreinte de la famille").waitFor();
    assert.equal(await page.locator("#detail img").count(), 0);
    await page
      .getByLabel("Motif de la décision")
      .fill("Reviewed exact signed fixture");
    await page.locator("#confirm").check();
    await page.getByRole("button", { name: "Approuver cette version" }).click();
    await page.getByText("Aucune soumission dans cette sélection.").waitFor();
    assert.equal(decisions, 1);
    state = "pending";
    await page.getByRole("button", { name: "Vérifier la connexion" }).click();
    await page.getByRole("button", { name: "App <img" }).click();
    await page
      .getByLabel("Motif de la décision")
      .fill("Review before revocation");
    await page.locator("#confirm").check();
    revoked = true;
    await page.getByRole("button", { name: "Approuver cette version" }).click();
    await page.getByRole("alert").filter({ hasText: "Accès refusé" }).waitFor();
    assert.equal(await page.locator("#detail").textContent(), "");
    assert.equal(decisions, 1);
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
        schema: "ogen.store.reviewer.browser.v1",
        browser: "chromium",
        passed: true,
        checks: [
          "unauthorized",
          "native-login-link",
          "actual-post-origin",
          "inert-metadata",
          "exact-artifact-revision",
          "decision-once",
          "revocation-clears-private",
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
