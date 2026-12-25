import Gen from "@ogen-technologies/gen-node";
/** Framework-owned distributed nonce/security state, shared by API replicas. */
export default Gen.createRedisFromEnv({
  namespace: "security",
  prefix: "REDIS_SECURITY",
  required: true,
  service: ({ redis }) => ({ ping: () => redis.ping() }),
});
