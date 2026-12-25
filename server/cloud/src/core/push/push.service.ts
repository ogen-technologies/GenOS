import Gen from "@ogen-technologies/gen-node";
import { ServiceCoreWithoutEntity } from "@ogen-technologies/gen-node/service";
import type { ISocket } from "@ogen-technologies/gen-node/socket.types";
import type { IncomingMessage } from "node:http";
import { readFileSync, statSync } from "node:fs";
import { CloudError } from "../../services/errors";
import type { Authority } from "../../services/authority";
import type {
  RecordRow,
  Repository,
  Transaction,
} from "../../services/persistence/records";
import {
  base64,
  digest,
  hex,
  id,
  integer,
  stable,
} from "../../services/validation";
import { IdentityService } from "../identity/identity.service";
import {
  PushEntity,
  decimal,
  exact,
  MAX_QUEUE,
  ORIGIN,
  RECEIVE_TTL,
  RENEW_AFTER,
  type Registration,
  type Publication,
} from "./push.entity";
import { PushRepository } from "./push.repository";
import model from "./push.model";

type Grant = {
  account: string;
  device: string;
  epoch: number;
  accountEpoch: number;
  receiver: string;
  hash: string;
  connection: string;
};
type Context = {
  socket: ISocket;
  grant: Grant;
  credit: boolean;
  outstanding?: {
    key: string;
    sequence: string;
    deliveryId: string;
    digest: string;
  };
  pumping: boolean;
  again: boolean;
  stopped: boolean;
  renewing?: boolean;
  pong: boolean;
  pongTimer?: ReturnType<typeof setTimeout>;
};
type SubscriptionState = Registration["subscriptions"][number] & {
  sequence?: string;
  deliveryId?: string;
  requestDigest?: string;
  serverSequence?: string;
};
type Verifier = Pick<IdentityService, "verifySignature">;
type ObservableRepository = Repository & {
  observe?(
    signal: AbortSignal,
    changed: (account: string, kind: string, key: string) => void,
    gap: () => void,
  ): Promise<() => Promise<void>>;
};
const epoch = (row: RecordRow) => integer(row.payload.epoch ?? 0);
function publishers(): Map<string, Buffer> {
  const path = process.env.CLOUD_PUSH_PUBLISHERS_FILE;
  if (!path) return new Map();
  const stat = statSync(path);
  if (!stat.isFile() || stat.size > 65536 || stat.mode & 0o077)
    throw new CloudError("push_publishers_permissions", 503);
  const values: unknown = JSON.parse(readFileSync(path, "utf8"));
  if (!Array.isArray(values) || values.length > 16)
    throw new CloudError("push_publishers_invalid", 503);
  const out = new Map<string, Buffer>();
  for (const value of values) {
    exact(value, ["application", "publicKey"]);
    const application = hex(value.application);
    if (out.has(application))
      throw new CloudError("push_publishers_duplicate", 503);
    out.set(application, base64(value.publicKey, 1952, 1952));
  }
  return out;
}
/** Receive credentials never become Cloud session authorities. Only this
 * module owns them, and all operations revalidate account/device/capability. */
export class PushService extends ServiceCoreWithoutEntity {
  private readonly contexts = new Map<ISocket, Context>();
  private readonly receivers = new Map<string, Context>();
  private stopped = false;
  private ready = false;
  private lifetime = 0;
  private timer?: ReturnType<typeof setInterval>;
  private retry?: ReturnType<typeof setTimeout>;
  private stopWatch?: () => Promise<void>;
  constructor(
    private readonly persistence: ObservableRepository,
    private readonly verifier: Verifier,
    private readonly approved: ReadonlyMap<string, Uint8Array>,
    private readonly clock: () => number = () => Math.floor(Date.now() / 1000),
  ) {
    super();
  }
  private now() {
    return integer(this.clock(), 1);
  }
  private async rate(
    tx: Transaction,
    bucket: string,
    maximum: number,
    now: number,
  ) {
    const key = `push-rate:${bucket}:${Math.floor(now / 60)}`,
      prior = await tx.read(key),
      count = Number(prior?.payload.count ?? 0);
    if (count >= maximum) throw new CloudError("push_rate_limited", 429);
    const row: RecordRow = {
      key,
      kind: "rate",
      account: "system",
      revision: (prior?.revision ?? 0) + 1,
      payload: { count: count + 1, expiresAt: now + 120 },
    };
    if (prior) await tx.replace(row, prior.revision);
    else await tx.insert(row);
  }
  private async enabled(tx: Transaction, receiver: RecordRow, now: number) {
    const device = await tx.read(`device:${hex(receiver.payload.deviceId)}`),
      account = await tx.read(`account:${receiver.account}`);
    if (
      !receiver.payload.active ||
      !device?.payload.active ||
      !account?.payload.active ||
      device.account !== receiver.account ||
      epoch(device) !== receiver.payload.deviceEpoch ||
      epoch(account) !== receiver.payload.accountEpoch
    )
      throw new CloudError("push_receiver_revoked", 401);
    await tx.fence(device.key, device.revision);
    await tx.fence(account.key, account.revision);
    return receiver;
  }
  private async current(tx: Transaction, grant: Grant, connection = true) {
    const cap = await tx.read(`receive-capability:${grant.hash}`),
      receiver = await tx.read(`push-receiver:${grant.receiver}`),
      now = this.now();
    if (
      !cap?.payload.active ||
      !receiver ||
      cap.account !== grant.account ||
      cap.payload.purpose !== "ogen.push.receive.v1" ||
      cap.payload.receiverId !== grant.receiver ||
      cap.payload.deviceId !== grant.device ||
      cap.payload.deviceEpoch !== grant.epoch ||
      cap.payload.accountEpoch !== grant.accountEpoch ||
      receiver.account !== grant.account ||
      receiver.payload.deviceId !== grant.device ||
      receiver.payload.deviceEpoch !== grant.epoch ||
      receiver.payload.accountEpoch !== grant.accountEpoch ||
      receiver.payload.capability !== grant.hash ||
      now < Number(cap.payload.issuedAt) ||
      now >= Number(cap.payload.expiresAt) ||
      (connection && receiver.payload.connection !== grant.connection)
    )
      throw new CloudError("push_receive_revoked", 401);
    await this.enabled(tx, receiver, now);
    await tx.fence(cap.key, cap.revision);
    return { cap: { ...cap, revision: cap.revision + 1 }, receiver };
  }
  registerReceiver = async (proof: Authority, input: Registration) => {
    const value = PushEntity.registration(input),
      token = id(),
      hash = digest(token),
      now = this.now();
    return this.persistence.run(async (tx) => {
      const p = await IdentityService.current(tx, proof, this.now());
      await this.rate(tx, `registration:${p.device}`, 8, now);
      const receiverId = digest(
          `ogen.push.receiver.v1:${p.account}:${p.device}:${value.keyId}`,
        ),
        key = `push-receiver:${receiverId}`;
      const prior = await tx.read(key),
        account = await tx.read(`account:${p.account}`);
      if (!account) throw new CloudError("push_account_required", 401);
      const connection = String(
        BigInt(String(prior?.payload.connection ?? "0")) + 1n,
      );
      const previousSubscriptions = (prior?.payload.subscriptions ??
        []) as SubscriptionState[];
      const subscriptions = value.subscriptions.map((s) => ({
        ...previousSubscriptions.find(
          (old) =>
            old.application === s.application &&
            old.channel === s.channel &&
            old.generation === s.generation,
        ),
        ...s,
      }));
      const receiver: RecordRow = {
        key,
        kind: "push-receiver",
        account: p.account,
        revision: (prior?.revision ?? 0) + 1,
        payload: {
          ...value,
          subscriptions,
          receiverId,
          active: true,
          deviceId: p.device,
          deviceEpoch: p.epoch,
          accountEpoch: epoch(account),
          connection,
          next: prior?.payload.next ?? "1",
          capability: hash,
        },
      };
      if (prior) {
        await tx.replace(receiver, prior.revision);
        const previous = await tx.read(
          `receive-capability:${String(prior.payload.capability)}`,
        );
        if (previous)
          await tx.replace(
            {
              ...previous,
              revision: previous.revision + 1,
              payload: { ...previous.payload, active: false },
            },
            previous.revision,
          );
      } else await tx.insert(receiver);
      await tx.insert({
        key: `receive-capability:${hash}`,
        kind: "receive-capability",
        account: p.account,
        revision: 1,
        payload: {
          purpose: "ogen.push.receive.v1",
          receiverId,
          deviceId: p.device,
          deviceEpoch: p.epoch,
          accountEpoch: epoch(account),
          active: true,
          issuedAt: now,
          expiresAt: now + RECEIVE_TTL,
        },
      });
      return {
        receiverId,
        token,
        expiresAt: now + RECEIVE_TTL,
        renewAt: now + RENEW_AFTER,
        keyId: value.keyId,
      };
    });
  };
  revokeReceiver = async (proof: Authority, receiverId: string) =>
    this.persistence.run(async (tx) => {
      const p = await IdentityService.current(tx, proof, this.now()),
        receiver = await tx.read(`push-receiver:${hex(receiverId)}`);
      if (
        !receiver ||
        receiver.account !== p.account ||
        receiver.payload.deviceId !== p.device
      )
        throw new CloudError("push_receiver_unknown", 404);
      await tx.replace(
        {
          ...receiver,
          revision: receiver.revision + 1,
          payload: { ...receiver.payload, active: false },
        },
        receiver.revision,
      );
      return { revoked: true };
    });
  publishEnvelope = async (input: Publication) => {
    const value = PushEntity.publication(input, this.now()),
      publicKey = this.approved.get(value.application);
    if (!publicKey) throw new CloudError("push_publisher_untrusted", 403);
    const sealedDigest = digest(base64(value.sealed, 1168, 7991));
    const { signature: _signature, sealed: _sealed, ...metadata } = value;
    const message = Buffer.from(
      stable({ purpose: "ogen.push.publish.v1", ...metadata, sealedDigest }),
    );
    const verified = await this.verifier.verifySignature(
      publicKey,
      message,
      base64(value.signature, 3309, 3309),
      "ogen.push.publish.v1",
    );
    if (this.stopped || !verified)
      throw new CloudError("push_publisher_invalid", 403);
    const result = await this.persistence.run(async (tx) => {
      const now = this.now(),
        receiver = await tx.read(`push-receiver:${value.receiverId}`);
      if (!receiver) throw new CloudError("push_receiver_unknown", 404);
      await this.enabled(tx, receiver, now);
      const subscriptions = receiver.payload
        .subscriptions as SubscriptionState[];
      const subscription = subscriptions.find(
        (s) =>
          s.application === value.application &&
          s.channel === value.channel &&
          s.generation === value.generation,
      );
      if (
        !subscription ||
        receiver.payload.keyId !== value.keyId ||
        now >= value.expiresAt
      )
        throw new CloudError("push_subscription_revoked", 403);
      const requestDigest = digest(message);
      const queue = await tx.page(
        "push-event",
        value.receiverId,
        "",
        MAX_QUEUE + 1,
      );
      if (queue.length > MAX_QUEUE)
        throw new CloudError("push_queue_corrupt", 503);
      const prior = queue.find(
        (row) => row.payload.deliveryId === value.deliveryId,
      );
      if (prior) {
        if (prior.payload.requestDigest !== requestDigest)
          throw new CloudError("push_delivery_conflict", 409);
        return {
          deliveryId: value.deliveryId,
          sequence: String(prior.payload.sequence),
          duplicate: true,
        };
      }
      if (subscription.deliveryId === value.deliveryId) {
        if (subscription.requestDigest !== requestDigest)
          throw new CloudError("push_delivery_conflict", 409);
        return {
          deliveryId: value.deliveryId,
          sequence: subscription.serverSequence!,
          duplicate: true,
        };
      }
      if (
        subscription.sequence &&
        BigInt(value.publisherSequence) <= BigInt(subscription.sequence)
      )
        throw new CloudError("push_publication_replay", 409);
      await this.rate(tx, `publisher:${value.application}`, 60, now);
      await this.rate(tx, `receiver:${value.receiverId}`, 120, now);
      const active = queue.filter(
        (row) => row.payload.active && Number(row.payload.expiresAt) > now,
      );
      if (active.length >= MAX_QUEUE || queue.length > MAX_QUEUE)
        throw new CloudError("push_queue_full", 429);
      const sequence = decimal(String(receiver.payload.next)),
        next = BigInt(sequence) + 1n;
      if (next > 0xffffffffffffffffn)
        throw new CloudError("push_sequence_exhausted", 409);
      const reusable = queue.find(
        (row) => !row.payload.active || Number(row.payload.expiresAt) <= now,
      );
      const missing = Array.from(
        { length: MAX_QUEUE },
        (_, i) =>
          `push-event:${value.receiverId}:${String(i).padStart(3, "0")}`,
      ).find((key) => !queue.some((row) => row.key === key));
      const key = reusable?.key ?? missing;
      if (!key) throw new CloudError("push_queue_full", 429);
      const event: RecordRow = {
        key,
        kind: "push-event",
        account: value.receiverId,
        revision: (reusable?.revision ?? 0) + 1,
        payload: {
          ...metadata,
          source: value.application,
          sealed: value.sealed,
          digest: sealedDigest,
          requestDigest,
          sequence,
          active: true,
          enqueuedAt: now,
        },
      };
      if (reusable) await tx.replace(event, reusable.revision);
      else await tx.insert(event);
      const updated = subscriptions.map((s) =>
        s === subscription
          ? {
              ...s,
              sequence: value.publisherSequence,
              deliveryId: value.deliveryId,
              requestDigest,
              serverSequence: sequence,
            }
          : s,
      );
      await tx.replace(
        {
          ...receiver,
          revision: receiver.revision + 1,
          payload: {
            ...receiver.payload,
            next: String(next),
            subscriptions: updated,
          },
        },
        receiver.revision,
      );
      return { deliveryId: value.deliveryId, sequence, duplicate: false };
    });
    const live = this.receivers.get(value.receiverId);
    if (live) this.hint(live);
    return result;
  };
  authenticateSocket = async (request: IncomingMessage, socket: ISocket) => {
    const lifetime = this.lifetime;
    if (this.stopped) {
      socket.close(1001);
      return false;
    }
    if (!this.ready) {
      socket.close(1012);
      return false;
    }
    if (
      !this.ready ||
      this.stopped ||
      request.url !== "/sockets/push" ||
      request.headers.origin !== ORIGIN ||
      request.headers.cookie !== undefined ||
      this.contexts.size >= 1024 ||
      typeof request.headers.authorization !== "string" ||
      !/^Bearer [a-f0-9]{64}$/.test(request.headers.authorization)
    )
      return false;
    const count = (name: string) =>
      request.rawHeaders.filter(
        (_, i) => i % 2 === 0 && request.rawHeaders[i]?.toLowerCase() === name,
      ).length;
    if (count("authorization") !== 1 || count("origin") !== 1) return false;
    const hash = digest(request.headers.authorization.slice(7));
    const grant = await this.persistence.run(async (tx) => {
      const cap = await tx.read(`receive-capability:${hash}`);
      if (!cap) throw new CloudError("push_receive_invalid", 401);
      const grant: Grant = {
        hash,
        account: cap.account,
        device: hex(cap.payload.deviceId),
        receiver: hex(cap.payload.receiverId),
        epoch: integer(cap.payload.deviceEpoch),
        accountEpoch: integer(cap.payload.accountEpoch),
        connection: "",
      };
      const { receiver } = await this.current(tx, grant, false);
      grant.connection = String(
        BigInt(String(receiver.payload.connection)) + 1n,
      );
      await tx.replace(
        {
          ...receiver,
          revision: receiver.revision + 1,
          payload: { ...receiver.payload, connection: grant.connection },
        },
        receiver.revision,
      );
      return grant;
    });
    if (!this.ready || this.stopped || lifetime !== this.lifetime) {
      socket.close(this.stopped ? 1001 : 1012);
      return false;
    }
    if (socket.readyState !== 1) return false;
    const old = this.receivers.get(grant.receiver);
    if (old) this.close(old, 4003);
    const context: Context = {
      socket,
      grant,
      credit: false,
      pumping: false,
      again: false,
      stopped: false,
      pong: true,
    };
    this.contexts.set(socket, context);
    this.receivers.set(grant.receiver, context);
    socket.prependListener("message", (raw: unknown, binary: boolean) => {
      if (binary) return; // The native transport owns its specified 1003 close.
      try {
        const text = String(raw);
        if (
          Buffer.byteLength(text) > 16384 ||
          /[^\x20-\x7e]/.test(text) ||
          JSON.stringify(JSON.parse(text)) !== text
        )
          this.close(context, 1008);
      } catch {
        this.close(context, 1008);
      }
    });
    socket.on("close", () => this.retire(context));
    socket.on("pong", () => {
      context.pong = true;
      clearTimeout(context.pongTimer);
    });
    return true;
  };
  private live(c: Context) {
    return (
      !this.stopped &&
      this.ready &&
      !c.stopped &&
      c.socket.readyState === 1 &&
      this.receivers.get(c.grant.receiver) === c
    );
  }
  private send(c: Context, type: string, data: object) {
    if (!this.live(c)) return;
    if (c.socket.bufferedAmount > 32768) {
      this.close(c, 1013);
      return;
    }
    c.socket.send(JSON.stringify({ type, data: { v: 1, ...data } }));
  }
  private retire(c: Context) {
    c.stopped = true;
    clearTimeout(c.pongTimer);
    this.contexts.delete(c.socket);
    if (this.receivers.get(c.grant.receiver) === c)
      this.receivers.delete(c.grant.receiver);
  }
  private close(c: Context, code: number) {
    this.retire(c);
    if (c.socket.readyState < 2) c.socket.close(code);
  }
  private hint(c: Context) {
    if (!this.live(c)) return;
    if (c.pumping || c.renewing) {
      c.again = true;
      return;
    }
    const grant = c.grant;
    void this.pump(c).catch((error: unknown) => {
      if (c.renewing) c.again = true;
      else if (c.grant !== grant) this.hint(c);
      else
        this.close(
          c,
          error instanceof CloudError && [401, 403].includes(error.statusCode)
            ? 4003
            : 1012,
        );
    });
  }
  private async pump(c: Context) {
    c.pumping = true;
    try {
      do {
        c.again = false;
        const event = await this.persistence.run(async (tx) => {
          await this.current(tx, c.grant);
          if (!c.credit || c.outstanding) return undefined;
          const events = (
            await tx.page("push-event", c.grant.receiver, "", MAX_QUEUE + 1)
          ).filter(
            (e) => e.payload.active && Number(e.payload.expiresAt) > this.now(),
          );
          if (events.length > MAX_QUEUE)
            throw new CloudError("push_queue_corrupt", 503);
          const event = events.sort((a, b) =>
            BigInt(String(a.payload.sequence)) <
            BigInt(String(b.payload.sequence))
              ? -1
              : 1,
          )[0];
          if (event) await tx.fence(event.key, event.revision);
          return event;
        });
        if (!this.live(c)) return;
        if (event && !c.outstanding) {
          c.outstanding = {
            key: event.key,
            deliveryId: String(event.payload.deliveryId),
            sequence: String(event.payload.sequence),
            digest: String(event.payload.digest),
          };
          c.credit = false;
          const {
            requestDigest: _request,
            active: _active,
            enqueuedAt: _at,
            signature: _sig,
            ...data
          } = event.payload;
          this.send(c, "push.event", data);
        }
      } while (c.again && this.live(c));
    } finally {
      c.pumping = false;
    }
  }
  receive = async (socket: ISocket, type: string, input: unknown) => {
    try {
      await this.receiveMessage(socket, type, input);
    } catch (error) {
      const c = this.contexts.get(socket);
      if (c)
        this.close(
          c,
          error instanceof CloudError
            ? [401, 403].includes(error.statusCode)
              ? 4003
              : error.statusCode === 503
                ? 1013
                : 1008
            : 1011,
        );
    }
  };
  private receiveMessage = async (
    socket: ISocket,
    type: string,
    input: unknown,
  ) => {
    const c = this.contexts.get(socket);
    if (!c || !this.live(c)) throw new CloudError("push_receive_required", 401);
    const keys =
      type === "push.hello"
        ? ["v", "receiverId", "cursor", "credit"]
        : type === "push.flow"
          ? ["v", "credit"]
          : type === "push.ack"
            ? ["v", "deliveryId", "sequence", "digest"]
            : type === "push.renew"
              ? ["v"]
              : [];
    exact(input, keys);
    if (input.v !== 1) throw new CloudError("push_version_invalid");
    if (type === "push.hello" || type === "push.flow") {
      if (input.credit !== 0 && input.credit !== 1)
        throw new CloudError("push_credit_invalid");
      if (
        type === "push.hello" &&
        (input.receiverId !== c.grant.receiver ||
          typeof input.cursor !== "string" ||
          !/^(0|[1-9][0-9]{0,19})$/.test(input.cursor))
      )
        throw new CloudError("push_receiver_invalid");
      await this.persistence.run((tx) => this.current(tx, c.grant));
      if (!this.live(c)) return;
      c.credit = input.credit === 1;
      if (type === "push.hello")
        this.send(c, "push.ready", {
          receiverId: c.grant.receiver,
          connection: c.grant.connection,
        });
      // A claimed client cursor never discards an unacknowledged event.
      this.hint(c);
    } else if (type === "push.ack") {
      const deliveryId = hex(input.deliveryId),
        sequence = decimal(input.sequence),
        digest = hex(input.digest),
        outstanding = c.outstanding;
      if (
        !outstanding ||
        outstanding.deliveryId !== deliveryId ||
        outstanding.sequence !== sequence ||
        outstanding.digest !== digest
      )
        throw new CloudError("push_ack_mismatch", 409);
      await this.persistence.run(async (tx) => {
        await this.current(tx, c.grant);
        const row = await tx.read(outstanding.key);
        if (
          !row ||
          row.account !== c.grant.receiver ||
          row.payload.sequence !== sequence ||
          row.payload.digest !== digest
        )
          throw new CloudError("push_ack_unknown", 409);
        if (row.payload.active)
          await tx.replace(
            {
              ...row,
              revision: row.revision + 1,
              payload: {
                ...row.payload,
                active: false,
                sealed: "",
                acknowledgedAt: this.now(),
              },
            },
            row.revision,
          );
      });
      if (!this.live(c)) return;
      c.outstanding = undefined;
      c.credit = true;
      this.hint(c);
    } else if (type === "push.renew") {
      const token = id(),
        hash = digest(token),
        now = this.now();
      c.renewing = true;
      try {
        await this.persistence.run(async (tx) => {
          const { cap, receiver } = await this.current(tx, c.grant);
          if (now < Number(cap.payload.issuedAt) + RENEW_AFTER)
            throw new CloudError("push_renew_too_early", 409);
          await tx.replace(
            {
              ...cap,
              revision: cap.revision + 1,
              payload: { ...cap.payload, active: false },
            },
            cap.revision,
          );
          await tx.insert({
            key: `receive-capability:${hash}`,
            kind: "receive-capability",
            account: cap.account,
            revision: 1,
            payload: {
              ...cap.payload,
              active: true,
              issuedAt: now,
              expiresAt: now + RECEIVE_TTL,
            },
          });
          await tx.replace(
            {
              ...receiver,
              revision: receiver.revision + 1,
              payload: { ...receiver.payload, capability: hash },
            },
            receiver.revision,
          );
        });
        if (!this.live(c)) return;
        c.grant = { ...c.grant, hash };
        this.send(c, "push.credential", {
          token,
          expiresAt: now + RECEIVE_TTL,
          renewAt: now + RENEW_AFTER,
        });
      } finally {
        c.renewing = false;
        if (c.again) this.hint(c);
      }
    } else throw new CloudError("push_message_unknown");
  };
  readiness = async () => {
    if (!this.ready || this.stopped)
      throw new CloudError("push_watch_unavailable", 503);
    return true;
  };
  start = async (signal: AbortSignal) => {
    if (!this.persistence.observe)
      throw new CloudError("push_change_stream_required", 503);
    this.stopped = false;
    let failures = 0;
    const schedule = () => {
      if (signal.aborted || this.stopped || this.retry) return;
      const maximum = Math.min(60000, 1000 * 2 ** Math.min(failures++, 6));
      this.retry = setTimeout(
        () => {
          this.retry = undefined;
          void observe().catch(schedule);
        },
        1 + Math.floor(Math.random() * maximum),
      );
    };
    const observe = async (): Promise<void> => {
      if (signal.aborted || this.stopped) return;
      this.stopWatch = await this.persistence.observe!(
        signal,
        (account, kind) => {
          if (this.stopped || signal.aborted) return;
          if (kind === "push-event") {
            const c = this.receivers.get(account);
            if (c) this.hint(c);
          } else
            for (const c of this.contexts.values())
              if (c.grant.account === account) this.hint(c);
        },
        () => {
          this.ready = false;
          this.lifetime++;
          for (const c of this.contexts.values()) this.close(c, 1012);
          schedule();
        },
      );
      if (signal.aborted || this.stopped) {
        await this.stopWatch();
        return;
      }
      this.ready = true;
      failures = 0;
    };
    await observe();
    this.timer = setInterval(() => {
      for (const c of this.contexts.values()) {
        if (!this.live(c)) {
          this.retire(c);
          continue;
        }
        c.pong = false;
        c.socket.ping();
        c.pongTimer = setTimeout(() => {
          if (!c.pong) {
            this.retire(c);
            c.socket.terminate();
          }
        }, 15000);
      }
    }, 60000);
    signal.addEventListener(
      "abort",
      () => {
        void this.shutdown();
      },
      { once: true },
    );
  };
  shutdown = async () => {
    if (this.stopped) return;
    this.stopped = true;
    this.ready = false;
    this.lifetime++;
    clearInterval(this.timer);
    clearTimeout(this.retry);
    for (const c of this.contexts.values()) this.close(c, 1001);
    await this.stopWatch?.();
  };
}
export default Gen.createModuleService(
  "cloud",
  PushEntity,
  model,
  ({ gen, service }) =>
    new PushService(
      new PushRepository(service.repository),
      gen.identity.service,
      publishers(),
    ),
);
