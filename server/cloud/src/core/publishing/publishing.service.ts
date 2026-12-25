import Gen from "@ogen-technologies/gen-node";
import { ServiceCoreWithoutEntity } from "@ogen-technologies/gen-node/service";
import type { Authority, Principal } from "../../services/authority";
import { CloudError } from "../../services/errors";
import {
  base64,
  digest,
  hex,
  id,
  integer,
  origin,
  stable,
} from "../../services/validation";
import type {
  Repository,
  Transaction,
  RecordRow,
} from "../../services/persistence/records";
import { MongoRepository } from "../../services/persistence/mongo";
import type { SignatureVerifier } from "../../services/crypto/verifier";
import { IdentityService } from "../identity/identity.service";
import { identityAudit } from "../identity/identity.lifecycle";
import {
  PublishingEntity,
  PUBLISHING_CONTEXT,
  operation,
  type GrantInput,
  type GrantView,
  type KeyInput,
  type Operation,
  type PublisherAdmission,
} from "./publishing.entity";
import { requireStoreCaller, type StoreCaller } from "./publishing.authority";
import model from "./publishing.model";

const failure = (code: string, statusCode = 403): never => {
  throw new CloudError(code, statusCode);
};
type ActiveGrant = { grantId: string; expiresAt: number; active: boolean };
/** The account owner admits short, exact operations. It never grants Admin
 * privileges and does not claim an atomic transaction with the Store database. */
export class PublishingService extends ServiceCoreWithoutEntity {
  constructor(
    private readonly persistence: Repository,
    private readonly verifier: SignatureVerifier,
    private readonly audience: string,
    private readonly clock: () => number = () => Math.floor(Date.now() / 1000),
  ) {
    super();
  }
  private now() {
    origin(this.audience);
    return integer(this.clock(), 1);
  }
  private async key(
    tx: Transaction,
    account: string,
    keyId: string,
    version: number,
    publisher: string,
  ) {
    const row = await tx.read(`key:${account}:${keyId}`),
      now = this.now();
    if (
      !row ||
      row.account !== account ||
      row.payload.status !== "active" ||
      row.payload.algorithm !== "ML-DSA-65" ||
      Number(row.payload.materialVersion ?? row.payload.version) !== version ||
      row.payload.fingerprint !== publisher ||
      !Array.isArray(row.payload.purposes) ||
      !row.payload.purposes.includes("sign") ||
      Number(row.payload.notBefore ?? 0) > now ||
      (Number(row.payload.expiresAt ?? 0) !== 0 &&
        Number(row.payload.expiresAt) <= now)
    )
      failure("publishing_key_inactive");
    return row!;
  }
  private async rate(tx: Transaction, account: string) {
    const now = this.now(),
      key = `publishing-rate:${account}:${Math.floor(now / 60)}`,
      row = await tx.read(key);
    if (Number(row?.payload.count ?? 0) >= 20)
      failure("publishing_rate_limited", 429);
    const next: RecordRow = {
      key,
      kind: "rate",
      account,
      revision: (row?.revision ?? 0) + 1,
      payload: {
        count: Number(row?.payload.count ?? 0) + 1,
        expiresAt: now + 120,
      },
    };
    if (row) await tx.replace(next, row.revision);
    else await tx.insert(next);
  }
  private async index(tx: Transaction, account: string) {
    const row = await tx.read(`publishing-index:${account}`);
    const values = (row?.payload.items ?? []) as ActiveGrant[];
    if (!Array.isArray(values) || values.length > 32)
      failure("publishing_index_invalid", 503);
    return {
      row,
      items: values
        .filter((item) => integer(item.expiresAt, 1) > this.now())
        .map((item) => ({
          grantId: hex(item.grantId),
          expiresAt: item.expiresAt,
          active: item.active === true,
        })),
    };
  }
  private async saveIndex(
    tx: Transaction,
    account: string,
    previous: RecordRow | null,
    items: ActiveGrant[],
  ) {
    const active = items.filter((i) => i.active),
      retired = items.filter((i) => !i.active).slice(-16);
    if (active.length > 16) failure("publishing_active_grant_capacity", 409);
    const next: RecordRow = {
      key: `publishing-index:${account}`,
      kind: "publishing-index",
      account,
      revision: (previous?.revision ?? 0) + 1,
      payload: { items: [...active, ...retired] },
    };
    if (previous) await tx.replace(next, previous.revision);
    else await tx.insert(next);
  }
  keyChallenge = async (
    proof: Authority,
    input: KeyInput,
  ): Promise<{
    challengeId: string;
    publisher: string;
    message: string;
    expiresAt: number;
    audience: string;
  }> => {
    const value = PublishingEntity.key(input),
      publisher = digest(base64(value.publicKey, 1952, 1952));
    const challengeId = id(),
      nonce = id(),
      now = this.now();
    return this.persistence.run(async (tx) => {
      const actor = await IdentityService.current(tx, proof, now);
      await this.key(
        tx,
        actor.account,
        value.keyId,
        value.keyVersion,
        publisher,
      );
      await this.rate(tx, actor.account);
      const key = `publishing-challenge:${actor.account}:${value.operationId}`,
        prior = await tx.read(key);
      const binding = digest(stable(value));
      if (prior) {
        if (
          prior.payload.binding !== binding ||
          prior.payload.consumed ||
          Number(prior.payload.expiresAt) <= now
        )
          failure("publishing_challenge_used", 409);
        return {
          challengeId: hex(prior.payload.challengeId),
          publisher,
          message: String(prior.payload.message),
          expiresAt: integer(prior.payload.expiresAt, 1),
          audience: this.audience,
        };
      }
      const transcript = {
        schema: "ogen.store.publisher-proof.v1",
        audience: this.audience,
        account: actor.account,
        device: actor.device,
        keyId: value.keyId,
        keyVersion: value.keyVersion,
        publisher,
        label: value.label,
        operationId: value.operationId,
        challengeId,
        nonce,
        expiresAt: now + 120,
      };
      const message = Buffer.from(
        "OGEN-STORE-PUBLISHER-1\n" + stable(transcript),
      ).toString("base64");
      await tx.insert({
        key,
        kind: "challenge",
        account: actor.account,
        revision: 1,
        payload: {
          ...transcript,
          binding,
          message,
          publicKey: value.publicKey,
          consumed: false,
        },
      });
      await tx.insert({
        key: `publishing-challenge-id:${challengeId}`,
        kind: "challenge",
        account: actor.account,
        revision: 1,
        payload: { key, expiresAt: now + 120 },
      });
      return {
        challengeId,
        publisher,
        message,
        expiresAt: now + 120,
        audience: this.audience,
      };
    });
  };
  keyComplete = async (
    proof: Authority,
    challengeId: string,
    signature: string,
  ) => {
    hex(challengeId);
    const signed = base64(signature, 3309, 3309);
    const proposal = await this.persistence.run(async (tx) => {
      const actor = await IdentityService.current(tx, proof, this.now()),
        ref = await tx.read(`publishing-challenge-id:${challengeId}`);
      if (!ref || ref.account !== actor.account)
        failure("publishing_challenge_missing", 404);
      const row = await tx.read(String(ref!.payload.key));
      if (
        !row ||
        row.account !== actor.account ||
        row.payload.device !== actor.device ||
        row.payload.consumed ||
        Number(row.payload.expiresAt) <= this.now()
      )
        failure("publishing_challenge_used", 409);
      return row!;
    });
    const valid = await this.verifier.verify(
      base64(proposal.payload.publicKey, 1952, 1952),
      base64(proposal.payload.message, 1, 8192),
      signed,
      PUBLISHING_CONTEXT,
    );
    const result = await this.persistence.run(async (tx) => {
      const actor = await IdentityService.current(tx, proof, this.now()),
        row = await tx.read(proposal.key);
      if (
        !row ||
        row.revision !== proposal.revision ||
        row.payload.consumed ||
        row.payload.device !== actor.device ||
        Number(row.payload.expiresAt) <= this.now()
      )
        failure("publishing_challenge_used", 409);
      await tx.replace(
        {
          ...row!,
          revision: row!.revision + 1,
          payload: { ...row!.payload, consumed: true },
        },
        row!.revision,
      );
      if (!valid) return null;
      const publisher = hex(row!.payload.publisher),
        keyId = hex(row!.payload.keyId),
        version = integer(row!.payload.keyVersion, 1);
      const material = await this.key(
        tx,
        actor.account,
        keyId,
        version,
        publisher,
      );
      const key = `publishing-key:${publisher}`,
        prior = await tx.read(key);
      if (prior && prior.account !== actor.account)
        failure("publishing_key_already_owned", 409);
      const payload = {
        publisher,
        keyId,
        keyVersion: version,
        publicKey: String(row!.payload.publicKey),
        label: String(row!.payload.label),
        active: true,
      };
      const membership: RecordRow = {
        key,
        kind: "publishing-key",
        account: actor.account,
        revision: (prior?.revision ?? 0) + 1,
        payload,
      };
      await tx.fence(material.key, material.revision);
      if (prior) await tx.replace(membership, prior.revision);
      else await tx.insert(membership);
      await identityAudit(
        tx,
        actor.account,
        "publishing.key.proved",
        { publisher, keyId, keyVersion: version },
        this.now(),
      );
      return payload;
    });
    if (!result) failure("publishing_key_proof_invalid");
    return result;
  };
  issue = async (proof: Authority, input: GrantInput) => {
    const value = PublishingEntity.grant(input),
      now = this.now(),
      grantId = digest(Buffer.from(value.token, "hex"));
    if (value.expiresAt <= now || value.expiresAt > now + 900)
      failure("publishing_grant_expiry_invalid", 400);
    return this.persistence.run(async (tx) => {
      const actor = await IdentityService.current(tx, proof, now),
        membership = await tx.read(`publishing-key:${value.publisher}`);
      if (
        !membership ||
        membership.account !== actor.account ||
        !membership.payload.active ||
        membership.payload.keyVersion !== value.keyVersion
      )
        failure("publishing_key_unproved");
      const key = await this.key(
        tx,
        actor.account,
        hex(membership!.payload.keyId),
        value.keyVersion,
        value.publisher,
      );
      const sourceSession = (await tx.read(`session:${actor.session}`))!;
      if (value.expiresAt > Number(sourceSession.payload.expiresAt))
        failure("publishing_grant_expiry_invalid", 400);
      const binding = digest(
        stable({
          publisher: value.publisher,
          keyVersion: value.keyVersion,
          expiresAt: value.expiresAt,
          operations: value.operations,
          tokenDigest: grantId,
          account: actor.account,
          device: actor.device,
          session: actor.session,
        }),
      );
      const stored = await tx.read(`publishing-grant:${grantId}`);
      if (stored) {
        if (
          stored.account !== actor.account ||
          stored.payload.binding !== binding ||
          stored.payload.active !== true
        )
          failure("publishing_grant_token_used", 409);
        return this.view(stored);
      }
      // The bounded active index expires; token-digest tombstones do not.
      // Historic audit archival is separate from live publisher admission.
      const index = await this.index(tx, actor.account);
      if (index.items.filter((item) => item.active).length >= 16)
        failure("publishing_active_grant_capacity", 409);
      const row: RecordRow = {
        key: `publishing-grant:${grantId}`,
        kind: "publishing-grant",
        account: actor.account,
        revision: 1,
        payload: {
          binding,
          grantId,
          active: true,
          epoch: 1,
          source: actor,
          publisher: value.publisher,
          keyId: membership!.payload.keyId,
          keyVersion: value.keyVersion,
          publicKey: membership!.payload.publicKey,
          label: membership!.payload.label,
          audience: this.audience,
          operations: value.operations,
          expiresAt: value.expiresAt,
          admissions: 0,
        },
      };
      await tx.fence(membership!.key, membership!.revision);
      await tx.fence(key.key, key.revision);
      await tx.insert(row);
      await this.saveIndex(tx, actor.account, index.row, [
        ...index.items,
        { grantId, expiresAt: value.expiresAt, active: true },
      ]);
      await identityAudit(
        tx,
        actor.account,
        "publishing.grant.issued",
        {
          grantId,
          publisher: value.publisher,
          operations: value.operations,
          expiresAt: value.expiresAt,
        },
        now,
      );
      return this.view(row);
    });
  };
  private view(row: RecordRow): GrantView {
    const p = row.payload,
      source = p.source as Principal;
    return {
      schema: "ogen.store.publisher-grant.v1",
      grantId: hex(p.grantId),
      epoch: integer(p.epoch, 1),
      account: row.account,
      device: hex(source.device),
      publisher: hex(p.publisher),
      publicKey: String(p.publicKey),
      label: String(p.label),
      keyId: hex(p.keyId),
      keyVersion: integer(p.keyVersion, 1),
      audience: String(p.audience),
      operations: (p.operations as Operation[]).map(operation),
      expiresAt: integer(p.expiresAt, 1),
    };
  }
  private async live(
    tx: Transaction,
    token: string,
    audience: string,
    caller: StoreCaller,
  ) {
    requireStoreCaller(caller);
    hex(token);
    if (audience !== this.audience) failure("publishing_audience_invalid");
    const grantId = digest(Buffer.from(token, "hex")),
      row = await tx.read(`publishing-grant:${grantId}`);
    if (
      !row ||
      row.payload.active !== true ||
      row.payload.audience !== audience ||
      Number(row.payload.expiresAt) <= this.now()
    )
      failure("publishing_grant_inactive");
    await IdentityService.currentDelegation(
      tx,
      row!.payload.source as Principal,
      this.now(),
    );
    const membership = await tx.read(
      `publishing-key:${hex(row!.payload.publisher)}`,
    );
    if (
      !membership ||
      membership.account !== row!.account ||
      membership.payload.active !== true ||
      membership.payload.keyId !== row!.payload.keyId ||
      membership.payload.keyVersion !== row!.payload.keyVersion
    )
      failure("publishing_key_inactive");
    const key = await this.key(
      tx,
      row!.account,
      hex(row!.payload.keyId),
      integer(row!.payload.keyVersion, 1),
      hex(row!.payload.publisher),
    );
    await tx.fence(row!.key, row!.revision);
    await tx.fence(membership!.key, membership!.revision);
    await tx.fence(key.key, key.revision);
    return { ...row!, revision: row!.revision + 1 };
  }
  introspect = (token: string, audience: string, caller: StoreCaller) =>
    this.persistence.run(async (tx) =>
      this.view(await this.live(tx, token, audience, caller)),
    );
  admit = (
    token: string,
    audience: string,
    operationId: string,
    requested: Operation,
    requestDigest: string,
    caller: StoreCaller,
  ): Promise<PublisherAdmission> => {
    hex(operationId);
    hex(requestDigest);
    operation(requested);
    return this.persistence.run(async (tx) => {
      const row = await this.live(tx, token, audience, caller),
        grant = this.view(row);
      if (!grant.operations.includes(requested))
        failure("publishing_operation_forbidden");
      const key = `publishing-permit:${grant.grantId}:${operationId}`,
        prior = await tx.read(key);
      if (prior) {
        if (
          prior.payload.operation !== requested ||
          prior.payload.digest !== requestDigest ||
          prior.payload.epoch !== grant.epoch
        )
          failure("publishing_operation_conflict", 409);
        if (Number(prior.payload.expiresAt) <= this.now())
          failure("publishing_admission_expired", 409);
        return {
          schema: "ogen.store.publisher-admission.v1",
          permitId: hex(prior.payload.permitId),
          epoch: grant.epoch,
          operation: requested,
          operationId,
          digest: requestDigest,
          admittedAt: integer(prior.payload.admittedAt, 1),
          expiresAt: integer(prior.payload.expiresAt, 1),
          grant,
        };
      }
      const count = integer(row.payload.admissions ?? 0);
      if (count >= 64) failure("publishing_permit_capacity", 409);
      const permit = {
        schema: "ogen.store.publisher-admission.v1" as const,
        permitId: id(),
        epoch: grant.epoch,
        operation: requested,
        operationId,
        digest: requestDigest,
        admittedAt: this.now(),
        expiresAt: Math.min(this.now() + 15, grant.expiresAt),
      };
      await tx.insert({
        key,
        kind: "publishing-permit",
        account: grant.account,
        revision: 1,
        payload: permit,
      });
      await tx.replace(
        {
          ...row,
          revision: row.revision + 1,
          payload: { ...row.payload, admissions: count + 1 },
        },
        row.revision,
      );
      await identityAudit(
        tx,
        grant.account,
        "publishing.operation.admitted",
        {
          grantId: grant.grantId,
          operationId,
          operation: requested,
          digest: requestDigest,
          permitId: permit.permitId,
        },
        this.now(),
      );
      return { ...permit, grant };
    });
  };
  list = (proof: Authority) =>
    this.persistence.run(async (tx) => {
      const actor = await IdentityService.current(tx, proof, this.now());
      const index = await this.index(tx, actor.account);
      const selected = [
        ...index.items.filter((i) => i.active),
        ...index.items.filter((i) => !i.active),
      ].slice(0, 16);
      const grants: object[] = [];
      for (const item of selected) {
        const row = await tx.read(`publishing-grant:${item.grantId}`);
        if (!row || row.account !== actor.account)
          failure("publishing_index_invalid", 503);
        const { publicKey: _public, ...summary } = this.view(row!);
        grants.push({
          ...summary,
          active: row!.payload.active === true && item.active,
        });
      }
      return {
        grants,
      };
    });
  revoke = (proof: Authority, grantId: string, epoch: number) => {
    hex(grantId);
    integer(epoch, 1);
    return this.persistence.run(async (tx) => {
      const actor = await IdentityService.current(tx, proof, this.now()),
        row = await tx.read(`publishing-grant:${grantId}`);
      if (!row || row.account !== actor.account)
        failure("publishing_grant_missing", 404);
      if (row!.payload.active === false && row!.payload.epoch === epoch + 1)
        return { grantId, epoch: epoch + 1, revoked: true };
      if (row!.payload.epoch !== epoch || epoch >= Number.MAX_SAFE_INTEGER)
        failure("publishing_grant_changed", 409);
      await tx.replace(
        {
          ...row!,
          revision: row!.revision + 1,
          payload: { ...row!.payload, active: false, epoch: epoch + 1 },
        },
        row!.revision,
      );
      const index = await this.index(tx, actor.account);
      await this.saveIndex(
        tx,
        actor.account,
        index.row,
        index.items.map((item) =>
          item.grantId === grantId ? { ...item, active: false } : item,
        ),
      );
      await identityAudit(
        tx,
        actor.account,
        "publishing.grant.revoked",
        { grantId, epoch: epoch + 1 },
        this.now(),
      );
      return { grantId, epoch: epoch + 1, revoked: true };
    });
  };
}
export default Gen.createModuleService(
  "cloud",
  PublishingEntity,
  model,
  ({ gen, service }) =>
    new PublishingService(
      new MongoRepository(service.repository),
      { verify: (...args) => gen.identity.service.verifySignature(...args) },
      process.env.CLOUD_STORE_PUBLIC_URL ?? "",
    ),
);
