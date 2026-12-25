import Gen from "@ogen-technologies/gen-node";
import type { TSocketControllerArgs } from "@ogen-technologies/gen-node/types";
import { ORIGIN } from "../../core/push/push.entity";
export function createPushSocket() {
  return Gen.createSocketServer({
    security: {
      maxPayloadBytes: 16384,
      maxConnections: 1024,
      maxPendingAuthentications: 32,
      authTimeoutMs: 5000,
      maxConcurrentMessages: 1,
      maxPendingMessages: 128,
      maxMessagesPerMinute: 120,
      allowedOrigins: [ORIGIN],
    },
    auth: async ({ gen, req, socket }) => {
      try {
        return await gen.push.service.authenticateSocket(req, socket);
      } catch {
        return false;
      }
    },
    emitters: ["push.ready", "push.event", "push.credential"],
    controllers: {
      "push.hello": async ({
        gen,
        socket,
        message,
      }: TSocketControllerArgs<any>) =>
        gen.push.service.receive(socket, "push.hello", message?.data),
      "push.flow": async ({
        gen,
        socket,
        message,
      }: TSocketControllerArgs<any>) =>
        gen.push.service.receive(socket, "push.flow", message?.data),
      "push.ack": async ({
        gen,
        socket,
        message,
      }: TSocketControllerArgs<any>) =>
        gen.push.service.receive(socket, "push.ack", message?.data),
      "push.renew": async ({
        gen,
        socket,
        message,
      }: TSocketControllerArgs<any>) =>
        gen.push.service.receive(socket, "push.renew", message?.data),
    },
  });
}
export default createPushSocket();
