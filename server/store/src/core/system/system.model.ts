import { defineModel } from "@ogen-technologies/gen-node/model";
export default defineModel({
  name: "SystemRelease",
  collection: "system_releases_v1",
  timestamps: true,
  admin: { read: true, write: false },
  fields: {
    id: { type: "string", required: true, unique: true },
    kind: { type: "string", required: true },
    target: { type: "string", required: true, index: true },
    revision: { type: "number", required: true },
    payload: { type: "object", required: true },
    actor: {
      type: "string",
      required: true,
      admin: { read: false, write: false },
    },
  },
});
