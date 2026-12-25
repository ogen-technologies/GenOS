import { defineModel } from "@ogen-technologies/gen-node/model";
export default defineModel({
  name: "StorePublisher",
  collection: "store_publishers",
  timestamps: true,
  admin: { read: true, write: false },
  fields: {
    fingerprint: { type: "string", required: true, unique: true },
    publicKey: { type: "string", required: true },
    label: { type: "string", required: true },
    enabled: { type: "boolean", required: true },
    approvalState: { type: "string", enum: ["pending", "approved", "revoked"] },
    ownerAccount: { type: "string", admin: { read: false, write: false } },
    ownerKeyId: { type: "string", admin: { read: false, write: false } },
    ownerKeyVersion: { type: "number", admin: { read: false, write: false } },
    approvedBy: {
      type: "string",
      required: false,
      admin: { read: false, write: false },
    },
  },
});
