import path from 'node:path';
import { fileURLToPath } from 'node:url';
import { defineConfig } from 'vite';
import { renderWebsitePages } from './scripts/render-pages.mjs';

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const srcDir = path.resolve(__dirname, 'src');
const publicDir = path.resolve(__dirname, 'public');
const distDir = path.resolve(__dirname, 'dist');

function normalizeBasePath(raw) {
  let base = (raw || '/').trim();
  if (!base.startsWith('/')) base = `/${base}`;
  if (!base.endsWith('/')) base = `${base}/`;
  return base;
}

function websiteGeneratorPlugin() {
  return {
    name: 'lumapane-website-pages',
    buildStart() {
      renderWebsitePages();
    },
    configureServer(server) {
      const watchFiles = [
        path.join(srcDir, 'locales', 'zh-CN.json'),
        path.join(srcDir, 'locales', 'en-US.json'),
        path.join(srcDir, 'data', 'mirrors.json'),
        path.join(srcDir, 'data', 'release-notes.zh.json'),
        path.resolve(__dirname, '..', 'CHANGELOG.md'),
      ];
      for (const file of watchFiles) server.watcher.add(file);
      server.watcher.on('change', (file) => {
        if (watchFiles.some((target) => path.resolve(file) === path.resolve(target))) {
          renderWebsitePages();
          server.ws.send({ type: 'full-reload' });
        }
      });
    },
  };
}

renderWebsitePages();

export default defineConfig({
  root: srcDir,
  publicDir,
  base: normalizeBasePath(process.env.WEBSITE_BASE_PATH || '/'),
  plugins: [websiteGeneratorPlugin()],
  build: {
    outDir: distDir,
    emptyOutDir: true,
    rollupOptions: {
      input: {
        zhHome: path.join(srcDir, 'index.html'),
        zhDownload: path.join(srcDir, 'download/index.html'),
        zhChangelog: path.join(srcDir, 'changelog/index.html'),
        enHome: path.join(srcDir, 'en/index.html'),
        enDownload: path.join(srcDir, 'en/download/index.html'),
        enChangelog: path.join(srcDir, 'en/changelog/index.html'),
      },
    },
  },
  server: {
    host: '127.0.0.1',
    port: Number(process.env.WEBSITE_PORT || 5174),
    strictPort: true,
  },
  preview: {
    host: '127.0.0.1',
    port: Number(process.env.WEBSITE_PREVIEW_PORT || 4173),
    strictPort: true,
  },
});
