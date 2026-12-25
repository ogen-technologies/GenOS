import { defineModel } from "@ogen-technologies/gen-node/model";
import { RELEASE_COLLECTION } from "../../services/crypto/profile";
/** Read-only projection of the historical schema. No automatic schema/index
 * replacement and no metadata default disguising a missing legacy field. */
export default defineModel({
  name: "LegacyStoreRelease",
  collection: RELEASE_COLLECTION,
  admin: { read: false, write: false },
  fields: {
    id: { type: "string" },
    publisher: { type: "string" },
    artifact: { type: "string" },
    version: { type: "string" },
    state: { type: "string" },
    publishedBy: { type: "string" },
  },
  indexes: [],
});
