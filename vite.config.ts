import path from 'node:path';
import { fileURLToPath } from 'node:url';
import tailwindcss from '@tailwindcss/vite';
import react from '@vitejs/plugin-react';
import { defineConfig, loadEnv } from 'vite';
import { designDemosPlugin } from './scripts/vite-design-demos-plugin.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));

export default defineConfig(({ mode }) => {
  const env = loadEnv(mode, __dirname, '');
  const webPort = Number(env.WEB_PORT || 5173);

  return {
    envDir: __dirname,
    envPrefix: 'VITE_',
    plugins: [
      react(),
      tailwindcss(),
      designDemosPlugin({ demosDir: path.join(__dirname, 'design-demos') }),
    ],
    resolve: {
      alias: {
        '@': path.resolve(__dirname, 'src'),
      },
    },
    server: {
      host: '127.0.0.1',
      port: webPort,
      strictPort: true,
      watch: {
        ignored: [
          '**/.git/**',
          '**/.worktrees/**',
          '**/worktrees/**',
          '**/target/**',
          '**/logs/**',
          '**/.tmp/**',
          '**/design-demos/**',
        ],
      },
    },
  };
});
