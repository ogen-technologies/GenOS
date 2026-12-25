/** Device and owner-only recovery workflows. All mutations remain inside the
 * Cloud repository transaction and recheck the original authority at commit. */
import { CloudError } from "../../services/errors";
import {
  base64,
  digest,
  hex,
  id,
  integer,
  label,
  stable,
  address,
} from "../../services/validation";
import type { Authority, Principal } from "../../services/authority";
import type {
  Repository,
  Transaction,
} from "../../services/persistence/records";
import type { SignatureVerifier } from "../../services/crypto/verifier";
import { IdentityService } from "./identity.service";
import { portable } from "../wallet/portable.libs";

export type DeviceProposal = {
  deviceId: string;
  publicKey: string;
  receivingPublic: string;
  label: string;
};
export function validatedDevice(value: DeviceProposal) {
  const publicKey = base64(value.publicKey, 1952, 1952),
    receiving = base64(value.receivingPublic, 1184, 1184),
    deviceId = hex(value.deviceId);
  if (digest(publicKey) !== deviceId)
    throw new CloudError("cloud_device_key_binding", 403);
  return {
    deviceId,
    publicKey: value.publicKey,
    publicKeyDigest: deviceId,
    receivingPublic: value.receivingPublic,
    receivingPublicDigest: digest(receiving),
    receivingKeyVersion: 1,
    label: label(value.label),
  };
}
const device = validatedDevice;
export async function identityAudit(
  tx: Transaction,
  account: string,
  event: string,
  data: object,
  now: number,
) {
  const head = (await tx.read(`account:${account}`))!;
  if (!head?.payload.active) throw new CloudError("cloud_account_revoked", 403);
  const sequence = Number(head.payload.identitySequence ?? 0) + 1;
  if (sequence > 100000)
    throw new CloudError("cloud_identity_audit_capacity", 409);
  const body = {
      sequence,
      event,
      at: now,
      ...data,
      previousHash: head.payload.identityHead ?? "0".repeat(64),
    },
    hash = digest(stable(body));
  await tx.insert({
    key: `identity-audit:${account}:${String(sequence).padStart(12, "0")}`,
    kind: "identity-audit",
    account,
    revision: 1,
    payload: { ...body, hash },
  });
  await tx.replace(
    {
      ...head,
      revision: head.revision + 1,
      payload: {
        ...head.payload,
        identitySequence: sequence,
        identityHead: hash,
      },
    },
    head.revision,
  );
}
function kit(encoded: string) {
  const bytes = base64(encoded, 12000, 16384);
  let offset = 0;
  const take = (n: number) => {
    if (offset + n > bytes.length || n < 0)
      throw new CloudError("cloud_recovery_kit_truncated");
    const out = bytes.subarray(offset, offset + n);
    offset += n;
    return out;
  };
  if (
    take(8).toString("binary") !== "OGRK\x02\0\0\0" ||
    take(2).readUInt16BE() !== 0x0309
  )
    throw new CloudError("cloud_recovery_kit_profile");
  const size = take(2).readUInt16BE();
  if (size > 253) throw new CloudError("cloud_recovery_origin");
  const audience = take(size).toString("utf8"),
    accountId = take(32).toString("hex"),
    epoch = integer(take(4).readUInt32BE(), 1, 0xffffffff);
  const auditSequence = take(8).readBigUInt64BE(),
    revision = take(8).readBigUInt64BE(),
    auditHead = take(32).toString("hex");
  if (
    auditSequence > BigInt(Number.MAX_SAFE_INTEGER) ||
    revision > BigInt(Number.MAX_SAFE_INTEGER)
  )
    throw new CloudError("cloud_recovery_checkpoint");
  const owner = take(1952),
    authentication = take(1952),
    receiving = take(1184);
  const authCapsule = take(80),
    receiveCapsule = take(112);
  if (
    authCapsule.subarray(0, 4).toString() !== "GCSL" ||
    authCapsule[6] !== 2 ||
    receiveCapsule.subarray(0, 4).toString() !== "GCSL" ||
    receiveCapsule[6] !== 1
  )
    throw new CloudError("cloud_recovery_capsules");
  const canaryBytes = take(integer(take(4).readUInt32BE(), 1, 8192)),
    canary = portable(canaryBytes.toString("base64"));
  const unsigned = bytes.subarray(0, offset),
    signature = take(3309);
  if (
    offset !== bytes.length ||
    canary.accountId !== accountId ||
    canary.algorithm !== "XGEN-K512" ||
    canary.recipients.length !== 1 ||
    canary.recipients[0]!.deviceId !== digest(receiving) ||
    canary.recipients[0]!.keyVersion !== epoch ||
    !canary.signer.equals(owner)
  )
    throw new CloudError("cloud_recovery_canary");
  return {
    bytes,
    unsigned,
    signature,
    owner,
    authentication,
    receiving,
    canary,
    audience,
    accountId,
    epoch,
    kitDigest: digest(bytes),
    ownerAnchor: digest(owner),
    authenticationPublic: authentication.toString("base64"),
    receivingPublic: receiving.toString("base64"),
    receivingPublicDigest: digest(receiving),
    auditSequence: Number(auditSequence),
    revision: Number(revision),
    auditHead,
    encoded,
  };
}
export class IdentityLifecycle {
  constructor(
    private readonly repo: Repository,
    private readonly verifier: SignatureVerifier,
    private readonly audience: string,
    private readonly clock: () => number,
  ) {}
  private now() {
    return integer(this.clock(), 1);
  }
  private async rate(tx: Transaction, bucket: string, limit: number) {
    const now = this.now(),
      window = Math.floor(now / 60),
      key = `rate:lifecycle:${bucket}:${window}`,
      old = await tx.read(key),
      count = Number(old?.payload.count ?? 0) + 1;
    if (count > limit) throw new CloudError("cloud_rate_limited", 429);
    const row = {
      key,
      kind: "rate" as const,
      account: "system",
      revision: (old?.revision ?? 0) + 1,
      payload: { count, expiresAt: (window + 2) * 60 },
    };
    if (old) await tx.replace(row, old.revision);
    else await tx.insert(row);
  }
  /** Attest an immutable receiver using the current profile identity. A new
   * device epoch may refresh its attestation, never rotate the receiving key. */
  bindReceiving = async (
    proof: Authority,
    operationId: string,
    receivingPublic: string,
    keyVersion: number,
    proofMessage: string,
    proofSignature: string,
  ) => {
    hex(operationId);
    if (integer(keyVersion, 1, 1) !== 1)
      throw new CloudError("cloud_receiver_version");
    const receiving = base64(receivingPublic, 1184, 1184),
      receivingPublicDigest = digest(receiving),
      message = base64(proofMessage, 1, 2048),
      signature = base64(proofSignature, 3309, 3309);
    const observe = async (tx: Transaction) => {
      const principal = await IdentityService.current(tx, proof, this.now());
      const device = await tx.read(`device:${principal.device}`),
        account = await tx.read(`account:${principal.account}`);
      if (!device || !account)
        throw new CloudError("cloud_receiver_unavailable", 403);
      if (
        device.payload.receivingPublic &&
        (device.payload.receivingPublic !== receivingPublic ||
          device.payload.receivingKeyVersion !== 1)
      )
        throw new CloudError("cloud_receiver_immutable", 409);
      const expected = Buffer.from(
        "OGEN-CLOUD-RECEIVER-1\n" +
          stable({
            schema: "ogen.device.receiver.v1",
            audience: this.audience,
            accountId: principal.account,
            deviceId: principal.device,
            deviceEpoch: principal.epoch,
            operationId,
            receivingPublicDigest,
            receivingKeyVersion: 1,
            usage: "portfolio.receive",
          }),
      );
      if (!expected.equals(message))
        throw new CloudError("cloud_receiver_binding", 403);
      return {
        principal,
        device,
        accountEpoch: integer(account.payload.epoch ?? 0),
      };
    };
    const observed = await this.repo.run(observe);
    const valid = await this.verifier.verify(
      base64(observed.device.payload.publicKey, 1952, 1952),
      message,
      signature,
      "ogen.cloud.device.approval.v2",
    );
    signature.fill(0);
    if (!valid) throw new CloudError("cloud_receiver_signature", 403);
    return this.repo.run(async (tx) => {
      const current = await observe(tx);
      if (
        current.principal.epoch !== observed.principal.epoch ||
        current.accountEpoch !== observed.accountEpoch ||
        current.device.payload.publicKey !== observed.device.payload.publicKey
      )
        throw new CloudError("cloud_receiver_binding", 403);
      const result = {
        deviceId: current.principal.device,
        deviceEpoch: current.principal.epoch,
        receivingPublicDigest,
        receivingKeyVersion: 1,
      };
      if (
        current.device.payload.receivingProof &&
        current.device.payload.receivingProofEpoch === current.principal.epoch
      )
        return result;
      await tx.replace(
        {
          ...current.device,
          revision: current.device.revision + 1,
          payload: {
            ...current.device.payload,
            receivingPublic,
            receivingPublicDigest,
            receivingKeyVersion: 1,
            receivingProof: {
              message: proofMessage,
              signature: proofSignature,
            },
            receivingProofEpoch: current.principal.epoch,
          },
        },
        current.device.revision,
      );
      await identityAudit(
        tx,
        current.principal.account,
        "device.receiving-attested",
        {
          actor: current.principal.device,
          deviceId: current.principal.device,
          deviceEpoch: current.principal.epoch,
          receivingPublicDigest,
          receivingKeyVersion: 1,
          operationId,
          usage: "portfolio.receive",
        },
        this.now(),
      );
      return result;
    });
  };
  beginEnrollment = async (
    proof: Authority,
    operationId: string,
    value: DeviceProposal,
  ) => {
    const candidate = device(value);
    hex(operationId);
    return this.repo.run(async (tx) => {
      const p = await IdentityService.current(tx, proof, this.now());
      await this.rate(tx, p.account, 12);
      const operationKey = `enrollment-operation:${p.account}:${operationId}`,
        binding = digest(stable(candidate)),
        previous = await tx.read(operationKey);
      if (previous) {
        if (
          previous.payload.binding !== binding ||
          previous.payload.session !== p.session
        )
          throw new CloudError("cloud_operation_conflict", 409);
        if (this.now() >= Number(previous.payload.expiresAt))
          throw new CloudError("cloud_enrollment_expired", 401);
        return previous.payload.response as {
          challengeId: string;
          expiresAt: number;
          message: string;
          accountId: string;
          deviceId: string;
        };
      }
      if (
        (await tx.read(`device:${candidate.deviceId}`)) ||
        (await tx.read(`binding:${candidate.deviceId}`))
      )
        throw new CloudError("cloud_device_already_bound", 409);
      if ((await tx.page("device", p.account, "", 65)).length >= 64)
        throw new CloudError("cloud_device_capacity", 409);
      const challengeId = id(),
        expiresAt = this.now() + 120,
        proposal = {
          schema: "ogen.device.enrollment.v2",
          audience: this.audience,
          accountId: p.account,
          approvingDeviceId: p.device,
          operationId,
          challengeId,
          nonce: id(),
          expiresAt,
          ...candidate,
        };
      const {
        publicKey: _public,
        receivingPublic: _receiving,
        ...transcript
      } = proposal;
      const message = Buffer.from("OGEN-CLOUD-DEVICE-2\n" + stable(transcript));
      await tx.insert({
        key: `enrollment:${challengeId}`,
        kind: "enrollment",
        account: p.account,
        revision: 1,
        payload: {
          proposal,
          message: message.toString("base64"),
          session: p.session,
          expiresAt,
          attempts: 0,
          consumed: false,
        },
      });
      const response = {
        challengeId,
        expiresAt,
        message: message.toString("base64"),
        accountId: p.account,
        deviceId: candidate.deviceId,
      };
      await tx.insert({
        key: operationKey,
        kind: "enrollment",
        account: p.account,
        revision: 1,
        payload: { binding, session: p.session, expiresAt, response },
      });
      return response;
    });
  };
  completeEnrollment = (
    proof: Authority,
    challengeId: string,
    newSignature: string,
    approvalSignature: string,
  ) =>
    this.finalizeEnrollment(
      (tx) => IdentityService.current(tx, proof, this.now()),
      challengeId,
      newSignature,
      approvalSignature,
    );
  /** Only another identity workflow may use a principal it persisted after
   * authentication. The session/device/account are still revalidated twice. */
  completeDelegatedEnrollment = (
    principal: Principal,
    challengeId: string,
    newSignature: string,
    approvalSignature: string,
    commit: (tx: Transaction, principal: Principal) => Promise<void>,
  ) =>
    this.finalizeEnrollment(
      (tx) => IdentityService.currentDelegation(tx, principal, this.now()),
      challengeId,
      newSignature,
      approvalSignature,
      commit,
    );
  private finalizeEnrollment = async (
    current: (tx: Transaction) => Promise<Principal>,
    challengeId: string,
    newSignature: string,
    approvalSignature: string,
    commit?: (tx: Transaction, principal: Principal) => Promise<void>,
  ) => {
    const key = `enrollment:${hex(challengeId)}`;
    const observed = await this.repo.run(async (tx) => {
      const p = await current(tx),
        row = await tx.read(key);
      if (
        !row ||
        row.account !== p.account ||
        row.payload.session !== p.session ||
        row.payload.consumed ||
        Number(row.payload.attempts) >= 3 ||
        this.now() >= Number(row.payload.expiresAt)
      )
        throw new CloudError("cloud_enrollment_expired", 401);
      const currentDevice = (await tx.read(`device:${p.device}`))!;
      return { row, current: currentDevice };
    });
    const proposal = observed.row.payload.proposal as ReturnType<
      typeof device
    > & { approvingDeviceId: string; operationId: string };
    const message = base64(observed.row.payload.message, 1, 8192);
    const valid =
      (await this.verifier.verify(
        base64(proposal.publicKey, 1952, 1952),
        message,
        base64(newSignature, 3309, 3309),
        "ogen.cloud.device.approval.v2",
      )) &&
      (await this.verifier.verify(
        base64(observed.current.payload.publicKey, 1952, 1952),
        message,
        base64(approvalSignature, 3309, 3309),
        "ogen.cloud.device.approval.v2",
      ));
    const result = await this.repo.run(async (tx) => {
      const p = await current(tx),
        row = await tx.read(key);
      if (
        !row ||
        row.account !== p.account ||
        row.payload.session !== p.session ||
        row.payload.consumed ||
        this.now() >= Number(row.payload.expiresAt) ||
        row.revision !== observed.row.revision
      )
        throw new CloudError("cloud_enrollment_expired", 401);
      if (!valid) {
        await tx.replace(
          {
            ...row,
            revision: row.revision + 1,
            payload: {
              ...row.payload,
              attempts: Number(row.payload.attempts) + 1,
            },
          },
          row.revision,
        );
        return null;
      }
      if ((await tx.page("device", p.account, "", 65)).length >= 64)
        throw new CloudError("cloud_device_capacity", 409);
      await commit?.(tx, p);
      await tx.insert({
        key: `binding:${proposal.deviceId}`,
        kind: "device-binding",
        account: p.account,
        revision: 1,
        payload: { deviceId: proposal.deviceId, retired: false },
      });
      await tx.insert({
        key: `device:${proposal.deviceId}`,
        kind: "device",
        account: p.account,
        revision: 1,
        payload: {
          ...device(proposal),
          active: true,
          enrolledAt: this.now(),
          epoch: 1,
          identityStrength: "device-key",
          approvedBy: p.device,
          approval: {
            message: observed.row.payload.message,
            newSignature,
            approvalSignature,
            approvingPublic: observed.current.payload.publicKey,
          },
        },
      });
      await tx.replace(
        {
          ...row,
          revision: row.revision + 1,
          payload: { ...row.payload, consumed: true },
        },
        row.revision,
      );
      await identityAudit(
        tx,
        p.account,
        "device.enrolled",
        {
          actor: p.device,
          deviceId: proposal.deviceId,
          operationId: proposal.operationId,
        },
        this.now(),
      );
      return { deviceId: proposal.deviceId };
    });
    if (!result) throw new CloudError("cloud_enrollment_signature", 403);
    return result;
  };
  installRecovery = async (
    proof: Authority,
    operationId: string,
    encoded: string,
    verificationMessage: string,
    verificationSignature: string,
  ) => {
    hex(operationId);
    const parsed = kit(encoded),
      message = base64(verificationMessage, 1, 2048),
      prefix = Buffer.from(
        `OGEN-CLOUD-RECOVERY-2\n${this.audience}\nverify-kit\n`,
      );
    if (
      parsed.audience !== this.audience ||
      message.length !== prefix.length + 100 ||
      !message.subarray(0, prefix.length).equals(prefix) ||
      message.subarray(prefix.length, prefix.length + 32).toString("hex") !==
        parsed.accountId ||
      message.readUInt32BE(prefix.length + 32) !== parsed.epoch ||
      message
        .subarray(prefix.length + 36, prefix.length + 68)
        .toString("hex") !== parsed.kitDigest
    )
      throw new CloudError("cloud_recovery_verification_binding", 403);
    if (
      !(await this.verifier.verify(
        parsed.owner,
        parsed.unsigned,
        parsed.signature,
        "ogen.cloud.recovery.kit.v2",
      )) ||
      !(await this.verifier.verify(
        parsed.canary.signer,
        parsed.canary.unsigned,
        parsed.canary.signature,
        "ogen.cloud.portfolio.manifest.v2",
      )) ||
      !(await this.verifier.verify(
        parsed.authentication,
        message,
        base64(verificationSignature, 3309, 3309),
        "ogen.cloud.recovery.proof.v2",
      ))
    )
      throw new CloudError("cloud_recovery_signature", 403);
    return this.repo.run(async (tx) => {
      const p = await IdentityService.current(tx, proof, this.now()),
        current = (await tx.read(`device:${p.device}`))!;
      if (
        parsed.accountId !== p.account ||
        current.payload.publicKey !== parsed.owner.toString("base64")
      )
        throw new CloudError("cloud_recovery_owner_not_admitted", 403);
      const key = `recovery:${p.account}`,
        old = await tx.read(key);
      if (old?.payload.kitDigest === parsed.kitDigest)
        return {
          epoch: parsed.epoch,
          kitDigest: parsed.kitDigest,
          active: old.payload.active,
        };
      if (parsed.epoch !== Number(old?.payload.epoch ?? 0) + 1)
        throw new CloudError("cloud_recovery_epoch_changed", 409);
      const payload = {
        epoch: parsed.epoch,
        kitDigest: parsed.kitDigest,
        ownerAnchor: parsed.ownerAnchor,
        authenticationPublic: parsed.authenticationPublic,
        receivingPublic: parsed.receivingPublic,
        receivingPublicDigest: parsed.receivingPublicDigest,
        encoded: parsed.encoded,
        verifiedPossession: true,
        active: !old,
        createdAt: this.now(),
      };
      if (old) {
        const pendingKey = `recovery-pending:${p.account}:${parsed.epoch}`;
        const pending = await tx.read(pendingKey);
        if (pending) {
          if (pending.payload.kitDigest !== parsed.kitDigest)
            throw new CloudError("cloud_operation_conflict", 409);
        } else
          await tx.insert({
            key: pendingKey,
            kind: "recovery",
            account: p.account,
            revision: 1,
            payload,
          });
      } else
        await tx.insert({
          key,
          kind: "recovery",
          account: p.account,
          revision: 1,
          payload,
        });
      await identityAudit(
        tx,
        p.account,
        "recovery.installed",
        {
          actor: p.device,
          operationId,
          epoch: parsed.epoch,
          kitDigest: parsed.kitDigest,
          active: payload.active,
        },
        this.now(),
      );
      return {
        epoch: parsed.epoch,
        kitDigest: parsed.kitDigest,
        active: payload.active,
      };
    });
  };
  recoveryStatus = async (proof: Authority) =>
    this.repo.run(async (tx) => {
      const p = await IdentityService.current(tx, proof, this.now()),
        row = await tx.read(`recovery:${p.account}`);
      const keys = await tx.page("key", p.account, "", 129);
      if (keys.length > 128) throw new CloudError("cloud_key_capacity", 409);
      const active = keys.filter((key) => key.payload.status === "active");
      const required = active.filter(
        (key) =>
          key.payload.format === 2 && (Number(key.payload.policy) & 2) !== 0,
      );
      const pending =
        row &&
        (await tx.read(
          `recovery-pending:${p.account}:${Number(row.payload.epoch) + 1}`,
        ));
      const pendingCovered = pending
        ? required.filter((key) =>
            (
              key.payload.recipients as {
                deviceId: string;
                keyVersion: number;
              }[]
            ).some(
              (recipient) =>
                recipient.deviceId === pending.payload.receivingPublicDigest &&
                recipient.keyVersion === pending.payload.epoch,
            ),
          ).length
        : 0;
      const covered = row?.payload.active
        ? active.filter(
            (key) =>
              key.payload.format === 2 &&
              (Number(key.payload.policy) & 2) !== 0 &&
              (
                key.payload.recipients as {
                  deviceId: string;
                  keyVersion: number;
                }[]
              ).some(
                (recipient) =>
                  recipient.deviceId === row.payload.receivingPublicDigest &&
                  recipient.keyVersion === row.payload.epoch,
              ),
          ).length
        : 0;
      const summary = {
        coveredKeys: covered,
        activeKeys: active.length,
        requiredKeys: required.length,
        pendingEpoch: pending?.payload.epoch ?? 0,
        pendingDigest: pending?.payload.kitDigest ?? "0".repeat(64),
        pendingCoveredKeys: pendingCovered,
        receivingPublic: row?.payload.active
          ? row.payload.receivingPublic
          : null,
        pendingReceivingPublic: pending?.payload.receivingPublic ?? null,
      };
      return row
        ? {
            available: true,
            epoch: row.payload.epoch,
            kitDigest: row.payload.kitDigest,
            ownerAnchor: row.payload.ownerAnchor,
            active: row.payload.active,
            ...summary,
          }
        : { available: false, ...summary };
    });
  revokeRecovery = async (proof: Authority, epoch: number, kitDigest: string) =>
    this.repo.run(async (tx) => {
      const p = await IdentityService.current(tx, proof, this.now()),
        row = await tx.read(`recovery:${p.account}`);
      if (
        !row ||
        row.payload.epoch !== integer(epoch, 1, 0xffffffff) ||
        row.payload.kitDigest !== hex(kitDigest)
      )
        throw new CloudError("cloud_recovery_epoch_changed", 409);
      if (!row.payload.active) return { epoch, kitDigest, active: false };
      await tx.replace(
        {
          ...row,
          revision: row.revision + 1,
          payload: { ...row.payload, active: false, revokedAt: this.now() },
        },
        row.revision,
      );
      await identityAudit(
        tx,
        p.account,
        "recovery.revoked",
        { actor: p.device, epoch, kitDigest },
        this.now(),
      );
      return { epoch, kitDigest, active: false };
    });
  activateRecovery = async (
    proof: Authority,
    epoch: number,
    kitDigest: string,
  ) =>
    this.repo.run(async (tx) => {
      const p = await IdentityService.current(tx, proof, this.now()),
        old = await tx.read(`recovery:${p.account}`),
        next = await tx.read(
          `recovery-pending:${p.account}:${integer(epoch, 1, 0xffffffff)}`,
        );
      if (
        old?.payload.epoch === epoch &&
        old.payload.kitDigest === hex(kitDigest) &&
        old.payload.active
      ) {
        return { epoch, kitDigest, active: true };
      }
      if (
        !old ||
        !next ||
        next.payload.kitDigest !== hex(kitDigest) ||
        epoch !== Number(old.payload.epoch) + 1
      )
        throw new CloudError("cloud_recovery_pending_missing", 409);
      for (const key of await tx.page("key", p.account, "", 129)) {
        if (
          key.payload.status === "active" &&
          key.payload.format === 2 &&
          Number(key.payload.policy) & 2 &&
          !(
            key.payload.recipients as { deviceId: string; keyVersion: number }[]
          ).some(
            (r) =>
              r.deviceId === next.payload.receivingPublicDigest &&
              r.keyVersion === epoch,
          )
        )
          throw new CloudError("cloud_recovery_rewrap_required", 409);
      }
      await tx.replace(
        {
          ...old,
          revision: old.revision + 1,
          payload: { ...next.payload, active: true },
        },
        old.revision,
      );
      await tx.replace(
        {
          ...next,
          revision: next.revision + 1,
          payload: { ...next.payload, activated: true },
        },
        next.revision,
      );
      await identityAudit(
        tx,
        p.account,
        "recovery.activated",
        { actor: p.device, epoch, kitDigest },
        this.now(),
      );
      return { epoch, kitDigest, active: true };
    });
  beginRecovery = async (
    accountAddress: string,
    operationId: string,
    value: DeviceProposal,
    transport: string,
  ) => {
    const alias = address(accountAddress),
      candidate = device(value);
    hex(operationId);
    return this.repo.run(async (tx) => {
      await this.rate(tx, `recovery-global`, 120);
      await this.rate(tx, `recovery:${digest(transport)}`, 12);
      await this.rate(tx, `recovery:${digest(alias)}`, 6);
      const account = await tx.read(`address:${alias}`),
        active = account && (await tx.read(`account:${account.account}`)),
        recovery = account && (await tx.read(`recovery:${account.account}`));
      if (!active?.payload.active || !recovery?.payload.active)
        throw new CloudError("cloud_recovery_unavailable", 403);
      const challengeId = id(),
        expiresAt = this.now() + 120,
        proposal = {
          schema: "ogen.account.recovery.v2",
          audience: this.audience,
          accountId: account!.account,
          operationId,
          challengeId,
          nonce: id(),
          expiresAt,
          recoveryEpoch: recovery.payload.epoch,
          kitDigest: recovery.payload.kitDigest,
          ...candidate,
        };
      const {
        publicKey: _public,
        receivingPublic: _receiving,
        ...transcript
      } = proposal;
      const message = Buffer.from(
        `OGEN-CLOUD-RECOVERY-2\n${this.audience}\n` + stable(transcript),
      );
      await tx.insert({
        key: `recovery-challenge:${challengeId}`,
        kind: "recovery-challenge",
        account: account!.account,
        revision: 1,
        payload: {
          proposal,
          message: message.toString("base64"),
          expiresAt,
          attempts: 0,
          consumed: false,
        },
      });
      return {
        challengeId,
        expiresAt,
        message: message.toString("base64"),
        kit: recovery.payload.encoded,
        accountId: account!.account,
      };
    });
  };
  completeRecovery = async (
    challengeId: string,
    recoverySignature: string,
    deviceSignature: string,
  ) => {
    const key = `recovery-challenge:${hex(challengeId)}`,
      observed = await this.repo.run(async (tx) => {
        const row = await tx.read(key);
        if (
          !row ||
          row.payload.consumed ||
          Number(row.payload.attempts) >= 3 ||
          this.now() >= Number(row.payload.expiresAt)
        )
          throw new CloudError("cloud_recovery_challenge_expired", 401);
        const recovery = await tx.read(`recovery:${row.account}`);
        if (!recovery?.payload.active)
          throw new CloudError("cloud_recovery_unavailable", 403);
        return { row, recovery };
      });
    const proposal = observed.row.payload.proposal as ReturnType<
      typeof device
    > & { recoveryEpoch: number; kitDigest: string; operationId: string };
    const message = base64(observed.row.payload.message, 1, 8192);
    const valid =
      (await this.verifier.verify(
        base64(observed.recovery.payload.authenticationPublic, 1952, 1952),
        message,
        base64(recoverySignature, 3309, 3309),
        "ogen.cloud.recovery.proof.v2",
      )) &&
      (await this.verifier.verify(
        base64(proposal.publicKey, 1952, 1952),
        message,
        base64(deviceSignature, 3309, 3309),
        "ogen.cloud.device.approval.v2",
      ));
    const result = await this.repo.run(async (tx) => {
      const row = await tx.read(key),
        recovery = row && (await tx.read(`recovery:${row.account}`)),
        account = row && (await tx.read(`account:${row.account}`));
      if (
        !row ||
        row.revision !== observed.row.revision ||
        row.payload.consumed ||
        this.now() >= Number(row.payload.expiresAt) ||
        !recovery?.payload.active ||
        recovery.payload.epoch !== proposal.recoveryEpoch ||
        recovery.payload.kitDigest !== proposal.kitDigest ||
        !account?.payload.active
      )
        throw new CloudError("cloud_recovery_challenge_expired", 401);
      if (!valid) {
        await tx.replace(
          {
            ...row,
            revision: row.revision + 1,
            payload: {
              ...row.payload,
              attempts: Number(row.payload.attempts) + 1,
            },
          },
          row.revision,
        );
        return null;
      }
      const devices = await tx.page("device", row.account, "", 65),
        binding = await tx.read(`binding:${proposal.deviceId}`),
        existing = await tx.read(`device:${proposal.deviceId}`);
      if (
        (binding &&
          (binding.account !== row.account ||
            !existing ||
            existing.account !== row.account ||
            existing.payload.publicKey !== proposal.publicKey)) ||
        (!binding && devices.length >= 64)
      )
        throw new CloudError("cloud_device_capacity_or_bound", 409);
      // Every previous device is fenced in this same transaction. Existing
      // receive capabilities and sessions fail against its incremented epoch.
      for (const old of devices)
        if (old.payload.active && old.key !== existing?.key)
          await tx.replace(
            {
              ...old,
              revision: old.revision + 1,
              payload: {
                ...old.payload,
                active: false,
                epoch: Number(old.payload.epoch) + 1,
              },
            },
            old.revision,
          );
      if (!binding)
        await tx.insert({
          key: `binding:${proposal.deviceId}`,
          kind: "device-binding",
          account: row.account,
          revision: 1,
          payload: { deviceId: proposal.deviceId, retired: false },
        });
      const payload = {
        ...device(proposal),
        active: true,
        enrolledAt: existing?.payload.enrolledAt ?? this.now(),
        epoch: Number(existing?.payload.epoch ?? 0) + 1,
        identityStrength: "device-key",
        recoveredEpoch: proposal.recoveryEpoch,
        recoveredUntil: this.now() + 900,
        recoveryApproval: {
          message: observed.row.payload.message,
          recoverySignature,
          deviceSignature,
          epoch: proposal.recoveryEpoch,
        },
      };
      if (existing)
        await tx.replace(
          { ...existing, revision: existing.revision + 1, payload },
          existing.revision,
        );
      else
        await tx.insert({
          key: `device:${proposal.deviceId}`,
          kind: "device",
          account: row.account,
          revision: 1,
          payload,
        });
      await tx.replace(
        {
          ...account,
          revision: account.revision + 1,
          payload: {
            ...account.payload,
            epoch: Number(account.payload.epoch ?? 0) + 1,
          },
        },
        account.revision,
      );
      await tx.replace(
        {
          ...row,
          revision: row.revision + 1,
          payload: { ...row.payload, consumed: true },
        },
        row.revision,
      );
      await identityAudit(
        tx,
        row.account,
        "account.recovered",
        {
          deviceId: proposal.deviceId,
          operationId: proposal.operationId,
          epoch: proposal.recoveryEpoch,
        },
        this.now(),
      );
      return {
        accountId: row.account,
        deviceId: proposal.deviceId,
        registered: true,
        loginRequired: true,
      };
    });
    if (!result) throw new CloudError("cloud_recovery_signature", 403);
    return result;
  };
  revokeDevice = async (
    proof: Authority,
    deviceId: string,
    expectedEpoch?: number,
  ) =>
    this.repo.run(async (tx) => {
      const p = await IdentityService.current(tx, proof, this.now()),
        row = await tx.read(`device:${hex(deviceId)}`);
      if (!row || row.account !== p.account)
        throw new CloudError("cloud_not_found", 404);
      if (
        expectedEpoch !== undefined &&
        integer(expectedEpoch, 1) !== row.payload.epoch
      )
        throw new CloudError("cloud_device_epoch_changed", 409);
      if (!row.payload.active) return { revoked: true };
      const active = (await tx.page("device", p.account, "", 65)).filter(
          (r) => r.payload.active,
        ),
        recovery = await tx.read(`recovery:${p.account}`);
      if (row.payload.active && active.length <= 1 && !recovery?.payload.active)
        throw new CloudError("cloud_last_device_requires_recovery", 409);
      await tx.replace(
        {
          ...row,
          revision: row.revision + 1,
          payload: {
            ...row.payload,
            active: false,
            epoch: Number(row.payload.epoch) + 1,
          },
        },
        row.revision,
      );
      await identityAudit(
        tx,
        p.account,
        "device.revoked",
        { actor: p.device, deviceId },
        this.now(),
      );
      return { revoked: true };
    });
  devicesPage = async (proof: Authority, after?: string) =>
    this.repo.run(async (tx) => {
      const p = await IdentityService.current(tx, proof, this.now()),
        rows = await tx.page(
          "device",
          p.account,
          after ? `device:${hex(after)}` : "",
          9,
        );
      return {
        items: rows.slice(0, 8).map((r) => ({
          deviceId: r.payload.deviceId,
          label: r.payload.label,
          active: r.payload.active,
          epoch: r.payload.epoch,
          current: r.payload.deviceId === p.device,
          identityStrength: r.payload.identityStrength,
          receivingPublicDigest: r.payload.receivingPublicDigest ?? null,
        })),
        next: rows.length > 8 ? rows[7]!.payload.deviceId : null,
      };
    });
  deviceKeys = async (proof: Authority, after?: string, deviceId?: string) =>
    this.repo.run(async (tx) => {
      const p = await IdentityService.current(tx, proof, this.now()),
        rows = deviceId
          ? await (async () => {
              const row = await tx.read(`device:${hex(deviceId)}`);
              return row?.account === p.account ? [row] : [];
            })()
          : await tx.page(
              "device",
              p.account,
              after ? `device:${hex(after)}` : "",
              3,
            );
      return {
        items: rows.slice(0, 2).map((row) => ({
          deviceId: row.payload.deviceId,
          publicKey: row.payload.publicKey,
          receivingPublic: row.payload.receivingPublic ?? null,
          receivingKeyVersion: row.payload.receivingKeyVersion ?? null,
          active: row.payload.active,
          epoch: row.payload.epoch,
          label: row.payload.label,
          approval: row.payload.approval ?? null,
          recoveryApproval: row.payload.recoveryApproval ?? null,
          receivingProof: row.payload.receivingProof ?? null,
        })),
        next: rows.length > 2 ? rows[1]!.payload.deviceId : null,
      };
    });
  audit = async (proof: Authority, after: string = "", limit: number = 32) =>
    this.repo.run(async (tx) => {
      const p = await IdentityService.current(tx, proof, this.now());
      integer(limit, 1, 32);
      if (after && !/^identity-audit:[a-f0-9]{64}:[0-9]{12}$/.test(after))
        throw new CloudError("cloud_cursor_invalid");
      const rows = await tx.page("identity-audit", p.account, after, limit + 1);
      return {
        items: rows.slice(0, limit).map((r) => r.payload),
        next: rows.length > limit ? rows[limit - 1]!.key : null,
      };
    });
}
