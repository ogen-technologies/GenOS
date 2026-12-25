import Gen from "@ogen-technologies/gen-node";
import { ServiceCoreWithoutEntity } from "@ogen-technologies/gen-node/service";
import {
  IdentityEntity,
  type Challenge,
  type ChallengeInput,
} from "./identity.entity";
import { CloudError } from "../../services/errors";
import {
  authority,
  bindRequest,
  requireAuthority,
  type Authority,
  type Principal,
} from "../../services/authority";
import {
  base64,
  digest,
  hex,
  id,
  integer,
  label,
  stable,
} from "../../services/validation";
import { MongoRepository } from "../../services/persistence/mongo";
import type {
  RecordRow,
  Repository,
  Transaction,
} from "../../services/persistence/records";
import {
  WasmVerifier,
  type SignatureVerifier,
  type SignatureContext,
} from "../../services/crypto/verifier";
import { configuration, trustedHardware } from "../../services/configuration";
import model from "./identity.model";
import {
  IdentityLifecycle,
  identityAudit,
  type DeviceProposal,
} from "./identity.lifecycle";
import { IdentityPairing, type PairingInput } from "./identity.pairing";
export type HardwareVerifier = (
  device: string,
  publicKeyDigest: string,
) => Promise<boolean>;
export interface SessionResult {
  accountId: string;
  deviceId: string;
  sessionToken: string;
  expiresAt: number;
  deviceEpoch: number;
}
export class IdentityService extends ServiceCoreWithoutEntity {
  private readonly lifecycle: IdentityLifecycle;
  private readonly pairing: IdentityPairing;
  constructor(
    private readonly persistence: Repository,
    private readonly verifier: SignatureVerifier,
    private readonly hardware: HardwareVerifier,
    private readonly audience: string,
    private readonly clock: () => number = () => Math.floor(Date.now() / 1000),
    private readonly registrationMode:
      "device-key" | "hardware-only" = "hardware-only",
  ) {
    super();
    this.lifecycle = new IdentityLifecycle(
      persistence,
      verifier,
      audience,
      clock,
    );
    this.pairing = new IdentityPairing(
      persistence,
      verifier,
      this.lifecycle,
      audience,
      clock,
    );
  }
  shutdown = async () => {
    await this.verifier.close?.();
  };
  verifySignature = (
    publicKey: Uint8Array,
    message: Uint8Array,
    signature: Uint8Array,
    context: SignatureContext = "ogen.cloud.authentication.v1",
  ) => this.verifier.verify(publicKey, message, signature, context);
  pairingChallenge = (input: PairingInput, transport: string) =>
    this.pairing.challenge(input, transport);
  pairingPropose = (
    challengeId: string,
    signature: string,
    ticket: string,
    transport: string,
  ) => this.pairing.propose(challengeId, signature, ticket, transport);
  pairingReview = (proof: Authority, code: string, operationId: string) =>
    this.pairing.review(proof, code, operationId);
  pairingApprove = (
    proof: Authority,
    code: string,
    challengeId: string,
    signature: string,
  ) => this.pairing.approve(proof, code, challengeId, signature);
  pairingStatus = (ticket: string, transport: string) =>
    this.pairing.status(ticket, transport);
  pairingComplete = (ticket: string, signature: string, transport: string) =>
    this.pairing.complete(ticket, signature, transport);
  bindReceiving = (
    proof: Authority,
    operationId: string,
    receivingPublic: string,
    keyVersion: number,
    proofMessage: string,
    proofSignature: string,
  ) =>
    this.lifecycle.bindReceiving(
      proof,
      operationId,
      receivingPublic,
      keyVersion,
      proofMessage,
      proofSignature,
    );
  enrollmentChallenge = (
    proof: Authority,
    operationId: string,
    device: DeviceProposal,
  ) => this.lifecycle.beginEnrollment(proof, operationId, device);
  enrollmentComplete = (
    proof: Authority,
    challengeId: string,
    newSignature: string,
    approvalSignature: string,
  ) =>
    this.lifecycle.completeEnrollment(
      proof,
      challengeId,
      newSignature,
      approvalSignature,
    );
  recoveryInstall = (
    proof: Authority,
    operationId: string,
    kit: string,
    message: string,
    signature: string,
  ) =>
    this.lifecycle.installRecovery(proof, operationId, kit, message, signature);
  recoveryStatus = (proof: Authority) => this.lifecycle.recoveryStatus(proof);
  recoveryRevoke = (proof: Authority, epoch: number, digest: string) =>
    this.lifecycle.revokeRecovery(proof, epoch, digest);
  recoveryActivate = (proof: Authority, epoch: number, digest: string) =>
    this.lifecycle.activateRecovery(proof, epoch, digest);
  recoveryChallenge = (
    address: string,
    operationId: string,
    device: DeviceProposal,
    transport: string,
  ) => this.lifecycle.beginRecovery(address, operationId, device, transport);
  recoveryComplete = (
    challengeId: string,
    recoverySignature: string,
    deviceSignature: string,
  ) =>
    this.lifecycle.completeRecovery(
      challengeId,
      recoverySignature,
      deviceSignature,
    );
  identityAudit = (proof: Authority, after?: string, limit?: number) =>
    this.lifecycle.audit(proof, after, limit);
  deviceKeys = (proof: Authority, after?: string, deviceId?: string) =>
    this.lifecycle.deviceKeys(proof, after, deviceId);
  readiness = async () => {
    await this.verifier.verify(
      new Uint8Array(1952),
      new Uint8Array(),
      new Uint8Array(3309),
    );
    await this.persistence.run((tx) =>
      tx.read("health:transaction-read-probe"),
    );
    return true;
  };
  private now() {
    return integer(this.clock(), 1);
  }
  private async rate(tx: Transaction, key: string, now: number, max: number) {
    const name = `rate:${key}:${Math.floor(now / 60)}`;
    const prior = await tx.read(name);
    const count = prior ? Number(prior.payload.count) : 0;
    if (count >= max) throw new CloudError("cloud_rate_limited", 429);
    const row: RecordRow = {
      key: name,
      kind: "rate",
      account: "system",
      revision: (prior?.revision ?? 0) + 1,
      payload: { count: count + 1, expiresAt: now + 120 },
    };
    if (prior) await tx.replace(row, prior.revision);
    else await tx.insert(row);
  }
  challenge = async (input: ChallengeInput, transportBucket: string) => {
    const request = IdentityEntity.input(input);
    const now = this.now();
    const value: Challenge = {
      ...request,
      challengeId: id(),
      nonce: id(),
      audience: this.audience,
      expiresAt: now + 120,
      publicKeyDigest: IdentityEntity.publicKeyDigest(request.publicKey),
    };
    if (!transportBucket || transportBucket.length > 256)
      throw new CloudError("cloud_transport_required", 403);
    await this.persistence.run(async (tx) => {
      await this.rate(tx, "global", now, 120);
      await this.rate(tx, digest(transportBucket), now, 12);
      await this.rate(tx, digest(request.address), now, 6);
      await tx.insert({
        key: `challenge:${value.challengeId}`,
        kind: "challenge",
        account: "system",
        revision: 1,
        payload: { ...value, issuedAt: now, consumed: false, attempts: 0 },
      });
    });
    return {
      challengeId: value.challengeId,
      nonce: value.nonce,
      expiresAt: value.expiresAt,
      audience: value.audience,
      message: IdentityEntity.message(value).toString("base64"),
    };
  };
  complete = async (
    challengeId: string,
    signature: string,
  ): Promise<SessionResult> => {
    const key = `challenge:${hex(challengeId)}`;
    const signed = base64(signature, 3309, 3309);
    const now = this.now();
    const row = await this.persistence.run((tx) => tx.read(key));
    if (
      !row ||
      row.payload.consumed ||
      now < Number(row.payload.issuedAt) ||
      now >= Number(row.payload.expiresAt) ||
      Number(row.payload.attempts) >= 3
    )
      throw new CloudError("cloud_challenge_expired", 401);
    const challenge = row.payload as unknown as Challenge;
    const verified = await this.verifier.verify(
      base64(challenge.publicKey, 1952, 1952),
      IdentityEntity.message(challenge),
      signed,
    );
    signed.fill(0);
    const hardwareVerified = await this.hardware(
      challenge.deviceId,
      challenge.publicKeyDigest,
    );
    const admitted =
      challenge.purpose !== "register" ||
      hardwareVerified ||
      (this.registrationMode === "device-key" &&
        challenge.deviceId === challenge.publicKeyDigest);
    const token = id();
    const expiresAt = now + 900;
    const accountId = id();
    const outcome = await this.persistence.run(async (tx) => {
      const current = await tx.read(key);
      if (
        !current ||
        current.revision !== row.revision ||
        current.payload.consumed ||
        this.now() >= Number(current.payload.expiresAt)
      )
        throw new CloudError("cloud_challenge_expired", 401);
      if (!verified || !admitted) {
        await tx.replace(
          {
            ...current,
            revision: current.revision + 1,
            payload: {
              ...current.payload,
              attempts: Number(current.payload.attempts) + 1,
              consumed: !admitted || Number(current.payload.attempts) >= 2,
            },
          },
          current.revision,
        );
        return null;
      }
      let account = await tx.read(`address:${challenge.address}`);
      const device = await tx.read(`device:${challenge.deviceId}`);
      if (challenge.purpose === "register") {
        if (
          account ||
          device ||
          (await tx.read(`binding:${challenge.publicKeyDigest}`))
        )
          throw new CloudError("cloud_registration_used", 409);
        await tx.insert({
          key: `binding:${challenge.publicKeyDigest}`,
          kind: "device-binding",
          account: accountId,
          revision: 1,
          payload: { deviceId: challenge.deviceId, retired: false },
        });
        account = {
          key: `address:${challenge.address}`,
          kind: "account",
          account: accountId,
          revision: 1,
          payload: {
            accountId,
            address: challenge.address,
            revision: 1,
            auditSequence: 0,
            auditHead: "0".repeat(64),
            keyCount: 0,
          },
        };
        await tx.insert(account);
        await tx.insert({
          key: `account:${accountId}`,
          kind: "account",
          account: accountId,
          revision: 1,
          payload: { address: challenge.address, active: true },
        });
        await tx.insert({
          key: `device:${challenge.deviceId}`,
          kind: "device",
          account: accountId,
          revision: 1,
          payload: {
            deviceId: challenge.deviceId,
            publicKey: challenge.publicKey,
            publicKeyDigest: challenge.publicKeyDigest,
            active: true,
            label: "OGEN OS",
            enrolledAt: now,
            epoch: 1,
            identityStrength: hardwareVerified
              ? "preprovisioned"
              : "device-key",
          },
        });
      } else if (
        !account ||
        !device ||
        !device.payload.active ||
        device.account !== account.account ||
        device.payload.publicKeyDigest !== challenge.publicKeyDigest
      ) {
        await tx.replace(
          {
            ...current,
            revision: current.revision + 1,
            payload: { ...current.payload, consumed: true },
          },
          current.revision,
        );
        return null;
      }
      if (challenge.purpose === "login") {
        const owner = await tx.read(`account:${account.account}`);
        if (!owner?.payload.active)
          throw new CloudError("cloud_session_revoked", 401);
        await tx.fence(device!.key, device!.revision);
        await tx.fence(owner.key, owner.revision);
      }
      await tx.replace(
        {
          ...current,
          revision: current.revision + 1,
          payload: { ...current.payload, consumed: true },
        },
        current.revision,
      );
      await tx.insert({
        key: `session:${digest(token)}`,
        kind: "session",
        account: account.account,
        revision: 1,
        payload: {
          deviceId: challenge.deviceId,
          issuedAt: now,
          expiresAt,
          active: true,
          deviceEpoch:
            challenge.purpose === "register"
              ? 1
              : Number(device!.payload.epoch),
        },
      });
      await identityAudit(
        tx,
        account.account,
        challenge.purpose === "register"
          ? "account.registered"
          : "session.created",
        { actor: challenge.deviceId, operationId: challenge.operationId },
        now,
      );
      return {
        accountId: account.account,
        deviceId: challenge.deviceId,
        sessionToken: token,
        deviceEpoch:
          challenge.purpose === "register"
            ? 1
            : integer(device?.payload.epoch, 1),
        expiresAt,
      };
    });
    if (!outcome) throw new CloudError("cloud_authentication_failed", 401);
    return outcome;
  };
  authenticate = async (token: string): Promise<Authority> => {
    hex(token);
    return this.persistence.run(async (tx) => {
      const session = await tx.read(`session:${digest(token)}`);
      if (
        !session ||
        !session.payload.active ||
        this.now() < Number(session.payload.issuedAt) ||
        this.now() >= Number(session.payload.expiresAt)
      )
        throw new CloudError("cloud_authentication_required", 401);
      const device = await tx.read(`device:${hex(session.payload.deviceId)}`);
      const account = await tx.read(`account:${session.account}`);
      if (
        !account?.payload.active ||
        !device?.payload.active ||
        device.account !== session.account ||
        device.payload.epoch !== session.payload.deviceEpoch
      )
        throw new CloudError("cloud_session_revoked", 401);
      return authority({
        account: session.account,
        device: String(device.payload.deviceId),
        session: digest(token),
        epoch: Number(device.payload.epoch),
      });
    });
  };
  verifyBearer = async (token: string, request: object): Promise<boolean> => {
    try {
      bindRequest(request, await this.authenticate(token));
      return true;
    } catch {
      return false;
    }
  };
  /** Revalidate in the exact wallet transaction, including concurrent device revocation. */
  static async current(
    tx: Transaction,
    proof: Authority,
    now: number,
  ): Promise<Principal> {
    return IdentityService.currentDelegation(tx, requireAuthority(proof), now);
  }
  /** Revalidate a delegation whose source principal was persisted by its
   * owning service after authentication. Never construct this from HTTP input;
   * it grants no authority without the still-live session/device/account rows. */
  static async currentDelegation(
    tx: Transaction,
    principal: Principal,
    now: number,
  ): Promise<Principal> {
    hex(principal.account);
    hex(principal.device);
    hex(principal.session);
    integer(principal.epoch, 1);
    integer(now, 1);
    const session = await tx.read(`session:${principal.session}`);
    const device = await tx.read(`device:${principal.device}`);
    const account = await tx.read(`account:${principal.account}`);
    if (
      !session?.payload.active ||
      !device?.payload.active ||
      !account?.payload.active ||
      now < Number(session.payload.issuedAt) ||
      now >= Number(session.payload.expiresAt) ||
      session.account !== principal.account ||
      session.payload.deviceId !== principal.device ||
      device.account !== principal.account ||
      device.payload.epoch !== principal.epoch ||
      session.payload.deviceEpoch !== principal.epoch
    )
      throw new CloudError("cloud_session_revoked", 401);
    await tx.fence(session.key, session.revision);
    await tx.fence(device.key, device.revision);
    await tx.fence(account.key, account.revision);
    return principal;
  }
  devices = async (proof: Authority) =>
    this.persistence.run(async (tx) => {
      const p = await IdentityService.current(tx, proof, this.now());
      return (await tx.page("device", p.account, "", 65)).map((row) => ({
        deviceId: row.payload.deviceId,
        label: row.payload.label,
        active: row.payload.active,
        publicKeyDigest: row.payload.publicKeyDigest,
        enrolledAt: row.payload.enrolledAt,
        epoch: row.payload.epoch,
        identityStrength: row.payload.identityStrength,
      }));
    });
  enrollDevice = async (
    _proof: Authority,
    _deviceId: string,
    _publicKey: string,
    _name: string,
  ) => {
    throw new CloudError("cloud_v2_enrollment_proof_required", 409);
  };
  revokeDevice = (proof: Authority, deviceId: string, expectedEpoch?: number) =>
    this.lifecycle.revokeDevice(proof, deviceId, expectedEpoch);
  devicesPage = (proof: Authority, after?: string) =>
    this.lifecycle.devicesPage(proof, after);
  logout = async (proof: Authority) =>
    this.persistence.run(async (tx) => {
      const p = await IdentityService.current(tx, proof, this.now());
      const row = (await tx.read(`session:${p.session}`))!;
      await tx.replace(
        {
          ...row,
          revision: row.revision + 1,
          payload: { ...row.payload, active: false },
        },
        row.revision,
      );
      await identityAudit(
        tx,
        p.account,
        "session.revoked",
        { actor: p.device },
        this.now(),
      );
      return { revoked: true };
    });
}
export default Gen.createModuleService(
  "cloud",
  IdentityEntity,
  model,
  ({ service }) => {
    const config = configuration();
    return new IdentityService(
      new MongoRepository(service.repository),
      new WasmVerifier(),
      trustedHardware(config),
      config.audience,
      undefined,
      config.registrationMode,
    );
  },
);
