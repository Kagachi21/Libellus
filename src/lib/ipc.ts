/**
 * The typed IPC surface. One wrapper per command, and nothing else.
 *
 * Wire conventions, mirrored from `types.ts` and enforced by
 * `#[tauri::command(rename_all = "camelCase")]` on every Rust command:
 *
 * - Command names are the Rust function names, verbatim and snake_case:
 *   `probe_document`, `read_file_bytes`, `apply_plan`. They are not aliased
 *   here, so a rename in Rust is a compile error in TypeScript rather than a
 *   silent runtime failure.
 * - Argument object keys are camelCase (`destPath`, `maxBytes`, `onCollision`).
 * - Failures never escape as strings, `Error` instances, or `null`. Every
 *   rejection is normalised to `AppError` by `normaliseError` and rethrown as
 *   that object. Call sites therefore `catch (error)` and read
 *   `normaliseError(error).code`.
 * - `Segment.start` / `Segment.end` are 0-based inclusive indices into
 *   `PlanPayload.pages`. Rust validates them again and returns `invalid_plan`
 *   for anything outside that range.
 * - `read_file_bytes` returns a base64 string from Rust. This module decodes it
 *   once with `atob` into a `Uint8Array`; nothing above this file sees base64.
 */

import { invoke } from '@tauri-apps/api/core';
import type {
  AppError,
  CompressOutcome,
  Collision,
  DocInfo,
  DocMetadata,
  ErrorCode,
  PlanPayload,
  Prefs,
  ReadFileBytesResult,
  RecentsEntry,
  SaveOutcome,
  Segment,
  SourceRef,
  SourceStatus,
  SplitOutcome,
} from './types';

/** Every legal code, used to validate an unknown rejection payload. */
export const ERROR_CODES: readonly ErrorCode[] = [
  'io',
  'read_only',
  'not_a_pdf',
  'damaged',
  'encrypted',
  'wrong_password',
  'empty_plan',
  'invalid_plan',
  'page_index_out_of_range',
  'source_missing',
  'source_changed',
  'not_found',
  'disk_full',
  'no_reduction',
  'too_large',
  'cancelled',
  'internal',
];

function isErrorCode(value: unknown): value is ErrorCode {
  return typeof value === 'string' && (ERROR_CODES as readonly string[]).includes(value);
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null;
}

function isAppError(value: unknown): value is AppError {
  if (!isRecord(value)) {
    return false;
  }
  const code = value['code'];
  const message = value['message'];
  const detail = value['detail'];
  if (!isErrorCode(code) || typeof message !== 'string') {
    return false;
  }
  return detail === undefined || detail === null || typeof detail === 'string';
}

/**
 * Turns anything thrown by `invoke` into an `AppError`.
 *
 * Tauri rejects with whatever the command returned, which is an `AppError`
 * object for every command in this app, but a panic or a serialisation failure
 * produces a plain string. Both end up here so no caller has to care.
 */
export function normaliseError(error: unknown): AppError {
  if (isAppError(error)) {
    return error;
  }
  if (typeof error === 'string') {
    return { code: 'internal', message: error };
  }
  if (error instanceof Error) {
    return { code: 'internal', message: error.message };
  }
  if (isRecord(error)) {
    const message = error['message'];
    if (typeof message === 'string') {
      return { code: 'internal', message };
    }
  }
  return { code: 'internal', message: 'The operation failed without a message.' };
}

async function call<T>(command: string, args: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(command, args);
  } catch (error) {
    throw normaliseError(error);
  }
}

/** Sniff a file, pin it into the source cache, and report what it is. */
export async function probe_document(path: string, password?: string): Promise<DocInfo> {
  return call<DocInfo>('probe_document', { path, password: password ?? null });
}

/**
 * Read a document's bytes for the viewer.
 *
 * `path` carries the **source key** returned by `probe_document`; Rust resolves
 * the pinned snapshot by key and falls back to treating the argument as a
 * filesystem path when no entry matches (the damaged-file recovery route).
 *
 * The payload is base64 and is decoded here, once. Nothing above this function
 * knows the transport exists. The length is checked from the encoded size before
 * `atob` runs, so an oversized payload is refused rather than materialised twice.
 */
export async function read_file_bytes(path: string, maxBytes: number): Promise<Uint8Array> {
  const encoded = await call<ReadFileBytesResult>('read_file_bytes', { path, maxBytes });
  return decodeBase64(encoded);
}

/** The largest decoded payload this client will allocate: 256 MB. */
export const MAX_DECODED_BYTES = 268_435_456;

function decodeBase64(encoded: string): Uint8Array {
  const padding = encoded.endsWith('==') ? 2 : encoded.endsWith('=') ? 1 : 0;
  const decodedLength = Math.floor((encoded.length * 3) / 4) - padding;

  if (decodedLength > MAX_DECODED_BYTES) {
    throw {
      code: 'too_large',
      message: 'This document is larger than this build can load into the viewer.',
      detail: `${decodedLength} bytes`,
    } satisfies AppError;
  }

  let binary: string;
  try {
    binary = atob(encoded);
  } catch {
    throw {
      code: 'internal',
      message: 'The document bytes could not be decoded.',
    } satisfies AppError;
  }

  const bytes = new Uint8Array(binary.length);
  for (let index = 0; index < binary.length; index += 1) {
    bytes[index] = binary.charCodeAt(index);
  }
  return bytes;
}

/** Compare the recorded fingerprints against the files on disk. */
export async function verify_sources(sources: SourceRef[]): Promise<SourceStatus[]> {
  return call<SourceStatus[]>('verify_sources', { sources });
}

/**
 * The single write path: save, save a copy, extract, merge and split-of-one.
 *
 * `overwriteSource` must be true before Rust will write over a path that is one
 * of the plan's own sources; otherwise it returns `invalid_plan` and the UI is
 * expected to have asked first.
 */
export async function apply_plan(
  plan: PlanPayload,
  destPath: string,
  onCollision: Collision,
  overwriteSource: boolean,
): Promise<SaveOutcome> {
  return call<SaveOutcome>('apply_plan', { plan, destPath, onCollision, overwriteSource });
}

/** Lossless stream recompression. Writes nothing when the result is not smaller. */
export async function compress_pdf(
  plan: PlanPayload,
  destPath: string,
  onCollision: Collision,
): Promise<CompressOutcome> {
  return call<CompressOutcome>('compress_pdf', { plan, destPath, onCollision });
}

/** Write one file per segment into `destDir`. Per-file failures are values. */
export async function split_plan_to_dir(
  plan: PlanPayload,
  destDir: string,
  segments: Segment[],
  onCollision: Collision,
): Promise<SplitOutcome> {
  return call<SplitOutcome>('split_plan_to_dir', { plan, destDir, segments, onCollision });
}

/** Read the Info dictionary of the file at `path`, for the inspector. */
export async function read_metadata(path: string): Promise<DocMetadata> {
  return call<DocMetadata>('read_metadata', { path });
}

/** Show the file in the OS file manager, selected where the platform allows. */
export async function reveal_in_folder(path: string): Promise<void> {
  await call<null>('reveal_in_folder', { path });
}

/** Read the recent list, with `missing` recomputed against the filesystem. */
export async function load_recents(): Promise<RecentsEntry[]> {
  return call<RecentsEntry[]>('load_recents', {});
}

/** Replace the recent list wholesale. Rust prunes it to twelve entries. */
export async function store_recents(entries: RecentsEntry[]): Promise<void> {
  await call<null>('store_recents', { entries });
}

/** Read the persisted preferences. Missing or unreadable values fall back. */
export async function load_prefs(): Promise<Prefs> {
  return call<Prefs>('load_prefs', {});
}

/** Persist the preferences atomically. */
export async function store_prefs(prefs: Prefs): Promise<void> {
  await call<null>('store_prefs', { prefs });
}

/** Ask a running job to stop. Unknown ids are ignored rather than an error. */
export async function cancel_job(jobId: string): Promise<void> {
  await call<null>('cancel_job', { jobId });
}
