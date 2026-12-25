import Gen from "@ogen-technologies/gen-node";
export default Gen.createDatabaseFromEnv({
  name: "cloud",
  type: Gen.DATABASE_TYPES.MONGODB,
  prefix: "MONGO_CLOUD",
  defaults: { database: "ogen_cloud" },
});
