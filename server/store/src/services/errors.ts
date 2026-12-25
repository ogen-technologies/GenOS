import {
  ServiceError,
  type ServiceErrorInit,
} from "@ogen-technologies/gen-node";
export class StoreError extends ServiceError {
  constructor(input: Pick<ServiceErrorInit, "code" | "statusCode">) {
    super({ ...input, report: false, danger: false });
  }
  static normalize(error: unknown, operation: string): ServiceError {
    if (error instanceof ServiceError) return error;
    if (
      error instanceof Error &&
      (error.message.startsWith("crypto_rejected_verify_") ||
        error.message === "package_invalid")
    )
      return new StoreError({ code: "package_invalid", statusCode: 400 });
    return new StoreError({
      code: `store_${operation}_unavailable`,
      statusCode: 503,
    });
  }
}
