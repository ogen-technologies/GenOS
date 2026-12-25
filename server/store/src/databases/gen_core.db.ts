import Gen from "@ogen-technologies/gen-node";
export default Gen.createDatabaseFromEnv({
  name: "gen_core",
  type: Gen.DATABASE_TYPES.MONGODB,
  prefix: "MONGO_CORE",
  defaults: { database: "ogen_control" },
});
