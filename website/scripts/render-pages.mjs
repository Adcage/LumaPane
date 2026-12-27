import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const THIS_DIR = path.dirname(fileURLToPath(import.meta.url));
const WEBSITE_DIR = path.resolve(THIS_DIR, '..');
const REPO_ROOT = path.resolve(WEBSITE_DIR, '..');
const SRC_DIR = path.join(WEBSITE_DIR, 'src');
const PUBLIC_DIR = path.join(WEBSITE_DIR, 'public');

function escapeHtml(text) {
  return String(text ?? '')
    .replaceAll('&', '&amp;')
    .replaceAll('<', '&lt;')
    .replaceAll('>', '&gt;')
    .replaceAll('"', '&quot;')
    .replaceAll("'", '&#39;');
}

function escapeJsonScript(value) {
  return JSON.stringify(value).replace(/</g, '\\u003c');
}

function normalizeBasePath(raw) {
  let base = (raw || '/').trim();
  if (!base.startsWith('/')) base = `/${base}`;
  if (!base.endsWith('/')) base = `${base}/`;
  return base;
}

function resolveCanonicalBase() {
  const explicitCanonical = (process.env.WEBSITE_CANONICAL_URL || '').trim();
  if (explicitCanonical) {
    return `${explicitCanonical.replace(/\/+$/u, '')}/`;
  }
  const basePath = normalizeBasePath(process.env.WEBSITE_BASE_PATH || '/');
  const rawOrigin = (process.env.WEBSITE_SITE_URL || 'https://lumapane.adcage.top').trim().replace(/\/+$/u, '');
  const isGithubPagesDefaultHost = /^https?:\/\/[^/]+\.github\.io(?:\/|$)/iu.test(rawOrigin);
  if (!isGithubPagesDefaultHost) {
    return `${rawOrigin}/`;
  }
  if (rawOrigin.endsWith(basePath.slice(0, -1)) && basePath !== '/') {
    return `${rawOrigin}/`;
  }
  return `${rawOrigin}${basePath}`;
}

function writeIfChanged(filePath, content) {
  fs.mkdirSync(path.dirname(filePath), { recursive: true });
  if (fs.existsSync(filePath) && fs.readFileSync(filePath, 'utf8') === content) {
    return;
  }
  fs.writeFileSync(filePath, content, 'utf8');
}

function syncDataFiles() {
  fs.mkdirSync(path.join(PUBLIC_DIR, 'data'), { recursive: true });
  const logoSrc = path.join(SRC_DIR, 'assets', 'logo.png');
  const logoDst = path.join(PUBLIC_DIR, 'logo.png');
  if (fs.existsSync(logoSrc)) {
    const srcBuf = fs.readFileSync(logoSrc);
    if (!fs.existsSync(logoDst) || !fs.readFileSync(logoDst).equals(srcBuf)) {
      fs.writeFileSync(logoDst, srcBuf);
    }
  }
  const mirrorsSrc = path.join(SRC_DIR, 'data', 'mirrors.json');
  const mirrorsDst = path.join(PUBLIC_DIR, 'data', 'mirrors.json');
  writeIfChanged(mirrorsDst, fs.readFileSync(mirrorsSrc, 'utf8'));

  const manifestOut = path.join(PUBLIC_DIR, 'data', 'versions.json');
  const overridePath = process.env.WEBSITE_MANIFEST_PATH
    ? path.resolve(REPO_ROOT, process.env.WEBSITE_MANIFEST_PATH)
    : null;
  let previousManifest = null;
  if (fs.existsSync(manifestOut)) {
    try {
      previousManifest = JSON.parse(fs.readFileSync(manifestOut, 'utf8'));
    } catch {
      previousManifest = null;
    }
  }

  if (overridePath && fs.existsSync(overridePath)) {
    writeIfChanged(manifestOut, fs.readFileSync(overridePath, 'utf8'));
  } else {
    execFileSync(
      process.execPath,
      [path.join(REPO_ROOT, 'scripts', 'extract-changelog.mjs'), '--out-manifest', manifestOut],
      { cwd: REPO_ROOT, stdio: 'pipe' },
    );
    const next = JSON.parse(fs.readFileSync(manifestOut, 'utf8'));
    if (previousManifest) {
      const prevComparable = JSON.stringify({ latest: previousManifest.latest, releases: previousManifest.releases });
      const nextComparable = JSON.stringify({ latest: next.latest, releases: next.releases });
      if (prevComparable === nextComparable) {
        next.generatedAt = previousManifest.generatedAt;
        writeIfChanged(manifestOut, `${JSON.stringify(next, null, 2)}\n`);
      }
    }
  }

  return {
    versions: JSON.parse(fs.readFileSync(manifestOut, 'utf8')),
    mirrors: JSON.parse(fs.readFileSync(mirrorsDst, 'utf8')),
    zhReleaseNotes: JSON.parse(
      fs.readFileSync(path.join(SRC_DIR, 'data', 'release-notes.zh.json'), 'utf8'),
    ),
  };
}

function inlineMdToHtml(text) {
  return escapeHtml(text)
    .replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>')
    .replace(/`([^`]+)`/g, '<code>$1</code>');
}

function markdownToHtml(markdown) {
  const lines = String(markdown || '').split(/\r?\n/u);
  const out = [];
  let inList = false;

  const closeList = () => {
    if (inList) {
      out.push('</ul>');
      inList = false;
    }
  };

  for (const rawLine of lines) {
    const line = rawLine.trim();
    if (!line) {
      closeList();
      continue;
    }
    if (line.startsWith('### ')) {
      closeList();
      out.push(`<h3>${escapeHtml(line.slice(4).trim())}</h3>`);
    } else if (line.startsWith('## ')) {
      closeList();
      out.push(`<h2>${escapeHtml(line.slice(3).trim())}</h2>`);
    } else if (line.startsWith('- ') || line.startsWith('* ')) {
      if (!inList) {
        out.push('<ul>');
        inList = true;
      }
      out.push(`<li>${inlineMdToHtml(line.slice(2).trim())}</li>`);
    } else {
      closeList();
      out.push(`<p>${inlineMdToHtml(line)}</p>`);
    }
  }
  closeList();
  return out.join('');
}

function formatDate(isoDate, locale) {
  if (!isoDate) return '';
  const parsed = new Date(`${isoDate}T00:00:00Z`);
  if (Number.isNaN(parsed.getTime())) return escapeHtml(isoDate);
  return new Intl.DateTimeFormat(locale, {
    year: 'numeric',
    month: 'long',
    day: 'numeric',
    timeZone: 'UTC',
  }).format(parsed);
}

function formatBytes(bytes) {
  if (!Number.isFinite(bytes) || bytes <= 0) return '';
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

function buildRoutes(locale, page) {
  const isEn = locale.lang === 'en';
  if (page === 'home') {
    return {
      home: './',
      features: '#features',
      lab: '#lab',
      help: '#help',
      download: './download/',
      changelog: './changelog/',
      altLang: isEn ? '../' : './en/',
      assetPrefix: isEn ? '..' : '.',
      dataPrefix: isEn ? '..' : '.',
      routePath: isEn ? 'en/' : '',
      zhRoutePath: '',
      enRoutePath: 'en/',
    };
  }
  if (page === 'download') {
    return {
      home: '../',
      features: '../#features',
      lab: '../#lab',
      help: '../#help',
      download: './',
      changelog: '../changelog/',
      altLang: isEn ? '../../download/' : '../en/download/',
      assetPrefix: isEn ? '../..' : '..',
      dataPrefix: isEn ? '../..' : '..',
      routePath: isEn ? 'en/download/' : 'download/',
      zhRoutePath: 'download/',
      enRoutePath: 'en/download/',
    };
  }
  return {
    home: '../',
    features: '../#features',
    lab: '../#lab',
    help: '../#help',
    download: '../download/',
    changelog: './',
    altLang: isEn ? '../../changelog/' : '../en/changelog/',
    assetPrefix: isEn ? '../..' : '..',
    dataPrefix: isEn ? '../..' : '..',
    routePath: isEn ? 'en/changelog/' : 'changelog/',
    zhRoutePath: 'changelog/',
    enRoutePath: 'en/changelog/',
  };
}

function renderHeader(locale, routes, currentPage, githubRepo) {
  const nav = locale.nav;
  const targetLang = locale.lang === 'en' ? 'zh-CN' : 'en';
  const cur = (name) => (currentPage === name ? ' aria-current="page"' : '');
  const repoUrl = `https://github.com/${githubRepo || 'Adcage/LumaPane'}`;

  return `<header>
    <div class="bar wrap">
      <a href="${routes.home}" class="brand"><img src="${routes.assetPrefix}/assets/logo.png" alt="">${escapeHtml(locale.brandName)}</a>
      <nav id="links" aria-label="${escapeHtml(nav.ariaLabel)}">
        <a href="${routes.features}">${escapeHtml(nav.features)}</a>
        <a href="${routes.lab}">${escapeHtml(nav.lab)}</a>
        <a href="${routes.changelog}"${cur('changelog')}>${escapeHtml(nav.changes)}</a>
        <a href="${routes.help}">${escapeHtml(nav.help)}</a>
        <a href="${routes.download}" class="mobile-only"${cur('download')}>${escapeHtml(nav.download)}</a>
        <a href="${escapeHtml(repoUrl)}" class="mobile-only" target="_blank" rel="noopener noreferrer" data-track-github="mobile-menu"><i data-icon="Github"></i>${escapeHtml(nav.github || 'GitHub')}</a>
      </nav>
      <div class="header-actions">
        <a class="gh-icon-btn" href="${escapeHtml(repoUrl)}" target="_blank" rel="noopener noreferrer" data-track-github="header" aria-label="${escapeHtml(nav.githubAria || 'GitHub')}" title="${escapeHtml(nav.github || 'GitHub')}"><i data-icon="Github"></i></a>
        <a class="lang-toggle" href="${routes.altLang}" data-target-lang="${targetLang}" aria-label="${escapeHtml(nav.langSwitchAria)}" hreflang="${targetLang === 'en' ? 'en' : 'zh-CN'}"><i data-icon="Globe"></i><span>${escapeHtml(nav.langSwitch)}</span></a>
        <button type="button" id="theme" aria-label="${escapeHtml(nav.themeToDark)}" title="${escapeHtml(nav.themeToDark)}"><i data-icon="Moon"></i></button>
        <a class="nav-cta" href="${routes.download}"${cur('download')}><i data-icon="Download"></i>${escapeHtml(nav.download)}</a>
        <button type="button" class="menu" aria-label="${escapeHtml(nav.menu)}" aria-expanded="false" aria-controls="links"><i data-icon="Menu"></i></button>
      </div>
    </div>
  </header>`;
}

function renderFooter(locale, routes, githubRepo) {
  const f = locale.footer;
  return `<footer>
    <div class="wrap">
      <span>${escapeHtml(locale.brandName)} &nbsp;·&nbsp; ${escapeHtml(locale.siteTagline)}</span>
      <div>
        <a href="${routes.help}">${escapeHtml(f.help)}</a>
        <a href="${routes.changelog}">${escapeHtml(f.changes)}</a>
        <a href="${routes.download}">${escapeHtml(f.download)}</a>
        <a href="https://github.com/${escapeHtml(githubRepo)}" target="_blank" rel="noopener noreferrer" data-track-github="footer">${escapeHtml(f.github)}</a>
      </div>
    </div>
  </footer>`;
}

function resolveLatestDirectDownload(versions, mirrors) {
  const latest =
    (versions.releases || []).find((r) => r.version === versions.latest) ||
    versions.releases?.[0] || { version: '0.1.0', tag: 'v0.1.0', assets: [] };
  const nsisAsset = (latest.assets || []).find((a) => a.kind === 'nsis');
  const repo = mirrors.githubRepo || 'Adcage/LumaPane';
  const defaultMirror = mirrors.mirrors?.[0] || { template: '{url}' };
  if (nsisAsset && nsisAsset.sha256) {
    const tag = latest.tag || `v${latest.version}`;
    const originUrl = `https://github.com/${repo}/releases/download/${tag}/${nsisAsset.name}`;
    return {
      ready: true,
      version: latest.version,
      fileName: nsisAsset.name,
      sizeText: formatBytes(nsisAsset.size),
      url: (defaultMirror.template || '{url}').replace('{url}', originUrl),
    };
  }
  return {
    ready: false,
    version: latest.version,
    fileName: `LumaPane_${latest.version}_x64-setup.exe`,
    sizeText: '',
    url: null,
  };
}

function renderHomeMain(locale, routes, versions, mirrors) {
  const h = locale.hero;
  const f = locale.features;
  const l = locale.lab;
  const faq = locale.help;
  const endcap = locale.endcap;
  const direct = resolveLatestDirectDownload(versions, mirrors);
  const directHref = direct.ready ? direct.url : routes.download;
  const directAttrs = direct.ready ? ' target="_blank" rel="noopener noreferrer"' : '';
  const heroMetaText = direct.sizeText
    ? (h.directMeta || 'v{version} · {size}').replace('{version}', direct.version).replace('{size}', direct.sizeText)
    : (h.directMetaFallback || 'v{version}').replace('{version}', direct.version);

  const chaptersHtml = h.chapters
    .map((ch, idx) => {
      const iconName = idx === 0 ? 'PictureInPicture2' : idx === 1 ? 'Contrast' : 'Focus';
      return `<button type="button" data-chapter="${idx}" aria-pressed="${idx === 0}"><i data-icon="${iconName}"></i>${escapeHtml(ch.label)}</button>`;
    })
    .join('\n                ');

  const slidesHtml = f.slides
    .map(
      (s, idx) => `<div class="story-slide" data-slide="${idx}"${idx > 0 ? ' aria-hidden="true"' : ''}>
                  <h2>${escapeHtml(s.titleLine1)}<br><span>${escapeHtml(s.titleAccent)}</span></h2>
                  <p>${escapeHtml(s.desc)}</p>
                </div>`,
    )
    .join('\n                ');

  const filterButtonsHtml = ['paper', 'dark', 'mono', 'spot']
    .map((key, idx) => {
      const iconName = idx === 0 ? 'BookOpen' : idx === 1 ? 'Moon' : idx === 2 ? 'Contrast' : 'Focus';
      return `<button type="button" data-filter="${key}" aria-pressed="${idx === 0}"><i data-icon="${iconName}"></i>${escapeHtml(f.filterNames[idx])}</button>`;
    })
    .join('\n                ');

  const photoAssets = ['lake.webp', 'huts.webp', 'stars.webp'];
  const photosHtml = l.photos
    .map(
      (label, idx) =>
        `<button type="button" aria-label="${escapeHtml(label)}" aria-pressed="${idx === 0}"><img src="${routes.assetPrefix}/assets/${photoAssets[idx]}" alt=""></button>`,
    )
    .join('\n                ');

  const checklistHtml = l.checklist
    .map(
      (item) =>
        `<label><input type="checkbox"${item.checked ? ' checked' : ''}>${escapeHtml(item.text)}</label>`,
    )
    .join('\n                ');

  const faqHtml = faq.items
    .map(
      (item, idx) =>
        `<details${idx === 0 ? ' open' : ''}><summary>${escapeHtml(item.q)}</summary><p>${escapeHtml(item.a)}</p></details>`,
    )
    .join('\n        ');

  return `<main id="home">
    <div class="journey">
      <section class="hero studio">
        <div class="wrap stage">
          <div class="intro">
            <div class="platform-row">
              <div class="platform"><i data-icon="Windows"></i> ${escapeHtml(h.platform)}</div>
              <a class="hero-gh-pill" href="https://github.com/${escapeHtml(mirrors.githubRepo || 'Adcage/LumaPane')}" target="_blank" rel="noopener noreferrer" data-track-github="hero"><i data-icon="Github"></i><span>${escapeHtml(h.githubBadge || 'GitHub')}</span><i data-icon="ArrowUpRight"></i></a>
            </div>
            <h1>${escapeHtml(h.titleLine1)}<br><span>${escapeHtml(h.titleAccent)}</span></h1>
            <p>${escapeHtml(h.subtitleLine1)}<br>${escapeHtml(h.subtitleLine2)}</p>
            <div class="actions">
              <a class="primary" id="hero-download" data-direct-download href="${escapeHtml(directHref)}"${directAttrs}><i data-icon="Download"></i><span>${escapeHtml(h.primaryCta)}</span></a>
              <a href="#features"><i data-icon="CirclePlay"></i>${escapeHtml(h.secondaryCta)}</a>
            </div>
            <div class="hero-dl-meta">
              <span id="hero-dl-info">${escapeHtml(heroMetaText)}</span>
              <a href="${routes.download}">${escapeHtml(h.moreOptions || 'More options')}<i data-icon="ArrowRight"></i></a>
            </div>
          </div>
          <div class="scene" id="cut" aria-label="${escapeHtml(h.sceneAria)}">
            <div class="back editor">
              <div class="title"><i data-icon="Film"></i>${escapeHtml(h.editorBrand)}<span>${escapeHtml(h.editorTitle)}</span><div class="caption"></div></div>
              <div class="canvas">
                <aside><i data-icon="Film"></i><i data-icon="Scissors"></i><i data-icon="Layers3"></i><i data-icon="SlidersHorizontal"></i><i data-icon="Aperture"></i></aside>
                <div class="footage"><img class="film-view" src="${routes.assetPrefix}/assets/lake.webp" alt="${escapeHtml(h.footageAltLight)}"><small>00:00:12:08</small></div>
              </div>
              <div class="playback"><span>4K &nbsp; / &nbsp; 24 fps</span><i data-icon="SkipBack"></i><i data-icon="Play"></i><i data-icon="SkipForward"></i><i data-icon="Maximize2"></i></div>
              <div class="timeline">
                <div class="ruler"><span>00:00</span><span>00:08</span><span>00:16</span><span>00:24</span><span>00:32</span></div>
                <div class="strip"><i data-icon="Film"></i><span></span><span></span><span></span></div>
                <div class="strip"><i data-icon="Music2"></i><div class="wave"></div></div>
                <div class="playhead"></div>
              </div>
            </div>
            <div class="floating">
              <div class="tools"></div>
              <div class="pane pip">
                <div class="handle"><i data-icon="PictureInPicture2"></i>${escapeHtml(h.pipTitle)}<div class="caption"></div></div>
                <div class="pan"><img src="${routes.assetPrefix}/assets/sunset.webp" alt="${escapeHtml(h.pipAlt)}"></div>
                <div class="scrub"><button type="button" aria-label="${escapeHtml(h.pipPauseAria)}" data-motion><i data-icon="Pause"></i></button><div></div><i data-icon="Volume2"></i></div>
              </div>
            </div>
          </div>

          <div class="sequence">
            <div class="chapters" aria-label="${escapeHtml(h.chaptersAria)}">
              ${chaptersHtml}
            </div>
            <div class="hint"><span>${escapeHtml(h.chapters[0].hint)}</span><button type="button" data-reset>${escapeHtml(h.reset)}</button></div>
          </div>
        </div>
      </section>
      <section id="features" aria-label="${escapeHtml(f.sectionAria)}">
        <div class="sticky-stage">
          <div class="wrap stage">
            <div class="filter-copy">
              <div class="story-label">
                <span class="chapter-dial" aria-hidden="true"><span class="chapter-track"><span>01</span><span>02</span><span>03</span><span>04</span></span></span>
                <span id="chapterNum" class="sr-only">01</span>
                <span class="story-rule"></span>${escapeHtml(f.eyebrow)}
              </div>
              <div aria-live="polite" class="narration">
                ${slidesHtml}
              </div>
              <button type="button" id="original" aria-pressed="false"><i data-icon="Sun"></i>${escapeHtml(f.originalShow)}</button>
            </div>
            <div class="showcase">
              <div class="reader-shell">
                <div class="reader-bar"><i data-icon="BookOpen"></i>${escapeHtml(f.readerWindowTitle)}<div class="caption"></div></div>
                <article class="reader" data-effect="paper" tabindex="0" aria-label="${escapeHtml(f.readerAria)}">
                  <div class="sheet">
                    <div class="magazine"><strong>${escapeHtml(f.magazineBrand)}</strong><span>${f.magazineIssue}</span><i data-icon="BookOpen"></i></div>
                    <div class="spread">
                      <img src="${routes.assetPrefix}/assets/huts.webp" alt="${escapeHtml(f.readerImgAlt)}">
                      <div class="essay">
                        <div>${escapeHtml(f.essayKicker)}</div>
                        <h3>${escapeHtml(f.essayTitle)}</h3>
                        <p>${escapeHtml(f.essayParagraphs[0])}</p>
                        <p>${escapeHtml(f.essayParagraphs[1])}</p>
                      </div>
                    </div>
                  </div>
                  <div class="splitter" aria-hidden="true"><span class="splitter-line"></span><i data-icon="MoveHorizontal"></i></div>
                  <input id="compare" type="range" min="0" max="100" value="50" aria-label="${escapeHtml(f.compareAria)}">
                </article>
              </div>
              <div class="guide" id="guide">${escapeHtml(f.guides[0])}</div>
            </div>
            <div class="sequence">
              <div class="chapters" aria-label="${escapeHtml(f.filterButtonsAria)}">
                ${filterButtonsHtml}
              </div>
              <a href="#lab">${escapeHtml(f.nextSection)}<i data-icon="ArrowRight"></i></a>
            </div>
          </div>
        </div>
      </section>
    </div>
    <section id="lab" class="lab">
      <div class="wrap stage">
        <div class="lab-intro">
          <div class="platform"><i data-icon="MousePointer2"></i>${escapeHtml(l.badge)}</div>
          <h2>${escapeHtml(l.titleLine1)}<br><span>${escapeHtml(l.titleAccent)}</span></h2>
          <p>${escapeHtml(l.descLine1)}<br>${escapeHtml(l.descLine2)}</p>
          <button type="button" id="pass-demo" aria-pressed="false" class="primary"><i data-icon="MousePointer2"></i><span>${escapeHtml(l.enableBtn)}</span></button>
        </div>
        <div class="notebook">
          <div class="scene" id="travel" aria-label="${escapeHtml(l.sceneAria)}">
            <div class="back browser">
              <div class="tabs"><i data-icon="PanelLeft"></i><span><i data-icon="Mountain"></i>${escapeHtml(l.browserTab)}<i data-icon="X"></i></span><i data-icon="Plus"></i><div class="caption"></div></div>
              <div class="address"><i data-icon="ArrowLeft"></i><i data-icon="ArrowRight"></i><i data-icon="RotateCcw"></i><span><i data-icon="LockKeyhole"></i>${escapeHtml(l.address)}<i data-icon="Star"></i></span><i data-icon="Ellipsis"></i></div>
              <div class="album">
                <img src="${routes.assetPrefix}/assets/lake.webp" alt="${escapeHtml(l.photos[0])}" class="scenery">
                <div class="location"><i data-icon="MapPin"></i>${escapeHtml(l.location)}</div>
                <strong lang="en">${escapeHtml(l.albumTitle)}</strong>
                <div class="photos" aria-label="${escapeHtml(l.photosAria)}">
                  ${photosHtml}
                </div>
              </div>
            </div>
            <div class="floating">
              <div class="tools"></div>
              <section class="pane note">
                <div class="handle"><i data-icon="NotebookPen"></i>${escapeHtml(l.noteBar)}<div class="caption"></div></div>
                <div class="note-content">
                  <div class="kicker">${escapeHtml(l.noteKicker)}</div>
                  <h2>${escapeHtml(l.noteHeading)}</h2>
                  ${checklistHtml}
                </div>
              </section>
            </div>
          </div>
          <div class="hint"><i data-icon="MoveHorizontal"></i><span aria-live="polite">${escapeHtml(l.hintDefault)}</span><button type="button" data-reset>${escapeHtml(l.reset)}</button></div>
        </div>
      </div>
    </section>
    <section id="help" class="wrap help">
      <h2>${escapeHtml(faq.heading)}</h2>
      <div>
        ${faqHtml}
      </div>
    </section>
    <section class="endcap">
      <img src="${routes.assetPrefix}/assets/logo.png" alt="">
      <h2>${escapeHtml(endcap.title)}</h2>
      <a href="${escapeHtml(directHref)}"${directAttrs} id="endcap-download" data-direct-download class="primary"><i data-icon="Windows"></i><span>${escapeHtml(endcap.cta)}</span></a>
      <a href="${routes.download}" class="endcap-more">${escapeHtml(endcap.moreOptions || h.moreOptions || 'More options')}<i data-icon="ArrowRight"></i></a>
    </section>
  </main>`;
}

function renderDownloadMain(locale, routes, versions, mirrors) {
  const d = locale.download;
  const localeKey = locale.lang === 'en' ? 'en' : 'zh-CN';
  const latest = versions.releases.find((r) => r.version === versions.latest) || versions.releases[0] || { version: '0.1.0', tag: 'v0.1.0', assets: [] };
  const nsisAsset = (latest.assets || []).find((a) => a.kind === 'nsis');
  const portableAsset = (latest.assets || []).find((a) => a.kind === 'portable');
  const msiAsset = (latest.assets || []).find((a) => a.kind === 'msi');
  const initialFile = nsisAsset ? nsisAsset.name : `LumaPane_${latest.version}_x64-setup.exe`;
  const initialSize = nsisAsset ? formatBytes(nsisAsset.size) : '';

  const versionOpts = versions.releases
    .map((rel) => {
      const label = rel.version === versions.latest ? `v${rel.version} (${d.latestSuffix})` : `v${rel.version}`;
      return `<option value="${escapeHtml(rel.version)}">${escapeHtml(label)}</option>`;
    })
    .join('');

  const mirrorOpts = mirrors.mirrors
    .map((m) => `<option value="${escapeHtml(m.id)}">${escapeHtml(m.label[localeKey] || m.id)}</option>`)
    .join('');

  const githubReleasesUrl = `https://github.com/${mirrors.githubRepo || 'Adcage/LumaPane'}/releases`;
  const initialMeta = d.metaTemplate.replace('{version}', latest.version);
  const pkgSizeBadge = (asset) => {
    const size = asset ? formatBytes(asset.size) : '';
    return `<em class="pkg-size" data-pkg-size>${escapeHtml(size)}</em>`;
  };

  return `<main id="download" class="subpage">
    <div class="wrap">
      <a class="backlink" href="${routes.home}"><i data-icon="ArrowLeft"></i>${escapeHtml(d.backHome)}</a>
      <div class="page-head">
        <h1>${escapeHtml(d.heading)}</h1>
        <p id="download-meta">${escapeHtml(initialMeta)}</p>
        <a href="${routes.changelog}">${escapeHtml(d.viewChangelog)}<i data-icon="ArrowRight"></i></a>
      </div>
      <div class="download-panel">
        <div class="choices">
          <h2>${escapeHtml(d.choicesHeading)}</h2>
          <button type="button" data-package="nsis" aria-pressed="true"><i data-icon="MonitorDown"></i><span><strong>${escapeHtml(d.packages.nsis.title)}</strong><small>${escapeHtml(d.packages.nsis.desc)}</small></span><span class="choice-aside"><b>${escapeHtml(d.recommended)}</b>${pkgSizeBadge(nsisAsset)}</span></button>
          <button type="button" data-package="portable" aria-pressed="false"><i data-icon="FolderArchive"></i><span><strong>${escapeHtml(d.packages.portable.title)}</strong><small>${escapeHtml(d.packages.portable.desc)}</small></span><span class="choice-aside">${pkgSizeBadge(portableAsset)}</span></button>
          <button type="button" data-package="msi" aria-pressed="false"><i data-icon="Package"></i><span><strong>${escapeHtml(d.packages.msi.title)}</strong><small>${escapeHtml(d.packages.msi.desc)}</small></span><span class="choice-aside">${pkgSizeBadge(msiAsset)}</span></button>
        </div>
        <div class="delivery">
          <div class="delivery-head">
            <img src="${routes.assetPrefix}/assets/logo.png" alt="">
            <div>
              <h2 id="pkg-title">${escapeHtml(d.packages.nsis.title)}</h2>
              <div class="delivery-file">
                <code id="file">${escapeHtml(initialFile)}</code>
                <span class="file-size" id="file-size"${initialSize ? '' : ' hidden'}>${escapeHtml(initialSize)}</span>
              </div>
            </div>
          </div>
          <div class="version-banner" id="version-banner" hidden>
            <span id="version-banner-text"></span>
            <button type="button" id="reset-latest-version">${escapeHtml(d.switchToLatest || 'Latest')}</button>
          </div>
          <div class="channel-field">
            <label for="channel">${escapeHtml(d.channelLabel)}</label>
            <div class="select-shell" data-custom-select="channel">
              <select id="channel">${mirrorOpts}</select>
            </div>
          </div>
          <a class="primary" id="download-btn" href="${escapeHtml(githubReleasesUrl)}"><i data-icon="Download"></i><span>${escapeHtml(d.downloadNow)}</span></a>
          <div class="delivery-foot">
            <small id="mirror-note">${escapeHtml(d.proxyNotice)}</small>
            <a class="secondary-link" id="releases-fallback" href="${escapeHtml(githubReleasesUrl)}" target="_blank" rel="noopener noreferrer">${escapeHtml(d.goReleases)}<i data-icon="ArrowUpRight"></i></a>
          </div>
          <small id="download-status" hidden>${escapeHtml(d.statusPending)}</small>
        </div>
      </div>
      <div class="download-extras">
        <details class="verify">
          <summary>${escapeHtml(d.verifySummary)}</summary>
          <p>${escapeHtml(d.verifyDesc)}</p>
          <div class="asset-meta">
            <strong>${escapeHtml(d.expectedHashLabel)}</strong>
            <code id="expected-sha256">${escapeHtml(nsisAsset?.sha256 || d.hashPending)}</code>
          </div>
          <div class="verify-cmd"><code id="command">Get-FileHash .\\${escapeHtml(initialFile)} -Algorithm SHA256</code><button type="button" id="copy">${escapeHtml(d.copyCmd)}</button></div>
        </details>
        <details class="history-versions">
          <summary>${escapeHtml(d.historySummary || d.versionLabel)}</summary>
          <p>${escapeHtml(d.historyDesc || '')}</p>
          <div class="version-picker">
            <label for="version-select">${escapeHtml(d.versionLabel)}</label>
            <div class="select-shell" data-custom-select="version">
              <select id="version-select">${versionOpts}</select>
            </div>
            <a href="${routes.changelog}">${escapeHtml(d.viewChangelog)}<i data-icon="ArrowRight"></i></a>
          </div>
        </details>
      </div>
    </div>
    <dialog class="dialog" aria-labelledby="dialog-heading">
      <button type="button" class="close" aria-label="${escapeHtml(d.dialogClose)}"><i data-icon="X"></i></button>
      <img src="${routes.assetPrefix}/assets/logo.png" alt="">
      <h2 id="dialog-heading">${escapeHtml(d.dialogHeading)}</h2>
      <p id="summary"></p>
      <p id="dialog-body">${escapeHtml(d.dialogPendingBody)}</p>
      <a class="primary" id="dialog-link" href="${escapeHtml(githubReleasesUrl)}" target="_blank" rel="noopener noreferrer"><span>${escapeHtml(d.dialogOpenReleases)}</span><i data-icon="ArrowUpRight"></i></a>
    </dialog>
  </main>`;
}

function renderChangelogMain(locale, routes, versions, mirrors, zhReleaseNotes) {
  const c = locale.changelog;
  const repo = mirrors.githubRepo || 'Adcage/LumaPane';
  const kindOrder = ['nsis', 'portable', 'msi'];
  const articles = versions.releases
    .map((rel) => {
      const badge = rel.version === versions.latest ? `<span class="release-badge">${escapeHtml(c.latestBadge)}</span>` : '';
      const timeHtml = rel.date
        ? `<time datetime="${escapeHtml(rel.date)}">${escapeHtml(formatDate(rel.date, c.dateLocale))}</time>`
        : '';
      const dlText = c.downloadVersion.replace('{version}', rel.version);
      const tag = rel.tag || `v${rel.version}`;
      const ghUrl = `https://github.com/${repo}/releases/tag/${encodeURIComponent(tag)}`;
      const sortedAssets = [...(rel.assets || [])].sort(
        (a, b) => kindOrder.indexOf(a.kind) - kindOrder.indexOf(b.kind),
      );
      const assetsHtml = sortedAssets.length
        ? `<div class="release-assets" aria-label="${escapeHtml(c.assetsHeading || 'Packages')}">${sortedAssets
            .map((asset) => {
              const label = c.assetLabels?.[asset.kind] || asset.kind;
              const size = formatBytes(asset.size);
              const text = size ? `${label} · ${size}` : label;
              return `<a class="release-asset-chip" href="${routes.download}?version=${encodeURIComponent(rel.version)}&amp;package=${encodeURIComponent(asset.kind)}">${escapeHtml(text)}</a>`;
            })
            .join('')}</div>`
        : '';
      const zhData = locale.lang !== 'en' ? zhReleaseNotes[rel.version] : null;
      let notesHtml;
      if (zhData?.notes) {
        notesHtml = markdownToHtml(zhData.notes);
      } else if (zhData) {
        const secHtml = (zhData.sections || [])
          .map((s) => `<h3>${escapeHtml(s.title)}</h3><p>${escapeHtml(s.body)}</p>`)
          .join('');
        notesHtml = `<h2>${escapeHtml(zhData.headline)}</h2><p>${escapeHtml(zhData.summary)}</p>${secHtml}`;
      } else {
        const hint = locale.lang !== 'en' && c.fallbackHint ? `<p class="notes-fallback">${escapeHtml(c.fallbackHint)}</p>` : '';
        notesHtml = `${hint}${markdownToHtml(rel.notes)}`;
      }
      return `<article class="release" id="v-${escapeHtml(rel.version)}">
        <div class="release-meta">
          <div class="release-version-row"><h2>v${escapeHtml(rel.version)}</h2>${badge}</div>
          ${timeHtml}
          <div class="release-links">
            <a href="${routes.download}?version=${encodeURIComponent(rel.version)}">${escapeHtml(dlText)}<i data-icon="ArrowRight"></i></a>
            <a class="release-gh-link" href="${escapeHtml(ghUrl)}" target="_blank" rel="noopener noreferrer">${escapeHtml(c.viewOnGithub || 'GitHub Release')}<i data-icon="ArrowUpRight"></i></a>
          </div>
          ${assetsHtml}
        </div>
        <div class="notes">${notesHtml}</div>
      </article>`;
    })
    .join('\n      ');

  return `<main id="changes" class="subpage">
    <div class="wrap">
      <a class="backlink" href="${routes.home}"><i data-icon="ArrowLeft"></i>${escapeHtml(c.backHome)}</a>
      <div class="page-head">
        <h1>${escapeHtml(c.heading)}</h1>
        <p>${escapeHtml(c.subtitle)}</p>
      </div>
      <div id="release-list">
        ${articles}
      </div>
    </div>
  </main>`;
}

function buildJsonLd(page, locale, canonicalUrl, canonicalBase, versions, mirrors) {
  if (page === 'changelog') return '';
  const seo = locale.seo[page];
  const schema = {
    '@context': 'https://schema.org',
    '@type': 'SoftwareApplication',
    name: 'LumaPane',
    operatingSystem: 'Windows 10, Windows 11',
    applicationCategory: 'UtilitiesApplication',
    softwareVersion: versions.latest || '0.1.0',
    inLanguage: locale.htmlLang,
    license: 'https://www.gnu.org/licenses/gpl-3.0.html',
    description: seo.description,
    url: canonicalUrl,
    image: `${canonicalBase}logo.png`,
    downloadUrl: `https://github.com/${mirrors.githubRepo || 'Adcage/LumaPane'}/releases`,
    offers: {
      '@type': 'Offer',
      price: '0',
      priceCurrency: 'USD',
    },
  };
  return `<script type="application/ld+json">${escapeJsonScript(schema)}</script>`;
}

function buildDocument({ page, locale, versions, mirrors, zhReleaseNotes, canonicalBase }) {
  const routes = buildRoutes(locale, page);
  const seo = locale.seo[page];
  const canonicalUrl = `${canonicalBase}${routes.routePath}`;
  const zhUrl = `${canonicalBase}${routes.zhRoutePath}`;
  const enUrl = `${canonicalBase}${routes.enRoutePath}`;
  const entryScript =
    page === 'home'
      ? `${routes.assetPrefix}/scripts/home-entry.js`
      : page === 'download'
        ? `${routes.assetPrefix}/scripts/download-entry.js`
        : `${routes.assetPrefix}/scripts/changelog-entry.js`;

  const mainHtml =
    page === 'home'
      ? renderHomeMain(locale, routes, versions, mirrors)
      : page === 'download'
        ? renderDownloadMain(locale, routes, versions, mirrors)
        : renderChangelogMain(locale, routes, versions, mirrors, zhReleaseNotes);

  const embeddedData = {
    lang: locale.lang,
    dataPrefix: routes.dataPrefix,
    routes: {
      home: routes.home,
      download: routes.download,
      changelog: routes.changelog,
    },
    nav: locale.nav,
    hero: locale.hero,
    features: locale.features,
    lab: locale.lab,
    tools: locale.tools,
    download: locale.download,
    changelog: locale.changelog,
    versions,
    mirrors,
    zhReleaseNotes: locale.lang !== 'en' ? zhReleaseNotes : {},
  };

  const googleVerification = (process.env.WEBSITE_GOOGLE_SITE_VERIFICATION || '').trim();
  const baiduVerification = (process.env.WEBSITE_BAIDU_SITE_VERIFICATION || '').trim();
  const verificationMetas = [
    googleVerification ? `  <meta name="google-site-verification" content="${escapeHtml(googleVerification)}">` : '',
    baiduVerification ? `  <meta name="baidu-site-verification" content="${escapeHtml(baiduVerification)}">` : '',
  ]
    .filter(Boolean)
    .join('\n');
  const umamiScriptUrl = (process.env.WEBSITE_UMAMI_SCRIPT_URL || '').trim();
  const umamiWebsiteId = (process.env.WEBSITE_UMAMI_WEBSITE_ID || '').trim();
  const umamiDomains = (process.env.WEBSITE_UMAMI_DOMAINS || '').trim();
  const umamiScriptTag =
    umamiScriptUrl && umamiWebsiteId
      ? `  <script defer src="${escapeHtml(umamiScriptUrl)}" data-website-id="${escapeHtml(umamiWebsiteId)}"${umamiDomains ? ` data-domains="${escapeHtml(umamiDomains)}"` : ''}></script>\n`
      : '';
  const keywordsMeta = seo.keywords ? `  <meta name="keywords" content="${escapeHtml(seo.keywords)}">\n` : '';
  const ogImageUrl = `${canonicalBase}logo.png`;
  const githubRepo = mirrors.githubRepo || 'Adcage/LumaPane';

  return `<!doctype html>
<html lang="${escapeHtml(locale.htmlLang)}" data-theme="light">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <meta name="robots" content="index, follow">
  <meta name="description" content="${escapeHtml(seo.description)}">
${keywordsMeta}${verificationMetas ? `${verificationMetas}\n` : ''}  <title>${escapeHtml(seo.title)}</title>
  <link rel="icon" href="${routes.assetPrefix}/assets/logo.png">
  <link rel="canonical" href="${escapeHtml(canonicalUrl)}">
  <link rel="alternate" hreflang="zh-CN" href="${escapeHtml(zhUrl)}">
  <link rel="alternate" hreflang="en" href="${escapeHtml(enUrl)}">
  <link rel="alternate" hreflang="x-default" href="${escapeHtml(zhUrl)}">
  <meta property="og:type" content="website">
  <meta property="og:site_name" content="LumaPane">
  <meta property="og:title" content="${escapeHtml(seo.title)}">
  <meta property="og:description" content="${escapeHtml(seo.description)}">
  <meta property="og:url" content="${escapeHtml(canonicalUrl)}">
  <meta property="og:image" content="${escapeHtml(ogImageUrl)}">
  <meta property="og:locale" content="${locale.lang === 'en' ? 'en_US' : 'zh_CN'}">
  <meta name="twitter:card" content="summary">
  <meta name="twitter:title" content="${escapeHtml(seo.title)}">
  <meta name="twitter:description" content="${escapeHtml(seo.description)}">
  <meta name="twitter:image" content="${escapeHtml(ogImageUrl)}">
  <link rel="stylesheet" href="${routes.assetPrefix}/styles/base.css">
  <link rel="stylesheet" href="${routes.assetPrefix}/styles/desktops.css">
  <link rel="stylesheet" href="${routes.assetPrefix}/styles/fusion.css">
  ${buildJsonLd(page, locale, canonicalUrl, canonicalBase, versions, mirrors)}
  <script>try { if (localStorage.getItem('lumapane-fusion') === 'dark') document.documentElement.dataset.theme = 'dark'; } catch {}</script>
  <script id="lumapane-page-data" type="application/json">${escapeJsonScript(embeddedData)}</script>
${umamiScriptTag}  <script type="module" src="${entryScript}"></script>
</head>
<body class="${page === 'home' ? 'is-home' : 'is-subpage'}">
  ${renderHeader(locale, routes, page, githubRepo)}
  ${mainHtml}
  ${renderFooter(locale, routes, githubRepo)}
</body>
</html>
`;
}

function writeSeoManifests(canonicalBase, versions) {
  const routes = [
    { zh: '', en: 'en/' },
    { zh: 'download/', en: 'en/download/' },
    { zh: 'changelog/', en: 'en/changelog/' },
  ];
  const latestDate = versions?.releases?.[0]?.date;
  const lastmodTag =
    latestDate && /^\d{4}-\d{2}-\d{2}$/u.test(latestDate)
      ? `\n    <lastmod>${escapeHtml(latestDate)}</lastmod>`
      : '';

  const urlNodes = [];
  for (const pair of routes) {
    for (const loc of [pair.zh, pair.en]) {
      urlNodes.push(`  <url>
    <loc>${escapeHtml(canonicalBase + loc)}</loc>${lastmodTag}
    <xhtml:link rel="alternate" hreflang="zh-CN" href="${escapeHtml(canonicalBase + pair.zh)}"/>
    <xhtml:link rel="alternate" hreflang="en" href="${escapeHtml(canonicalBase + pair.en)}"/>
    <xhtml:link rel="alternate" hreflang="x-default" href="${escapeHtml(canonicalBase + pair.zh)}"/>
  </url>`);
    }
  }

  const sitemap = `<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9"
        xmlns:xhtml="http://www.w3.org/1999/xhtml">
${urlNodes.join('\n')}
</urlset>
`;

  const robots = `User-agent: *
Allow: /

Sitemap: ${canonicalBase}sitemap.xml
`;

  writeIfChanged(path.join(PUBLIC_DIR, 'sitemap.xml'), sitemap);
  writeIfChanged(path.join(PUBLIC_DIR, 'robots.txt'), robots);
}

export function renderWebsitePages() {
  const canonicalBase = resolveCanonicalBase();
  const { versions, mirrors, zhReleaseNotes } = syncDataFiles();
  const zhLocale = JSON.parse(fs.readFileSync(path.join(SRC_DIR, 'locales', 'zh-CN.json'), 'utf8'));
  const enLocale = JSON.parse(fs.readFileSync(path.join(SRC_DIR, 'locales', 'en-US.json'), 'utf8'));

  const targets = [
    { file: 'index.html', page: 'home', locale: zhLocale },
    { file: 'download/index.html', page: 'download', locale: zhLocale },
    { file: 'changelog/index.html', page: 'changelog', locale: zhLocale },
    { file: 'en/index.html', page: 'home', locale: enLocale },
    { file: 'en/download/index.html', page: 'download', locale: enLocale },
    { file: 'en/changelog/index.html', page: 'changelog', locale: enLocale },
  ];

  for (const target of targets) {
    const outPath = path.join(SRC_DIR, target.file);
    const html = buildDocument({
      page: target.page,
      locale: target.locale,
      versions,
      mirrors,
      zhReleaseNotes,
      canonicalBase,
    });
    writeIfChanged(outPath, html);
  }

  writeSeoManifests(canonicalBase, versions);
  return { count: targets.length, canonicalBase };
}

if (process.argv[1] && path.resolve(process.argv[1]) === path.resolve(fileURLToPath(import.meta.url))) {
  const info = renderWebsitePages();
  console.log(`[website] Rendered ${info.count} localized pages (canonical base: ${info.canonicalBase}).`);
}
