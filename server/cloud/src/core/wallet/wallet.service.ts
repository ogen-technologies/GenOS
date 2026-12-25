import Gen from "@ogen-technologies/gen-node";
import { ServiceCoreWithoutEntity } from "@ogen-technologies/gen-node/service";
import type { Authority } from "../../services/authority";
import { CloudError } from "../../services/errors";
import {
  base64,
  digest,
  hex,
  integer,
  label,
  stable,
} from "../../services/validation";
import {
  portableInput,
  type PortableInput,
  type Portable,
} from "./portable.libs";
import type { SignatureVerifier } from "../../services/crypto/verifier";
import type {
  RecordRow,
  Repository,
  Transaction,
} from "../../services/persistence/records";
import { MongoRepository } from "../../services/persistence/mongo";
import { IdentityService } from "../identity/identity.service";
import { WalletEntity, type KeyInput } from "./wallet.entity";
import model from "./wallet.model";
export class WalletService extends ServiceCoreWithoutEntity {
  constructor(
    private readonly persistence: Repository,
    private readonly clock: () => number = () => Math.floor(Date.now() / 1000),
    private readonly verifier?: SignatureVerifier,
  ) {
    super();
  }
  private now() {
    return integer(this.clock(), 1);
  }
  private async write(
    proof: Authority,
    operationId: string,
    expectedRevision: number,
    input: object,
    event: string,
    change: (tx: Transaction, account: string) => Promise<object>,
    requestBody?: object,
  ) {
    hex(operationId);
    integer(expectedRevision);
    const binding = digest(stable({ event, expectedRevision, input }));
    const requestDigest = digest(
      stable(
        requestBody ??
          ("label" in input
            ? { operationId, expectedRevision, key: input }
            : { operationId, expectedRevision, ...input }),
      ),
    );
    return this.persistence.run(async (tx) => {
      const actor = await IdentityService.current(tx, proof, this.now());
      const receiptKey = `receipt:${actor.account}:${operationId}`;
      const receipt = await tx.read(receiptKey);
      if (receipt) {
        if (receipt.payload.binding !== binding)
          throw new CloudError("cloud_operation_conflict", 409);
        return receipt.payload.result as Record<string, unknown>;
      }
      const key = `wallet:${actor.account}`;
      const previous = await tx.read(key);
      const revision = previous?.revision ?? 0;
      if (revision !== expectedRevision)
        throw new CloudError("cloud_revision_changed", 409);
      const sequence = Number(previous?.payload.sequence ?? 0) + 1;
      if (sequence > 1000000)
        throw new CloudError("cloud_audit_capacity_requires_archive", 409);
      const result = await change(tx, actor.account);
      const eventBody = {
        sequence,
        event,
        operationId,
        actor: actor.device,
        at: this.now(),
        revision: revision + 1,
        binding,
        keyId: (input as { keyId?: string }).keyId ?? null,
        previousHash: previous?.payload.head ?? "0".repeat(64),
      };
      const eventHash = digest(stable(eventBody));
      await tx.insert({
        key: `audit:${actor.account}:${String(sequence).padStart(16, "0")}`,
        kind: "audit",
        account: actor.account,
        revision: 1,
        payload: { ...eventBody, hash: eventHash },
      });
      const next: RecordRow = {
        key,
        kind: "wallet",
        account: actor.account,
        revision: revision + 1,
        payload: { sequence, head: eventHash },
      };
      if (previous) await tx.replace(next, revision);
      else await tx.insert(next);
      const response = {
        ...result,
        revision: revision + 1,
        auditSequence: sequence,
        auditHead: eventHash,
      };
      await tx.insert({
        key: receiptKey,
        kind: "receipt",
        account: actor.account,
        revision: 1,
        payload: { binding, requestDigest, result: response },
      });
      return response;
    });
  }
  put = async (
    proof: Authority,
    operationId: string,
    expectedRevision: number,
    value: KeyInput,
  ) => {
    const key = WalletEntity.key(value);
    return this.write(
      proof,
      operationId,
      expectedRevision,
      key,
      "key.created",
      async (tx, account) => {
        if (await tx.read(`key:${account}:${key.keyId}`))
          throw new CloudError("cloud_key_exists", 409);
        if ((await tx.page("key", account, "", 129)).length >= 128)
          throw new CloudError("cloud_key_capacity", 409);
        await this.recipients(tx, account, key);
        const payload = {
          ...key,
          version: 1,
          status: "active",
          createdAt: this.now(),
          updatedAt: this.now(),
        };
        await tx.insert({
          key: `key:${account}:${key.keyId}`,
          kind: "key",
          account,
          revision: 1,
          payload,
        });
        await tx.insert({
          key: `version:${account}:${key.keyId}:00000001`,
          kind: "key-version",
          account,
          revision: 1,
          payload,
        });
        return { key: WalletEntity.public(payload) };
      },
    );
  };
  operation = async (proof: Authority, operationId: string) =>
    this.persistence.run(async (tx) => {
      const p = await IdentityService.current(tx, proof, this.now());
      const receipt = await tx.read(`receipt:${p.account}:${hex(operationId)}`);
      if (!receipt) return { found: false, operationId };
      const result = receipt.payload.result as Record<string, unknown>;
      return {
        found: true,
        operationId,
        requestDigest: receipt.payload.requestDigest ?? null,
        revision: result.revision,
        auditSequence: result.auditSequence,
        auditHead: result.auditHead,
      };
    });
  private async portableRecipients(
    tx: Transaction,
    account: string,
    key: Portable,
    actorDevice: string,
    receivingPublic?: string,
  ) {
    let recoveryPresent = false;
    for (const recipient of key.recipients) {
      const device = await tx.read(`device:${recipient.deviceId}`);
      if (device?.payload.active && device.account === account) {
        if (recipient.deviceId === actorDevice && receivingPublic) {
          const publicDigest = digest(base64(receivingPublic, 1184, 1184));
          if (
            publicDigest !== recipient.publicDigest ||
            recipient.keyVersion !== 1 ||
            (device.payload.receivingPublic &&
              device.payload.receivingPublic !== receivingPublic)
          )
            throw new CloudError("cloud_receiver_binding_changed", 409);
          if (!device.payload.receivingPublic)
            await tx.replace(
              {
                ...device,
                revision: device.revision + 1,
                payload: {
                  ...device.payload,
                  receivingPublic,
                  receivingKeyVersion: 1,
                  receivingPublicDigest: publicDigest,
                },
              },
              device.revision,
            );
          else await tx.fence(device.key, device.revision);
        } else if (
          device.payload.receivingPublicDigest !== recipient.publicDigest ||
          device.payload.receivingKeyVersion !== recipient.keyVersion
        )
          throw new CloudError("cloud_receiver_key_not_admitted", 403);
        else await tx.fence(device.key, device.revision);
        continue;
      }
      const current = await tx.read(`recovery:${account}`);
      const recovery =
        current?.payload.epoch === recipient.keyVersion
          ? current
          : await tx.read(
              `recovery-pending:${account}:${recipient.keyVersion}`,
            );
      const admitted =
        recovery?.payload.active ||
        (recovery?.payload.verifiedPossession &&
          recipient.keyVersion === Number(current?.payload.epoch ?? 0) + 1);
      if (
        !(key.policy & 2) ||
        !admitted ||
        recovery?.payload.receivingPublicDigest !== recipient.deviceId ||
        recovery.payload.receivingPublicDigest !== recipient.publicDigest ||
        recovery.payload.epoch !== recipient.keyVersion
      )
        throw new CloudError("cloud_recipient_not_admitted", 403);
      recoveryPresent = true;
      if (current && recovery.key !== current.key)
        await tx.fence(current.key, current.revision);
      await tx.fence(recovery.key, recovery.revision);
    }
    if (key.policy & 2 && !recoveryPresent)
      throw new CloudError("cloud_recovery_recipient_required", 403);
  }
  putPortable = async (
    proof: Authority,
    operationId: string,
    expectedRevision: number,
    mode: "create" | "rotate" | "rewrap" | "migrate",
    value: PortableInput,
  ) => {
    const parsed = portableInput(value);
    const signer = await this.persistence.run(async (tx) => {
      const p = await IdentityService.current(tx, proof, this.now());
      const device = (await tx.read(`device:${p.device}`))!;
      if (parsed.accountId !== p.account)
        throw new CloudError("cloud_portable_account", 403);
      if (
        Buffer.from(String(device.payload.publicKey), "base64").equals(
          parsed.signer,
        )
      )
        return parsed.signer;
      const recovery = await tx.read(`recovery:${p.account}`);
      if (
        !recovery?.payload.active ||
        device.payload.recoveredEpoch !== recovery.payload.epoch ||
        this.now() > Number(device.payload.recoveredUntil) ||
        !Buffer.from(
          String(recovery.payload.authenticationPublic),
          "base64",
        ).equals(parsed.signer)
      )
        throw new CloudError("cloud_portable_signer_not_admitted", 403);
      return parsed.signer;
    });
    if (
      !this.verifier ||
      !(await this.verifier.verify(
        signer,
        parsed.unsigned,
        parsed.signature,
        "ogen.cloud.portfolio.manifest.v2",
      ))
    )
      throw new CloudError("cloud_portable_signature", 403);
    const requestBody = JSON.parse(
      JSON.stringify({ operationId, expectedRevision, mode, ...value }),
    );
    return this.write(
      proof,
      operationId,
      expectedRevision,
      {
        keyId: parsed.keyId,
        mode,
        envelopeDigest: parsed.envelopeDigest,
        label: parsed.label,
        notBefore: parsed.notBefore,
        expiresAt: parsed.expiresAt,
      },
      `key.portable_${mode}`,
      async (tx, account) => {
        const p = await IdentityService.current(tx, proof, this.now());
        const currentDevice = (await tx.read(`device:${p.device}`))!;
        if (
          !Buffer.from(
            String(currentDevice.payload.publicKey),
            "base64",
          ).equals(parsed.signer)
        ) {
          const recovery = await tx.read(`recovery:${account}`);
          if (
            !recovery?.payload.active ||
            currentDevice.payload.recoveredEpoch !== recovery.payload.epoch ||
            this.now() > Number(currentDevice.payload.recoveredUntil) ||
            !Buffer.from(
              String(recovery.payload.authenticationPublic),
              "base64",
            ).equals(parsed.signer)
          )
            throw new CloudError("cloud_portable_signer_revoked", 403);
        }
        const old = await tx.read(`key:${account}:${parsed.keyId}`);
        if (mode === "create") {
          if (
            old ||
            parsed.materialVersion !== 1 ||
            parsed.envelopeRevision !== 1 ||
            parsed.previousManifest !== "0".repeat(64)
          )
            throw new CloudError("cloud_portable_creation_conflict", 409);
          if ((await tx.page("key", account, "", 129)).length >= 128)
            throw new CloudError("cloud_key_capacity", 409);
        } else {
          if (!old || old.payload.status !== "active")
            throw new CloudError("cloud_key_not_active", 409);
          if (mode === "migrate") {
            if (
              old.payload.format === 2 ||
              old.payload.algorithm !== parsed.algorithm ||
              old.payload.fingerprint !== parsed.fingerprint ||
              old.payload.version !== parsed.materialVersion ||
              parsed.envelopeRevision !== 1
            )
              throw new CloudError("cloud_portable_migration_mismatch", 409);
          } else if (mode === "rotate") {
            if (
              old.payload.algorithm !== parsed.algorithm ||
              old.payload.fingerprint === parsed.fingerprint ||
              Number(old.payload.materialVersion ?? old.payload.version) + 1 !==
                parsed.materialVersion ||
              parsed.envelopeRevision !== 1
            )
              throw new CloudError("cloud_rotation_requires_new_material", 409);
          } else if (mode === "rewrap") {
            if (old.payload.format !== 2)
              throw new CloudError(
                "cloud_explicit_portable_migration_required",
                409,
              );
            if (
              old.payload.algorithm !== parsed.algorithm ||
              old.payload.fingerprint !== parsed.fingerprint ||
              old.payload.materialVersion !== parsed.materialVersion ||
              Number(old.payload.envelopeRevision) + 1 !==
                parsed.envelopeRevision ||
              old.payload.envelopeDigest !== parsed.previousManifest ||
              old.payload.materialDigest !== parsed.materialDigest
            )
              throw new CloudError(
                "cloud_rewrap_cannot_change_material_or_usage",
                409,
              );
          } else throw new CloudError("cloud_portable_mode");
        }
        await this.portableRecipients(
          tx,
          account,
          parsed,
          p.device,
          parsed.receivingPublic,
        );
        const version = Number(old?.payload.version ?? 0) + 1;
        if (version > 256) throw new CloudError("cloud_version_capacity", 409);
        const payload = {
          format: 2,
          keyId: parsed.keyId,
          label: parsed.label,
          algorithm: parsed.algorithm,
          purposes:
            parsed.algorithm === "ML-DSA-65"
              ? ["sign", "verify"]
              : ["encrypt", "decrypt"],
          fingerprint: parsed.fingerprint,
          origin: mode === "migrate" ? "imported" : "generated",
          version,
          materialVersion: parsed.materialVersion,
          envelopeRevision: parsed.envelopeRevision,
          envelopeDigest: parsed.envelopeDigest,
          materialDigest: parsed.materialDigest,
          policy: parsed.policy,
          portableEnvelope: parsed.encoded,
          recipients: parsed.recipients,
          notBefore: parsed.notBefore,
          expiresAt: parsed.expiresAt,
          exportable: false,
          status: "active",
          createdAt: old?.payload.createdAt ?? this.now(),
          updatedAt: this.now(),
        };
        if (old)
          await tx.replace(
            { ...old, revision: old.revision + 1, payload },
            old.revision,
          );
        else
          await tx.insert({
            key: `key:${account}:${parsed.keyId}`,
            kind: "key",
            account,
            revision: 1,
            payload,
          });
        await tx.insert({
          key: `version:${account}:${parsed.keyId}:${String(version).padStart(8, "0")}`,
          kind: "key-version",
          account,
          revision: 1,
          payload,
        });
        return { key: WalletEntity.public(payload) };
      },
      requestBody,
    );
  };
  portableEnvelope = async (
    proof: Authority,
    operationId: string,
    expectedRevision: number,
    keyId: string,
    version: number,
  ) => {
    hex(keyId);
    integer(version, 1, 256);
    const read = async (tx: Transaction, account: string) => {
      const p = await IdentityService.current(tx, proof, this.now());
      const head = await tx.read(`key:${account}:${keyId}`),
        row = await tx.read(
          `version:${account}:${keyId}:${String(version).padStart(8, "0")}`,
        );
      const device = (await tx.read(`device:${p.device}`))!,
        recovery = await tx.read(`recovery:${account}`);
      for (const record of [head, row]) {
        const own =
          record &&
          Number(record.payload.policy) & 1 &&
          (record.payload.recipients as { deviceId: string }[]).some(
            (x) => x.deviceId === p.device,
          );
        const recovering =
          record &&
          Number(record.payload.policy) & 2 &&
          recovery?.payload.active &&
          device.payload.recoveredEpoch === recovery.payload.epoch &&
          this.now() < Number(device.payload.recoveredUntil) &&
          (
            record.payload.recipients as {
              deviceId: string;
              keyVersion: number;
            }[]
          ).some(
            (x) =>
              x.deviceId === recovery.payload.receivingPublicDigest &&
              x.keyVersion === recovery.payload.epoch,
          );
        if (
          !record ||
          record.payload.format !== 2 ||
          record.payload.status !== "active" ||
          this.now() < Number(record.payload.notBefore) ||
          (Number(record.payload.expiresAt) !== 0 &&
            this.now() >= Number(record.payload.expiresAt)) ||
          (!own && !recovering)
        )
          throw new CloudError("cloud_portable_sync_denied", 403);
      }
      return {
        key: WalletEntity.public(row!.payload),
        envelope: row!.payload.portableEnvelope,
      };
    };
    const receipt = await this.write(
      proof,
      operationId,
      expectedRevision,
      { keyId, version },
      "key.portable_read",
      async (tx, account) => {
        await read(tx, account);
        return { keyId, version };
      },
    );
    return this.persistence.run(async (tx) => {
      const p = await IdentityService.current(tx, proof, this.now());
      return { ...receipt, ...(await read(tx, p.account)) };
    });
  };
  private async recipients(tx: Transaction, account: string, key: KeyInput) {
    for (const recipient of key.recipients) {
      const device = await tx.read(`device:${recipient.deviceId}`);
      if (!device?.payload.active || device.account !== account)
        throw new CloudError("cloud_recipient_not_admitted", 403);
    }
  }
  rotate = async (
    proof: Authority,
    operationId: string,
    expectedRevision: number,
    value: KeyInput,
  ) => {
    const key = WalletEntity.key(value);
    return this.write(
      proof,
      operationId,
      expectedRevision,
      key,
      "key.rotated",
      async (tx, account) => {
        const previous = await tx.read(`key:${account}:${key.keyId}`);
        if (!previous) throw new CloudError("cloud_not_found", 404);
        if (previous.payload.status !== "active")
          throw new CloudError("cloud_key_revoked", 409);
        if (
          previous.payload.algorithm !== key.algorithm ||
          previous.payload.fingerprint === key.fingerprint
        )
          throw new CloudError("cloud_rotation_requires_new_material", 409);
        const version = Number(previous.payload.version) + 1;
        if (version > 256) throw new CloudError("cloud_version_capacity", 409);
        await this.recipients(tx, account, key);
        const payload = {
          ...key,
          version,
          status: "active",
          createdAt: previous.payload.createdAt,
          updatedAt: this.now(),
          previousFingerprint: previous.payload.fingerprint,
        };
        await tx.replace(
          { ...previous, revision: previous.revision + 1, payload },
          previous.revision,
        );
        await tx.insert({
          key: `version:${account}:${key.keyId}:${String(version).padStart(8, "0")}`,
          kind: "key-version",
          account,
          revision: 1,
          payload,
        });
        return { key: WalletEntity.public(payload) };
      },
    );
  };
  rewrap = async (
    proof: Authority,
    operationId: string,
    expectedRevision: number,
    value: KeyInput,
  ) => {
    const key = WalletEntity.key(value);
    return this.write(
      proof,
      operationId,
      expectedRevision,
      key,
      "key.rewrapped",
      async (tx, account) => {
        const previous = await tx.read(`key:${account}:${key.keyId}`);
        if (!previous) throw new CloudError("cloud_not_found", 404);
        if (previous.payload.status !== "active")
          throw new CloudError("cloud_key_revoked", 409);
        if (
          previous.payload.fingerprint !== key.fingerprint ||
          previous.payload.algorithm !== key.algorithm ||
          stable(previous.payload.purposes) !== stable(key.purposes)
        )
          throw new CloudError(
            "cloud_rewrap_cannot_change_material_or_usage",
            409,
          );
        const version = Number(previous.payload.version) + 1;
        if (version > 256) throw new CloudError("cloud_version_capacity", 409);
        await this.recipients(tx, account, key);
        const payload = {
          ...key,
          version,
          status: "active",
          createdAt: previous.payload.createdAt,
          updatedAt: this.now(),
        };
        await tx.replace(
          { ...previous, revision: previous.revision + 1, payload },
          previous.revision,
        );
        await tx.insert({
          key: `version:${account}:${key.keyId}:${String(version).padStart(8, "0")}`,
          kind: "key-version",
          account,
          revision: 1,
          payload,
        });
        return { key: WalletEntity.public(payload) };
      },
    );
  };
  versions = async (proof: Authority, keyId: string, after = 0, limit = 16) =>
    this.persistence.run(async (tx) => {
      const p = await IdentityService.current(tx, proof, this.now());
      hex(keyId);
      integer(after, 0, 256);
      integer(limit, 1, 32);
      const head = await tx.read(`key:${p.account}:${keyId}`);
      if (!head) throw new CloudError("cloud_not_found", 404);
      const end = Math.min(Number(head.payload.version), after + limit);
      const items: Record<string, unknown>[] = [];
      for (let version = after + 1; version <= end; version++) {
        const row = await tx.read(
          `version:${p.account}:${keyId}:${String(version).padStart(8, "0")}`,
        );
        if (!row) throw new CloudError("cloud_version_missing", 503);
        items.push(WalletEntity.public(row.payload));
      }
      return { items, next: end < Number(head.payload.version) ? end : null };
    });
  revoke = async (
    proof: Authority,
    operationId: string,
    expectedRevision: number,
    keyId: string,
    reason: string,
  ) =>
    this.write(
      proof,
      operationId,
      expectedRevision,
      { keyId: hex(keyId), reason: label(reason, 160) },
      "key.revoked",
      async (tx, account) => {
        const previous = await tx.read(`key:${account}:${keyId}`);
        if (!previous) throw new CloudError("cloud_not_found", 404);
        if (previous.payload.status !== "active")
          throw new CloudError("cloud_key_revoked", 409);
        const payload = {
          ...previous.payload,
          status: "revoked",
          revokedAt: this.now(),
          reason,
        };
        await tx.replace(
          { ...previous, revision: previous.revision + 1, payload },
          previous.revision,
        );
        return { key: WalletEntity.public(payload) };
      },
    );
  list = async (proof: Authority, after = "", limit = 32) =>
    this.persistence.run(async (tx) => {
      const p = await IdentityService.current(tx, proof, this.now());
      if (after) hex(after);
      integer(limit, 1, 32);
      const prefix = `key:${p.account}:`;
      const rows = await tx.page("key", p.account, prefix + after, limit + 1);
      const more = rows.length > limit;
      const page = rows.slice(0, limit);
      const head = await tx.read(`wallet:${p.account}`);
      return {
        revision: head?.revision ?? 0,
        auditHead: head?.payload.head ?? "0".repeat(64),
        items: page.map((row) => ({
          ...WalletEntity.public(row.payload),
          importable:
            row.payload.format === 2 &&
            row.payload.status === "active" &&
            (Number(row.payload.policy) & 1) !== 0 &&
            this.now() >= Number(row.payload.notBefore) &&
            (Number(row.payload.expiresAt) === 0 ||
              this.now() < Number(row.payload.expiresAt)) &&
            (row.payload.recipients as { deviceId: string }[]).some(
              (recipient) => recipient.deviceId === p.device,
            ),
        })),
        next: more ? page.at(-1)!.payload.keyId : null,
      };
    });
  audit = async (proof: Authority, after = 0, limit = 32) =>
    this.persistence.run(async (tx) => {
      const p = await IdentityService.current(tx, proof, this.now());
      integer(after);
      integer(limit, 1, 32);
      const rows = await tx.page(
        "audit",
        p.account,
        `audit:${p.account}:${String(after).padStart(16, "0")}`,
        limit + 1,
      );
      const more = rows.length > limit;
      const page = rows.slice(0, limit);
      return {
        items: page.map((row) => row.payload),
        next: more ? page.at(-1)!.payload.sequence : null,
      };
    });
  /** Descending bounded reads connect directly to a client-held audit pin.
   * This avoids replaying the whole account history for every visible page. */
  history = async (proof: Authority, before: number, limit = 8) =>
    this.persistence.run(async (tx) => {
      const p = await IdentityService.current(tx, proof, this.now());
      integer(before, 1);
      integer(limit, 1, 8);
      const head = await tx.read(`wallet:${p.account}`);
      const sequence = Number(head?.payload.sequence ?? 0);
      if (before > sequence + 1)
        throw new CloudError("cloud_audit_rollback", 409);
      const items: Record<string, unknown>[] = [];
      for (let next = before - 1; next > 0 && items.length < limit; next--) {
        const row = await tx.read(
          `audit:${p.account}:${String(next).padStart(16, "0")}`,
        );
        if (!row) throw new CloudError("cloud_audit_history_missing", 503);
        items.push(row.payload);
      }
      const last = items.at(-1)?.sequence as number | undefined;
      return { items, next: last && last > 1 ? last - 1 : null };
    });
  private async envelope(
    tx: Transaction,
    proof: Authority,
    account: string,
    keyId: string,
    version: number,
  ) {
    const principal = await IdentityService.current(tx, proof, this.now());
    const head = await tx.read(`key:${account}:${keyId}`);
    if (!head) throw new CloudError("cloud_not_found", 404);
    if (head.payload.status !== "active")
      throw new CloudError("cloud_key_revoked", 403);
    if (
      !head.payload.exportable ||
      !(head.payload.recipients as { deviceId: string }[]).some(
        (r) => r.deviceId === principal.device,
      )
    )
      throw new CloudError("cloud_key_export_denied", 403);
    if (
      this.now() < Number(head.payload.notBefore) ||
      (Number(head.payload.expiresAt) !== 0 &&
        this.now() >= Number(head.payload.expiresAt))
    )
      throw new CloudError("cloud_key_expired_or_not_ready", 403);
    const row = await tx.read(
      `version:${account}:${keyId}:${String(version).padStart(8, "0")}`,
    );
    if (!row) throw new CloudError("cloud_not_found", 404);
    if (!row.payload.exportable)
      throw new CloudError("cloud_key_export_denied", 403);
    if (
      this.now() < Number(row.payload.notBefore) ||
      (Number(row.payload.expiresAt) !== 0 &&
        this.now() >= Number(row.payload.expiresAt))
    )
      throw new CloudError("cloud_key_expired_or_not_ready", 403);
    const recipients = row.payload.recipients as {
      deviceId: string;
      wrappedKey: string;
    }[];
    const recipient = recipients.find((r) => r.deviceId === principal.device);
    if (!recipient) throw new CloudError("cloud_recipient_not_admitted", 403);
    return {
      key: WalletEntity.public(row.payload),
      sealed: row.payload.sealed,
      recipient,
    };
  }
  exportEnvelope = async (
    proof: Authority,
    operationId: string,
    expectedRevision: number,
    keyId: string,
    version: number,
  ) => {
    hex(keyId);
    integer(version, 1, 256);
    const receipt = await this.write(
      proof,
      operationId,
      expectedRevision,
      { keyId, version },
      "key.envelope_read",
      async (tx, account) => {
        await this.envelope(tx, proof, account, keyId, version);
        // Receipts and audit never retain a returned envelope or a wrapped key.
        return { keyId, version };
      },
    );
    return this.persistence.run(async (tx) => {
      const principal = await IdentityService.current(tx, proof, this.now());
      return {
        ...receipt,
        ...(await this.envelope(tx, proof, principal.account, keyId, version)),
      };
    });
  };
}
export default Gen.createModuleService(
  "cloud",
  WalletEntity,
  model,
  ({ gen, service }) =>
    new WalletService(new MongoRepository(service.repository), undefined, {
      verify: (...args) => gen.identity.service.verifySignature(...args),
    }),
);
