import assert from 'node:assert/strict';
import fs from 'node:fs';
import path from 'node:path';
import test from 'node:test';
import { JSDOM } from 'jsdom';

const MIRRORS = JSON.parse(fs.readFileSync(path.resolve('website/src/data/mirrors.json'), 'utf8'));
const ZH_LOCALE = JSON.parse(fs.readFileSync(path.resolve('website/src/locales/zh-CN.json'), 'utf8'));
const ZH_NOTES = JSON.parse(fs.readFileSync(path.resolve('website/src/data/release-notes.zh.json'), 'utf8'));

const SAMPLE_MANIFEST = {
  schemaVersion: 1,
  product: 'LumaPane',
  latest: '0.2.0',
  generatedAt: '2026-12-26T00:00:00.000Z',
  releases: [
    {
      version: '0.2.0',
      tag: 'v0.2.0',
      date: '2026-12-26',
      notes: '### Added\n- **Mirror Sync**: Multi-mirror release assets & fallback markdown.',
      assets: [
        {
          name: 'LumaPane_0.2.0_x64-setup.exe',
          kind: 'nsis',
          size: 3200000,
          sha256: 'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
        },
        {
          name: 'LumaPane_0.2.0_x64-portable.zip',
          kind: 'portable',
          size: 4100000,
          sha256: 'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
        },
        {
          name: 'LumaPane_0.2.0_x64_en-US.msi',
          kind: 'msi',
          size: 4500000,
          sha256: 'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc',
        },
      ],
    },
    {
      version: '0.1.0',
      tag: 'v0.1.0',
      date: '2026-12-25',
      notes: '### Added\n- Initial release.',
      assets: [
        {
          name: 'LumaPane_0.1.0_x64-setup.exe',
          kind: 'nsis',
          size: 3095751,
          sha256: '8542fdbc4484f253e042f0a5b0fe4995b109c540bba24a57b30933c4065e16ac',
        },
      ],
    },
  ],
};

function setupDomGlobals(dom) {
  const keys = ['window', 'document', 'location', 'getSelection', 'navigator'];
  const saved = {};
  for (const k of keys) saved[k] = globalThis[k];
  Object.defineProperty(globalThis, 'window', { value: dom.window, configurable: true });
  Object.defineProperty(globalThis, 'document', { value: dom.window.document, configurable: true });
  Object.defineProperty(globalThis, 'location', { value: dom.window.location, configurable: true });
  Object.defineProperty(globalThis, 'getSelection', { value: () => dom.window.getSelection(), configurable: true });
  return () => {
    for (const k of keys) {
      if (saved[k] === undefined) delete globalThis[k];
      else Object.defineProperty(globalThis, k, { value: saved[k], configurable: true });
    }
  };
}

test('initDownloadPage resolves fresh multi-version assets, mirror URLs, and SHA-256 checksums', async () => {
  const downloadHtml = fs.readFileSync(path.resolve('website/src/download/index.html'), 'utf8');
  const dom = new JSDOM(downloadHtml, { url: 'https://example.test/download/' });
  const restore = setupDomGlobals(dom);
  const origFetch = globalThis.fetch;

  try {
    globalThis.fetch = async (url) => {
      if (String(url).endsWith('versions.json')) {
        return new Response(JSON.stringify(SAMPLE_MANIFEST), { status: 200 });
      }
      if (String(url).endsWith('mirrors.json')) {
        return new Response(JSON.stringify(MIRRORS), { status: 200 });
      }
      throw new Error(`Unexpected fetch: ${url}`);
    };

    const { initDownloadPage } = await import('../src/scripts/releases.js');
    const pageData = {
      lang: 'zh-CN',
      dataPrefix: '..',
      download: ZH_LOCALE.download,
      versions: { latest: '0.1.0', releases: [SAMPLE_MANIFEST.releases[1]] },
      mirrors: MIRRORS,
    };

    initDownloadPage(pageData);
    await new Promise((r) => setTimeout(r, 20));

    assert.equal(dom.window.document.querySelector('#file').textContent, 'LumaPane_0.2.0_x64-setup.exe');
    assert.equal(
      dom.window.document.querySelector('#expected-sha256').textContent,
      'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
    );
    assert.equal(
      dom.window.document.querySelector('#download-btn').getAttribute('href'),
      'https://gh-proxy.com/https://github.com/Adcage/LumaPane/releases/download/v0.2.0/LumaPane_0.2.0_x64-setup.exe',
    );

    // Switch package to portable and mirror to direct via custom dropdown
    dom.window.document.querySelector('[data-package="portable"]').click();
    dom.window.document.querySelector('[data-custom-select="channel"] .select-trigger').click();
    dom.window.document.querySelector('[data-custom-select="channel"] .select-option[data-value="direct"]').click();

    assert.equal(dom.window.document.querySelector('#file').textContent, 'LumaPane_0.2.0_x64-portable.zip');
    assert.equal(
      dom.window.document.querySelector('#download-btn').getAttribute('href'),
      'https://github.com/Adcage/LumaPane/releases/download/v0.2.0/LumaPane_0.2.0_x64-portable.zip',
    );
    assert.match(
      dom.window.document.querySelector('#command').textContent,
      /bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb/,
    );

    // Switch release version back to 0.1.0 (nsis exists, falls back cleanly when selecting msi)
    const verSel = dom.window.document.querySelector('#version-select');
    verSel.value = '0.1.0';
    verSel.onchange();
    dom.window.document.querySelector('[data-package="nsis"]').click();
    assert.equal(dom.window.document.querySelector('#file').textContent, 'LumaPane_0.1.0_x64-setup.exe');
    assert.equal(
      dom.window.document.querySelector('#expected-sha256').textContent,
      '8542fdbc4484f253e042f0a5b0fe4995b109c540bba24a57b30933c4065e16ac',
    );
  } finally {
    globalThis.fetch = origFetch;
    restore();
  }
});

test('initChangelogPage renders localized Chinese notes for 0.1.0 and safe markdown fallback for new releases', async () => {
  const changelogHtml = fs.readFileSync(path.resolve('website/src/changelog/index.html'), 'utf8');
  const dom = new JSDOM(changelogHtml, { url: 'https://example.test/changelog/' });
  const restore = setupDomGlobals(dom);
  const origFetch = globalThis.fetch;

  try {
    globalThis.fetch = async () => new Response(JSON.stringify(SAMPLE_MANIFEST), { status: 200 });
    const { initChangelogPage } = await import('../src/scripts/releases.js');

    initChangelogPage({
      lang: 'zh-CN',
      dataPrefix: '..',
      routes: { download: '../download/' },
      changelog: ZH_LOCALE.changelog,
      zhReleaseNotes: ZH_NOTES,
    });
    await new Promise((r) => setTimeout(r, 20));

    const v2 = dom.window.document.querySelector('#v-0\\.2\\.0');
    assert.ok(v2, '0.2.0 article should render');
    assert.ok(v2.querySelector('.notes-fallback'), '0.2.0 without Chinese summary should display fallback notice');
    assert.match(v2.textContent, /Mirror Sync/);

    const v1 = dom.window.document.querySelector('#v-0\\.1\\.0');
    assert.ok(v1, '0.1.0 article should render');
    assert.match(v1.textContent, /新增功能/);
    assert.match(v1.textContent, /WindowStateRegistry/);
    assert.equal(v1.querySelector('a').getAttribute('href'), '../download/?version=0.1.0');
    assert.equal(
      v1.querySelector('.release-gh-link')?.getAttribute('href'),
      'https://github.com/Adcage/LumaPane/releases/tag/v0.1.0',
    );
    assert.equal(
      v1.querySelector('.release-asset-chip')?.getAttribute('href'),
      '../download/?version=0.1.0&package=nsis',
    );
  } finally {
    globalThis.fetch = origFetch;
    restore();
  }
});

test('initHomeDirectDownload binds Hero and Endcap buttons directly to latest release installer', async () => {
  const homeHtml = fs.readFileSync(path.resolve('website/src/index.html'), 'utf8');
  const dom = new JSDOM(homeHtml, { url: 'https://example.test/' });
  const restore = setupDomGlobals(dom);
  const origFetch = globalThis.fetch;

  try {
    globalThis.fetch = async (url) => {
      if (String(url).endsWith('versions.json')) {
        return new Response(JSON.stringify(SAMPLE_MANIFEST), { status: 200 });
      }
      if (String(url).endsWith('mirrors.json')) {
        return new Response(JSON.stringify(MIRRORS), { status: 200 });
      }
      throw new Error(`Unexpected fetch: ${url}`);
    };

    const { initHomeDirectDownload } = await import('../src/scripts/releases.js');
    initHomeDirectDownload({
      lang: 'zh-CN',
      dataPrefix: '.',
      routes: { download: './download/' },
      hero: ZH_LOCALE.hero,
      versions: { latest: '0.1.0', releases: [SAMPLE_MANIFEST.releases[1]] },
      mirrors: MIRRORS,
    });
    await new Promise((r) => setTimeout(r, 20));

    const expectedHref =
      'https://gh-proxy.com/https://github.com/Adcage/LumaPane/releases/download/v0.2.0/LumaPane_0.2.0_x64-setup.exe';
    assert.equal(dom.window.document.querySelector('#hero-download')?.getAttribute('href'), expectedHref);
    assert.equal(dom.window.document.querySelector('#endcap-download')?.getAttribute('href'), expectedHref);
    assert.match(dom.window.document.querySelector('#hero-dl-info')?.textContent || '', /v0\.2\.0/);
    assert.equal(
      dom.window.document.querySelector('.gh-icon-btn')?.getAttribute('href'),
      'https://github.com/Adcage/LumaPane',
    );
    assert.equal(
      dom.window.document.querySelector('.hero-gh-pill')?.getAttribute('href'),
      'https://github.com/Adcage/LumaPane',
    );

    const tracked = [];
    dom.window.umami = { track: (name, props) => tracked.push({ name, props }) };
    dom.window.document.querySelector('#hero-download')?.click();
    assert.equal(tracked.length, 1);
    assert.equal(tracked[0].name, 'download-click');
    assert.deepEqual(tracked[0].props, {
      source: 'home-hero',
      version: '0.2.0',
      package: 'nsis',
      channel: 'gh-proxy',
      lang: 'zh-CN',
    });
  } finally {
    globalThis.fetch = origFetch;
    restore();
  }
});

test('renderWebsitePages injects Umami analytics script only when env vars are configured', async () => {
  const savedUrl = process.env.WEBSITE_UMAMI_SCRIPT_URL;
  const savedId = process.env.WEBSITE_UMAMI_WEBSITE_ID;
  const savedDomains = process.env.WEBSITE_UMAMI_DOMAINS;
  const { renderWebsitePages } = await import('./render-pages.mjs');

  try {
    process.env.WEBSITE_UMAMI_SCRIPT_URL = 'https://cloud.umami.is/script.js';
    process.env.WEBSITE_UMAMI_WEBSITE_ID = '00000000-0000-0000-0000-000000000001';
    process.env.WEBSITE_UMAMI_DOMAINS = 'lumapane.adcage.top';
    renderWebsitePages();
    const withAnalytics = fs.readFileSync(path.resolve('website/src/index.html'), 'utf8');
    assert.match(
      withAnalytics,
      /<script defer src="https:\/\/cloud\.umami\.is\/script\.js" data-website-id="00000000-0000-0000-0000-000000000001" data-domains="lumapane\.adcage\.top"><\/script>/,
    );
  } finally {
    if (savedUrl === undefined) delete process.env.WEBSITE_UMAMI_SCRIPT_URL;
    else process.env.WEBSITE_UMAMI_SCRIPT_URL = savedUrl;
    if (savedId === undefined) delete process.env.WEBSITE_UMAMI_WEBSITE_ID;
    else process.env.WEBSITE_UMAMI_WEBSITE_ID = savedId;
    if (savedDomains === undefined) delete process.env.WEBSITE_UMAMI_DOMAINS;
    else process.env.WEBSITE_UMAMI_DOMAINS = savedDomains;
    renderWebsitePages();
  }

  const withoutAnalytics = fs.readFileSync(path.resolve('website/src/index.html'), 'utf8');
  assert.doesNotMatch(withoutAnalytics, /data-website-id=/);
});
