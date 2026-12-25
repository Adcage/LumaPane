import { $, all, clamp, isDark, pressed } from './shared.js';
import { icon } from './icons.js';

export function initDesktopSim(pageData) {
  const heroCopy = pageData.hero || {};
  const labCopy = pageData.lab || {};
  const toolCopy = pageData.tools || {};
  const reduce = matchMedia('(prefers-reduced-motion: reduce)');
  const compact = matchMedia('(max-width: 850px)');

  function selectPhoto(index) {
    const image = $('.scenery');
    const buttons = all('.photos button');
    const option = buttons[index];
    if (!image || !option) return;
    image.src = $('img', option).src;
    image.alt = option.getAttribute('aria-label') || '';
    buttons.forEach((button) => pressed(button, button === option));
    if (!reduce.matches) {
      image.animate(
        [{ opacity: 0.65, transform: 'scale(1.03)' }, { opacity: 1, transform: 'none' }],
        { duration: 420 },
      );
    }
  }

  function syncThemeMedia(dark) {
    const movie = $('.film-view');
    const buttons = all('.photos button');
    const idx = dark ? 2 : 0;
    if (movie && buttons[idx]) {
      movie.src = $('img', buttons[idx]).src;
      movie.alt = dark
        ? (heroCopy.footageAltDark || 'Night mountain peaks')
        : (heroCopy.footageAltLight || 'Alpine lake');
    }
    selectPhoto(idx);
  }

  all('.photos button').forEach((button, index) => {
    button.onclick = () => selectPhoto(index);
  });

  function createDesktop(scene, video) {
    const find = (selector) => $(selector, scene);
    const frame = find('.floating');
    const handle = find('.handle');
    const pane = find('.pane');
    const toolbar = find('.tools');

    const toolBtn = (id, label, glyph) =>
      `<button type="button" data-tool="${id}" aria-label="${label}" aria-pressed="false">${icon(glyph)}</button>`;

    toolbar.innerHTML =
      toolBtn('pin', toolCopy.pin || '置顶', 'Pin') +
      (video ? '' : toolBtn('pass', toolCopy.pass || '鼠标穿透', 'MousePointer2')) +
      toolBtn('focus', toolCopy.focus || '聚光灯', 'Focus') +
      `<span class="divider"></span>${toolBtn('fade', toolCopy.fade || '半透明', 'Contrast')}<input type="range" min="15" max="100" aria-label="${toolCopy.opacityAria || '窗口不透明度'}"><output></output>`;

    const slider = find('input[type="range"]');
    const pin = find('[data-tool=pin]');
    const pass = find('[data-tool=pass]');
    const focus = find('[data-tool=focus]');
    const fade = find('[data-tool=fade]');
    let drag = null;
    let dx = 0;
    let dy = 0;

    const setHint = (text) => {
      if (!video) {
        const hintEl = $('#lab .hint span');
        if (hintEl) hintEl.textContent = text;
      }
    };

    function move(x, y) {
      const maxY = video && compact.matches ? toolbar.offsetTop : scene.clientHeight;
      dx = clamp(x, -frame.offsetLeft, scene.clientWidth - frame.offsetLeft - frame.offsetWidth);
      dy = clamp(y, -frame.offsetTop, maxY - frame.offsetTop - frame.offsetHeight);
      frame.style.setProperty('--dx', `${dx}px`);
      frame.style.setProperty('--dy', `${dy}px`);
    }

    function home() {
      dx = 0;
      dy = 0;
      frame.style.removeProperty('--dx');
      frame.style.removeProperty('--dy');
    }

    function dock() {
      if (video) {
        if (compact.matches) scene.append(toolbar);
        else frame.prepend(toolbar);
      }
      home();
    }

    dock();
    compact.addEventListener('change', dock);
    new ResizeObserver(home).observe(scene);

    function avoid() {
      const timeline = find('.timeline');
      if (!timeline) return;
      const overlap = pane.getBoundingClientRect().bottom - timeline.getBoundingClientRect().top;
      if (overlap > 0) move(dx, dy - overlap - 18);
    }

    function opacity(value) {
      slider.value = value;
      slider.style.setProperty('--fill', `${((value - 15) / 85) * 100}%`);
      find('output').textContent = `${value}%`;
      pane.style.opacity = value / 100;
      pressed(fade, value < 100);
    }

    function spotlight(on) {
      scene.classList.toggle('focus', on);
      pressed(focus, on);
      if (on) setPin(true);
    }

    function setPin(on) {
      scene.classList.toggle('pinned', on);
      pressed(pin, on);
      if (!on) spotlight(false);
    }

    function through(on) {
      if (!pass) return;
      scene.classList.toggle('ghost', on);
      pane.inert = on;
      pressed(pass, on);
      const passDemo = $('#pass-demo');
      if (passDemo) {
        pressed(passDemo, on);
        const span = $('span', passDemo);
        if (span) {
          span.textContent = on
            ? (labCopy.disableBtn || '关闭穿透')
            : (labCopy.enableBtn || '开启穿透');
        }
      }
      if (on) {
        const photos = find('.photos').getBoundingClientRect();
        const rect = pane.getBoundingClientRect();
        move(dx + photos.left - rect.left - 14, dy + photos.top - rect.top - 64);
        opacity(35);
        spotlight(false);
        setPin(true);
        setHint(labCopy.hintThrough || '');
      } else {
        home();
        opacity(100);
        setHint(labCopy.hintDefault || '');
      }
    }

    function reset() {
      home();
      through(false);
      spotlight(false);
      setPin(true);
      opacity(100);
    }

    pin.onclick = () => {
      if (scene.classList.contains('ghost')) through(false);
      setPin(!scene.classList.contains('pinned'));
      setHint(
        scene.classList.contains('pinned')
          ? (labCopy.hintPinned || '')
          : (labCopy.hintUnpinned || ''),
      );
    };

    if (pass) {
      pass.onclick = () => through(!scene.classList.contains('ghost'));
    }

    focus.onclick = () => {
      if (scene.classList.contains('ghost')) through(false);
      spotlight(!scene.classList.contains('focus'));
    };

    fade.onclick = () => opacity(slider.valueAsNumber === 100 ? 50 : 100);
    slider.oninput = () => opacity(slider.valueAsNumber);

    find('.back').onpointerdown = () => {
      if (!scene.classList.contains('pinned')) scene.classList.add('behind');
    };

    handle.onpointerdown = (event) => {
      if (!event.isPrimary || event.button !== 0) return;
      drag = { x: event.clientX - dx, y: event.clientY - dy };
      scene.classList.add('dragging');
      handle.setPointerCapture(event.pointerId);
    };

    handle.onpointermove = (event) => {
      if (drag && event.isPrimary) move(event.clientX - drag.x, event.clientY - drag.y);
    };

    const release = () => {
      scene.classList.remove('behind', 'dragging');
      if (drag && video) avoid();
      drag = null;
    };

    window.addEventListener('pointerup', release);
    window.addEventListener('pointercancel', release);
    window.addEventListener('blur', release);
    reset();

    return { reset, move, opacity, spotlight, avoid };
  }

  const travel = createDesktop($('#travel'), false);
  const cut = $('#cut');
  const editor = createDesktop(cut, true);

  $('#lab [data-reset]').onclick = () => {
    travel.reset();
    selectPhoto(isDark() ? 2 : 0);
    all('.note input').forEach((box) => {
      box.checked = box.defaultChecked;
    });
  };

  const motion = $('[data-motion]');
  if (motion) {
    motion.onclick = () => {
      const paused = $('.pip').classList.toggle('paused');
      motion.setAttribute(
        'aria-label',
        paused ? (heroCopy.pipPlayAria || 'Play') : (heroCopy.pipPauseAria || 'Pause'),
      );
      motion.innerHTML = icon(paused ? 'Play' : 'Pause');
    };
  }

  const wave = $('.wave');
  if (wave) {
    for (let i = 0; i < 155; i += 1) {
      const bar = document.createElement('b');
      bar.style.height = `${10 + Math.abs(Math.sin(i * 0.21) * Math.cos(i * 1.4)) * 80}%`;
      wave.append(bar);
    }
  }

  let replayTimers = [];
  function interrupt() {
    replayTimers.forEach(clearTimeout);
    replayTimers = [];
  }

  function demo(index, replay = true) {
    interrupt();
    editor.reset();
    const chapters = heroCopy.chapters || [];
    const hintText = chapters[index]?.hint;
    if (hintText) $('.hero .hint span').textContent = hintText;
    all('[data-chapter]').forEach((button, i) => pressed(button, index === i));
    cut.classList.toggle('active', index !== 0);

    if (index === 0 && replay && !reduce.matches) {
      replayTimers.push(setTimeout(() => editor.move(-cut.clientWidth * 0.2, cut.clientHeight), 60));
      replayTimers.push(setTimeout(editor.avoid, 800));
    } else if (index === 1) {
      editor.move(-cut.clientWidth * 0.24, -cut.clientWidth * 0.04);
      editor.opacity(48);
    } else if (index === 2) {
      editor.move(-cut.clientWidth * 0.12, 0);
      editor.spotlight(true);
    }
  }

  cut.addEventListener('pointerdown', interrupt, true);
  cut.addEventListener('keydown', interrupt, true);
  all('[data-chapter]').forEach((button, index) => {
    button.onclick = () => demo(index);
  });
  $('.hero [data-reset]').onclick = () => demo(0, false);
  $('#pass-demo').onclick = () => $('#travel [data-tool=pass]').click();

  syncThemeMedia(isDark());
  return { syncThemeMedia, interrupt };
}
