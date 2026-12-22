import { defineConfig } from 'vite';
import react from '@vitejs/plugin-react';

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: { port: 1420, strictPort: true, watch: { ignored: ['**/src-tauri/**'] } },
  // The Mac and Linux windows are WebKit, which still needs its own prefixes (user-select, for one).
  build: { target: 'es2022', cssTarget: ['chrome111', 'safari16.4'], chunkSizeWarningLimit: 1500 },
  test: { environment: 'node' },
} as never);
