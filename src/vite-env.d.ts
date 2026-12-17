/// <reference types="vite/client" />

/**
 * Vite turns a `?url` import into the emitted asset's URL. `vite/client` declares
 * the generic pattern; this narrows the pdf.js worker so a typo in the path is a
 * type error rather than a runtime 404 with a blank document behind it.
 */
declare module 'pdfjs-dist/build/pdf.worker.min.mjs?url' {
  const url: string;
  export default url;
}
