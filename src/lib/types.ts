/**
 * The wire contract between the WebView and the Rust process.
 *
 * Conventions, stated once and relied on everywhere:
 *
 * 1. Every object that crosses IPC uses camelCase field names on both sides.
 *    The Rust mirrors carry `#[serde(rename_all = "camelCase")]`.
 * 2. `ErrorCode` values are the exception: they are snake_case identifiers
 *    (`page_index_out_of_range`), because they are the contract the UI switches
 *    on and are quoted verbatim in the architecture's error taxonomy.
 * 3. A field the Rust side may omit is optional here (`?`). A field that is
 *    present but empty is `null`, never `undefined` and never `''`. An absent
 *    metadata value is `null` so the UI can render an em dash.
 * 4. Page indices in `PageEntry.sourceIndex` are 0-based into the source
 *    document. Page numbers shown to the user are 1-based and derived at the
 *    edge, never stored.
 * 5. Nothing in this file may import from `ipc.ts`; it is the leaf of the
 *    dependency graph.
 */

/** A content rotation, in degrees, applied on top of the source page's own. */
export type Rotation = 0 | 90 | 180 | 270;

/**
 * How the session's bytes are held for the life of the session.
 * `linked` and `copied` mean the source store owns a stable inode; `unstable`
 * means the plan resolves to the user's path and the document is therefore
 * subject to external modification between view and save.
 */
export type Stability = 'linked' | 'copied' | 'unstable';

/** Collision policy for a write, applied uniformly across a batch. */
export type Collision = 'replace' | 'skip' | 'keepBoth';

/** Theme preference. `system` follows the OS and tracks it live. */
export type ThemeName = 'system' | 'light' | 'dark';

/**
 * Whether undo history survives a save. `trim-on-save` is the honest
 * degradation for sources that could not be pinned in the cache.
 */
export type HistoryPolicy = 'keep' | 'trim-on-save';

/** Progress phases, so the status bar can name the work in progress. */
export type JobPhase = 'reading' | 'grafting' | 'writing' | 'optimising';

/** The full error taxonomy. The UI maps code to presentation, never to text. */
export type ErrorCode =
  | 'io'
  | 'read_only'
  | 'not_a_pdf'
  | 'damaged'
  | 'encrypted'
  | 'wrong_password'
  | 'empty_plan'
  | 'invalid_plan'
  | 'page_index_out_of_range'
  | 'source_missing'
  | 'source_changed'
  | 'not_found'
  | 'disk_full'
  | 'no_reduction'
  | 'too_large'
  | 'cancelled'
  | 'internal';

/**
 * The only error shape that ever reaches the UI. Every IPC rejection is
 * normalised into this by `ipc.ts`; nothing throws a raw string.
 */
export interface AppError {
  code: ErrorCode;
  /** User-facing, cause first, no blame. */
  message: string;
  /** A path, a filename, an offending token, or a size. */
  detail?: string;
}

/** A source document, pinned into the app cache at open time. */
export interface SourceRef {
  /** Cache-file name. Opaque to the UI; never displayed. */
  key: string;
  /** The user's path. For display and reveal only, never for reading bytes. */
  path: string;
  pageCount: number;
  encrypted: boolean;
  /** False when lopdf cannot decrypt the file or permissions forbid editing. */
  editable: boolean;
  stability: Stability;
}

/**
 * One page of the plan. Identity is `uid`, not position: the array order is the
 * page order, and `uid` survives reorders so React keys and selection stay
 * stable.
 */
export interface PageEntry {
  uid: string;
  sourceKey: string;
  /** 0-based index into the source document. */
  sourceIndex: number;
  /** Relative to the source page's own effective rotation. */
  rotation: Rotation;
}

/** The metadata draft. It is part of the plan, so a save writes it. */
export interface MetadataDraft {
  title: string | null;
  author: string | null;
  subject: string | null;
  keywords: string[];
  creator: string | null;
}

/** One undo step: a snapshot of `pages` plus the label shown in the history. */
export interface PlanSnapshot {
  pages: PageEntry[];
  label: string;
}

/** The in-memory document. Never crosses IPC whole; `PlanPayload` does. */
export interface DocumentSession {
  id: string;
  title: string;
  origin: { path: string; mtimeMs: number; sizeBytes: number } | null;
  /** Append-only for the life of the session. */
  sources: SourceRef[];
  pages: PageEntry[];
  metadata: MetadataDraft;
  /** Display only. Never written into a plan, never persisted to a file. */
  viewRotation: Rotation;
  undo: PlanSnapshot[];
  redo: PlanSnapshot[];
  /** Undo-stack length at the last successful save. */
  savePoint: number;
  historyPolicy: HistoryPolicy;
  /** True when pdf.js recovered fewer pages than lopdf reported. */
  damaged: boolean;
}

/**
 * The plan as Rust receives it. Identical in shape to the session's editable
 * state; named separately so the session can grow fields Rust must not see.
 */
export interface PlanPayload {
  sources: SourceRef[];
  pages: PageEntry[];
  metadata: MetadataDraft;
}

/** One output range for a split. Indices are 0-based and inclusive. */
export interface Segment {
  start: number;
  end: number;
  /** Suggested file name, without a directory. Rust appends `.pdf` if absent. */
  filename: string;
}

/** What the source document's permission bits allow. */
export interface DocPermissions {
  print: boolean;
  copy: boolean;
  modify: boolean;
  annotate: boolean;
}

/** The Info dictionary, read verbatim. Absent values are `null`. */
export interface DocMetadata {
  title: string | null;
  author: string | null;
  subject: string | null;
  keywords: string[];
  creator: string | null;
  producer: string | null;
  /** Raw PDF date string (`D:20240101120000+01:00`). Not parsed here. */
  created: string | null;
  modified: string | null;
}

/** The result of `probe_document`: everything needed to build a session. */
export interface DocInfo {
  path: string;
  /** Authoritative for grafting. The viewer reports its own count separately. */
  pageCount: number;
  /** Read from the `%PDF-` header, e.g. `1.7`. */
  pdfVersion: string;
  encrypted: boolean;
  needsPassword: boolean;
  permissions: DocPermissions;
  fileSize: number;
  mtimeMs: number;
  metadata: DocMetadata;
  sourceKey: string;
  stability: Stability;
}

/** The return type of `probe_document`, named for call sites that read better. */
export type ProbeResult = DocInfo;

/**
 * The wire form of a document's bytes: base64.
 *
 * Rust encodes, `ipc.ts` decodes exactly once, and nothing above that file ever
 * sees an encoded string. Base64 rather than a number array because a 20 MB
 * document as JSON numbers is ~80 MB of text with twenty million elements to
 * parse.
 */
export type ReadFileBytesResult = string;

/** External-change report for one source. */
export interface SourceStatus {
  key: string;
  exists: boolean;
  changed: boolean;
  /** Null when the file is gone. */
  currentMtimeMs: number | null;
}

/** The outcome of a single write through `apply_plan`. */
export interface SaveOutcome {
  path: string;
  bytesWritten: number;
  elapsedMs: number;
  /** True when the collision policy skipped an existing file. */
  skipped: boolean;
}

/** The outcome of `compress_pdf`. `written` is false when nothing was written. */
export interface CompressOutcome {
  path: string;
  beforeBytes: number;
  afterBytes: number;
  written: boolean;
}

/** Per-file result of a batch. A failure is a value, not a thrown error. */
export interface FileResult {
  path: string;
  filename: string;
  ok: boolean;
  code: ErrorCode | null;
  message: string | null;
  bytesWritten: number;
}

/** The outcome of `split_plan_to_dir`. */
export interface SplitOutcome {
  destDir: string;
  results: FileResult[];
  cancelled: boolean;
}

/** One row of the recent list. */
export interface RecentsEntry {
  path: string;
  pageCount: number;
  lastOpenedMs: number;
  /** Recomputed by Rust at read time; never trusted from the stored file. */
  missing: boolean;
}

/** Restored window geometry. Off-screen values are rejected by Rust. */
export interface WindowGeometry {
  x: number;
  y: number;
  width: number;
  height: number;
}

/** Everything persisted between launches. */
export interface Prefs {
  theme: ThemeName;
  lastOpenDir: string | null;
  lastSaveDir: string | null;
  window: WindowGeometry | null;
}

/** `job:progress` payload. Throttled to at most 8 per second per job. */
export interface JobProgress {
  jobId: string;
  phase: JobPhase;
  done: number;
  total: number;
}

/** `job:done` payload. Always emitted, including on cancel. */
export interface JobDone {
  jobId: string;
  ok: boolean;
  code?: ErrorCode;
  message?: string;
}

/** `app:open-file` payload. */
export interface OpenFileEvent {
  path: string;
}

/** Event names, so no module retypes a string literal. */
export const EVENTS = {
  jobProgress: 'job:progress',
  jobDone: 'job:done',
  openFile: 'app:open-file',
} as const;
