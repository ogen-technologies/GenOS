import {
  ServiceError,
  domainErrorResponse,
  type ServiceErrorInit,
} from "@ogen-technologies/gen-node";
export class CloudError extends ServiceError {
  constructor(code: string, statusCode = 400) {
    super({ code, statusCode, report: false, danger: false });
  }
  static from(error: unknown, operation: string): ServiceError {
    if (error instanceof ServiceError) return error;
    return new CloudError(`cloud_${operation}_unavailable`, 503);
  }
}
/** Preserve the concrete router response type at the public code-only boundary. */
export function respondError<
  Response extends Parameters<typeof domainErrorResponse>[0]["response"],
>(
  args: Omit<Parameters<typeof domainErrorResponse>[0], "response"> & {
    response: Response;
  },
): Response {
  domainErrorResponse(args);
  return args.response;
}
