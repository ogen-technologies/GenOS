/** The cloud owns one transaction boundary. Payloads are internal, never route input. */
export type Kind =
  | "account"
  | "device"
  | "challenge"
  | "session"
  | "key"
  | "audit"
  | "receipt"
  | "rate"
  | "wallet"
  | "key-version"
  | "device-binding"
  | "portable-key"
  | "portable-version"
  | "recovery"
  | "recovery-challenge"
  | "enrollment"
  | "identity-audit"
  | "receive-capability"
  | "push-event"
  | "push-receiver"
  | "push-cursor"
  | "push-subscription"
  | "push-publisher"
  | "publishing-key"
  | "publishing-grant"
  | "publishing-index"
  | "publishing-permit";
export interface RecordRow {
  key: string;
  kind: Kind;
  account: string;
  revision: number;
  payload: { [key: string]: unknown };
}
export interface Transaction {
  read(key: string): Promise<RecordRow | null>;
  insert(row: RecordRow): Promise<void>;
  replace(row: RecordRow, expected: number): Promise<void>;
  /** A real CAS increment serializes authority checks against revocation. */
  fence(key: string, expected: number): Promise<void>;
  page(
    kind: Kind,
    account: string,
    after: string,
    limit: number,
  ): Promise<RecordRow[]>;
}
export interface Repository {
  run<T>(work: (tx: Transaction) => Promise<T>): Promise<T>;
}
