import Gen from "@ogen-technologies/gen-node";
import model from "./catalog.model";
import {
  ServiceCore,
  ServiceCoreWithoutEntity,
} from "@ogen-technologies/gen-node/service";
import { StoreError } from "../../services/errors";
import { ReleaseEntity } from "./catalog.entity";
import { CatalogueRepository } from "./catalog.repository";
import { PACKAGE_LIMIT, hash } from "./package";
import type { PublishersService } from "../publishers/publishers.service";
import { getStoreServices } from "../../services";
import { requireAuthority, type Authority } from "../../services/authority";
import {
  compatible,
  DEFAULT_TARGET,
  deriveCompatibility,
  target,
  type CatalogueTarget,
} from "./compatibility";
import type { Manifest, VerifiedRelease } from "./package";
import {
  publisherClaims,
  admitPublisher,
  checkAdmission,
  revalidatePublisher,
  type PublisherAuthority,
} from "../publishing/publishing.authority";
import { hex as publisherHex } from "../publishing/publishing.client";
interface PublicReleases {
  publicPage(
    after: string,
    limit: number,
    target: CatalogueTarget,
  ): Promise<Record<string, unknown>[]>;
  approved(artifact: string): Promise<void>;
  withdraw(
    artifact: string,
    authority: Authority,
  ): Promise<{ artifact: string; withdrawn: boolean }>;
}
type Services = {
  crypto: { verify(bytes: Uint8Array): Promise<VerifiedRelease> };
  artifacts: {
    put(bytes: Buffer, artifact: string): Promise<void>;
    get(artifact: string): Promise<Buffer>;
  };
};
export class CatalogueService extends ServiceCoreWithoutEntity {
  constructor(
    private readonly core: ServiceCore,
    private readonly publishers: () => PublishersService,
    private readonly services: () => Services = getStoreServices,
    private readonly publicReleases?: () => PublicReleases,
  ) {
    super();
  }
  list = async (
    after = "",
    limit = 24,
    selected: CatalogueTarget = DEFAULT_TARGET,
  ) => {
    selected = target(selected);
    if (
      (after !== "" && !/^[a-f0-9]{64}$/.test(after)) ||
      !Number.isInteger(limit) ||
      limit < 1 ||
      limit > 32
    )
      throw new StoreError({
        code: "catalogue_query_invalid",
        statusCode: 400,
      });
    const records = this.publicReleases
      ? await this.publicReleases().publicPage(after, limit, selected)
      : await new CatalogueRepository(this.core.repository).page(after, limit);
    const items: Record<string, unknown>[] = [];
    // Include the worst-case cursor/envelope before appending any release.
    let bytes = Buffer.byteLength(
      JSON.stringify({ version: 1, items: [], next: "0".repeat(64) }),
    );
    let cursor = after;
    let truncated = false;
    for (const record of records) {
      if (!compatible(record, selected)) {
        cursor = String(record.id);
        continue;
      }
      try {
        await this.publishers().authorize(String(record.publisher));
      } catch (error) {
        if (error instanceof StoreError && error.statusCode === 403) {
          cursor = String(record.id);
          continue;
        }
        throw error;
      }
      const manifest = structuredClone(record.manifest as Manifest);
      if (manifest.integration) manifest.integration.actions = [];
      const item = {
        ...record,
        description: manifest.description,
        manifest,
        compatibility: deriveCompatibility(record.manifest as Manifest),
      };
      const size =
        Buffer.byteLength(JSON.stringify(item)) + (items.length ? 1 : 0);
      if (bytes + size > 64 * 1024) {
        if (items.length === 0)
          throw new StoreError({
            code: "catalogue_record_oversize",
            statusCode: 503,
          });
        truncated = true;
        break;
      }
      items.push(item);
      bytes += size;
      cursor = String(record.id);
    }
    return {
      version: 1,
      items,
      next: truncated || records.length === limit ? cursor : null,
    };
  };

  #verify = async (encoded: string) => {
    if (
      encoded.length > Math.ceil(PACKAGE_LIMIT / 3) * 4 ||
      !/^[-A-Za-z0-9+/]*={0,2}$/.test(encoded)
    )
      throw new StoreError({ code: "package_invalid", statusCode: 400 });
    const bytes = Buffer.from(encoded, "base64");
    if (bytes.toString("base64") !== encoded)
      throw new StoreError({ code: "package_invalid", statusCode: 400 });
    const services = this.services();
    const verified = await services.crypto.verify(bytes);
    await this.publishers().authorize(verified.publisher);
    return { services, verified, bytes };
  };
  #persist = async (
    encoded: string,
    actor: string,
    state: "draft" | "published",
    guard?: {
      check: (release: VerifiedRelease) => void;
      admit: () => Promise<void>;
      current: () => void;
    },
  ) => {
    const { services, verified, bytes } = await this.#verify(encoded);
    guard?.check(verified);
    const prior = await this.core.repository.findOne({
      id: verified.id,
      version: verified.manifest.version,
      architecture: verified.manifest.target?.architecture ?? "aarch64",
    });
    if (prior) {
      if (prior.artifact === verified.artifact) {
        await guard?.admit();
        guard?.current();
        if (prior.state === "withdrawn")
          throw new StoreError({ code: "release_withdrawn", statusCode: 409 });
        if (state === "published" && prior.state === "draft")
          await new CatalogueRepository(this.core.repository).transition(
            prior,
            "published",
            actor,
          );
        return { id: verified.id, artifact: verified.artifact };
      }
      throw new StoreError({ code: "release_immutable", statusCode: 409 });
    }
    await services.artifacts.put(bytes, verified.artifact);
    await this.publishers().authorize(verified.publisher);
    await guard?.admit();
    guard?.current();
    // An immutable object is durable before any catalogue pointer can expose it.
    // A failed DB write leaves an unreferenced object, never a broken release.
    try {
      await this.core.repository.create(
        ReleaseEntity.fromVerified(verified, actor, state),
      );
    } catch (error) {
      const concurrent = await this.core.repository.findOne({
        id: verified.id,
        version: verified.manifest.version,
        architecture: verified.manifest.target?.architecture ?? "aarch64",
      });
      if (!concurrent) throw error;
      if (concurrent.artifact !== verified.artifact)
        throw new StoreError({ code: "release_immutable", statusCode: 409 });
      if (concurrent.state === "withdrawn")
        throw new StoreError({ code: "release_withdrawn", statusCode: 409 });
      if (state === "published" && concurrent.state === "draft")
        await new CatalogueRepository(this.core.repository).transition(
          concurrent,
          "published",
          actor,
        );
    }
    return { id: verified.id, artifact: verified.artifact };
  };

  stage = async (encoded: string, authority: Authority) =>
    this.#persist(
      encoded,
      requireAuthority(authority, "releases-stage"),
      "draft",
    );
  stagePublisher = async (
    encoded: string,
    proof: PublisherAuthority,
    operationId: string,
  ) => {
    const grant = publisherClaims(proof, "stage");
    if (encoded.length > Math.ceil(PACKAGE_LIMIT / 3) * 4)
      throw new StoreError({ code: "package_invalid", statusCode: 400 });
    const artifact = hash(Buffer.from(encoded, "base64")).toString("hex");
    await this.publishers().authorizeOwned(proof, "stage");
    return this.#persist(encoded, `cloud:${grant.account}`, "draft", {
      check: (release) => {
        if (
          release.publisher !== grant.publisher ||
          release.artifact !== artifact
        )
          throw new StoreError({
            code: "publisher_artifact_mismatch",
            statusCode: 403,
          });
      },
      admit: async () => {
        await this.publishers().authorizeOwned(proof, "stage");
        await admitPublisher(proof, "stage", operationId, artifact);
      },
      current: () => checkAdmission(proof, "stage", operationId, artifact),
    });
  };
  validatePublisher = async (encoded: string, proof: PublisherAuthority) => {
    const grant = publisherClaims(proof, "stage");
    await this.publishers().authorizeOwned(proof, "stage");
    const release = (await this.#verify(encoded)).verified;
    if (release.publisher !== grant.publisher || !release.manifestDigest)
      throw new StoreError({
        code: "publisher_artifact_mismatch",
        statusCode: 403,
      });
    await revalidatePublisher(proof, "stage");
    await this.publishers().authorizeOwned(proof, "stage");
    return {
      schema: "ogen.store.package-validation.v1",
      artifact: release.artifact,
      publisher: release.publisher,
      id: release.id,
      version: release.manifest.version,
      manifestDigest: release.manifestDigest,
      compatibility: deriveCompatibility(release.manifest),
      bytes: release.bytes,
      ...(release.project ? { project: release.project } : {}),
    };
  };
  publisherArtifact = async (artifact: string, proof: PublisherAuthority) => {
    const grant = publisherClaims(proof, "submit");
    publisherHex(artifact);
    await this.publishers().authorizeOwned(proof, "submit");
    const record = await this.#verifiedRecord(artifact);
    if (record.publisher !== grant.publisher)
      throw new StoreError({
        code: "publisher_artifact_mismatch",
        statusCode: 403,
      });
    return record;
  };
  publisherCandidate = async (artifact: string, proof: PublisherAuthority) => {
    const grant = publisherClaims(proof, "reconcile");
    publisherHex(artifact);
    await this.publishers().authorizeOwned(proof, "reconcile", false);
    const record = await this.#release(artifact);
    if (record.publisher !== grant.publisher)
      throw new StoreError({
        code: "publisher_artifact_mismatch",
        statusCode: 403,
      });
    return {
      schema: "ogen.store.staging-status.v1",
      artifact,
      id: record.id,
      publisher: record.publisher,
      version: record.version,
      state: record.state ?? "published",
    };
  };
  publish = async (_encoded: string, authority: Authority) => {
    requireAuthority(authority, "releases");
    if (this.publicReleases)
      throw new StoreError({ code: "review_required", statusCode: 409 });
    return this.#persist(
      _encoded,
      requireAuthority(authority, "releases"),
      "published",
    );
  };
  publishDraft = async (artifact: string, authority: Authority) => {
    const actor = requireAuthority(authority, "releases");
    if (this.publicReleases)
      throw new StoreError({ code: "review_required", statusCode: 409 });
    const record = await this.#release(artifact);
    if (record.state === "withdrawn")
      throw new StoreError({ code: "release_withdrawn", statusCode: 409 });
    // Revalidate immutable signed bytes and the current publisher at approval.
    const bytes = await this.services().artifacts.get(artifact);
    const verified = await this.services().crypto.verify(bytes);
    if (
      verified.artifact !== artifact ||
      verified.id !== record.id ||
      verified.manifest.version !== record.version ||
      verified.publisher !== record.publisher
    )
      throw new StoreError({ code: "release_changed", statusCode: 409 });
    await this.publishers().authorize(verified.publisher);
    await new CatalogueRepository(this.core.repository).transition(
      record,
      "published",
      actor,
    );
    return { id: verified.id, artifact };
  };
  withdraw = async (artifact: string, authority: Authority) => {
    if (this.publicReleases)
      return this.publicReleases().withdraw(artifact, authority);
    const actor = requireAuthority(authority, "releases-withdraw");
    const record = await this.#release(artifact);
    await new CatalogueRepository(this.core.repository).transition(
      record,
      "withdrawn",
      actor,
    );
    return { artifact, withdrawn: true };
  };
  candidate = async (artifact: string, authority: Authority) => {
    requireAuthority(authority, "releases-stage");
    const record = await this.#release(artifact);
    const state = record.state ?? "published";
    if (!["draft", "published", "withdrawn"].includes(String(state)))
      throw new StoreError({ code: "release_state_invalid", statusCode: 503 });
    return {
      id: record.id,
      artifact,
      publisher: record.publisher,
      version: record.version,
      state,
      revision: record.revision ?? 1,
      compatibility: deriveCompatibility(record.manifest as Manifest),
    };
  };
  importLegacy = async (
    record: Record<string, unknown>,
    authority: Authority,
  ) => {
    const actor = requireAuthority(authority, "releases-migrate");
    const artifact = String(record.artifact);
    if (!/^[a-f0-9]{64}$/.test(artifact))
      throw new StoreError({
        code: "legacy_artifact_invalid",
        statusCode: 400,
      });
    const bytes = await this.services().artifacts.get(artifact);
    const release = await this.services().crypto.verify(bytes);
    if (
      release.artifact !== artifact ||
      release.id !== record.id ||
      release.publisher !== record.publisher ||
      release.manifest.version !== record.version ||
      release.manifest.abi >= 5
    )
      throw new StoreError({
        code: "legacy_artifact_changed",
        statusCode: 409,
      });
    await this.#persist(bytes.toString("base64"), actor, "draft");
    return this.#verifiedRecord(artifact);
  };
  reviewArtifact = async (artifact: string, authority: Authority) => {
    requireAuthority(authority, "releases-stage");
    return this.#verifiedRecord(artifact);
  };
  reverifyArtifact = async (
    artifact: string,
    authority: Authority,
  ): Promise<Record<string, unknown>> => {
    requireAuthority(authority, "reviews-approve");
    return this.#verifiedRecord(artifact);
  };
  #verifiedRecord = async (
    artifact: string,
  ): Promise<Record<string, unknown>> => {
    const record = await this.#release(artifact);
    const bytes = await this.services().artifacts.get(artifact);
    try {
      const release = await this.services().crypto.verify(bytes);
      await this.publishers().authorize(release.publisher);
      if (
        release.artifact !== artifact ||
        release.id !== record.id ||
        release.publisher !== record.publisher ||
        release.manifest.version !== record.version ||
        JSON.stringify(release.manifest) !== JSON.stringify(record.manifest) ||
        JSON.stringify(release.project ?? null) !==
          JSON.stringify(record.project ?? null)
      )
        throw new StoreError({
          code: "review_artifact_changed",
          statusCode: 409,
        });
      return {
        id: release.id,
        publisher: release.publisher,
        artifact: release.artifact,
        version: release.manifest.version,
        name: release.manifest.name,
        bundle: release.manifest.bundle,
        manifest: release.manifest,
        ...(release.project ? { project: release.project } : {}),
        bytes: release.bytes,
        compatibility: deriveCompatibility(release.manifest),
      };
    } finally {
      bytes.fill(0);
    }
  };
  #release = async (artifact: string) => {
    if (!/^[a-f0-9]{64}$/.test(artifact))
      throw new StoreError({ code: "artifact_invalid", statusCode: 400 });
    const record = await this.core.repository.findOne({ artifact });
    if (!record)
      throw new StoreError({ code: "artifact_missing", statusCode: 404 });
    return record;
  };
  download = async (artifact: string): Promise<Buffer> => {
    const release = await this.#release(artifact);
    if (this.publicReleases) await this.publicReleases().approved(artifact);
    if (
      release.state === "withdrawn" ||
      (!this.publicReleases && release.state === "draft")
    )
      throw new StoreError({ code: "artifact_missing", statusCode: 404 });
    await this.publishers().authorize(String(release.publisher));
    const bytes = await this.services().artifacts.get(artifact);
    try {
      await this.publishers().authorize(String(release.publisher));
      const current = await this.#release(artifact);
      if (this.publicReleases) await this.publicReleases().approved(artifact);
      if (
        current.state === "withdrawn" ||
        (!this.publicReleases && current.state === "draft")
      )
        throw new StoreError({ code: "artifact_missing", statusCode: 404 });
      return bytes;
    } catch (error) {
      bytes.fill(0);
      throw error;
    }
  };
}

export default Gen.createModuleService(
  "store",
  ReleaseEntity,
  model,
  ({ gen, service }): CatalogueService =>
    new CatalogueService(
      service,
      () => gen.publishers.service,
      getStoreServices,
      (): PublicReleases => gen.reviews.service,
    ),
);
