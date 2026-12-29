import { defineConfig } from "vite";
export default defineConfig({
  server: { port: 1421, strictPort: true },
  // The app's content security policy only loads fonts from its own files, never from data: URLs.
  build: { assetsInlineLimit: 0 },
});
