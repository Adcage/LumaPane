import { hydrateIcons, icon } from './icons.js';

export const $ = (selector, root = document) => root.querySelector(selector);
export const all = (selector, root = document) => [...root.querySelectorAll(selector)];
export const clamp = (n, low, high) => Math.min(high, Math.max(low, n));
export const pressed = (node, state) => node?.setAttribute('aria-pressed', String(state));

export function readPageData() {
  const el = document.getElementById('lumapane-page-data');
  if (!el) return {};
  try {
    return JSON.parse(el.textContent || '{}');
  } catch {
    return {};
  }
}

export const isDark = () => document.documentElement.dataset.theme === 'dark';

export function trackEvent(name, props = {}) {
  try {
    if (typeof window !== 'undefined' && window.umami && typeof window.umami.track === 'function') {
      window.umami.track(name, props);
    }
  } catch {
    /* 统计脚本未加载或被拦截时静默跳过 */
  }
}

export function initChrome(pageData, onThemeChange) {
  hydrateIcons(document);

  const themeBtn = $('#theme');
  const nav = pageData.nav || {};
  const applyTheme = (dark) => {
    document.documentElement.dataset.theme = dark ? 'dark' : 'light';
    if (themeBtn) {
      themeBtn.innerHTML = icon(dark ? 'Sun' : 'Moon');
      const label = dark ? (nav.themeToLight || 'Light') : (nav.themeToDark || 'Dark');
      themeBtn.title = label;
      themeBtn.setAttribute('aria-label', label);
    }
    if (onThemeChange) onThemeChange(dark);
  };

  applyTheme(isDark());
  if (themeBtn) {
    themeBtn.onclick = () => {
      applyTheme(!isDark());
      try {
        localStorage.setItem('lumapane-fusion', document.documentElement.dataset.theme);
      } catch {
        /* 隐私浏览模式下跳过本地持久化 */
      }
    };
  }

  const menu = $('.menu');
  const links = $('#links');
  const setMenu = (open) => {
    if (!links || !menu) return;
    links.classList.toggle('open', open);
    menu.setAttribute('aria-expanded', String(open));
  };

  document.addEventListener('click', (event) => {
    if (!menu || !links) return;
    setMenu(menu.contains(event.target) && !links.classList.contains('open'));
  });
  document.addEventListener('keydown', (event) => {
    if (event.key === 'Escape' && links?.classList.contains('open')) {
      setMenu(false);
      menu?.focus();
    }
  });

  const langToggle = $('.lang-toggle');
  if (langToggle) {
    langToggle.addEventListener('click', () => {
      try {
        localStorage.setItem('lumapane-lang', langToggle.dataset.targetLang || 'zh-CN');
      } catch {
        /* 跳过本地存储 */
      }
    });
  }

  const header = $('header');
  if (header && !document.body.classList.contains('is-home')) {
    header.classList.add('raised');
  }

  all('[data-track-github]').forEach((link) => {
    link.addEventListener('click', () => {
      trackEvent('github-click', {
        source: link.dataset.trackGithub || 'unknown',
        lang: pageData.lang || 'zh-CN',
      });
    });
  });

  return { applyTheme, setMenu };
}
