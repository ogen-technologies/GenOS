import { test, mock } from "node:test";
import assert from "node:assert/strict";
import {
  ReviewsService,
  coreDigest,
} from "../src/core/reviews/reviews.service";
import {
  compatible,
  deriveCompatibility,
  target,
} from "../src/core/catalog/compatibility";
import type { Manifest } from "../src/core/catalog/package";
import * as authorities from "../src/services/authority";
import type { Authority } from "../src/services/authority";
import { StoreError } from "../src/services/errors";
import { reviewerPortal } from "../src/core/reviews/portal";
const hex = (n: number) => n.toString(16).padStart(64, "0");
const manifest = (architecture: "aarch64" | "x86_64"): Manifest => ({
  bundle: "org.test.app",
  name: "Example",
  description: "",
  version: "1",
  abi: 5,
  permissions: 0,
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
    requiredInputs: 0,
  },
});
test("windowed compatibility fits a signed small viewport without stretching it", () => {
  const app = manifest("x86_64");
  app.target!.viewport = {
    minWidth: 480,
    minHeight: 320,
    maxWidth: 800,
    maxHeight: 600,
  };
  const selected = target({
    architecture: "x86_64",
    sceneAbi: 5,
    surface: "windowed",
    width: 1248,
    height: 460,
    inputs: 6,
  });
  assert(compatible({ manifest: app }, selected));
  assert(!compatible({ manifest: app }, { ...selected, height: 260 }));
  assert(!compatible({ manifest: app }, { ...selected, surface: "compact" }));
});
function fixture() {
  const rows = new Map<string, Record<string, unknown>>(),
    artifacts = new Map<string, Record<string, unknown>>();
  let enabled = true,
    audits = 0;
  for (const [n, arch] of [
    [2, "aarch64"],
    [3, "x86_64"],
  ] as const) {
    const m = manifest(arch);
    artifacts.set(hex(n), {
      id: hex(1),
      version: "1",
      publisher: hex(4),
      name: "Example",
      artifact: hex(n),
      manifest: m,
      compatibility: deriveCompatibility(m),
      bytes: 128,
    });
  }
  const repository = {
    findOne: async (filter: Record<string, unknown>) =>
      structuredClone(
        [...rows.values()].find((r) =>
          Object.entries(filter).every(([k, v]) =>
            k === "artifacts.artifact"
              ? (r.artifacts as Record<string, unknown>[]).some(
                  (a) => a.artifact === v,
                )
              : r[k] === v,
          ),
        ) ?? null,
      ),
    create: async (r: Record<string, unknown>) => {
      if (rows.has(String(r.family))) throw Error("duplicate");
      rows.set(String(r.family), structuredClone(r));
      return r;
    },
    native: {
      aggregate: async (p: Record<string, unknown>[]) => {
        const pub = JSON.stringify(p).includes("$group");
        return [...rows.values()].filter((r) => !pub || r.state === "approved");
      },
      updateOne: async (
        f: Record<string, unknown>,
        u: { $set: Record<string, unknown>; $inc: { revision: number } },
      ) => {
        const r = rows.get(String(f.family));
        if (
          !r ||
          r.revision !== f.revision ||
          (typeof f.state === "string" && r.state !== f.state)
        )
          return { matchedCount: 0 };
        Object.assign(r, u.$set, {
          revision: Number(r.revision) + u.$inc.revision,
        });
        return { matchedCount: 1 };
      },
    },
  };
  const catalog = {
    reviewArtifact: async (a: string) => structuredClone(artifacts.get(a)!),
    reverifyArtifact: async (a: string) => structuredClone(artifacts.get(a)!),
    importLegacy: async (r: Record<string, unknown>) =>
      structuredClone(artifacts.get(String(r.artifact))!),
  };
  const service = () =>
    new ReviewsService(
      { repository } as never,
      () => catalog,
      () => ({
        authorize: async () => {
          if (!enabled)
            throw new StoreError({
              code: "publisher_unapproved",
              statusCode: 403,
            });
        },
      }),
      async () => {
        audits++;
      },
    );
  return {
    rows,
    artifacts,
    service,
    revoke: () => {
      enabled = false;
    },
    audits: () => audits,
  };
}
const proof = {} as Authority;
test("Studio families require the same validated project, revision and canonical source on both ISA", async () => {
  const gate = mock.method(
    authorities,
    "requireAuthority",
    () => "native-reviewer",
  );
  try {
    const metadata = {
      schema: "ogen-project-metadata:1",
      project: hex(11),
      revision: "7",
      sourceDigest: hex(12),
      programDigest: hex(13),
    };
    for (const field of [
      "project",
      "revision",
      "sourceDigest",
      "programDigest",
      "missing",
    ] as const) {
      const f = fixture();
      for (const record of f.artifacts.values()) {
        (record.manifest as Manifest).abi = 6;
        record.project = { ...metadata };
        record.compatibility = deriveCompatibility(record.manifest as Manifest);
      }
      const second = f.artifacts.get(hex(3))!;
      if (field === "missing") delete second.project;
      else
        (second.project as Record<string, string>)[field] =
          field === "revision" ? "8" : hex(14);
      await assert.rejects(
        f.service().submit([hex(2), hex(3)], proof),
        (error: unknown) =>
          error instanceof StoreError && error.code === "family_mismatch",
      );
      assert.equal(f.rows.size, 0);
    }
    const f = fixture();
    for (const record of f.artifacts.values()) {
      (record.manifest as Manifest).abi = 6;
      record.project = { ...metadata };
      record.compatibility = deriveCompatibility(record.manifest as Manifest);
    }
    const service = f.service();
    const review = await service.submit([hex(2), hex(3)], proof);
    assert.equal(review.state, "pending");
    (f.artifacts.get(hex(3))!.project as Record<string, string>).sourceDigest =
      hex(14);
    await assert.rejects(
      service.decide(hex(2), 1, "approve", "Changed source", proof),
      (error: unknown) =>
        error instanceof StoreError && error.code === "review_artifact_changed",
    );
  } finally {
    gate.mock.restore();
  }
});
test("review pins both ISA artifacts, approves atomically and withdrawal retires the whole family", async () => {
  const gate = mock.method(
    authorities,
    "requireAuthority",
    () => "native-reviewer",
  );
  try {
    const f = fixture(),
      s = f.service();
    const q = await s.submit([hex(3), hex(2)], proof);
    assert.equal(q.state, "pending");
    assert.equal((await s.publicPage("", 24, target())).length, 0);
    await assert.rejects(s.approved(hex(2)));
    const approved = await s.decide(
      hex(2),
      1,
      "approve",
      "Validated pair",
      proof,
    );
    assert.equal(approved.state, "approved");
    assert.equal(approved.revision, 2);
    assert.deepEqual(
      await f.service().decide(hex(2), 1, "approve", "Validated pair", proof),
      approved,
    );
    assert.equal(f.audits(), 1);
    const arm = await s.publicPage("", 24, target({ sceneAbi: 5 }));
    const pc = await s.publicPage(
      "",
      24,
      target({
        architecture: "x86_64",
        sceneAbi: 5,
        surface: "windowed",
        width: 800,
        height: 600,
        inputs: 6,
      }),
    );
    assert.equal(arm[0]!.artifact, hex(2));
    assert.equal(pc[0]!.artifact, hex(3));
    await s.withdraw(hex(3), proof);
    await assert.rejects(s.approved(hex(2)));
    await assert.rejects(s.decide(hex(2), 2, "approve", "Restore", proof));
  } finally {
    gate.mock.restore();
  }
});
test("family set and shared metadata are immutable; different ISA alone does not change common core", async () => {
  const gate = mock.method(
    authorities,
    "requireAuthority",
    () => "native-reviewer",
  );
  try {
    const f = fixture(),
      s = f.service();
    await s.submit([hex(2)], proof);
    await assert.rejects(s.submit([hex(2), hex(3)], proof));
    const other = fixture();
    (other.artifacts.get(hex(3))!.manifest as Manifest).name = "Different";
    await assert.rejects(other.service().submit([hex(2), hex(3)], proof));
    assert.equal(
      coreDigest(manifest("aarch64")),
      coreDigest(manifest("x86_64")),
    );
  } finally {
    gate.mock.restore();
  }
});
test("stale revision, changed bytes, revoked role or publisher never approve", async () => {
  const gate = mock.method(
    authorities,
    "requireAuthority",
    () => "native-reviewer",
  );
  try {
    const f = fixture(),
      s = f.service();
    await s.submit([hex(2)], proof);
    await assert.rejects(s.decide(hex(2), 2, "approve", "old", proof));
    f.artifacts.get(hex(2))!.bytes = 129;
    await assert.rejects(s.decide(hex(2), 1, "approve", "changed", proof));
    f.artifacts.get(hex(2))!.bytes = 128;
    await assert.rejects(
      s.decide(hex(2), 1, "approve", "revoked", proof, async () => {
        throw new StoreError({ code: "review_forbidden", statusCode: 403 });
      }),
    );
    assert.equal([...f.rows.values()][0]!.state, "pending");
    f.revoke();
    await assert.rejects(
      s.decide(hex(2), 1, "approve", "revoked publisher", proof),
    );
  } finally {
    gate.mock.restore();
  }
});
test("concurrent different decisions have one CAS winner", async () => {
  const gate = mock.method(
    authorities,
    "requireAuthority",
    () => "native-reviewer",
  );
  try {
    const f = fixture(),
      s = f.service();
    await s.submit([hex(2)], proof);
    const result = await Promise.allSettled([
      s.decide(hex(2), 1, "approve", "accepted", proof),
      s.decide(hex(2), 1, "reject", "rejected", proof),
    ]);
    assert.equal(result.filter((r) => r.status === "fulfilled").length, 1);
    assert.equal([...f.rows.values()][0]!.revision, 2);
  } finally {
    gate.mock.restore();
  }
});
test("review commands reject forged authority", async () => {
  const s = fixture().service();
  await assert.rejects(s.submit([hex(2)], proof));
  await assert.rejects(s.query("", undefined, proof));
  await assert.rejects(s.decide(hex(2), 1, "approve", "x", proof));
});
test("portal CSP binds local scripts; untrusted metadata remains inert and credentials stay native", () => {
  const p = reviewerPortal({
    origin: "https://store.example",
    applicationUid: "ogen-store-reviewer-v1",
    authPath: "/_gen-admin/auth",
  });
  assert.match(p.csp, /script-src 'sha256-/);
  for (const value of [
    "unsafe-inline",
    "innerHTML",
    "localStorage",
    "mfaProof",
    "returnTo",
  ])
    assert(!p.html.includes(value));
  assert(p.html.includes("/reviews/decide"));
  assert.throws(() =>
    reviewerPortal({
      origin: "https://store.example/path",
      applicationUid: "x",
      authPath: "/auth",
    }),
  );
});

test("migration is replayable, retains withdrawal and never invents a previous approval", async () => {
  const gate = mock.method(
    authorities,
    "requireAuthority",
    () => "native-migration-operator",
  );
  try {
    const f = fixture(),
      s = f.service();
    const source = { artifact: hex(2), state: "withdrawn" };
    const first = await s.migrate("", proof, async () => [source]);
    assert.equal(first.outcomes[0]!.state, "withdrawn");
    assert.deepEqual(
      await f.service().migrate("", proof, async () => [source]),
      first,
    );
    assert.equal(f.rows.size, 1);
    await assert.rejects(s.approved(hex(2)));
    const published = fixture();
    const result = await published
      .service()
      .migrate("", proof, async () => [
        { artifact: hex(2), state: "published" },
      ]);
    assert.equal(result.outcomes[0]!.state, "pending");
    await assert.rejects(published.service().approved(hex(2)));
  } finally {
    gate.mock.restore();
  }
});
