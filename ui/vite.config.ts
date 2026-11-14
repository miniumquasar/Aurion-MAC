import react from "@vitejs/plugin-react";
import { defineConfig } from "vite";

// The development server listens only on the port that `build.devUrl` and
// `devCsp` of crates/aurion-app/tauri.conf.json name (D-164).
export default defineConfig({
  plugins: [react()],
  server: { port: 5173, strictPort: true },
});
