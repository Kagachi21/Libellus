import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

// The dev server port is fixed because tauri.conf.json points `devUrl` at it and
// a silent port change would leave the Tauri window showing a blank page.
export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: 1420,
    strictPort: true,
    watch: {
      ignored: ['**/src-tauri/**'],
    },
  },
  envPrefix: ['VITE_', 'TAURI_'],
  build: {
    // Windows WebView2 is the binding constraint: Chrome 110 is the oldest
    // engine any supported Windows install ships.
    target: 'chrome110',
  },
});
