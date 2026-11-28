import { defineConfig } from "vite";
import react from "@vitejs/plugin-react";

const puertoDesarrollo = 1420;

export default defineConfig({
  plugins: [react()],
  clearScreen: false,
  server: {
    port: puertoDesarrollo,
    strictPort: true,
    watch: {
      ignored: ["**/src-tauri/**"],
    },
  },
});
