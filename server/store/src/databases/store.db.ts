import Gen from "@ogen-technologies/gen-node";
export default Gen.createDatabaseFromEnv({
  name: "store",
  type: Gen.DATABASE_TYPES.MONGODB,
  prefix: "MONGO_STORE",
  defaults: { database: "ogen_store" },
});
