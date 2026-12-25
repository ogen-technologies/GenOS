import { defineModel } from "@ogen-technologies/gen-node/model";
import { RELEASE_COLLECTION } from "../../services/crypto/profile";
export default defineModel({
  name: "StoreRelease",
  collection: "store_release_artifacts_v2",
  timestamps: true,
  admin: { read: true, write: false },
  fields: {
    architecture: { type: "string", required: true },
    id: { type: "string", required: true, index: true },
    publisher: { type: "string", required: true, index: true },
    artifact: { type: "string", required: true, unique: true },
    version: { type: "string", required: true },
    versionSort: { type: "string", required: true },
    name: { type: "string", required: true },
    bundle: { type: "string", required: true },
    manifest: { type: "object", required: true },
    project: { type: "object" },
    bytes: { type: "number", required: true },
    state: {
      type: "string",
      enum: ["draft", "published", "withdrawn"],
      index: true,
    },
    revision: { type: "number" },
    compatibility: { type: "object" },
    withdrawnBy: { type: "string", admin: { read: false, write: false } },
    publishedBy: {
      type: "string",
      required: true,
      admin: { read: false, write: false },
    },
  },
  indexes: [
    { fields: ["id", "version", "architecture"], unique: true },
    { fields: ["id", "versionSort"] },
  ],
});
