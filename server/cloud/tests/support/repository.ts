import { DatabaseSync } from "node:sqlite";
import type {
  Repository,
  RecordRow,
  Transaction,
} from "../../src/services/persistence/records";
/** Disposable test adapter, not selected by the production module. Real commits/rollback/reopen. */
export class SqliteFixture implements Repository {
  private readonly db: DatabaseSync;
  private queue: Promise<void> = Promise.resolve();
  failAfter: number | null = null;
  constructor(file: string) {
    this.db = new DatabaseSync(file);
    this.db.exec(
      "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; CREATE TABLE IF NOT EXISTS records(key TEXT PRIMARY KEY,kind TEXT NOT NULL,account TEXT NOT NULL,revision INTEGER NOT NULL,payload TEXT NOT NULL); CREATE INDEX IF NOT EXISTS account_page ON records(account,kind,key);",
    );
  }
  async run<T>(work: (tx: Transaction) => Promise<T>): Promise<T> {
    const before = this.queue;
    let release!: () => void;
    this.queue = new Promise((r) => (release = r));
    await before;
    const mutate = () => {
      if (this.failAfter !== null) {
        if (this.failAfter === 0) throw new Error("injected_commit_failure");
        this.failAfter--;
      }
    };
    const decode = (r: unknown): RecordRow | null =>
      r
        ? {
            ...(r as RecordRow),
            payload: JSON.parse((r as { payload: string }).payload),
          }
        : null;
    const tx: Transaction = {
      read: async (key) =>
        decode(this.db.prepare("SELECT * FROM records WHERE key=?").get(key)),
      insert: async (row) => {
        mutate();
        this.db
          .prepare(
            "INSERT INTO records(key,kind,account,revision,payload)VALUES(?,?,?,?,?)",
          )
          .run(
            row.key,
            row.kind,
            row.account,
            row.revision,
            JSON.stringify(row.payload),
          );
      },
      replace: async (row, expected) => {
        mutate();
        const r = this.db
          .prepare(
            "UPDATE records SET revision=?,payload=? WHERE key=? AND revision=?",
          )
          .run(row.revision, JSON.stringify(row.payload), row.key, expected);
        if (Number(r.changes) !== 1) throw new Error("revision_changed");
      },
      fence: async (key, expected) => {
        mutate();
        const result = this.db
          .prepare(
            "UPDATE records SET revision=revision+1 WHERE key=? AND revision=?",
          )
          .run(key, expected);
        if (Number(result.changes) !== 1) throw new Error("revision_changed");
      },
      page: async (kind, account, after, limit) =>
        this.db
          .prepare(
            "SELECT * FROM records WHERE kind=? AND account=? AND key>? ORDER BY key LIMIT ?",
          )
          .all(kind, account, after, limit)
          .map((row) => decode(row)!),
    };
    this.db.exec("BEGIN IMMEDIATE");
    try {
      const value = await work(tx);
      this.db.exec("COMMIT");
      return value;
    } catch (error) {
      this.db.exec("ROLLBACK");
      throw error;
    } finally {
      release();
    }
  }
  close() {
    this.db.close();
  }
}
