(() => {
  'use strict';
  const $ = selector => document.querySelector(selector);
  const all = selector => [...document.querySelectorAll(selector)];
  const theme = document.body.className;
  const studio = theme === 'studio';
  const paper = theme === 'paper';
  const scene = $('.scene');
  const floating = $('.floating');
  const pane = $('.pane');
  const themes = [
    ['fluent', 'index.html', 'A', '原生通透'],
    ['studio', 'studio.html', 'B', '沉浸工作台'],
    ['paper', 'paper.html', 'C', '极简阅读']
  ];
  const icon = name => name === 'Windows'
    ? '<svg aria-hidden="true" class="win" viewBox="0 0 20 20"><path d="M0 0H9V9H0ZM11 0H20V9H11ZM0 11H9V20H0ZM11 11H20V20H11Z"/></svg>'
    : `<svg aria-hidden="true" viewBox="0 0 24 24">${symbols[name]}</svg>`;
  const brand = '<img src="assets/logo.png" alt="">LumaPane';
  $('header').innerHTML = `<div class="wrap bar">
    <a class="brand" href="#">${brand}</a>
    <nav id="navigation"><a href="#experience">功能体验</a><button data-help>使用指南</button><button data-faq>常见问题</button></nav>
    <button class="nav-cta" data-download>${icon('Download')}下载</button>
    <button class="menu" aria-label="切换菜单" aria-controls="navigation" aria-expanded="false">${icon('Menu')}</button>
  </div>`;
  $('footer').innerHTML = `<div class="wrap"><span>LumaPane &nbsp; · &nbsp; Windows 窗口工具</span><div><button data-help>使用指南</button><button data-faq>常见问题</button><button data-download>下载</button></div></div>`;
  document.body.insertAdjacentHTML('beforeend', `<aside class="switch" aria-label="切换官网设计方案">${themes.map(([key, url, letter, title]) =>
    `<a href="${url}" ${theme === key ? 'aria-current="page"' : ''} title="${letter} · ${title}" aria-label="${letter} · ${title}">${letter}</a>`).join('')}</aside>
    <dialog class="dialog" aria-labelledby="heading"></dialog>`);
  $('.nav-cta').before($('.switch'));
  const menu = $('.menu');
  document.addEventListener('click', event => {
    const open = menu.contains(event.target) && !$('nav').classList.contains('open');
    $('nav').classList.toggle('open', open);
    menu.setAttribute('aria-expanded', String(open));
  });
  document.addEventListener('keydown', event => {
    if (event.key === 'Escape' && $('nav').classList.contains('open')) {
      menu.click();
      menu.focus();
    }
  });

  const guide = studio ? '按住参考画面的标题栏，把它拖到剪辑时间线上再松开。小窗会自动让位。也可以点下方的模式，看看聚光灯和半透明的效果。'
    : paper ? '拖动黑色工具栏上的滑块，调节笔记的不透明度。用照片左下角的箭头换图，或拖住笔记标题栏，换个位置。'
    : '拖动旅行笔记的标题栏，把它移到顺手的位置。试着勾选清单、点击左下角的小图换景，再用悬浮栏调节透明度。';
  const dialogs = {
    download: ['下载 LumaPane', '<p>适用于 Windows 10 和 Windows 11。</p><p>这是官网交互原型，暂未接入安装包。你可以直接在此页面体验窗口操作，无需安装。</p>'],
    help: ['上手试试', `<p>${guide}</p><p>图钉控制置顶。取消置顶后，按住后方窗口可将它临时移到前面。点「复位」恢复演示。</p>`],
    faq: ['常见问题', '<details open><summary>能对哪些窗口使用？</summary><p>LumaPane 面向 Windows 桌面窗口。管理员权限或受系统保护的窗口可能限制操作。</p></details><details><summary>会打断我正在输入的内容吗？</summary><p>桌面版的悬浮工具栏不抢输入焦点，操作后可以继续在原窗口输入。</p></details><details><summary>网页演示会修改我的桌面吗？</summary><p>不会。这里的窗口和效果都只在当前网页内模拟。</p></details>']
  };
  const dialog = $('.dialog');
  for (const [key, [title, body]] of Object.entries(dialogs)) {
    all(`[data-${key}]`).forEach(button => button.onclick = () => {
      stopTour();
      dialog.innerHTML = `<button class="close" aria-label="关闭">${icon('X')}</button><img src="assets/logo.png" alt=""><h2 id="heading">${title}</h2>${body}<button class="primary">返回体验</button>`;
      $('.dialog .primary').onclick = () => { dialog.close(); scene.scrollIntoView({block:'center'}); };
      $('.dialog .close').onclick = () => dialog.close();
      dialog.showModal();
    });
  }
  dialog.onclick = event => {
    const rect = dialog.getBoundingClientRect();
    if (event.clientX < rect.left || event.clientX > rect.right || event.clientY < rect.top || event.clientY > rect.bottom) dialog.close();
  };

  all('[data-icon]').forEach(node => node.outerHTML = icon(node.dataset.icon));
  all('.caption').forEach(node => node.innerHTML = icon('Minus') + icon('Square') + icon('X'));
  const tool = (id, title, image) => `<button data-tool="${id}" aria-label="${title}" aria-pressed="false">${icon(image)}</button>`;
  $('.tools').innerHTML = `${tool('pin', '置顶', 'Pin')}${tool('focus', '聚光灯', 'Focus')}<span class="divider"></span>${tool('fade', '半透明', 'Contrast')}<input type="range" aria-label="窗口不透明度" min="15" max="100"><output></output>`;
  const tools = $('.tools');
  const compact = matchMedia('(max-width: 850px)');
  function dockToolbar() {
    if (!studio) return;
    if (compact.matches) scene.append(tools);
    else floating.prepend(tools);
  }
  dockToolbar();
  compact.addEventListener('change',dockToolbar);
  const slider = $('.tools input');
  const baseOpacity = paper ? 82 : 100;
  const setPressed = (id, state) => $(`[data-tool="${id}"]`).setAttribute('aria-pressed',String(state));
  function setOpacity(value) {
    slider.value = value;
    slider.style.setProperty('--fill', `${(value-15)/85*100}%`);
    $('.tools output').textContent = `${value}%`;
    pane.style.opacity = value / 100;
    setPressed('fade', value < 100);
  }
  function setFocus(on) {
    scene.classList.toggle('focus',on);
    setPressed('focus',on);
    if (on) setPinned(true);
  }
  function setPinned(on) {
    scene.classList.toggle('pinned',on);
    setPressed('pin',on);
    if (!on) setFocus(false);
  }
  let offset = {x:0, y:0};
  const clamp = (n, low, high) => Math.max(low,Math.min(n,high));
  function move(x, y) {
    const left = floating.offsetLeft;
    const top = floating.offsetTop - (paper && getComputedStyle(floating).transform !== 'none' ? floating.offsetHeight/2 : 0);
    const limit = studio && compact.matches ? tools.offsetTop : scene.clientHeight;
    offset = {
      x:clamp(x, -left, scene.clientWidth - left - floating.offsetWidth),
      y:clamp(y, -top, limit - top - floating.offsetHeight)
    };
    floating.style.setProperty('--dx', `${offset.x}px`);
    floating.style.setProperty('--dy', `${offset.y}px`);
  }
  function home() {
    offset = {x:0,y:0};
    floating.style.removeProperty('--dx');
    floating.style.removeProperty('--dy');
  }
  const modeText = {avoid:'拖动参考画面到时间线上，再松手',focus:'突出参考画面，压暗后方的剪辑窗口',fade:'拖动工具栏滑块，透过小窗查看下层'};
  function mode(id) {
    all('[data-mode]').forEach(btn => btn.setAttribute('aria-pressed',String(btn.dataset.mode === id)));
    if (studio) $('.hint span').textContent = modeText[id];
  }
  function choose(id) {
    setFocus(id === 'focus');
    setOpacity(id === 'fade' ? 52 : baseOpacity);
    mode(id);
    home();
  }
  function reset() {
    stopTour();
    choose('avoid');
    setPinned(true);
    all('.note input').forEach(box => box.checked = box.defaultChecked);
    if (studio) setPaused(false);
    else showPhoto(0);
  }
  $('[data-reset]').onclick = reset;
  all('[data-mode]').forEach(btn => btn.onclick = () => {
    stopTour();
    choose(btn.dataset.mode);
    if (btn.dataset.mode === 'avoid') startTour();
  });
  $('[data-tool="pin"]').onclick = () => {
    setPinned(!scene.classList.contains('pinned'));
    mode(slider.valueAsNumber < 100 ? 'fade' : 'avoid');
  };
  $('[data-tool="focus"]').onclick = () => {
    setFocus(!scene.classList.contains('focus'));
    mode(scene.classList.contains('focus') ? 'focus' : slider.valueAsNumber < 100 ? 'fade' : 'avoid');
  };
  function fade(value) {
    setOpacity(value);
    setFocus(false);
    mode(value < 100 ? 'fade' : 'avoid');
  }
  $('[data-tool="fade"]').onclick = () => fade(slider.valueAsNumber < 100 ? 100 : 52);
  slider.oninput = () => fade(slider.valueAsNumber);
  $('.back').onpointerdown = () => {
    if (!scene.classList.contains('pinned')) scene.classList.add('behind');
  };
  const handle = $('.handle');
  let drag;
  handle.onpointerdown = event => {
    if (!event.isPrimary || event.button !== 0) return;
    drag = {x:event.clientX - offset.x,y:event.clientY - offset.y};
    scene.classList.add('dragging');
    handle.setPointerCapture(event.pointerId);
  };
  handle.onpointermove = event => {
    if (drag && event.isPrimary) move(event.clientX-drag.x,event.clientY-drag.y);
  };
  function avoidTimeline() {
    const bottom = pane.getBoundingClientRect().bottom;
    const edge = $('.timeline').getBoundingClientRect().top;
    if (bottom > edge) move(offset.x, offset.y - (bottom-edge) - 16);
  }
  function release() {
    scene.classList.remove('behind','dragging');
    if (drag && studio) avoidTimeline();
    drag = null;
  }
  window.addEventListener('pointerup',release);
  window.addEventListener('pointercancel',release);
  window.addEventListener('blur',release);
  window.addEventListener('resize',home);

  const photos = [['ocean','一片平静的深蓝色海面','Tides','潮汐'],['lake','山间碧绿的湖水','Drift','泛舟'],['huts','湖畔的木屋','Haven','栖居']];
  let photo = 0;
  function showPhoto(index) {
    photo = index;
    if (paper) {
      const [name,alt,title,caption] = photos[index];
      $('.gallery img').src = `assets/${name}.webp`;
      $('.gallery img').alt = alt;
      $('.edition strong').textContent = title;
      $('.edition span').textContent = `${caption}  /  水岸摄影集`;
      $('.pagination span').textContent = `0${index+1} / 03`;
    } else {
      all('.photos button').forEach((btn,i) => {
        btn.setAttribute('aria-pressed',String(i===index));
        if (i === index) {
          $('.album>img').src = btn.firstElementChild.src;
          $('.album>img').alt = btn.getAttribute('aria-label');
        }
      });
    }
  }
  all('.photos button').forEach((btn,index) => btn.onclick = () => showPhoto(index));
  all('[data-step]').forEach(btn => btn.onclick = () => showPhoto((photo+Number(btn.dataset.step)+photos.length)%photos.length));
  function setPaused(paused) {
    pane.classList.toggle('paused',paused);
    $('[data-motion]').setAttribute('aria-label',paused ? '播放参考画面' : '暂停参考画面');
    $('[data-motion]').innerHTML = icon(paused ? 'Play' : 'Pause');
  }
  if (studio) {
    $('[data-motion]').onclick = () => setPaused(!pane.classList.contains('paused'));
    for (let n=0;n<155;n++) {
      const bar = document.createElement('b');
      bar.style.height = `${10+Math.abs(Math.sin(n*.21)*Math.cos(n*1.4))*80}%`;
      $('.wave').append(bar);
    }
  }

  const tour = $('[data-tour]');
  const label = tour.innerHTML;
  let timers = [];
  function stopTour() {
    if (!timers.length) return;
    timers.forEach(clearTimeout);
    timers = [];
    scene.classList.remove('playing');
    tour.innerHTML = label;
  }
  function startTour() {
    reset();
    scene.scrollIntoView({block:'center'});
    scene.classList.add('playing');
    tour.innerHTML = icon('Pause') + '停止演示';
    const steps = studio ? [
      () => move(-scene.clientWidth*.18, scene.clientHeight),
      avoidTimeline,
      () => move(-scene.clientWidth*.44, -scene.clientHeight),
      home
    ] : paper ? [() => fade(100),() => fade(36),() => fade(64),() => fade(baseOpacity)] : [
      () => move(-scene.clientWidth*.23,0), () => fade(46),
      () => { fade(100); setFocus(true); }, () => choose('avoid')
    ];
    timers = [...steps,stopTour].map((step,i) => setTimeout(step, 550+i*1250));
  }
  tour.onclick = () => timers.length ? reset() : startTour();
  scene.addEventListener('pointerdown',stopTour,true);
  scene.addEventListener('keydown',stopTour,true);
  reset();
})();
