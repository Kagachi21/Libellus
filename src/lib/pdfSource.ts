/**
 * The pdf.js side of the viewer: one parsed document per source, measured once.
 *
 * Invariants:
 *
 * 1. **A source is fetched and parsed once.** `read_file_bytes` is expensive
 *    (base64 over IPC), so a second call for the same key returns the first
 *    promise rather than racing it.
 * 2. **Page dimensions are measured once, at load, at scale 1.** Every later
 *    calculation multiplies a cached number instead of asking pdf.js again; that
 *    is what keeps a zoom change from costing a page-tree walk.
 * 3. **Text is cached per source page**, keyed `sourceKey:sourceIndex`. Keying it
 *    by `PageEntry.uid` would re-extract the same page for every duplicate of it
 *    in the plan.
 * 4. **Nothing here knows about the plan.** It deals in source pages; the plan is
 *    the viewer's problem.
 *
 * The worker is a Vite asset URL, not a blob and not a constructed Worker: a blob
 * worker would need a CSP exception and a URL-object worker cannot be loaded from
 * a `tauri://` origin.
 */

import { GlobalWorkerOptions, Util, getDocument } from 'pdfjs-dist';
import type { PDFDocumentProxy, PDFPageProxy, RenderTask, TextContent } from 'pdfjs-dist';
import workerSrc from 'pdfjs-dist/build/pdf.worker.min.mjs?url';

import type { PageDim } from './geometry';
import { read_file_bytes } from './ipc';

GlobalWorkerOptions.workerSrc = workerSrc;

/** The largest document the viewer will ask Rust to send: 256 MB. */
export const MAX_VIEWER_BYTES = 268_435_456;

/** How many pages are measured in parallel at load. */
const MEASURE_CONCURRENCY = 8;

export interface SourceDocument {
  key: string;
  doc: PDFDocumentProxy;
  /** Indexed by 0-based source page index. */
  pageDims: PageDim[];
  textCache: Map<number, TextContent | null>;
}

const sources = new Map<string, SourceDocument>();
const pending = new Map<string, Promise<SourceDocument>>();

/** A page dimension of 612x792 (US Letter) until the real one is measured. */
export const DEFAULT_DIM: PageDim = { width: 612, height: 792, baseRotate: 0 };

function measurePage(page: PDFPageProxy): PageDim {
  // Rotation 0 on purpose: this is the unrotated box, and `page.rotate` is
  // captured beside it so `geometry.effectiveRotation` can apply the total once.
  const viewport = page.getViewport({ scale: 1, rotation: 0 });
  return { width: viewport.width, height: viewport.height, baseRotate: page.rotate };
}

async function measureAll(doc: PDFDocumentProxy): Promise<PageDim[]> {
  const dims: PageDim[] = new Array<PageDim>(doc.numPages);
  let next = 0;

  const worker = async (): Promise<void> => {
    for (;;) {
      const index = next;
      next += 1;
      if (index >= doc.numPages) {
        return;
      }
      const page = await doc.getPage(index + 1);
      dims[index] = measurePage(page);
    }
  };

  const workers = Math.min(MEASURE_CONCURRENCY, Math.max(doc.numPages, 1));
  await Promise.all(Array.from({ length: workers }, worker));
  return dims;
}

/**
 * Loads a source by its store key, or returns the already-loaded one.
 *
 * A parse failure is thrown, not swallowed: the viewer turns it into an error
 * panel with the page count it managed to reach.
 */
export function loadSource(key: string): Promise<SourceDocument> {
  const cached = sources.get(key);
  if (cached !== undefined) {
    return Promise.resolve(cached);
  }

  const inFlight = pending.get(key);
  if (inFlight !== undefined) {
    return inFlight;
  }

  const load = (async (): Promise<SourceDocument> => {
    const bytes = await read_file_bytes(key, MAX_VIEWER_BYTES);

    const doc = await getDocument({
      data: bytes,
      isEvalSupported: false,
      useSystemFonts: true,
      disableFontFace: false,
      // No CDN, ever: this application makes no network requests.
      cMapUrl: undefined,
    }).promise;

    const source: SourceDocument = {
      key,
      doc,
      pageDims: await measureAll(doc),
      textCache: new Map<number, TextContent | null>(),
    };

    sources.set(key, source);
    pending.delete(key);
    return source;
  })().catch((error: unknown) => {
    pending.delete(key);
    throw error;
  });

  pending.set(key, load);
  return load;
}

/** The loaded source, or null when it has not been loaded yet. */
export function peekSource(key: string): SourceDocument | null {
  return sources.get(key) ?? null;
}

/** The dimension of a source page, or the default box when not measured yet. */
export function dimOf(key: string, sourceIndex: number): PageDim {
  const source = sources.get(key);
  const dim = source?.pageDims[sourceIndex];
  return dim ?? DEFAULT_DIM;
}

/** A pdf.js page proxy, 1-based internally, 0-based at this boundary. */
export async function getPage(key: string, sourceIndex: number): Promise<PDFPageProxy | null> {
  const source = sources.get(key) ?? (await loadSource(key));
  const pageNumber = sourceIndex + 1;
  if (pageNumber < 1 || pageNumber > source.doc.numPages) {
    return null;
  }
  return source.doc.getPage(pageNumber);
}

/**
 * The page's text content, extracted at most once.
 *
 * Returns null rather than throwing when extraction fails: a page whose text
 * cannot be read is still a page that can be shown, and the viewer degrades to
 * an image of it.
 */
export async function getText(key: string, sourceIndex: number): Promise<TextContent | null> {
  const source = sources.get(key) ?? (await loadSource(key));

  const cached = source.textCache.get(sourceIndex);
  if (cached !== undefined) {
    return cached;
  }

  let text: TextContent | null = null;
  try {
    const page = await getPage(key, sourceIndex);
    text = page === null ? null : await page.getTextContent();
  } catch {
    text = null;
  }

  source.textCache.set(sourceIndex, text);
  return text;
}

/**
 * Starts a render task, or returns null when the page cannot be resolved.
 *
 * `scale` is the **device** scale (`zoom * devicePixelRatio`); the caller sizes the
 * element's CSS box separately, from the layout, so this function never sets
 * `style.width`. Doing both here is how a canvas ends up blurry at 125%.
 */
export async function renderPage(
  key: string,
  sourceIndex: number,
  canvas: HTMLCanvasElement,
  scale: number,
  rotation: number,
): Promise<RenderTask | null> {
  const page = await getPage(key, sourceIndex);
  if (page === null) {
    return null;
  }

  const context = canvas.getContext('2d');
  if (context === null) {
    return null;
  }

  const viewport = page.getViewport({ scale, rotation });
  canvas.width = Math.max(1, Math.floor(viewport.width));
  canvas.height = Math.max(1, Math.floor(viewport.height));

  return page.render({ canvasContext: context, viewport });
}

/**
 * The concatenated text of a page, and where each item sits inside it.
 *
 * Search and the text layer both need this mapping, and they must agree, so it
 * lives here rather than being computed twice with two different separators.
 */
export interface TextRange {
  index: number;
  start: number;
  end: number;
}

export function flattenText(text: TextContent | null): { full: string; ranges: TextRange[] } {
  if (text === null) {
    return { full: '', ranges: [] };
  }

  const ranges: TextRange[] = [];
  let full = '';

  text.items.forEach((item, index) => {
    if (!('str' in item)) {
      return;
    }
    const start = full.length;
    full += item.str;
    ranges.push({ index, start, end: full.length });
  });

  return { full, ranges };
}

/** True for a pdf.js render that was cancelled rather than failed. */
export function isRenderCancelled(error: unknown): boolean {
  return (
    typeof error === 'object' &&
    error !== null &&
    'name' in error &&
    (error as { name?: unknown }).name === 'RenderingCancelledException'
  );
}

/**
 * A counting semaphore.
 *
 * pdf.js will happily start fifty renders at once and hand back fifty canvases,
 * which is how a viewer ends up using a gigabyte of graphics memory while showing
 * one page. The cap is enforced here rather than by hoping the virtualisation
 * window is small enough.
 */
class Semaphore {
  private active = 0;
  private readonly waiting: (() => void)[] = [];

  constructor(private readonly limit: number) {}

  acquire(): Promise<void> {
    if (this.active < this.limit) {
      this.active += 1;
      return Promise.resolve();
    }
    return new Promise<void>((resolve) => {
      this.waiting.push(() => {
        this.active += 1;
        resolve();
      });
    });
  }

  release(): void {
    this.active = Math.max(0, this.active - 1);
    const next = this.waiting.shift();
    if (next !== undefined) {
      next();
    }
  }
}

/** Four pages may be rasterising at once. */
const renderSlots = new Semaphore(4);

/** Two thumbnails may be rasterising at once; the rail is not the main event. */
const thumbSlots = new Semaphore(2);

export function acquireRenderSlot(): Promise<void> {
  return renderSlots.acquire();
}

export function releaseRenderSlot(): void {
  renderSlots.release();
}

export function acquireThumbSlot(): Promise<void> {
  return thumbSlots.acquire();
}

export function releaseThumbSlot(): void {
  thumbSlots.release();
}

/** Drops one source and its worker-side document. */
export function releaseSource(key: string): void {
  const source = sources.get(key);
  if (source === undefined) {
    return;
  }
  sources.delete(key);
  void source.doc.destroy();
}

/** Drops every source. Called when the session closes. */
export function releaseAll(): void {
  for (const key of [...sources.keys()]) {
    releaseSource(key);
  }
  pending.clear();
}

/**
 * Applies a pdf.js text transform to a viewport transform.
 *
 * Re-exported so the text layer never reaches into pdf.js for `Util` itself: one
 * import of the library, in one file.
 */
export const applyTextTransform = Util.transform;
