import test from "node:test";
import assert from "node:assert/strict";
import { mkdtemp, readFile, rm, writeFile } from "node:fs/promises";
import { execFile } from "node:child_process";
import { promisify } from "node:util";
import { randomBytes } from "node:crypto";
import path from "node:path";
import { tmpdir } from "node:os";
import Gen, {
  enforceRouteContract,
  type TController,
} from "@ogen-technologies/gen-node";
import {
  CloudPublishingClient,
  digest,
  type PublisherGrant,
} from "../src/core/publishing/publishing.client";
import {
  publisherAuthority,
  verifyPublisherBearer,
  publisherClaims,
  type PublisherAuthority,
} from "../src/core/publishing/publishing.authority";
import { requireAuthority, type Authority } from "../src/services/authority";
import { PublishersService } from "../src/core/publishers/publishers.service";
import { CatalogueService } from "../src/core/catalog/catalog.service";
import { ReviewsService } from "../src/core/reviews/reviews.service";
import { PublishingService } from "../src/core/publishing/publishing.service";
import { StoreCrypto } from "../src/services/crypto/crypto";
import { ArtifactStore } from "../src/services/artifacts/artifacts";
import { hash } from "../src/core/catalog/package";
import "../src/core/publishing/_controllers/publishing.ctrl";
const h = (n: number) => n.toString(16).padStart(64, "0"),
  execute = promisify(execFile),
  audience = "https://store.ogen.test";
type Row = Record<string, unknown>;
class Memory {
  rows: Row[] = [];
  findOne = async (filter: Row) =>
    structuredClone(
      this.rows.find((r) =>
        Object.entries(filter).every(([k, v]) =>
          k === "artifacts.artifact"
            ? (r.artifacts as Row[]).some((a) => a.artifact === v)
            : r[k] === v,
        ),
      ) ?? null,
    );
  create = async (value: Row) => {
    if (
      this.rows.some((r) =>
        value.family
          ? r.family === value.family
          : value.artifact
            ? r.artifact === value.artifact
            : r.fingerprint === value.fingerprint,
      )
    )
      throw Error("duplicate");
    this.rows.push(structuredClone(value));
    return value;
  };
  native = {
    updateOne: async (filter: Row, update: { $set: Row; $inc?: Row }) => {
      const row = this.rows.find((r) =>
        Object.entries(filter).every(([k, v]) =>
          typeof v === "object" && v !== null
            ? "$exists" in v
              ? k in r === (v as Row).$exists
              : "$in" in v
                ? ((v as Row).$in as unknown[]).includes(r[k])
                : false
            : r[k] === v,
        ),
      );
      if (!row) return { matchedCount: 0 };
      Object.assign(row, update.$set);
      for (const [k, v] of Object.entries(update.$inc ?? {}))
        row[k] = Number(row[k]) + Number(v);
      return { matchedCount: 1 };
    },
    aggregate: async () => [] as Row[],
  };
}
async function fixture() {
  const directory = await mkdtemp(
      path.join(tmpdir(), "ogen-store-publishing-"),
    ),
    root = path.resolve(__dirname, "../../../.."),
    tool = path.join(root, "target/debug/gen-app-tool");
  const key = path.join(directory, "publisher.sealed"),
    recovery = path.join(directory, "publisher.recovery"),
    file = path.join(directory, "package.ogenapp"),
    storeKey = path.join(directory, "store.key");
  await execute(tool, ["keygen", key, recovery]);
  await execute(tool, [
    "pack",
    path.join(root, "user/counter/manifest.json"),
    path.join(
      root,
      "target/user/aarch64-unknown-none-softfloat/release/gen-user-counter",
    ),
    key,
    recovery,
    file,
  ]);
  const bytes = await readFile(file);
  await writeFile(storeKey, randomBytes(64), { mode: 0o600 });
  const crypto = new StoreCrypto(storeKey),
    verified = await crypto.verify(bytes),
    artifacts = new ArtifactStore(path.join(directory, "objects"), crypto);
  const token = h(8),
    now = 1794760000;
  const grant: PublisherGrant = {
    schema: "ogen.store.publisher-grant.v1",
    grantId: hash(Buffer.from(token, "hex")).toString("hex"),
    epoch: 1,
    account: h(1),
    device: h(2),
    publisher: verified.publisher,
    publicKey: verified.publicKey,
    label: "Publisher",
    keyId: h(3),
    keyVersion: 1,
    audience,
    operations: ["enroll", "stage", "submit", "reconcile", "withdraw"],
    expiresAt: now + 300,
  };
  let revoked = false,
    revokeOnPut = false,
    admissions = 0;
  const permits = new Map<string, Row>();
  const client = new CloudPublishingClient(
    async (url, body) => {
      if (revoked) throw Error("cloud_grant_revoked");
      const b = body as Row;
      if (url.endsWith("introspect")) return grant;
      const prior = permits.get(String(b.operationId));
      if (
        prior &&
        (prior.operation !== b.operation || prior.digest !== b.digest)
      )
        throw Error("operation_conflict");
      const receipt = prior ?? {
        schema: "ogen.store.publisher-admission.v1",
        permitId: h(100 + admissions++),
        epoch: 1,
        operation: b.operation,
        operationId: b.operationId,
        digest: b.digest,
        admittedAt: now,
        expiresAt: now + 15,
        grant,
      };
      permits.set(String(b.operationId), receipt);
      return receipt;
    },
    audience,
    () => now,
  );
  const request = {};
  await verifyPublisherBearer(request, token, client);
  const proof = publisherAuthority(request);
  const publishersRepo = new Memory(),
    catalogRepo = new Memory(),
    familyRepo = new Memory();
  const publishers = new PublishersService({
    repository: publishersRepo,
  } as never);
  const catalog = new CatalogueService(
    { repository: catalogRepo } as never,
    () => publishers,
    () => ({
      crypto,
      artifacts: {
        get: artifacts.get.bind(artifacts),
        put: async (data, artifact) => {
          await artifacts.put(data, artifact);
          if (revokeOnPut) revoked = true;
        },
      },
    }),
  );
  const reviews = new ReviewsService(
    { repository: familyRepo } as never,
    () => catalog,
    () => publishers,
    async () => {},
  );
  return {
    bytes,
    verified,
    proof,
    request,
    client,
    grant,
    token,
    publishers,
    catalog,
    reviews,
    publishing: new PublishingService(
      () => publishers,
      () => catalog,
      () => reviews,
    ),
    publishersRepo,
    catalogRepo,
    familyRepo,
    revokeOnPut: () => {
      revokeOnPut = true;
    },
    restore: () => {
      revoked = false;
      revokeOnPut = false;
    },
    revoked: () => {
      revoked = true;
    },
    close: async () => {
      await crypto.close();
      await rm(directory, { recursive: true, force: true });
    },
  };
}
test("Cloud publisher proof is separate from Admin and cannot be forged by a caller object", async () => {
  const f = await fixture();
  try {
    assert.throws(() =>
      publisherClaims(
        { account: f.grant.account } as unknown as PublisherAuthority,
        "stage",
      ),
    );
    assert.throws(() =>
      requireAuthority(f.proof as unknown as Authority, "publishers"),
    );
    await assert.rejects(
      f.publishers.approve(
        f.verified.publicKey,
        "Forged Admin",
        f.proof as unknown as Authority,
      ),
    );
    const enrolled = await f.publishers.enroll(f.proof, h(20));
    assert.equal(enrolled.approved, false);
    await assert.rejects(
      f.catalog.stagePublisher(f.bytes.toString("base64"), f.proof, h(21)),
    );
    const other = { ...f.grant, account: h(90) },
      request = {};
    await verifyPublisherBearer(
      request,
      f.token,
      new CloudPublishingClient(async () => other, audience, f.client.clock),
    );
    await assert.rejects(
      f.publishers.enroll(publisherAuthority(request), h(22)),
    );
  } finally {
    await f.close();
  }
});
test("real signed package validates, stages once and enters human review; owner reconciliation/withdrawal bind the immutable family", async () => {
  const f = await fixture();
  try {
    await f.publishers.enroll(f.proof, h(30));
    // The existing native Admin browser suite owns the actual TOTP approval.
    // This domain fixture starts after that independent approval commits.
    Object.assign(f.publishersRepo.rows[0]!, {
      enabled: true,
      approvalState: "approved",
    });
    const validation = await f.catalog.validatePublisher(
      f.bytes.toString("base64"),
      f.proof,
    );
    assert.equal(validation.artifact, f.verified.artifact);
    assert.equal(validation.manifestDigest, f.verified.manifestDigest);
    const staged = await f.catalog.stagePublisher(
      f.bytes.toString("base64"),
      f.proof,
      h(31),
    );
    assert.equal(staged.artifact, f.verified.artifact);
    const observed = await f.publishing.reconcile(f.proof, staged.artifact);
    assert.equal(observed.schema, "ogen.store.staging-status.v1");
    assert.equal(observed.artifact, staged.artifact);
    assert.deepEqual(
      await f.catalog.stagePublisher(
        f.bytes.toString("base64"),
        f.proof,
        h(31),
      ),
      staged,
    );
    assert.equal(f.catalogRepo.rows.length, 1);
    assert.equal(
      (await f.catalog.publisherCandidate(staged.artifact, f.proof)).state,
      "draft",
    );
    const submitted = await f.reviews.submitPublisher(
      [staged.artifact],
      f.proof,
      h(32),
    );
    assert.equal(submitted.state, "pending");
    assert.equal(submitted.setDigest, digest([staged.artifact]));
    assert(!("decision" in submitted));
    assert.deepEqual(
      await f.reviews.reconcilePublisher(staged.artifact, f.proof),
      submitted,
    );
    assert.equal(
      (await f.reviews.withdrawPublisher(staged.artifact, f.proof, h(33)))
        .state,
      "withdrawn",
    );
    await assert.rejects(f.reviews.approved(staged.artifact));
    f.revoked();
    await assert.rejects(
      f.catalog.stagePublisher(f.bytes.toString("base64"), f.proof, h(34)),
    );
  } finally {
    await f.close();
  }
});
test("revocation during artifact IO prevents the subsequent catalogue commit", async () => {
  const f = await fixture();
  try {
    await f.publishers.enroll(f.proof, h(40));
    Object.assign(f.publishersRepo.rows[0]!, {
      enabled: true,
      approvalState: "approved",
    });
    f.revokeOnPut();
    await assert.rejects(
      f.catalog.stagePublisher(f.bytes.toString("base64"), f.proof, h(41)),
    );
    assert.equal(f.catalogRepo.rows.length, 0);
    f.restore();
    assert.equal(
      (
        await f.catalog.stagePublisher(
          f.bytes.toString("base64"),
          f.proof,
          h(42),
        )
      ).artifact,
      f.verified.artifact,
    );
  } finally {
    await f.close();
  }
});
test("publisher HTTP routes demand verified delegation and never accept a bare Cloud/Admin mirror", async () => {
  const routes = (Gen.controllers as TController[]).filter((c) =>
    c.route.contract?.operationId?.startsWith("store.publishing."),
  );
  assert.equal(routes.length, 7);
  for (const controller of routes) {
    assert.equal(controller.route.contract!.auth, "bearer");
    assert.equal(controller.route.contract!.exposure, "public");
    await assert.rejects(
      enforceRouteContract({
        gen: Gen.node,
        controller,
        request: {
          headers: {},
          body: {},
          principal: { subject: "forged" },
          adminActorUserUid: "forged",
        },
      }),
    );
  }
});
