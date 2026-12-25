import { $, all, clamp, pressed } from './shared.js';
import { icon } from './icons.js';

export function initFilterStage(pageData) {
  const featuresCopy = pageData.features || {};
  const reduce = matchMedia('(prefers-reduced-motion: reduce)');
  const filters = ['paper', 'dark', 'mono', 'spot'];
  const intervals = [[-0.5, 0.5], [0.5, 1.5], [1.5, 2.5], [2.5, 3]];
  const guides = featuresCopy.guides || ['', '', '', ''];

  const reader = $('.reader');
  const baseSheet = $('.sheet', reader);
  const curtains = {};
  const frag = document.createDocumentFragment();
  for (const name of filters) {
    const wrap = document.createElement('div');
    wrap.className = 'curtain-layer';
    wrap.dataset.layer = name;
    wrap.setAttribute('aria-hidden', 'true');
    wrap.append(baseSheet.cloneNode(true));
    if (name === 'spot') {
      const veil = document.createElement('div');
      veil.className = 'spot-veil';
      wrap.append(veil);
    }
    frag.append(wrap);
    curtains[name] = wrap;
  }
  baseSheet.after(frag);

  const slides = all('.story-slide');
  const filterButtons = all('[data-filter]');
  const chapterTrack = $('.chapter-track');
  const chapterNum = $('#chapterNum');
  const compare = $('#compare');
  const original = $('#original');
  const guide = $('#guide');
  const lerp = (a, b, t) => a + (b - a) * t;
  const ease = (t) => t * t * (3 - 2 * t);

  let selected = -1;
  let renderedPos = 0;
  let dragOverride = null;
  let clickGlide = null;

  function cancelGlide() {
    if (!clickGlide) return;
    clickGlide.cancelled = true;
    clickGlide.anim.cancel();
    clickGlide = null;
  }

  function showOriginal(on) {
    reader.classList.toggle('original', on);
    pressed(original, on);
    original.innerHTML =
      icon(on ? 'RotateCcw' : 'Sun') +
      (on ? (featuresCopy.originalRestore || '恢复滤镜') : (featuresCopy.originalShow || '查看原色'));
    compare.hidden = on || selected === 3;
    guide.textContent = on
      ? (featuresCopy.originalActiveGuide || '')
      : guides[Math.max(0, selected)];
  }
  original.onclick = () => showOriginal(!reader.classList.contains('original'));

  function setSplit(value) {
    const rounded = String(Math.round(value));
    if (compare.value !== rounded) compare.value = rounded;
    reader.style.setProperty('--split', `${value.toFixed(2)}%`);
  }

  function computeWipes(t) {
    const wipes = intervals.map(([start, end]) => clamp((t - start) / (end - start), 0, 1) * 100);
    if (dragOverride) {
      const { index, pos, value } = dragOverride;
      const [start, end] = intervals[index];
      if (t <= start || t >= end) {
        dragOverride = null;
      } else if (Math.abs(t - pos) < 1e-4) {
        wipes[index] = value;
      } else if (t > pos) {
        wipes[index] = lerp(value, 100, (t - pos) / (end - pos));
      } else {
        wipes[index] = lerp(value, 0, (pos - t) / (pos - start));
      }
    }
    return wipes;
  }

  function setActiveChapter(index) {
    if (index === selected) return;
    selected = index;
    reader.dataset.effect = filters[index];
    chapterNum.textContent = `0${index + 1}`;
    filterButtons.forEach((button, i) => pressed(button, i === index));
    slides.forEach((slide, i) => slide.setAttribute('aria-hidden', String(i !== index)));
    showOriginal(false);
  }

  const header = $('header');
  const journey = $('.journey');
  const hero = $('.hero');
  const section = $('#features');
  const stage = $('.sticky-stage');
  const markerIds = ['features', 'lab', 'help'];
  const markerEls = markerIds.map((id) => document.getElementById(id));
  const navLinks = all('nav a[href^="#"]');
  const short = matchMedia('(max-height:590px), (max-width:850px) and (max-height:700px)');
  const continuous = () => !short.matches && !reduce.matches;

  function applyFilterProgress(t) {
    t = clamp(t, -0.5, filters.length - 1);
    renderedPos = t;
    const wipes = computeWipes(t);
    const activeIdx = t < 0.5 ? 0 : t < 1.5 ? 1 : t < 2.5 ? 2 : 3;
    const activeWipe = wipes[activeIdx];
    const isManualHold = Boolean(
      dragOverride && dragOverride.index === activeIdx && Math.abs(t - dragOverride.pos) < 1e-4,
    );

    for (let i = 0; i < filters.length; i += 1) {
      const layer = curtains[filters[i]];
      const w = wipes[i];
      layer.style.setProperty('--wipe', `${w.toFixed(2)}%`);
      layer.style.visibility = w > 0.01 ? 'visible' : 'hidden';
    }
    setSplit(activeWipe);

    const lineAlpha = isManualHold ? 1 : clamp(Math.min(activeWipe, 100 - activeWipe) / 2, 0, 1);
    const handleAlpha =
      activeIdx === 3 ? 0 : isManualHold ? 1 : clamp(Math.min(activeWipe, 100 - activeWipe) / 9, 0, 1);
    reader.style.setProperty('--line-opacity', lineAlpha.toFixed(4));
    reader.style.setProperty('--handle-opacity', handleAlpha.toFixed(4));

    const dialPos =
      ease(clamp((t - 0.38) / 0.24, 0, 1)) +
      ease(clamp((t - 1.38) / 0.24, 0, 1)) +
      ease(clamp((t - 2.38) / 0.24, 0, 1));
    chapterTrack.style.setProperty('--pos', dialPos.toFixed(4));

    slides.forEach((slide, i) => {
      const inAlpha = i === 0 ? 1 : ease(clamp((t - (i - 0.55)) / 0.16, 0, 1));
      const outProgress = i === 3 ? 0 : ease(clamp((t - (i + 0.39)) / 0.16, 0, 1));
      const alpha = Math.min(inAlpha, 1 - outProgress);
      const shift = (1 - inAlpha) * 20 - outProgress * 20;
      slide.style.setProperty('--alpha', alpha.toFixed(4));
      slide.style.setProperty('--shift', `${shift.toFixed(2)}px`);
      slide.style.visibility = alpha > 0.002 ? 'visible' : 'hidden';
    });

    const isContinuous = continuous();
    filterButtons.forEach((button, i) => {
      const p = i === activeIdx ? (isContinuous ? wipes[i] / 100 : 1) : 0;
      button.style.setProperty('--p', p.toFixed(4));
      button.style.setProperty('--origin', 'left');
    });
  }

  compare.oninput = () => {
    cancelGlide();
    const index = renderedPos < 0.5 ? 0 : renderedPos < 1.5 ? 1 : renderedPos < 2.5 ? 2 : 3;
    if (index === 3) return;
    dragOverride = { index, pos: renderedPos, value: compare.valueAsNumber };
    applyFilterProgress(renderedPos);
  };

  function selectFilter(index, animate = false) {
    const fromPos = renderedPos;
    cancelGlide();
    dragOverride = null;
    setActiveChapter(index);
    showOriginal(false);
    if (!animate || reduce.matches || Math.abs(fromPos - index) < 0.001) {
      applyFilterProgress(index);
      return;
    }
    const duration = 420;
    const anim = reader.animate([{ opacity: 1 }, { opacity: 1 }], { duration });
    const glide = { anim, cancelled: false, scrollY };
    clickGlide = glide;
    const step = () => {
      if (glide.cancelled) return;
      const raw = clamp((anim.currentTime ?? 0) / duration, 0, 1);
      const eased = 1 - Math.pow(1 - raw, 3);
      applyFilterProgress(lerp(fromPos, index, eased));
      if (raw < 1) requestAnimationFrame(step);
    };
    anim.onfinish = () => {
      if (glide.cancelled) return;
      clickGlide = null;
      applyFilterProgress(index);
    };
    requestAnimationFrame(step);
  }

  function sync() {
    const y = scrollY;
    const vh = innerHeight;
    const headerH = header.offsetHeight;
    const distance = section.getBoundingClientRect().top - headerH;
    const span = section.offsetHeight - stage.offsetHeight;
    const travelDist = Math.max(1, section.offsetTop - headerH);
    const markerTops = markerEls.map((el) => el.getBoundingClientRect().top);

    const motion = continuous() && span > 0;
    const enter = motion ? clamp(1 - distance / travelDist, 0, 1) : 1;
    const activeSpan = span * 0.88;
    const timeline = motion
      ? distance > 0
        ? -0.5 + clamp((enter - 0.45) / 0.55, 0, 1) * 0.5
        : clamp(-distance / activeSpan, 0, 1) * (filters.length - 1)
      : Math.max(0, selected);

    const filterActive = motion && enter > 0.48;
    const inactive = motion && !filterActive;
    const rem = 1 - enter;
    const rise = motion && distance > 0 ? rem * rem * 84 - distance : 0;
    const readerEnter = motion ? ease(clamp((enter - 0.12) / 0.88, 0, 1)) : 1;

    let current = null;
    for (let i = 0; i < markerIds.length; i += 1) {
      if (markerTops[i] <= vh * 0.42) current = markerIds[i];
    }

    header.classList.toggle('raised', y > 22);
    if (hero.inert !== filterActive) hero.inert = filterActive;
    if (stage.inert !== inactive) stage.inert = inactive;

    journey.style.setProperty('--enter', enter.toFixed(4));
    journey.style.setProperty('--hero-alpha', (1 - ease(clamp(enter / 0.5, 0, 1))).toFixed(4));
    journey.style.setProperty('--editor-alpha', (1 - ease(clamp((enter - 0.34) / 0.54, 0, 1))).toFixed(4));
    journey.style.setProperty('--filter-alpha', (motion ? ease(clamp((enter - 0.39) / 0.32, 0, 1)) : 1).toFixed(4));
    journey.style.setProperty('--reader-alpha', (motion ? ease(clamp((enter - 0.16) / 0.45, 0, 1)) : 1).toFixed(4));
    stage.style.setProperty('--rise', `${rise.toFixed(2)}px`);
    stage.style.setProperty('--reader-enter', readerEnter.toFixed(4));

    if (clickGlide && Math.abs(y - clickGlide.scrollY) > 2) cancelGlide();
    if (!clickGlide) {
      if (motion) {
        const activeIdx = timeline < 0.5 ? 0 : timeline < 1.5 ? 1 : timeline < 2.5 ? 2 : 3;
        setActiveChapter(activeIdx);
        applyFilterProgress(timeline);
      } else {
        applyFilterProgress(Math.max(0, selected));
      }
    }

    for (const link of navLinks) {
      const active = current !== null && link.hash === `#${current}`;
      if (active && !link.hasAttribute('aria-current')) link.setAttribute('aria-current', 'location');
      if (!active && link.hasAttribute('aria-current')) link.removeAttribute('aria-current');
    }
  }

  let scheduled = false;
  function schedule() {
    if (scheduled) return;
    scheduled = true;
    requestAnimationFrame(() => {
      sync();
      scheduled = false;
    });
  }

  filterButtons.forEach((button, index) => {
    button.onclick = () => {
      if (continuous()) {
        const top = scrollY + section.getBoundingClientRect().top - header.offsetHeight;
        const activeSpan = (section.offsetHeight - stage.offsetHeight) * 0.88;
        scrollTo({ top: top + (index * activeSpan) / (filters.length - 1), behavior: 'instant' });
      }
      selectFilter(index, true);
      sync();
    };
  });

  addEventListener('scroll', schedule, { passive: true });
  addEventListener('resize', schedule);
  reduce.addEventListener('change', schedule);
  short.addEventListener('change', schedule);
  selectFilter(0);
  sync();

  let lightX = 68;
  let lightY = 46;
  function light(px, py) {
    lightX = clamp(px, 0, 100);
    lightY = clamp(py, 0, 100);
    reader.style.setProperty('--x', `${lightX}%`);
    reader.style.setProperty('--y', `${lightY}%`);
  }

  reader.onpointerdown = reader.onpointermove = (event) => {
    if (reader.dataset.effect !== 'spot') return;
    const rect = reader.getBoundingClientRect();
    light((100 * (event.clientX - rect.left)) / rect.width, (100 * (event.clientY - rect.top)) / rect.height);
  };

  reader.onkeydown = (event) => {
    const delta = { ArrowLeft: [-5, 0], ArrowRight: [5, 0], ArrowUp: [0, -5], ArrowDown: [0, 5] }[event.key];
    if (reader.dataset.effect !== 'spot' || !delta) return;
    event.preventDefault();
    light(lightX + delta[0], lightY + delta[1]);
  };

  all('a[href^="#features"]').forEach((link) => {
    link.addEventListener('click', () => {
      selectFilter(0);
      showOriginal(false);
      requestAnimationFrame(sync);
    });
  });

  return { selectFilter, sync };
}
