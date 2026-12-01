/** Which text of an entry is shown: the transcript as recognized, or the polished result. */
export type HistoryVersion = "original" | "polished";

/** Input history entry (mirrors Rust `HistoryEntry` in src-tauri/src/stats.rs). */
export interface HistoryItem {
  ts: string;
  /** Text that was delivered: the polished result whenever `rawText` is present. */
  text: string;
  /** Transcript as recognized, before polishing. Stored only when polishing changed it. */
  rawText?: string;
  status?: "success" | "failed";
  audioPath?: string;
  error?: string;
  /** Structured error code (plus params) for failures from migrated domains;
   * rendered through the locale files. Absent on legacy entries. */
  code?: string;
  params?: Record<string, string>;
  retryOf?: string;
  /** Prompt template the entry was polished with. It outlives a regenerate, which
   * drops the polished text, so it does not by itself mean there is a polished version. */
  promptId?: string;
}

/** One page of history as the backend serves it (mirrors Rust `HistoryPage`). */
export interface HistoryPage {
  items: HistoryItem[];
  /** Whether entries older than this page remain. */
  hasMore: boolean;
}
