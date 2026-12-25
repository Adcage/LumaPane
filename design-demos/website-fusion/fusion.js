(() => {
  'use strict';
  const $ = (selector, root = document) => root.querySelector(selector);
  const all = (selector, root = document) => [...root.querySelectorAll(selector)];
  const clamp = (n, low, high) => Math.min(high, Math.max(low, n));
  const icon = name => name === 'Windows'
    ? '<svg aria-hidden="true" class="win" viewBox="0 0 20 20"><path d="M0 0H9V9H0ZM11 0H20V9H11ZM0 11H9V20H0ZM11 11H20V20H11Z"/></svg>'
    : `<svg aria-hidden="true" viewBox="0 0 24 24">${symbols[name]}</svg>`;
  const reduce = matchMedia('(prefers-reduced-motion: reduce)');
  const compact = matchMedia('(max-width: 850px)');
  const pressed = (node, state) => node.setAttribute('aria-pressed', String(state));
  all('[data-icon]').forEach(node => node.outerHTML = icon(node.dataset.icon));
  all('.caption').forEach(node => node.innerHTML = icon('Minus') + icon('Square') + icon('X'));

  const theme = $('#theme');
  function selectPhoto(index) {
    const image = $('.scenery');
    const option = all('.photos button')[index];
    image.src = $('img', option).src;
    image.alt = option.getAttribute('aria-label');
    all('.photos button').forEach(button => pressed(button, button === option));
    if (!reduce.matches) image.animate([{opacity:.65,transform:'scale(1.03)'},{opacity:1,transform:'none'}],{duration:420});
  }
  function colorScheme(dark) {
    document.documentElement.dataset.theme = dark ? 'dark' : 'light';
    theme.innerHTML = icon(dark ? 'Sun' : 'Moon');
    theme.title = dark ? '切换到浅色' : '切换到深色';
    theme.setAttribute('aria-label', theme.title);
    const movie = $('.film-view');
    movie.src = $('img',all('.photos button')[dark ? 2 : 0]).src;
    movie.alt = dark ? '星空下的雪山' : '群山环绕的湖面';
    selectPhoto(dark ? 2 : 0);
  }
  const isDark = () => document.documentElement.dataset.theme === 'dark';
  colorScheme(isDark());
  theme.onclick = () => {
    colorScheme(!isDark());
    try { localStorage.setItem('lumapane-fusion', document.documentElement.dataset.theme); }
    catch { /* 隐私浏览时仍允许本次切换。 */ }
  };
  all('.photos button').forEach((button, i) => button.onclick = () => selectPhoto(i));
  const menu = $('.menu');
  function setMenu(open) {
    $('#links').classList.toggle('open', open);
    menu.setAttribute('aria-expanded', String(open));
  }
  document.addEventListener('click', event => setMenu(menu.contains(event.target) && !$('#links').classList.contains('open')));
  document.addEventListener('keydown', event => {
    if (event.key === 'Escape' && $('#links').classList.contains('open')) {
      setMenu(false);
      menu.focus();
    }
  });

  // 两个桌面共享一套窗口坐标、工具栏和触控行为，所有状态均限于宿主场景。
  function desktop(scene, video) {
    const find = selector => $(selector, scene);
    const frame = find('.floating');
    const handle = find('.handle');
    const pane = find('.pane');
    const toolbar = find('.tools');
    const tool = (id, label, glyph) => `<button data-tool="${id}" aria-label="${label}" aria-pressed="false">${icon(glyph)}</button>`;
    toolbar.innerHTML = tool('pin','置顶','Pin') + (video ? '' : tool('pass','鼠标穿透','MousePointer2')) + tool('focus','聚光灯','Focus') +
      `<span class="divider"></span>${tool('fade','半透明','Contrast')}<input type="range" min="15" max="100" aria-label="窗口不透明度"><output></output>`;
    const slider = find('input[type="range"]');
    const pin = find('[data-tool=pin]');
    const pass = find('[data-tool=pass]');
    const focus = find('[data-tool=focus]');
    const fade = find('[data-tool=fade]');
    let drag = null;
    let dx = 0, dy = 0;
    const hint = text => { if (!video) $('#lab .hint span').textContent = text; };
    function move(x, y) {
      const maxY = video && compact.matches ? toolbar.offsetTop : scene.clientHeight;
      dx = clamp(x, -frame.offsetLeft, scene.clientWidth - frame.offsetLeft - frame.offsetWidth);
      dy = clamp(y, -frame.offsetTop, maxY - frame.offsetTop - frame.offsetHeight);
      frame.style.setProperty('--dx', `${dx}px`);
      frame.style.setProperty('--dy', `${dy}px`);
    }
    function home() {
      dx = dy = 0;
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
    compact.addEventListener('change',dock);
    new ResizeObserver(home).observe(scene);
    function avoid() {
      const overlap = pane.getBoundingClientRect().bottom - find('.timeline').getBoundingClientRect().top;
      if (overlap > 0) move(dx, dy - overlap - 18);
    }
    function opacity(value) {
      slider.value = value;
      slider.style.setProperty('--fill',`${(value-15)/85*100}%`);
      find('output').textContent = `${value}%`;
      pane.style.opacity = value / 100;
      pressed(fade,value < 100);
    }
    function spotlight(on) {
      scene.classList.toggle('focus',on);
      pressed(focus,on);
      if (on) setPin(true);
    }
    function setPin(on) {
      scene.classList.toggle('pinned',on);
      pressed(pin,on);
      if (!on) spotlight(false);
    }
    function through(on) {
      if (!pass) return;
      scene.classList.toggle('ghost', on);
      pane.inert = on;
      pressed(pass,on);
      pressed($('#pass-demo'),on);
      $('#pass-demo span').textContent = on ? '关闭穿透' : '开启穿透';
      if (on) {
        // 把笔记对准相册缩略图；工具栏始终独立在可穿透区域之外。
        const photos = find('.photos').getBoundingClientRect();
        const rect = pane.getBoundingClientRect();
        move(dx + photos.left - rect.left - 14, dy + photos.top - rect.top - 64);
        opacity(35);
        spotlight(false);
        setPin(true);
        hint('直接点笔记下方的小图换景，再点鼠标图标退出');
      } else {
        home();
        opacity(100);
        hint('拖动笔记，或在悬浮栏调整透明度');
      }
    }
    function reset() {
      home(); through(false); spotlight(false); setPin(true); opacity(100);
    }
    pin.onclick = () => {
      if (scene.classList.contains('ghost')) through(false);
      setPin(!scene.classList.contains('pinned'));
      hint(scene.classList.contains('pinned') ? '已置顶，拖动笔记试试看' : '按住相册，可以把它临时放到笔记前面');
    };
    if (pass) pass.onclick = () => through(!scene.classList.contains('ghost'));
    focus.onclick = () => {
      if (scene.classList.contains('ghost')) through(false);
      spotlight(!scene.classList.contains('focus'));
    };
    fade.onclick = () => opacity(slider.valueAsNumber === 100 ? 50 : 100);
    slider.oninput = () => opacity(slider.valueAsNumber);
    find('.back').onpointerdown = () => {
      if (!scene.classList.contains('pinned')) scene.classList.add('behind');
    };
    handle.onpointerdown = event => {
      if (!event.isPrimary || event.button !== 0) return;
      drag = {x:event.clientX-dx, y:event.clientY-dy};
      scene.classList.add('dragging');
      handle.setPointerCapture(event.pointerId);
    };
    handle.onpointermove = event => {
      if (drag && event.isPrimary) move(event.clientX-drag.x,event.clientY-drag.y);
    };
    function release() {
      scene.classList.remove('behind','dragging');
      if (drag && video) avoid();
      drag = null;
    }
    window.addEventListener('pointerup',release);
    window.addEventListener('pointercancel',release);
    window.addEventListener('blur',release);
    reset();
    return { reset, move, opacity, spotlight, avoid };
  }
  const travel = desktop($('#travel'),false);
  const cut = $('#cut');
  const editor = desktop(cut,true);
  $('#lab [data-reset]').onclick = () => {
    travel.reset(); selectPhoto(isDark() ? 2 : 0);
    all('.note input').forEach(box => box.checked = box.defaultChecked);
  };
  const motion = $('[data-motion]');
  motion.onclick = () => {
    const paused = $('.pip').classList.toggle('paused');
    motion.setAttribute('aria-label',paused ? '播放参考画面' : '暂停参考画面');
    motion.innerHTML = icon(paused ? 'Play' : 'Pause');
  };
  for (let i=0; i<155; i++) {
    const bar = document.createElement('b');
    bar.style.height = `${10+Math.abs(Math.sin(i*.21)*Math.cos(i*1.4))*80}%`;
    $('.wave').append(bar);
  }

  let replayTimers = [];
  function interrupt() {
    replayTimers.forEach(clearTimeout);
    replayTimers = [];
  }
  function demo(index, replay = true) {
    interrupt();
    editor.reset();
    const captions = ['拖动小窗到时间线上，再松手','拖动滑块，对照前后两层画面','拖动小窗，让焦点跟着画面走'];
    $('.hero .hint span').textContent = captions[index];
    all('[data-chapter]').forEach((button,i) => pressed(button,index === i));
    cut.classList.toggle('active',index !== 0);
    if (index === 0 && replay && !reduce.matches) {
      replayTimers.push(setTimeout(() => editor.move(-cut.clientWidth*.2,cut.clientHeight),60));
      replayTimers.push(setTimeout(editor.avoid,800));
    } else if (index === 1) {
      editor.move(-cut.clientWidth*.24,-cut.clientWidth*.04);
      editor.opacity(48);
    } else if (index === 2) {
      editor.move(-cut.clientWidth*.12,0);
      editor.spotlight(true);
    }
  }
  cut.addEventListener('pointerdown',interrupt,true);
  cut.addEventListener('keydown',interrupt,true);
  all('[data-chapter]').forEach((button,index) => button.onclick = () => demo(index));
  $('.hero [data-reset]').onclick = () => demo(0,false);
  $('#pass-demo').onclick = () => $('#travel [data-tool=pass]').click();

  const filters = ['paper','dark','mono','spot'];
  const intervals = [[-.5, .5], [.5, 1.5], [1.5, 2.5], [2.5, 3]];
  const guides = [
    '左右拖动分界线，对比纸感与原色',
    '左右拖动分界线，对比智能暗色与纸感',
    '左右拖动分界线，对比墨水与智能暗色',
    '移动指针、轻触或用方向键移动光圈'
  ];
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
  const ease = t => t * t * (3 - 2 * t);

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
    original.innerHTML = icon(on ? 'RotateCcw' : 'Sun') + (on ? '恢复滤镜' : '查看原色');
    compare.hidden = on || selected === 3;
    guide.textContent = on ? '正在显示未加滤镜的原始页面' : guides[Math.max(0, selected)];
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
  function applyFilterProgress(t) {
    t = clamp(t, -.5, filters.length - 1);
    renderedPos = t;
    const wipes = computeWipes(t);
    const activeIdx = t < .5 ? 0 : t < 1.5 ? 1 : t < 2.5 ? 2 : 3;
    const activeWipe = wipes[activeIdx];
    const isManualHold = Boolean(dragOverride && dragOverride.index === activeIdx && Math.abs(t - dragOverride.pos) < 1e-4);

    for (let i = 0; i < filters.length; i++) {
      const layer = curtains[filters[i]];
      const w = wipes[i];
      layer.style.setProperty('--wipe', `${w.toFixed(2)}%`);
      layer.style.visibility = w > .01 ? 'visible' : 'hidden';
    }
    setSplit(activeWipe);
    const lineAlpha = isManualHold ? 1 : clamp(Math.min(activeWipe, 100 - activeWipe) / 2, 0, 1);
    const handleAlpha = activeIdx === 3 ? 0 : isManualHold ? 1 : clamp(Math.min(activeWipe, 100 - activeWipe) / 9, 0, 1);
    reader.style.setProperty('--line-opacity', lineAlpha.toFixed(4));
    reader.style.setProperty('--handle-opacity', handleAlpha.toFixed(4));

    const dialPos =
      ease(clamp((t - .38) / .24, 0, 1)) +
      ease(clamp((t - 1.38) / .24, 0, 1)) +
      ease(clamp((t - 2.38) / .24, 0, 1));
    chapterTrack.style.setProperty('--pos', dialPos.toFixed(4));

    slides.forEach((slide, i) => {
      const inAlpha = i === 0 ? 1 : ease(clamp((t - (i - .55)) / .16, 0, 1));
      const outProgress = i === 3 ? 0 : ease(clamp((t - (i + .39)) / .16, 0, 1));
      const alpha = Math.min(inAlpha, 1 - outProgress);
      const shift = (1 - inAlpha) * 20 - outProgress * 20;
      slide.style.setProperty('--alpha', alpha.toFixed(4));
      slide.style.setProperty('--shift', `${shift.toFixed(2)}px`);
      slide.style.visibility = alpha > .002 ? 'visible' : 'hidden';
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
    const index = renderedPos < .5 ? 0 : renderedPos < 1.5 ? 1 : renderedPos < 2.5 ? 2 : 3;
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
    if (!animate || reduce.matches || Math.abs(fromPos - index) < .001) {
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

  const header = $('header');
  const journey = $('.journey');
  const hero = $('.hero');
  const section = $('#features');
  const stage = $('.sticky-stage');
  const markerIds = ['features','lab','help'];
  const markerEls = markerIds.map(id => document.getElementById(id));
  const navLinks = all('nav a');
  const short = matchMedia('(max-height:590px), (max-width:850px) and (max-height:700px)');
  function continuous() { return !short.matches && !reduce.matches; }
  function sync() {
    const home = !$('#home').hidden;
    const y = scrollY;
    if (!home) {
      header.classList.add('raised');
      return;
    }
    const vh = innerHeight;
    const headerH = header.offsetHeight;
    const distance = section.getBoundingClientRect().top - headerH;
    const span = section.offsetHeight - stage.offsetHeight;
    const travelDist = Math.max(1, section.offsetTop - headerH);
    const markerTops = markerEls.map(el => el.getBoundingClientRect().top);

    const motion = continuous() && span > 0;
    const enter = motion ? clamp(1 - distance / travelDist, 0, 1) : 1;
    // 统一时间轴 [-0.5, 3]：每层滤镜依次从左到右 0%→100% 完整扫过；尾部留 12% 停留区方便体验聚光灯。
    const activeSpan = span * .88;
    const timeline = motion
      ? (distance > 0
        ? -.5 + clamp((enter - .45) / .55, 0, 1) * .5
        : clamp(-distance / activeSpan, 0, 1) * (filters.length - 1))
      : Math.max(0, selected);
    const filterActive = motion && enter > .48;
    const inactive = motion && !filterActive;
    const rem = 1 - enter;
    // 以零末速度平滑落位到 sticky 顶部，避免卡顿或撞停。
    const rise = motion && distance > 0 ? rem * rem * 84 - distance : 0;
    const readerEnter = motion ? ease(clamp((enter - .12) / .88, 0, 1)) : 1;
    let current = null;
    for (let i = 0; i < markerIds.length; i++) {
      if (markerTops[i] <= vh * .42) current = markerIds[i];
    }

    header.classList.toggle('raised', y > 22);
    if (hero.inert !== filterActive) hero.inert = filterActive;
    if (stage.inert !== inactive) stage.inert = inactive;
    journey.style.setProperty('--enter', enter.toFixed(4));
    journey.style.setProperty('--hero-alpha', (1 - ease(clamp(enter / .50, 0, 1))).toFixed(4));
    journey.style.setProperty('--editor-alpha', (1 - ease(clamp((enter - .34) / .54, 0, 1))).toFixed(4));
    journey.style.setProperty('--filter-alpha', (motion ? ease(clamp((enter - .39) / .32, 0, 1)) : 1).toFixed(4));
    journey.style.setProperty('--reader-alpha', (motion ? ease(clamp((enter - .16) / .45, 0, 1)) : 1).toFixed(4));
    stage.style.setProperty('--rise', `${rise.toFixed(2)}px`);
    stage.style.setProperty('--reader-enter', readerEnter.toFixed(4));

    if (clickGlide && Math.abs(y - clickGlide.scrollY) > 2) cancelGlide();
    if (!clickGlide) {
      if (motion) {
        const activeIdx = timeline < .5 ? 0 : timeline < 1.5 ? 1 : timeline < 2.5 ? 2 : 3;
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
    requestAnimationFrame(() => { sync(); scheduled = false; });
  }
  filterButtons.forEach((button, index) => button.onclick = () => {
    if (continuous()) {
      const top = scrollY + section.getBoundingClientRect().top - header.offsetHeight;
      const activeSpan = (section.offsetHeight - stage.offsetHeight) * .88;
      scrollTo({ top: top + index * activeSpan / (filters.length - 1), behavior: 'instant' });
    }
    selectFilter(index, true);
    sync();
  });
  addEventListener('scroll', schedule, { passive: true });
  addEventListener('resize', schedule);
  reduce.addEventListener('change', schedule);
  short.addEventListener('change', schedule);
  selectFilter(0);
  let x = 68, y = 46;
  function light(px,py) {
    x = clamp(px,0,100); y = clamp(py,0,100);
    reader.style.setProperty('--x',`${x}%`);
    reader.style.setProperty('--y',`${y}%`);
  }
  reader.onpointerdown = reader.onpointermove = event => {
    if (reader.dataset.effect !== 'spot') return;
    const rect = reader.getBoundingClientRect();
    light(100*(event.clientX-rect.left)/rect.width,100*(event.clientY-rect.top)/rect.height);
  };
  reader.onkeydown = event => {
    const delta = {ArrowLeft:[-5,0],ArrowRight:[5,0],ArrowUp:[0,-5],ArrowDown:[0,5]}[event.key];
    if (reader.dataset.effect !== 'spot' || !delta) return;
    event.preventDefault();
    light(x+delta[0],y+delta[1]);
  };

  const packages = { installer:'LumaPane_0.1.0_x64-setup.exe', portable:'LumaPane_0.1.0_x64-portable.zip', msi:'LumaPane_0.1.0_x64_en-US.msi' };
  const copy = $('#copy');
  function choosePackage(button) {
    const file = packages[button.dataset.package];
    all('[data-package]').forEach(item => pressed(item,item === button));
    $('#pkg-title').textContent = $('strong',button).textContent;
    $('#file').textContent = file;
    $('#command').textContent = `Get-FileHash .\\${file} -Algorithm SHA256`;
    copy.textContent = '复制命令';
  }
  all('[data-package]').forEach(button => button.onclick = () => choosePackage(button));
  choosePackage($('[data-package]'));
  copy.onclick = async () => {
    try {
      await navigator.clipboard.writeText($('#command').textContent);
      copy.textContent = '已复制';
    } catch {
      const selection = getSelection();
      selection.selectAllChildren($('#command'));
      copy.textContent = '已选中，请手动复制';
    }
  };
  const dialog = $('dialog');
  $('#preview').onclick = () => {
    $('#summary').textContent = `${$('#pkg-title').textContent} · ${$('#channel').value}。`;
    dialog.showModal();
  };
  $('.close').onclick = () => dialog.close();
  dialog.onclick = event => {
    const rect = dialog.getBoundingClientRect();
    if (event.clientX < rect.left || event.clientX > rect.right || event.clientY < rect.top || event.clientY > rect.bottom) dialog.close();
  };

  const titles = { home:'窗口在前，专注不变',download:'下载中心',changes:'更新日志' };
  function route() {
    const hash = location.hash.slice(1);
    const page = ['download','changes'].includes(hash) ? hash : 'home';
    const target = ['features','lab','help'].includes(hash) ? hash : page;
    if (dialog.open) dialog.close();
    interrupt();
    setMenu(false);
    all('main').forEach(main => main.hidden = main.id !== page);
    all('nav a').forEach(link => {
      if (link.hash === `#${target}`) link.setAttribute('aria-current','location');
      else link.removeAttribute('aria-current');
    });
    document.title = `LumaPane · ${titles[page]}`;
    if (target === page) scrollTo(0,0);
    else document.getElementById(target).scrollIntoView({block:'start'});
    if (target === 'features') { selectFilter(0); showOriginal(false); }
    sync();
  }
  history.scrollRestoration = 'manual';
  addEventListener('hashchange',route);
  all('a[href^="#"]').forEach(link => link.addEventListener('click',event => {
    if (link.hash === location.hash) { event.preventDefault(); route(); }
  }));
  route();
})();
