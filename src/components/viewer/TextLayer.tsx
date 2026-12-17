/**
 * The text layer: real selectable text over the canvas.
 *
 * Hand-positioned from `page.getTextContent()` rather than built with pdf.js's own
 * `TextLayer` class, whose shape changed across 4.x and cannot be verified here.
 * The arithmetic is the documented transform chain:
 *
 *   tx        = viewport.transform × item.transform
 *   fontHeight= hypot(tx[2], tx[3])
 *   left, top = tx[4], tx[5] - fontHeight
 *
 * Each item becomes one absolutely positioned span whose horizontal scale is
 * `targetWidth / measuredWidth`. `measuredWidth` comes from an **offscreen canvas
 * 2D `measureText`** using the identical font string — never from the DOM, because
 * reading `offsetWidth` per span forces a layout per span and turns a 60-page
 * document into a 60-frame stall.
 *
 * Degradation is silent by design: if the page's text cannot be extracted, no
 * layer is rendered and the page is still an image you can read and scroll. An
 * error dialog for a missing text layer would be worse than the missing text.
 */

import { useEffect, useState } from 'react';
import type { ReactElement } from 'react';

import { applyTextTransform, flattenText, getPage, getText } from '../../lib/pdfSource';

export interface TextMatch {
  start: number;
  end: number;
}

export interface TextLayerProps {
  sourceKey: string;
  sourceIndex: number;
  /** The effective rotation, already resolved by `geometry`. */
  rotation: number;
  zoom: number;
  /** Every match on this page, as offsets into the flattened text. */
  matches: readonly TextMatch[];
  /** The match the user is currently on, if it is on this page. */
  activeMatch: TextMatch | null;
}

interface Span {
  index: number;
  text: string;
  left: number;
  top: number;
  fontSize: number;
  fontFamily: string;
  scaleX: number;
  start: number;
  end: number;
}

/** One reusable canvas for text measurement; creating one per span would be absurd. */
let measureCanvas: HTMLCanvasElement | null = null;

function measureWidth(text: string, font: string): number {
  if (measureCanvas === null) {
    measureCanvas = document.createElement('canvas');
  }
  const context = measureCanvas.getContext('2d');
  if (context === null) {
    return 0;
  }
  context.font = font;
  return context.measureText(text).width;
}

function intersects(span: Span, match: TextMatch | null): boolean {
  return match !== null && span.start < match.end && span.end > match.start;
}

export function TextLayer({
  sourceKey,
  sourceIndex,
  rotation,
  zoom,
  matches,
  activeMatch,
}: TextLayerProps): ReactElement | null {
  const [spans, setSpans] = useState<Span[]>([]);

  useEffect(() => {
    let cancelled = false;
    setSpans([]);

    void (async () => {
      const text = await getText(sourceKey, sourceIndex);
      if (cancelled || text === null) {
        return;
      }

      const page = await getPage(sourceKey, sourceIndex);
      if (cancelled || page === null) {
        return;
      }

      const viewport = page.getViewport({ scale: zoom, rotation });
      const { ranges } = flattenText(text);
      const next: Span[] = [];

      for (const range of ranges) {
        const item = text.items[range.index];
        if (item === undefined || !('str' in item) || item.str === '') {
          continue;
        }

        const tx = applyTextTransform(viewport.transform, item.transform);
        const fontSize = Math.hypot(tx[2] ?? 0, tx[3] ?? 0);
        if (!(fontSize > 0)) {
          continue;
        }

        const style = text.styles[item.fontName];
        const fontFamily = style?.fontFamily ?? 'sans-serif';
        const font = `${fontSize}px ${fontFamily}`;

        const measured = measureWidth(item.str, font);
        const target = item.width * viewport.scale;
        const scaleX = measured > 0 && target > 0 ? target / measured : 1;

        next.push({
          index: range.index,
          text: item.str,
          left: tx[4] ?? 0,
          top: (tx[5] ?? 0) - fontSize,
          fontSize,
          fontFamily,
          scaleX,
          start: range.start,
          end: range.end,
        });
      }

      if (!cancelled) {
        setSpans(next);
      }
    })().catch(() => {
      // No text layer. The page still renders.
    });

    return () => {
      cancelled = true;
    };
  }, [sourceKey, sourceIndex, rotation, zoom]);

  if (spans.length === 0) {
    return null;
  }

  return (
    <div className="text-layer">
      {spans.map((span) => {
        const isActive = intersects(span, activeMatch);
        const isMatch = isActive || matches.some((match) => intersects(span, match));

        return (
          <span
            key={span.index}
            className="text-layer__span"
            data-match={isActive ? 'active' : isMatch ? 'true' : undefined}
            style={{
              left: `${span.left}px`,
              top: `${span.top}px`,
              fontSize: `${span.fontSize}px`,
              fontFamily: span.fontFamily,
              transform: `scaleX(${span.scaleX})`,
            }}
          >
            {span.text}
          </span>
        );
      })}
    </div>
  );
}
