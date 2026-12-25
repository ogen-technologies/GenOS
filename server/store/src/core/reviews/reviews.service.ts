import Gen from "@ogen-technologies/gen-node";
import {
  ServiceCore,
  ServiceCoreWithoutEntity,
} from "@ogen-technologies/gen-node/service";
import { ReviewEntity } from "./reviews.entity";
import { appendAdminAuditEvent } from "@ogen-technologies/gen-node/admin-audit";
import model from "./reviews.model";
import { ReviewsRepository } from "./reviews.repository";
import { requireAuthority, type Authority } from "../../services/authority";
import { StoreError } from "../../services/errors";
import { hash, type Manifest } from "../catalog/package";
import { compatible, type CatalogueTarget } from "../catalog/compatibility";
import {
  publisherClaims,
  admitPublisher,
  checkAdmission,
  type PublisherAuthority,
} from "../publishing/publishing.authority";
import { digest as requestDigest, hex } from "../publishing/publishing.client";
type RecordData = Record<string, unknown>;
export interface ReviewCatalog {
  reviewArtifact(artifact: string, authority: Authority): Promise<RecordData>;
  reverifyArtifact(artifact: string, authority: Authority): Promise<RecordData>;
  importLegacy(record: RecordData, authority: Authority): Promise<RecordData>;
  publisherArtifact?(
    artifact: string,
    proof: PublisherAuthority,
  ): Promise<RecordData>;
}
const digest = (value: unknown) =>
  hash(Buffer.from(JSON.stringify(value))).toString("hex");
export function coreDigest(manifest: Manifest) {
  const { target: ignored, ...core } = manifest;
  return digest(core);
}
export class ReviewsService extends ServiceCoreWithoutEntity {
  private readonly families: ReviewsRepository;
  constructor(
    core: ServiceCore,
    private readonly catalog: () => ReviewCatalog,
    private readonly publisher: () => {
      authorize(fingerprint: string): Promise<void>;
      authorizeOwned?(
        proof: PublisherAuthority,
        operation: "submit" | "reconcile" | "withdraw",
        enabled?: boolean,
      ): Promise<unknown>;
    },
    private readonly audit: typeof appendAdminAuditEvent = appendAdminAuditEvent,
  ) {
    super();
    this.families = new ReviewsRepository(core.repository);
  }
  submit = async (artifacts: string[], authority: Authority) => {
    const actor = requireAuthority(authority, "releases-stage");
    if (
      !Array.isArray(artifacts) ||
      artifacts.length < 1 ||
      artifacts.length > 2 ||
      new Set(artifacts).size !== artifacts.length
    )
      throw new StoreError({ code: "family_invalid", statusCode: 400 });
    const records: RecordData[] = [];
    for (const artifact of [...artifacts].sort())
      records.push(await this.catalog().reviewArtifact(artifact, authority));
    return this.persistFamily(records, actor);
  };
  private async persistFamily(
    records: RecordData[],
    actor: string,
    migration?: RecordData,
    admission?: () => Promise<void>,
  ) {
    const first = records[0]!;
    const core = coreDigest(first.manifest as Manifest);
    const architectures = new Set<string>();
    for (const r of records) {
      const m = r.manifest as Manifest,
        architecture = m.target?.architecture ?? "aarch64";
      if (
        r.id !== first.id ||
        r.version !== first.version ||
        r.publisher !== first.publisher ||
        (m.abi === 6) !== Boolean(r.project) ||
        coreDigest(m) !== core ||
        digest(r.project ?? null) !== digest(first.project ?? null) ||
        architectures.has(architecture)
      )
        throw new StoreError({ code: "family_mismatch", statusCode: 409 });
      architectures.add(architecture);
    }
    const family = digest(["ogen.release-family.v1", first.id, first.version]);
    const setDigest = digest(records.map((r) => r.artifact));
    const prior = await this.families.get({ family });
    if (prior) {
      if (prior.setDigest !== setDigest)
        throw new StoreError({ code: "release_immutable", statusCode: 409 });
      await admission?.();
      return this.summary(prior);
    }
    const record = {
      family,
      id: first.id,
      version: first.version,
      versionSort: String(first.version).padStart(20, "0"),
      publisher: first.publisher,
      name: first.name,
      coreDigest: core,
      setDigest,
      artifacts: records,
      state: migration?.previousState === "withdrawn" ? "withdrawn" : "pending",
      revision: 1,
      submittedBy: actor,
      ...(migration ? { migration } : {}),
    };
    await admission?.();
    try {
      await this.families.create(record);
    } catch (error) {
      const current = await this.families.get({ family });
      if (!current || current.setDigest !== setDigest) throw error;
      return this.summary(current);
    }
    return this.summary(record);
  }
  submitPublisher = async (
    artifacts: string[],
    proof: PublisherAuthority,
    operationId: string,
  ) => {
    const grant = publisherClaims(proof, "submit");
    if (
      !Array.isArray(artifacts) ||
      artifacts.length < 1 ||
      artifacts.length > 2 ||
      new Set(artifacts).size !== artifacts.length
    )
      throw new StoreError({ code: "family_invalid", statusCode: 400 });
    const selected = artifacts.map(hex).sort(),
      catalog = this.catalog();
    if (!catalog.publisherArtifact || !this.publisher().authorizeOwned)
      throw new StoreError({
        code: "publishing_owner_unavailable",
        statusCode: 503,
      });
    await this.publisher().authorizeOwned!(proof, "submit");
    const records: RecordData[] = [];
    for (const artifact of selected)
      records.push(await catalog.publisherArtifact(artifact, proof));
    const binding = requestDigest({ artifacts: selected });
    const result = await this.persistFamily(
      records,
      `cloud:${grant.account}`,
      undefined,
      async () => {
        await this.publisher().authorizeOwned!(proof, "submit");
        await admitPublisher(proof, "submit", operationId, binding);
        checkAdmission(proof, "submit", operationId, binding);
      },
    );
    return this.publisherSummary(result);
  };
  reconcilePublisher = async (artifact: string, proof: PublisherAuthority) => {
    const grant = publisherClaims(proof, "reconcile"),
      record = await this.familiesRecord(artifact);
    if (
      record.publisher !== grant.publisher ||
      !this.publisher().authorizeOwned
    )
      throw new StoreError({
        code: "publisher_artifact_mismatch",
        statusCode: 403,
      });
    await this.publisher().authorizeOwned!(proof, "reconcile", false);
    return this.publisherSummary(this.summary(record));
  };
  withdrawPublisher = async (
    artifact: string,
    proof: PublisherAuthority,
    operationId: string,
  ) => {
    const grant = publisherClaims(proof, "withdraw"),
      record = await this.familiesRecord(artifact);
    if (
      record.publisher !== grant.publisher ||
      !this.publisher().authorizeOwned
    )
      throw new StoreError({
        code: "publisher_artifact_mismatch",
        statusCode: 403,
      });
    await this.publisher().authorizeOwned!(proof, "withdraw", false);
    const binding = requestDigest({ artifact });
    await admitPublisher(proof, "withdraw", operationId, binding);
    checkAdmission(proof, "withdraw", operationId, binding);
    if (record.state !== "withdrawn")
      await this.families.withdraw(
        String(record.family),
        Number(record.revision),
        { actor: `cloud:${grant.account}`, artifact },
      );
    return this.publisherSummary(
      this.summary((await this.families.get({ family: record.family }))!),
    );
  };
  private publisherSummary(summary: RecordData): RecordData {
    const { decision, ...result } = summary;
    // Native Admin identity and audit metadata are not publisher credentials.
    return {
      ...result,
      ...(decision && typeof decision === "object"
        ? { reason: (decision as RecordData).reason }
        : {}),
    };
  }
  migrate = async (
    after: string,
    authority: Authority,
    legacy: () => Promise<RecordData[]>,
  ) => {
    const actor = requireAuthority(authority, "releases-migrate");
    if (after !== "" && !/^[a-f0-9]{64}$/.test(after))
      throw new StoreError({ code: "legacy_cursor_invalid", statusCode: 400 });
    const rows = await legacy();
    if (rows.length > 8)
      throw new StoreError({ code: "legacy_batch_invalid", statusCode: 503 });
    const outcomes: { artifact: string; state: string }[] = [];
    for (const row of rows) {
      const artifact = String(row.artifact);
      if (!/^[a-f0-9]{64}$/.test(artifact))
        throw new StoreError({
          code: "legacy_artifact_invalid",
          statusCode: 503,
        });
      try {
        const verified = await this.catalog().importLegacy(row, authority);
        const family = await this.persistFamily([verified], actor, {
          collection: "store_releases_0309",
          artifact,
          previousState: row.state ?? "published",
          sourceDigest: digest(row),
        });
        outcomes.push({ artifact, state: String(family.state) });
      } catch (error) {
        const normalized = StoreError.normalize(error, "migration");
        if (normalized.statusCode >= 500) throw normalized;
        outcomes.push({ artifact, state: "quarantined" });
      }
    }
    return {
      version: 1,
      outcomes,
      next: rows.length === 8 ? String(rows.at(-1)!.artifact) : null,
    };
  };
  query = async (
    after: string,
    state: string | undefined,
    authority: Authority,
  ) => {
    requireAuthority(authority, "reviews-read");
    if (
      (after !== "" && !/^[a-f0-9]{64}$/.test(after)) ||
      (state !== undefined &&
        !["pending", "approved", "rejected", "withdrawn"].includes(state))
    )
      throw new StoreError({ code: "review_query_invalid", statusCode: 400 });
    const rows = await this.families.query(after, state);
    const items = rows.slice(0, 24).map((r) => this.summary(r));
    return {
      version: 1,
      items,
      next: rows.length > 24 ? items.at(-1)!.family : null,
    };
  };
  detail = async (artifact: string, authority: Authority) => {
    requireAuthority(authority, "reviews-read");
    return this.familiesRecord(artifact);
  };
  decide = async (
    artifact: string,
    revision: number,
    decision: "approve" | "reject",
    reason: string,
    authority: Authority,
    revalidate?: () => Promise<Authority>,
  ) => {
    const actor = requireAuthority(
      authority,
      decision === "approve" ? "reviews-approve" : "reviews-reject",
    );
    if (
      !Number.isSafeInteger(revision) ||
      revision < 1 ||
      !["approve", "reject"].includes(decision) ||
      typeof reason !== "string" ||
      !reason.trim() ||
      Buffer.byteLength(reason) > 512 ||
      /[\p{Cc}\u200b-\u200f\u2028-\u202e\u2060-\u206f\ufeff]/u.test(reason)
    )
      throw new StoreError({
        code: "review_decision_invalid",
        statusCode: 400,
      });
    const record = await this.familiesRecord(artifact);
    const receipt = {
      version: 1,
      decision,
      actor,
      artifact,
      revision,
      setDigest: record.setDigest,
      reason: reason.trim(),
    };
    const receiptId = digest(receipt);
    if (record.state !== "pending") {
      if ((record.decision as RecordData | undefined)?.receiptId === receiptId)
        return this.summary(record);
      throw new StoreError({ code: "review_changed", statusCode: 409 });
    }
    if (
      record.setDigest !==
      digest((record.artifacts as RecordData[]).map((r) => r.artifact))
    )
      throw new StoreError({ code: "review_set_changed", statusCode: 409 });
    if (record.revision !== revision)
      throw new StoreError({ code: "review_changed", statusCode: 409 });
    await this.publisher().authorize(String(record.publisher));
    // Approval pins and re-verifies every exact signed object; no publisher text
    // or catalogue metadata can replace an artifact under a reviewer's cursor.
    if (decision === "approve")
      for (const r of record.artifacts as RecordData[]) {
        const current = await this.catalog().reverifyArtifact(
          String(r.artifact),
          authority,
        );
        if (digest(current) !== digest(r))
          throw new StoreError({
            code: "review_artifact_changed",
            statusCode: 409,
          });
      }
    await this.publisher().authorize(String(record.publisher));
    if (revalidate)
      requireAuthority(
        await revalidate(),
        decision === "approve" ? "reviews-approve" : "reviews-reject",
      );
    await this.families.decide(
      String(record.family),
      revision,
      { ...receipt, receiptId },
      decision === "approve" ? "approved" : "rejected",
    );
    await this.audit({
      actorUserUid: actor,
      action: `store.review.${decision}`,
      target: String(record.family),
      status: "success",
      payload: { artifact, revision, setDigest: record.setDigest, receiptId },
    });
    return this.summary((await this.families.get({ family: record.family }))!);
  };
  withdraw = async (artifact: string, authority: Authority) => {
    const actor = requireAuthority(authority, "releases-withdraw");
    const r = await this.familiesRecord(artifact);
    if (r.state !== "withdrawn")
      await this.families.withdraw(String(r.family), Number(r.revision), {
        actor,
        artifact,
      });
    return { artifact, withdrawn: true };
  };
  publicPage = async (
    after: string,
    limit: number,
    selected: CatalogueTarget,
  ) => {
    const rows = await this.families.published(after, limit);
    return rows.map((r) => {
      const artifact = (r.artifacts as RecordData[]).find((a) =>
        compatible(a, selected),
      );
      return artifact ?? { id: r.id };
    });
  };
  approved = async (artifact: string) => {
    const r = await this.familiesRecord(artifact);
    if (r.state !== "approved")
      throw new StoreError({ code: "artifact_missing", statusCode: 404 });
  };
  private async familiesRecord(artifact: string) {
    if (!/^[a-f0-9]{64}$/.test(artifact))
      throw new StoreError({ code: "artifact_invalid", statusCode: 400 });
    const record = await this.families.get({
      "artifacts.artifact": artifact,
    });
    if (!record)
      throw new StoreError({ code: "review_missing", statusCode: 404 });
    return record;
  }
  private summary(r: RecordData) {
    const first = (r.artifacts as RecordData[])[0]!;
    return {
      family: r.family,
      id: r.id,
      publisher: r.publisher,
      artifact: first.artifact,
      version: r.version,
      name: r.name,
      state: r.state,
      revision: r.revision,
      setDigest: r.setDigest,
      artifacts: (r.artifacts as RecordData[]).map((a) => ({
        artifact: a.artifact,
        compatibility: a.compatibility,
        bytes: a.bytes,
      })),
      ...(r.decision ? { decision: r.decision } : {}),
    };
  }
}
export default Gen.createModuleService(
  "store",
  ReviewEntity,
  model,
  ({ gen, service }): ReviewsService =>
    new ReviewsService(
      service,
      (): ReviewCatalog => gen.catalog.service,
      () => gen.publishers.service,
    ),
);
