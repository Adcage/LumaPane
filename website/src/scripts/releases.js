import { $, all, pressed, trackEvent } from './shared.js';

function formatBytes(bytes) {
  if (!Number.isFinite(bytes) || bytes <= 0) return '';
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(2)} MB`;
}

function defaultFileName(version, kind) {
  if (kind === 'portable') return `LumaPane_${version}_x64-portable.zip`;
  if (kind === 'msi') return `LumaPane_${version}_x64_en-US.msi`;
  return `LumaPane_${version}_x64-setup.exe`;
}

function appendInlineMarkdown(parent, text) {
  const tokenRe = /(\*\*[^*]+\*\*|`[^`]+`)/g;
  let lastIndex = 0;
  let match;
  while ((match = tokenRe.exec(text)) !== null) {
    if (match.index > lastIndex) {
      parent.append(document.createTextNode(text.slice(lastIndex, match.index)));
    }
    const token = match[0];
    if (token.startsWith('**')) {
      const strong = document.createElement('strong');
      strong.textContent = token.slice(2, -2);
      parent.append(strong);
    } else {
      const code = document.createElement('code');
      code.textContent = token.slice(1, -1);
      parent.append(code);
    }
    lastIndex = tokenRe.lastIndex;
  }
  if (lastIndex < text.length) {
    parent.append(document.createTextNode(text.slice(lastIndex)));
  }
}

export function renderMarkdownNotes(container, markdown) {
  container.replaceChildren();
  const lines = String(markdown || '').split(/\r?\n/u);
  let list = null;

  const flushList = () => {
    if (list) {
      container.append(list);
      list = null;
    }
  };

  for (const rawLine of lines) {
    const line = rawLine.trim();
    if (!line) {
      flushList();
      continue;
    }
    if (line.startsWith('### ')) {
      flushList();
      const h3 = document.createElement('h3');
      h3.textContent = line.slice(4).trim();
      container.append(h3);
    } else if (line.startsWith('## ')) {
      flushList();
      const h2 = document.createElement('h2');
      h2.textContent = line.slice(3).trim();
      container.append(h2);
    } else if (line.startsWith('- ') || line.startsWith('* ')) {
      if (!list) list = document.createElement('ul');
      const li = document.createElement('li');
      appendInlineMarkdown(li, line.slice(2).trim());
      list.append(li);
    } else {
      flushList();
      const p = document.createElement('p');
      appendInlineMarkdown(p, line);
      container.append(p);
    }
  }
  flushList();
}

export async function loadManifestData(pageData) {
  const prefix = pageData.dataPrefix || '.';
  let versions = pageData.versions || { latest: '0.1.0', releases: [] };
  let mirrors = pageData.mirrors || { githubRepo: 'Adcage/LumaPane', mirrors: [] };

  try {
    const [vRes, mRes] = await Promise.all([
      fetch(`${prefix}/data/versions.json`, { cache: 'no-cache' }),
      fetch(`${prefix}/data/mirrors.json`, { cache: 'no-cache' }),
    ]);
    if (vRes.ok) {
      const parsedV = await vRes.json();
      if (parsedV && Array.isArray(parsedV.releases) && parsedV.releases.length > 0) {
        versions = parsedV;
      }
    }
    if (mRes.ok) {
      const parsedM = await mRes.json();
      if (parsedM && Array.isArray(parsedM.mirrors) && parsedM.mirrors.length > 0) {
        mirrors = parsedM;
      }
    }
  } catch {
    /* 离线或受限环境下回退使用页面内嵌清单 */
  }

  return { versions, mirrors };
}

function createCustomSelect(selectEl, getOptionHint) {
  if (!selectEl) return { sync() {} };
  const shell = selectEl.closest('.select-shell') || selectEl.parentElement;
  if (!shell) return { sync() {} };

  selectEl.classList.add('native-select-hidden');
  selectEl.tabIndex = -1;
  selectEl.setAttribute('aria-hidden', 'true');

  const trigger = document.createElement('button');
  trigger.type = 'button';
  trigger.className = 'select-trigger';
  trigger.setAttribute('aria-haspopup', 'listbox');
  trigger.setAttribute('aria-expanded', 'false');
  const labelSpan = document.createElement('span');
  labelSpan.className = 'select-value';
  trigger.append(labelSpan);
  trigger.insertAdjacentHTML(
    'beforeend',
    '<svg class="select-chevron" aria-hidden="true" viewBox="0 0 24 24"><path d="m6 9 6 6 6-6"></path></svg>',
  );

  const menu = document.createElement('div');
  menu.className = 'select-menu';
  menu.setAttribute('role', 'listbox');
  menu.hidden = true;

  shell.append(trigger, menu);

  let isOpen = false;
  const setOpen = (next) => {
    isOpen = next;
    shell.classList.toggle('is-open', next);
    trigger.setAttribute('aria-expanded', String(next));
    menu.hidden = !next;
  };

  const choose = (value) => {
    if (selectEl.value !== value) {
      selectEl.value = value;
      if (typeof selectEl.onchange === 'function') {
        selectEl.onchange(new Event('change'));
      } else {
        selectEl.dispatchEvent(new Event('change', { bubbles: true }));
      }
    }
    sync();
    setOpen(false);
    trigger.focus();
  };

  const sync = () => {
    const opts = [...selectEl.options];
    const current = opts.find((o) => o.value === selectEl.value) || opts[0];
    labelSpan.textContent = current ? current.textContent : '';
    menu.replaceChildren();
    for (const opt of opts) {
      const selected = opt.value === selectEl.value;
      const item = document.createElement('button');
      item.type = 'button';
      item.className = 'select-option';
      item.setAttribute('role', 'option');
      item.setAttribute('aria-selected', String(selected));
      item.dataset.value = opt.value;

      const textCol = document.createElement('span');
      textCol.className = 'select-option-text';
      const title = document.createElement('strong');
      title.textContent = opt.textContent || opt.value;
      textCol.append(title);
      const hint = typeof getOptionHint === 'function' ? getOptionHint(opt.value) : '';
      if (hint) {
        const sub = document.createElement('small');
        sub.textContent = hint;
        textCol.append(sub);
      }
      item.append(textCol);
      item.insertAdjacentHTML(
        'beforeend',
        '<svg class="select-check" aria-hidden="true" viewBox="0 0 24 24"><path d="M20 6 9 17l-5-5"></path></svg>',
      );
      item.onclick = () => choose(opt.value);
      menu.append(item);
    }
  };

  trigger.onclick = (event) => {
    event.stopPropagation();
    setOpen(!isOpen);
  };

  trigger.onkeydown = (event) => {
    if (event.key === 'ArrowDown' || event.key === 'ArrowUp' || event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      if (!isOpen) {
        setOpen(true);
      } else {
        const opts = [...menu.querySelectorAll('.select-option')];
        const idx = opts.findIndex((el) => el.getAttribute('aria-selected') === 'true');
        const nextIdx =
          event.key === 'ArrowUp'
            ? (idx - 1 + opts.length) % opts.length
            : (idx + 1) % opts.length;
        opts[nextIdx]?.focus();
      }
    } else if (event.key === 'Escape' && isOpen) {
      event.preventDefault();
      setOpen(false);
    }
  };

  menu.onkeydown = (event) => {
    const opts = [...menu.querySelectorAll('.select-option')];
    const idx = opts.indexOf(document.activeElement);
    if (event.key === 'ArrowDown') {
      event.preventDefault();
      opts[(idx + 1) % opts.length]?.focus();
    } else if (event.key === 'ArrowUp') {
      event.preventDefault();
      opts[(idx - 1 + opts.length) % opts.length]?.focus();
    } else if (event.key === 'Escape') {
      event.preventDefault();
      setOpen(false);
      trigger.focus();
    }
  };

  document.addEventListener('click', (event) => {
    if (isOpen && !shell.contains(event.target)) setOpen(false);
  });

  sync();
  return { sync };
}

export function initHomeDirectDownload(pageData) {
  const buttons = all('[data-direct-download]');
  if (buttons.length === 0) return;

  const heroCopy = pageData.hero || {};
  const infoEl = $('#hero-dl-info');
  const downloadRoute = pageData.routes?.download || './download/';
  let latestMeta = null;
  let toastTimer = null;

  const showToast = (meta) => {
    if (!meta || !meta.ready) return;
    let toast = $('.dl-toast');
    if (!toast) {
      toast = document.createElement('div');
      toast.className = 'dl-toast';
      toast.setAttribute('role', 'status');
      toast.setAttribute('aria-live', 'polite');
      document.body.append(toast);
    }
    toast.replaceChildren();
    const msg = document.createElement('span');
    msg.textContent = (heroCopy.downloadToast || 'Downloading {file} (v{version})')
      .replace('{file}', meta.fileName)
      .replace('{version}', meta.version);
    const link = document.createElement('a');
    link.href = downloadRoute;
    link.textContent = heroCopy.downloadToastAction || 'Switch mirror';
    toast.append(msg, link);
    toast.classList.add('is-visible');
    if (toastTimer) clearTimeout(toastTimer);
    toastTimer = setTimeout(() => toast.classList.remove('is-visible'), 6500);
  };

  const applyManifest = ({ versions, mirrors }) => {
    const latest =
      (versions.releases || []).find((r) => r.version === versions.latest) ||
      versions.releases?.[0];
    const nsisAsset = (latest?.assets || []).find((a) => a.kind === 'nsis');
    const repo = mirrors.githubRepo || 'Adcage/LumaPane';
    const defaultMirror = mirrors.mirrors?.[0] || { template: '{url}' };

    if (latest && nsisAsset && nsisAsset.sha256) {
      const tag = latest.tag || `v${latest.version}`;
      const originUrl = `https://github.com/${repo}/releases/download/${tag}/${nsisAsset.name}`;
      const finalUrl = (defaultMirror.template || '{url}').replace('{url}', originUrl);
      const sizeText = formatBytes(nsisAsset.size);
      latestMeta = {
        ready: true,
        version: latest.version,
        fileName: nsisAsset.name,
        sizeText,
        channel: defaultMirror.id || 'direct',
        url: finalUrl,
      };
      buttons.forEach((btn) => {
        btn.href = finalUrl;
        btn.setAttribute('target', '_blank');
        btn.setAttribute('rel', 'noopener noreferrer');
      });
      if (infoEl) {
        infoEl.textContent = (heroCopy.directMeta || 'v{version} · {size}')
          .replace('{version}', latest.version)
          .replace('{size}', sizeText);
      }
    } else if (latest) {
      latestMeta = { ready: false, version: latest.version, fileName: defaultFileName(latest.version, 'nsis') };
      buttons.forEach((btn) => {
        btn.href = downloadRoute;
        btn.removeAttribute('target');
        btn.removeAttribute('rel');
      });
      if (infoEl) {
        infoEl.textContent = (heroCopy.directMetaFallback || 'v{version}').replace('{version}', latest.version);
      }
    }
  };

  buttons.forEach((btn) => {
    btn.addEventListener('click', () => {
      if (latestMeta?.ready) {
        trackEvent('download-click', {
          source: btn.id === 'endcap-download' ? 'home-endcap' : 'home-hero',
          version: latestMeta.version,
          package: 'nsis',
          channel: latestMeta.channel || 'direct',
          lang: pageData.lang || 'zh-CN',
        });
        showToast(latestMeta);
      }
    });
  });

  applyManifest({
    versions: pageData.versions || { latest: '0.1.0', releases: [] },
    mirrors: pageData.mirrors || { githubRepo: 'Adcage/LumaPane', mirrors: [] },
  });

  loadManifestData(pageData).then(applyManifest);
}

export function initDownloadPage(pageData) {
  const copyText = pageData.download || {};
  const localeKey = pageData.lang === 'en' ? 'en' : 'zh-CN';
  let manifest = {
    versions: pageData.versions || { latest: '0.1.0', releases: [] },
    mirrors: pageData.mirrors || { githubRepo: 'Adcage/LumaPane', mirrors: [] },
  };

  const versionSelect = $('#version-select');
  const channelSelect = $('#channel');
  const pkgButtons = all('[data-package]');
  const pkgTitle = $('#pkg-title');
  const pageMeta = $('#download-meta');
  const fileEl = $('#file');
  const fileSizeEl = $('#file-size');
  const versionBanner = $('#version-banner');
  const versionBannerText = $('#version-banner-text');
  const resetLatestBtn = $('#reset-latest-version');
  const statusEl = $('#download-status');
  const hashEl = $('#expected-sha256');
  const mirrorNoteEl = $('#mirror-note');
  const downloadBtn = $('#download-btn');
  const releasesLink = $('#releases-fallback');
  const commandEl = $('#command');
  const copyBtn = $('#copy');
  const dialog = $('dialog');
  const dialogTitle = $('#dialog-heading');
  const dialogSummary = $('#summary');
  const dialogBody = $('#dialog-body');
  const dialogLink = $('#dialog-link');

  const searchParams = new URLSearchParams(location.search);
  const queryVersion = searchParams.get('version');
  const queryPkg = searchParams.get('package');
  let userPickedVersion = Boolean(queryVersion);
  let selectedPkg = ['nsis', 'portable', 'msi'].includes(queryPkg) ? queryPkg : 'nsis';
  let selectedVersion = queryVersion || manifest.versions.latest || manifest.versions.releases[0]?.version || '0.1.0';
  let selectedMirrorId = manifest.mirrors.mirrors[0]?.id || 'direct';

  const getRelease = () =>
    manifest.versions.releases.find((r) => r.version === selectedVersion) ||
    manifest.versions.releases[0] || { version: '0.1.0', tag: 'v0.1.0', assets: [] };

  const getMirror = () =>
    manifest.mirrors.mirrors.find((m) => m.id === selectedMirrorId) ||
    manifest.mirrors.mirrors[0] || { id: 'direct', kind: 'direct', label: { 'zh-CN': 'GitHub', en: 'GitHub' }, template: '{url}' };

  const channelCustom = createCustomSelect(channelSelect, (id) => {
    const m = (manifest.mirrors.mirrors || []).find((item) => item.id === id);
    return m?.note?.[localeKey] || m?.note?.['zh-CN'] || '';
  });
  const versionCustom = createCustomSelect(versionSelect, (ver) => {
    const r = (manifest.versions.releases || []).find((item) => item.version === ver);
    return r?.date || '';
  });

  function populateSelects() {
    if (versionSelect) {
      const releases = manifest.versions.releases || [];
      if (!releases.some((r) => r.version === selectedVersion)) {
        selectedVersion = manifest.versions.latest || releases[0]?.version || '0.1.0';
      }
      versionSelect.replaceChildren();
      for (const rel of releases) {
        const opt = document.createElement('option');
        opt.value = rel.version;
        const isLatest = rel.version === manifest.versions.latest;
        opt.textContent = isLatest
          ? `v${rel.version} (${copyText.latestSuffix || 'Latest'})`
          : `v${rel.version}`;
        versionSelect.append(opt);
      }
      versionSelect.value = selectedVersion;
      versionCustom.sync();
    }

    if (channelSelect) {
      const list = manifest.mirrors.mirrors || [];
      if (!list.some((m) => m.id === selectedMirrorId)) {
        selectedMirrorId = list[0]?.id || 'direct';
      }
      channelSelect.replaceChildren();
      for (const m of list) {
        const opt = document.createElement('option');
        opt.value = m.id;
        opt.textContent = m.label?.[localeKey] || m.label?.['zh-CN'] || m.id;
        channelSelect.append(opt);
      }
      channelSelect.value = selectedMirrorId;
      channelCustom.sync();
    }
  }

  function render() {
    const release = getRelease();
    const mirror = getMirror();
    const repo = manifest.mirrors.githubRepo || 'Adcage/LumaPane';
    const asset = (release.assets || []).find((a) => a.kind === selectedPkg);
    const activeBtn = pkgButtons.find((btn) => btn.dataset.package === selectedPkg) || pkgButtons[0];

    pkgButtons.forEach((btn) => {
      pressed(btn, btn === activeBtn);
      const sizeSlot = $('[data-pkg-size]', btn);
      if (sizeSlot) {
        const matched = (release.assets || []).find((a) => a.kind === btn.dataset.package);
        sizeSlot.textContent = matched ? formatBytes(matched.size) : '';
      }
    });
    const titleLabel = activeBtn ? $('strong', activeBtn)?.textContent || '' : '';
    if (pkgTitle) pkgTitle.textContent = titleLabel;
    if (pageMeta) {
      pageMeta.textContent = (copyText.metaTemplate || 'Windows 10 / 11 · x64 · v{version}')
        .replace('{version}', release.version);
    }

    const latestVersion = manifest.versions.latest || manifest.versions.releases[0]?.version;
    if (versionBanner) {
      const isOlder = Boolean(latestVersion && release.version !== latestVersion);
      versionBanner.hidden = !isOlder;
      if (isOlder && versionBannerText) {
        versionBannerText.textContent = (copyText.olderVersionBanner || 'v{version}')
          .replace('{version}', release.version);
      }
    }

    const fileName = asset ? asset.name : defaultFileName(release.version, selectedPkg);
    if (fileEl) fileEl.textContent = fileName;
    if (fileSizeEl) {
      const sizeText = asset ? formatBytes(asset.size) : '';
      fileSizeEl.textContent = sizeText;
      fileSizeEl.hidden = !sizeText;
    }

    const releasesUrl = `https://github.com/${repo}/releases`;
    if (releasesLink) releasesLink.href = asset ? `${releasesUrl}/tag/${release.tag}` : releasesUrl;

    const channelLabel = mirror.label?.[localeKey] || mirror.label?.['zh-CN'] || mirror.id;
    const isDirect = mirror.kind === 'direct';
    if (mirrorNoteEl) {
      mirrorNoteEl.textContent = isDirect
        ? (copyText.directNotice || '')
        : (mirror.note?.[localeKey] || copyText.proxyNotice || '');
    }

    if (asset && asset.sha256) {
      const originUrl = `https://github.com/${repo}/releases/download/${release.tag}/${asset.name}`;
      const finalUrl = (mirror.template || '{url}').replace('{url}', originUrl);
      if (statusEl) {
        statusEl.textContent = (copyText.statusReady || '{size} · {channel}')
          .replace('{size}', formatBytes(asset.size))
          .replace('{channel}', channelLabel);
        statusEl.hidden = true;
      }
      if (hashEl) hashEl.textContent = asset.sha256;
      if (commandEl) {
        commandEl.textContent = `(Get-FileHash .\\${asset.name} -Algorithm SHA256).Hash -eq '${asset.sha256}'`;
      }
      if (downloadBtn) {
        downloadBtn.href = finalUrl;
        downloadBtn.setAttribute('target', '_blank');
        downloadBtn.setAttribute('rel', 'noopener noreferrer');
        downloadBtn.classList.remove('is-disabled');
        const btnLabel = $('span', downloadBtn);
        if (btnLabel) btnLabel.textContent = copyText.downloadNow || 'Download';
      }
    } else {
      if (statusEl) {
        statusEl.textContent = copyText.statusPending || '';
        statusEl.hidden = false;
      }
      if (hashEl) hashEl.textContent = copyText.hashPending || '';
      if (commandEl) {
        commandEl.textContent = `Get-FileHash .\\${fileName} -Algorithm SHA256`;
      }
      if (downloadBtn) {
        downloadBtn.href = '#pending-release';
        downloadBtn.removeAttribute('target');
        downloadBtn.removeAttribute('rel');
        downloadBtn.classList.add('is-disabled');
        const btnLabel = $('span', downloadBtn);
        if (btnLabel) btnLabel.textContent = copyText.goReleases || 'GitHub Releases';
      }
    }

    if (copyBtn) copyBtn.textContent = copyText.copyCmd || 'Copy';
  }

  pkgButtons.forEach((button) => {
    button.onclick = () => {
      selectedPkg = button.dataset.package || 'nsis';
      render();
    };
  });

  if (versionSelect) {
    versionSelect.onchange = () => {
      userPickedVersion = true;
      selectedVersion = versionSelect.value;
      versionCustom.sync();
      render();
    };
  }

  if (resetLatestBtn) {
    resetLatestBtn.onclick = () => {
      userPickedVersion = false;
      selectedVersion = manifest.versions.latest || manifest.versions.releases[0]?.version || '0.1.0';
      if (versionSelect) versionSelect.value = selectedVersion;
      versionCustom.sync();
      render();
    };
  }

  if (channelSelect) {
    channelSelect.onchange = () => {
      selectedMirrorId = channelSelect.value;
      channelCustom.sync();
      render();
    };
  }

  if (downloadBtn && dialog) {
    downloadBtn.onclick = (event) => {
      const release = getRelease();
      const asset = (release.assets || []).find((a) => a.kind === selectedPkg);
      const repo = manifest.mirrors.githubRepo || 'Adcage/LumaPane';
      if (!asset) {
        event.preventDefault();
        if (dialogTitle) dialogTitle.textContent = copyText.dialogPendingHeading || '';
        if (dialogSummary) dialogSummary.textContent = `${pkgTitle?.textContent || ''} · v${release.version}`;
        if (dialogBody) dialogBody.textContent = copyText.dialogPendingBody || '';
        if (dialogLink) {
          dialogLink.href = `https://github.com/${repo}/releases`;
          const linkText = $('span', dialogLink);
          if (linkText) linkText.textContent = copyText.dialogOpenReleases || 'GitHub Releases';
        }
        dialog.showModal();
        return;
      }
      trackEvent('download-click', {
        source: 'download-page',
        version: release.version,
        package: selectedPkg,
        channel: selectedMirrorId,
        lang: pageData.lang || 'zh-CN',
      });
    };
  }

  if (copyBtn && commandEl) {
    copyBtn.onclick = async () => {
      try {
        await navigator.clipboard.writeText(commandEl.textContent || '');
        copyBtn.textContent = copyText.copied || 'Copied';
      } catch {
        const selection = getSelection();
        selection?.selectAllChildren(commandEl);
        copyBtn.textContent = copyText.manualCopy || 'Selected';
      }
    };
  }

  if (dialog) {
    const closeBtn = $('.close', dialog);
    if (closeBtn) closeBtn.onclick = () => dialog.close();
    dialog.onclick = (event) => {
      const rect = dialog.getBoundingClientRect();
      if (
        event.clientX < rect.left ||
        event.clientX > rect.right ||
        event.clientY < rect.top ||
        event.clientY > rect.bottom
      ) {
        dialog.close();
      }
    };
  }

  populateSelects();
  render();

  loadManifestData(pageData).then((fresh) => {
    manifest = fresh;
    if (!userPickedVersion && fresh.versions?.latest) {
      selectedVersion = fresh.versions.latest;
    }
    populateSelects();
    render();
  });
}

export function initChangelogPage(pageData) {
  const copyText = pageData.changelog || {};
  const zhOverrides = pageData.zhReleaseNotes || {};
  const listRoot = $('#release-list');
  if (!listRoot) return;

  const formatDate = (isoDate) => {
    if (!isoDate) return '';
    const parsed = new Date(`${isoDate}T00:00:00Z`);
    if (Number.isNaN(parsed.getTime())) return isoDate;
    return new Intl.DateTimeFormat(copyText.dateLocale || 'en-US', {
      year: 'numeric',
      month: 'long',
      day: 'numeric',
      timeZone: 'UTC',
    }).format(parsed);
  };

  const renderReleases = (versions, mirrors) => {
    const releases = versions.releases || [];
    if (releases.length === 0) return;
    const downloadRoute = pageData.routes?.download || '../download/';
    const repo = mirrors?.githubRepo || pageData.mirrors?.githubRepo || 'Adcage/LumaPane';
    const kindOrder = ['nsis', 'portable', 'msi'];
    listRoot.replaceChildren();

    for (const rel of releases) {
      const article = document.createElement('article');
      article.className = 'release';
      article.id = `v-${rel.version}`;

      const metaCol = document.createElement('div');
      metaCol.className = 'release-meta';

      const verRow = document.createElement('div');
      verRow.className = 'release-version-row';
      const h2 = document.createElement('h2');
      h2.textContent = `v${rel.version}`;
      verRow.append(h2);

      if (rel.version === versions.latest) {
        const badge = document.createElement('span');
        badge.className = 'release-badge';
        badge.textContent = copyText.latestBadge || 'Latest';
        verRow.append(badge);
      }
      metaCol.append(verRow);

      if (rel.date) {
        const timeEl = document.createElement('time');
        timeEl.dateTime = rel.date;
        timeEl.textContent = formatDate(rel.date);
        metaCol.append(timeEl);
      }

      const linksBox = document.createElement('div');
      linksBox.className = 'release-links';

      const dlLink = document.createElement('a');
      dlLink.href = `${downloadRoute}?version=${encodeURIComponent(rel.version)}`;
      dlLink.textContent = (copyText.downloadVersion || 'Download v{version}').replace('{version}', rel.version);
      dlLink.insertAdjacentHTML(
        'beforeend',
        '<svg aria-hidden="true" viewBox="0 0 24 24"><path d="M5 12h14"></path><path d="m12 5 7 7-7 7"></path></svg>',
      );
      linksBox.append(dlLink);

      const tag = rel.tag || `v${rel.version}`;
      const ghLink = document.createElement('a');
      ghLink.className = 'release-gh-link';
      ghLink.href = `https://github.com/${repo}/releases/tag/${encodeURIComponent(tag)}`;
      ghLink.target = '_blank';
      ghLink.rel = 'noopener noreferrer';
      ghLink.textContent = copyText.viewOnGithub || 'GitHub Release';
      ghLink.insertAdjacentHTML(
        'beforeend',
        '<svg aria-hidden="true" viewBox="0 0 24 24"><path d="M7 7h10v10"></path><path d="M7 17 17 7"></path></svg>',
      );
      linksBox.append(ghLink);
      metaCol.append(linksBox);

      const sortedAssets = [...(rel.assets || [])].sort(
        (a, b) => kindOrder.indexOf(a.kind) - kindOrder.indexOf(b.kind),
      );
      if (sortedAssets.length > 0) {
        const assetsWrap = document.createElement('div');
        assetsWrap.className = 'release-assets';
        assetsWrap.setAttribute('aria-label', copyText.assetsHeading || 'Packages');
        for (const asset of sortedAssets) {
          const chip = document.createElement('a');
          chip.className = 'release-asset-chip';
          chip.href = `${downloadRoute}?version=${encodeURIComponent(rel.version)}&package=${encodeURIComponent(asset.kind)}`;
          const label = copyText.assetLabels?.[asset.kind] || asset.kind;
          const size = formatBytes(asset.size);
          chip.textContent = size ? `${label} · ${size}` : label;
          assetsWrap.append(chip);
        }
        metaCol.append(assetsWrap);
      }

      const notesCol = document.createElement('div');
      notesCol.className = 'notes';

      const zhData = pageData.lang !== 'en' ? zhOverrides[rel.version] : null;
      if (zhData?.notes) {
        renderMarkdownNotes(notesCol, zhData.notes);
      } else if (zhData) {
        const head = document.createElement('h2');
        head.textContent = zhData.headline;
        const summary = document.createElement('p');
        summary.textContent = zhData.summary;
        notesCol.append(head, summary);
        for (const sec of zhData.sections || []) {
          const sh = document.createElement('h3');
          sh.textContent = sec.title;
          const sp = document.createElement('p');
          sp.textContent = sec.body;
          notesCol.append(sh, sp);
        }
      } else {
        if (pageData.lang !== 'en' && copyText.fallbackHint) {
          const tip = document.createElement('p');
          tip.className = 'notes-fallback';
          tip.textContent = copyText.fallbackHint;
          const mdWrap = document.createElement('div');
          renderMarkdownNotes(mdWrap, rel.notes);
          notesCol.replaceChildren(tip, ...mdWrap.childNodes);
        } else {
          renderMarkdownNotes(notesCol, rel.notes);
        }
      }

      article.append(metaCol, notesCol);
      listRoot.append(article);
    }
  };

  loadManifestData(pageData).then(({ versions, mirrors }) => {
    renderReleases(versions, mirrors);
  });
}
