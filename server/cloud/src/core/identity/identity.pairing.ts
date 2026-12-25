/** Cross-device enrollment. A public rendezvous code is never an authority.
 * Only proposal-key proof + a secret ticket + both enrollment signatures may
 * reach the existing transaction-owned device binding workflow. */
import { CloudError } from "../../services/errors";
import {
  address,
  base64,
  digest,
  hex,
  id,
  integer,
  stable,
} from "../../services/validation";
import type { Authority, Principal } from "../../services/authority";
import type {
  RecordRow,
  Repository,
  Transaction,
} from "../../services/persistence/records";
import type { SignatureVerifier } from "../../services/crypto/verifier";
import { IdentityService } from "./identity.service";
import {
  IdentityLifecycle,
  validatedDevice,
  type DeviceProposal,
} from "./identity.lifecycle";

export type PairingInput = DeviceProposal & {
  address: string;
  operationId: string;
  ticketHash: string;
};
export type PairingReview = {
  code: string;
  challengeId: string;
  expiresAt: number;
  message: string;
  accountId: string;
  deviceId: string;
  address: string;
  approvingDeviceId: string;
  approvingPublic: string;
  operationId: string;
  device: DeviceProposal;
};
export type PairingReceipt = {
  accountId: string;
  deviceId: string;
  address: string;
};
export type PairingStatus =
  | {
      state: "waiting";
      code: string;
      deviceId: string;
      address: string;
      expiresAt: number;
    }
  | ({
      state: "approved";
      code: string;
      approvalSignature: string;
    } & PairingReview)
  | ({ state: "complete"; expiresAt: number } & PairingReceipt);
const PROOF_SECONDS = 120,
  TICKET_SECONDS = 600;
const unavailable = () => new CloudError("cloud_pairing_unavailable", 403);
function code(value: unknown): string {
  if (typeof value !== "string" || !/^[a-f0-9]{32}$/.test(value))
    throw unavailable();
  return value;
}
function ticketHash(ticket: string) {
  return digest(Buffer.from(hex(ticket), "hex"));
}
function proposal(value: DeviceProposal): DeviceProposal {
  const checked = validatedDevice(value);
  return {
    deviceId: checked.deviceId,
    publicKey: checked.publicKey,
    receivingPublic: checked.receivingPublic,
    label: checked.label,
  };
}
function initialMessage(
  input: PairingInput,
  challengeId: string,
  nonce: string,
  expiresAt: number,
  audience: string,
) {
  const checked = validatedDevice(input);
  return Buffer.from(
    "OGEN-CLOUD-PAIRING-1\n" +
      stable({
        schema: "ogen.device.pairing.v1",
        audience,
        address: address(input.address),
        operationId: hex(input.operationId),
        ticketHash: hex(input.ticketHash),
        deviceId: checked.deviceId,
        publicKeyDigest: checked.publicKeyDigest,
        receivingPublicDigest: checked.receivingPublicDigest,
        receivingKeyVersion: 1,
        label: checked.label,
        challengeId,
        nonce,
        expiresAt,
      }),
  );
}
export class IdentityPairing {
  constructor(
    private readonly repo: Repository,
    private readonly verifier: SignatureVerifier,
    private readonly lifecycle: IdentityLifecycle,
    private readonly audience: string,
    private readonly clock: () => number,
  ) {}
  private now() {
    return integer(this.clock(), 1);
  }
  private async rate(tx: Transaction, transport: string, maximum: number) {
    if (!transport || transport.length > 256) throw unavailable();
    const now = this.now(),
      window = Math.floor(now / 60);
    for (const [bucket, limit] of [
      ["global", 600],
      [digest(transport), maximum],
    ] as const) {
      const key = `rate:pairing:${bucket}:${window}`,
        old = await tx.read(key);
      const count = Number(old?.payload.count ?? 0) + 1;
      if (count > limit) throw new CloudError("cloud_rate_limited", 429);
      const row: RecordRow = {
        key,
        kind: "rate",
        account: "system",
        revision: (old?.revision ?? 0) + 1,
        payload: { count, expiresAt: (window + 2) * 60 },
      };
      if (old) await tx.replace(row, old.revision);
      else await tx.insert(row);
    }
  }
  private live(row: RecordRow | null): asserts row is RecordRow {
    if (!row || this.now() >= Number(row.payload.expiresAt))
      throw unavailable();
  }
  private async byCode(tx: Transaction, publicCode: string) {
    const index = await tx.read(`pairing-code:${code(publicCode)}`);
    this.live(index);
    const row = await tx.read(`pairing:${hex(index.payload.ticketHash)}`);
    this.live(row);
    if (row.payload.code !== publicCode) throw unavailable();
    return row;
  }
  private async target(tx: Transaction, proof: Authority, row: RecordRow) {
    const principal = await IdentityService.current(tx, proof, this.now());
    const account = await tx.read(`account:${principal.account}`);
    if (
      !account?.payload.active ||
      account.payload.address !== row.payload.address
    )
      throw unavailable();
    return { principal, accountEpoch: integer(account.payload.epoch ?? 0) };
  }
  challenge = async (input: PairingInput, transport: string) => {
    const candidate = proposal(input),
      targetAddress = address(input.address);
    hex(input.ticketHash);
    hex(input.operationId);
    if (/^0+$/.test(input.ticketHash)) throw unavailable();
    const binding = digest(
      stable({
        ...candidate,
        address: targetAddress,
        operationId: input.operationId,
        ticketHash: input.ticketHash,
      }),
    );
    return this.repo.run(async (tx) => {
      await this.rate(tx, transport, 12);
      const key = `pairing-start:${input.ticketHash}`,
        old = await tx.read(key);
      if (old && this.now() < Number(old.payload.expiresAt)) {
        if (old.payload.binding !== binding)
          throw new CloudError("cloud_operation_conflict", 409);
        return old.payload.response as {
          challengeId: string;
          nonce: string;
          audience: string;
          expiresAt: number;
          message: string;
        };
      }
      const challengeId = id(),
        nonce = id(),
        expiresAt = this.now() + PROOF_SECONDS;
      const message = initialMessage(
        { ...input, ...candidate, address: targetAddress },
        challengeId,
        nonce,
        expiresAt,
        this.audience,
      ).toString("base64");
      const response = {
        challengeId,
        nonce,
        audience: this.audience,
        expiresAt,
        message,
      };
      await tx.insert({
        key: `pairing-proof:${challengeId}`,
        kind: "enrollment",
        account: "system",
        revision: 1,
        payload: {
          ...candidate,
          address: targetAddress,
          ticketHash: input.ticketHash,
          operationId: input.operationId,
          binding,
          message,
          expiresAt,
          attempts: 0,
          consumed: false,
        },
      });
      const row: RecordRow = {
        key,
        kind: "enrollment",
        account: "system",
        revision: (old?.revision ?? 0) + 1,
        payload: { binding, response, expiresAt },
      };
      if (old) await tx.replace(row, old.revision);
      else await tx.insert(row);
      return response;
    });
  };
  propose = async (
    challengeId: string,
    signature: string,
    ticket: string,
    transport: string,
  ) => {
    const hash = ticketHash(ticket),
      key = `pairing-proof:${hex(challengeId)}`;
    const signed = base64(signature, 3309, 3309);
    const observed = await this.repo.run(async (tx) => {
      await this.rate(tx, transport, 24);
      const row = await tx.read(key);
      this.live(row);
      if (row.payload.ticketHash !== hash || Number(row.payload.attempts) >= 3)
        throw unavailable();
      const existing = await tx.read(`pairing:${hash}`);
      if (existing) {
        this.live(existing);
        if (existing.payload.binding !== row.payload.binding)
          throw unavailable();
        return { existing, row };
      }
      if (row.payload.consumed) throw unavailable();
      return { row, existing: null };
    });
    const reply = (row: RecordRow) => ({
      code: code(row.payload.code),
      deviceId: hex(row.payload.deviceId),
      expiresAt: integer(row.payload.expiresAt, 1),
    });
    if (
      observed.existing &&
      (observed.existing.payload.proof === challengeId ||
        (observed.row.payload.consumed &&
          observed.row.payload.pairing === hash))
    ) {
      signed.fill(0);
      return reply(observed.existing);
    }
    const valid = await this.verifier.verify(
      base64(observed.row.payload.publicKey, 1952, 1952),
      base64(observed.row.payload.message, 1, 8192),
      signed,
      "ogen.cloud.device.approval.v2",
    );
    signed.fill(0);
    const result = await this.repo.run(async (tx) => {
      const row = await tx.read(key);
      this.live(row);
      if (
        row.revision !== observed.row.revision ||
        row.payload.consumed ||
        row.payload.ticketHash !== hash
      )
        throw unavailable();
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
      // A first /propose may have committed while its reply was lost. After
      // the short proof expires, a freshly signed challenge with the EXACT
      // same operation/keys/address/ticket may recover that existing code.
      // Its lifetime, approval and authority never restart or expand.
      const existing = await tx.read(`pairing:${hash}`);
      if (existing) {
        this.live(existing);
        if (existing.payload.binding !== row.payload.binding)
          throw unavailable();
        await tx.replace(
          {
            ...row,
            revision: row.revision + 1,
            payload: { ...row.payload, consumed: true, pairing: hash },
          },
          row.revision,
        );
        return existing;
      }
      const candidate = proposal(row.payload as DeviceProposal);
      if (
        (await tx.read(`device:${candidate.deviceId}`)) ||
        (await tx.read(`binding:${candidate.deviceId}`))
      )
        throw new CloudError("cloud_device_already_bound", 409);
      const publicCode = id().slice(0, 32),
        expiresAt = this.now() + TICKET_SECONDS;
      const pairing: RecordRow = {
        key: `pairing:${hash}`,
        kind: "enrollment",
        account: "system",
        revision: 1,
        payload: {
          ...candidate,
          address: row.payload.address,
          binding: row.payload.binding,
          ticketHash: hash,
          code: publicCode,
          proof: challengeId,
          state: "waiting",
          expiresAt,
        },
      };
      await tx.insert(pairing);
      await tx.insert({
        key: `pairing-code:${publicCode}`,
        kind: "enrollment",
        account: "system",
        revision: 1,
        payload: { ticketHash: hash, expiresAt },
      });
      await tx.replace(
        {
          ...row,
          revision: row.revision + 1,
          payload: { ...row.payload, consumed: true, pairing: hash },
        },
        row.revision,
      );
      return pairing;
    });
    if (!result) throw new CloudError("cloud_pairing_signature", 403);
    return reply(result);
  };
  review = async (
    proof: Authority,
    publicCode: string,
    operationId: string,
  ): Promise<PairingReview> => {
    hex(operationId);
    const observed = await this.repo.run(async (tx) => {
      const row = await this.byCode(tx, publicCode);
      const { principal } = await this.target(tx, proof, row);
      if (row.payload.state === "complete") throw unavailable();
      const approver = await tx.read(`device:${principal.device}`);
      if (!approver) throw unavailable();
      return {
        row,
        principal,
        approvingPublic: String(approver.payload.publicKey),
      };
    });
    const candidate = proposal(observed.row.payload as DeviceProposal);
    const challenge = await this.lifecycle.beginEnrollment(
      proof,
      operationId,
      candidate,
    );
    return {
      ...challenge,
      code: publicCode,
      address: address(observed.row.payload.address),
      approvingDeviceId: observed.principal.device,
      approvingPublic: observed.approvingPublic,
      operationId,
      device: candidate,
    };
  };
  approve = async (
    proof: Authority,
    publicCode: string,
    challengeId: string,
    signature: string,
  ) => {
    const key = `enrollment:${hex(challengeId)}`,
      signed = base64(signature, 3309, 3309);
    const observe = async (tx: Transaction) => {
      const row = await this.byCode(tx, publicCode),
        { principal, accountEpoch } = await this.target(tx, proof, row);
      const enrollment = await tx.read(key);
      this.live(enrollment);
      const candidate = validatedDevice(row.payload as DeviceProposal),
        offered = enrollment.payload.proposal as ReturnType<
          typeof validatedDevice
        >;
      if (
        row.payload.state === "complete" ||
        enrollment.account !== principal.account ||
        enrollment.payload.session !== principal.session ||
        enrollment.payload.consumed ||
        Number(enrollment.payload.attempts) >= 3 ||
        stable(candidate) !== stable(validatedDevice(offered))
      )
        throw unavailable();
      const approver = await tx.read(`device:${principal.device}`);
      if (!approver) throw unavailable();
      return { row, principal, accountEpoch, enrollment, approver };
    };
    const observed = await this.repo.run(observe);
    const valid = await this.verifier.verify(
      base64(observed.approver.payload.publicKey, 1952, 1952),
      base64(observed.enrollment.payload.message, 1, 8192),
      signed,
      "ogen.cloud.device.approval.v2",
    );
    signed.fill(0);
    return this.repo.run(async (tx) => {
      const current = await observe(tx);
      if (
        current.row.revision !== observed.row.revision ||
        current.enrollment.revision !== observed.enrollment.revision ||
        current.accountEpoch !== observed.accountEpoch
      )
        throw unavailable();
      if (!valid) throw new CloudError("cloud_pairing_signature", 403);
      await tx.fence(current.enrollment.key, current.enrollment.revision);
      await tx.replace(
        {
          ...current.row,
          revision: current.row.revision + 1,
          payload: {
            ...current.row.payload,
            state: "approved",
            principal: current.principal,
            accountEpoch: current.accountEpoch,
            challengeId,
            approvalSignature: signature,
          },
        },
        current.row.revision,
      );
      return {
        approved: true,
        expiresAt: Number(current.enrollment.payload.expiresAt),
      };
    });
  };
  private async receipt(
    tx: Transaction,
    row: RecordRow,
  ): Promise<PairingReceipt> {
    const result = row.payload.receipt as PairingReceipt;
    const account = await tx.read(`account:${hex(result.accountId)}`),
      device = await tx.read(`device:${hex(result.deviceId)}`);
    if (
      !account?.payload.active ||
      !device?.payload.active ||
      device.account !== result.accountId ||
      Number(account.payload.epoch ?? 0) !== row.payload.accountEpoch ||
      device.payload.publicKey !== row.payload.publicKey ||
      device.payload.receivingPublic !== row.payload.receivingPublic
    )
      throw unavailable();
    return {
      accountId: result.accountId,
      deviceId: result.deviceId,
      address: address(result.address),
    };
  }
  status = async (ticket: string, transport: string): Promise<PairingStatus> =>
    this.repo.run(async (tx) => {
      await this.rate(tx, transport, 120);
      const row = await tx.read(`pairing:${ticketHash(ticket)}`);
      this.live(row);
      const publicCode = code(row.payload.code);
      if (row.payload.state === "complete")
        return {
          state: "complete",
          expiresAt: Number(row.payload.expiresAt),
          ...(await this.receipt(tx, row)),
        };
      if (row.payload.state === "waiting")
        return {
          state: "waiting",
          code: publicCode,
          deviceId: hex(row.payload.deviceId),
          address: address(row.payload.address),
          expiresAt: Number(row.payload.expiresAt),
        };
      if (row.payload.state !== "approved") throw unavailable();
      const principal = await IdentityService.currentDelegation(
        tx,
        row.payload.principal as Principal,
        this.now(),
      );
      const account = await tx.read(`account:${principal.account}`),
        approver = await tx.read(`device:${principal.device}`),
        enrollment = await tx.read(
          `enrollment:${hex(row.payload.challengeId)}`,
        );
      this.live(enrollment);
      if (
        !account ||
        Number(account.payload.epoch ?? 0) !== row.payload.accountEpoch ||
        account.payload.address !== row.payload.address ||
        !approver ||
        enrollment.payload.consumed ||
        enrollment.account !== principal.account ||
        enrollment.payload.session !== principal.session
      )
        throw unavailable();
      return {
        state: "approved",
        code: publicCode,
        challengeId: hex(row.payload.challengeId),
        expiresAt: Number(enrollment.payload.expiresAt),
        message: String(enrollment.payload.message),
        accountId: principal.account,
        deviceId: hex(row.payload.deviceId),
        address: address(row.payload.address),
        approvingDeviceId: principal.device,
        approvingPublic: String(approver.payload.publicKey),
        operationId: hex(
          (enrollment.payload.proposal as { operationId: string }).operationId,
        ),
        device: proposal(row.payload as DeviceProposal),
        approvalSignature: String(row.payload.approvalSignature),
      };
    });
  complete = async (
    ticket: string,
    newSignature: string,
    transport: string,
  ): Promise<PairingReceipt> => {
    const hash = ticketHash(ticket),
      signed = base64(newSignature, 3309, 3309),
      signatureHash = digest(signed);
    signed.fill(0);
    const observed = await this.repo.run(async (tx) => {
      await this.rate(tx, transport, 24);
      const row = await tx.read(`pairing:${hash}`);
      this.live(row);
      if (row.payload.state === "complete") {
        if (row.payload.signatureHash !== signatureHash) throw unavailable();
        return { row, receipt: await this.receipt(tx, row) };
      }
      if (row.payload.state !== "approved") throw unavailable();
      return { row, receipt: null };
    });
    if (observed.receipt) return observed.receipt;
    const principal = observed.row.payload.principal as Principal;
    const receipt: PairingReceipt = {
      accountId: principal.account,
      deviceId: hex(observed.row.payload.deviceId),
      address: address(observed.row.payload.address),
    };
    await this.lifecycle.completeDelegatedEnrollment(
      principal,
      hex(observed.row.payload.challengeId),
      newSignature,
      String(observed.row.payload.approvalSignature),
      async (tx, current) => {
        const row = await tx.read(observed.row.key);
        this.live(row);
        const account = await tx.read(`account:${current.account}`);
        if (
          row.revision !== observed.row.revision ||
          row.payload.state !== "approved" ||
          !account ||
          account.payload.address !== receipt.address ||
          Number(account.payload.epoch ?? 0) !== row.payload.accountEpoch
        )
          throw unavailable();
        await tx.replace(
          {
            ...row,
            revision: row.revision + 1,
            payload: {
              ...row.payload,
              state: "complete",
              signatureHash,
              receipt,
            },
          },
          row.revision,
        );
      },
    );
    return receipt;
  };
}
