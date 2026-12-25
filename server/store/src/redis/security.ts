import Gen from "@ogen-technologies/gen-node";
export default Gen.createRedisFromEnv({
  namespace: "security",
  prefix: "REDIS_SECURITY",
  required: true,
  service: ({ redis }) => ({ ping: () => redis.ping() }),
});
