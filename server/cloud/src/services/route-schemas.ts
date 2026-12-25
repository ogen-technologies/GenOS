import type { TGenJsonSchema } from "@ogen-technologies/gen-node";
export const hexSchema: TGenJsonSchema = {
  type: "string",
  pattern: "^[a-f0-9]{64}$",
};
export const operationProperties = {
  operationId: hexSchema,
  expectedRevision: {
    type: "integer",
    minimum: 0,
    maximum: Number.MAX_SAFE_INTEGER,
  } as TGenJsonSchema,
};
export function objectSchema(
  properties: Record<string, TGenJsonSchema>,
  required = Object.keys(properties),
): TGenJsonSchema {
  return { type: "object", additionalProperties: false, properties, required };
}
export const keySchema = objectSchema({
  keyId: hexSchema,
  label: { type: "string", minLength: 1, maxLength: 64 },
  algorithm: { type: "string", enum: ["ML-KEM-768", "ML-DSA-65", "XGEN-K512"] },
  purposes: {
    type: "array",
    minItems: 1,
    maxItems: 5,
    items: {
      type: "string",
      enum: ["encrypt", "decrypt", "sign", "verify", "derive"],
    },
  },
  fingerprint: hexSchema,
  origin: { type: "string", enum: ["generated", "imported", "recovered"] },
  sealed: { type: "string", minLength: 44, maxLength: 87384 },
  recipients: {
    type: "array",
    minItems: 1,
    maxItems: 16,
    items: objectSchema({
      deviceId: hexSchema,
      wrappedKey: { type: "string", minLength: 44, maxLength: 10924 },
    }),
  },
  notBefore: { type: "integer", minimum: 0, maximum: Number.MAX_SAFE_INTEGER },
  expiresAt: { type: "integer", minimum: 0, maximum: Number.MAX_SAFE_INTEGER },
  exportable: { type: "boolean" },
});
