import { defineModel } from "@ogen-technologies/gen-node/model";
/** Cloud-owned transactional records: public ids refer to account keys. No cross-service document relation. */
export default defineModel({
  name: "CloudRecord",
  collection: "cloud_records_v1",
  timestamps: true,
  admin: { read: false, write: false },
  fields: {
    key: { type: "string", required: true, unique: true },
    kind: { type: "string", required: true, index: true },
    account: { type: "string", required: true, index: true },
    revision: { type: "number", required: true },
    expiresAt: { type: "date", required: false },
    payload: {
      type: "object",
      required: true,
      admin: { read: false, write: false },
    },
  },
  indexes: [
    { fields: ["account", "kind", "key"] },
    { fields: ["expiresAt"], expireAfterSeconds: 0 },
  ],
});
