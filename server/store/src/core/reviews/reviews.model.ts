import { defineModel } from "@ogen-technologies/gen-node/model";
export const FAMILY_COLLECTION = "store_release_families_v1";
export default defineModel({
  name: "StoreReleaseFamily",
  collection: FAMILY_COLLECTION,
  timestamps: true,
  admin: { read: false, write: false },
  fields: {
    family: { type: "string", required: true, unique: true },
    id: { type: "string", required: true, index: true },
    version: { type: "string", required: true },
    versionSort: { type: "string", required: true },
    publisher: { type: "string", required: true, index: true },
    name: { type: "string", required: true },
    coreDigest: { type: "string", required: true },
    setDigest: { type: "string", required: true },
    artifacts: { type: "array", required: true },
    state: { type: "string", required: true, index: true },
    revision: { type: "number", required: true },
    submittedBy: { type: "string", required: true },
    decision: { type: "object" },
    withdrawal: { type: "object" },
    migration: { type: "object" },
  },
  indexes: [
    { fields: ["id", "version"], unique: true },
    { fields: ["artifacts.artifact"], unique: true },
    { fields: ["id", "versionSort"] },
  ],
});
