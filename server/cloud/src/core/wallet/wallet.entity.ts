import { EntityCore } from "@ogen-technologies/gen-node/entity";
import { base64, hex, integer, label, object } from "../../services/validation";
import { CloudError } from "../../services/errors";
export type Recipient = { deviceId: string; wrappedKey: string };
export type KeyInput = {
  keyId: string;
  label: string;
  algorithm: "ML-KEM-768" | "ML-DSA-65" | "XGEN-K512";
  purposes: string[];
  fingerprint: string;
  origin: "generated" | "imported" | "recovered";
  sealed: string;
  recipients: Recipient[];
  notBefore: number;
  expiresAt: number;
  exportable: boolean;
};
export class WalletEntity extends EntityCore {
  static key(input: KeyInput): KeyInput {
    object(input, [
      "keyId",
      "label",
      "algorithm",
      "purposes",
      "fingerprint",
      "origin",
      "sealed",
      "recipients",
      "notBefore",
      "expiresAt",
      "exportable",
    ]);
    if (
      !["ML-KEM-768", "ML-DSA-65", "XGEN-K512"].includes(input.algorithm) ||
      !["generated", "imported", "recovered"].includes(input.origin) ||
      !Array.isArray(input.purposes) ||
      !input.purposes.length ||
      input.purposes.length > 5 ||
      new Set(input.purposes).size !== input.purposes.length ||
      input.purposes.some(
        (p) => !["encrypt", "decrypt", "sign", "verify", "derive"].includes(p),
      )
    )
      throw new CloudError("cloud_key_metadata_invalid");
    if (
      (input.algorithm === "ML-DSA-65" &&
        input.purposes.some((p) => p !== "sign" && p !== "verify")) ||
      (input.algorithm === "ML-KEM-768" &&
        input.purposes.some(
          (p) => p !== "encrypt" && p !== "decrypt" && p !== "derive",
        )) ||
      (input.algorithm === "XGEN-K512" &&
        input.purposes.some((p) => p === "sign" || p === "verify"))
    )
      throw new CloudError("cloud_key_usage_invalid");
    const sealed = base64(input.sealed, 32, 65536);
    if (sealed.subarray(0, 4).toString() !== "GCSL")
      throw new CloudError("cloud_sealed_envelope_required");
    if (
      typeof input.exportable !== "boolean" ||
      !Array.isArray(input.recipients) ||
      !input.recipients.length ||
      input.recipients.length > 16
    )
      throw new CloudError("cloud_key_recipients_invalid");
    const recipients = input.recipients.map((recipient) => {
      object(recipient, ["deviceId", "wrappedKey"]);
      base64(recipient.wrappedKey, 32, 8192);
      return {
        deviceId: hex(recipient.deviceId),
        wrappedKey: recipient.wrappedKey,
      };
    });
    if (new Set(recipients.map((r) => r.deviceId)).size !== recipients.length)
      throw new CloudError("cloud_key_recipients_invalid");
    const notBefore = integer(input.notBefore),
      expiresAt = integer(input.expiresAt);
    if (expiresAt !== 0 && expiresAt <= notBefore)
      throw new CloudError("cloud_key_validity_invalid");
    return {
      keyId: hex(input.keyId),
      label: label(input.label),
      algorithm: input.algorithm,
      purposes: [...input.purposes],
      fingerprint: hex(input.fingerprint),
      origin: input.origin,
      sealed: input.sealed,
      recipients,
      notBefore,
      expiresAt,
      exportable: input.exportable,
    };
  }
  static public(row: Record<string, unknown>) {
    const {
      sealed: _sealed,
      portableEnvelope: _portable,
      recipients: _recipients,
      ...metadata
    } = row;
    return {
      ...metadata,
      recipients: Array.isArray(row.recipients)
        ? row.recipients.map((r: Recipient) => ({ deviceId: r.deviceId }))
        : [],
    };
  }
}
