import { EntityCore } from "@ogen-technologies/gen-node/entity";
import { hash } from "../catalog/package";
export class PublisherEntity extends EntityCore {
  static validate(publicKey: string, label: string) {
    if (
      !/^[A-Za-z0-9+/]+={0,2}$/.test(publicKey) ||
      Buffer.from(publicKey, "base64").length !== 1952 ||
      Buffer.from(publicKey, "base64").toString("base64") !== publicKey
    )
      throw new Error("publisher_key_invalid");
    if (
      !label.trim() ||
      Buffer.byteLength(label) > 64 ||
      /[\p{Cc}\u200b-\u200f\u2028-\u202e\u2060-\u206f\ufeff]/u.test(label)
    )
      throw new Error("publisher_label_invalid");
    return {
      fingerprint: hash(Buffer.from(publicKey, "base64")).toString("hex"),
      publicKey,
      label,
    };
  }
}
