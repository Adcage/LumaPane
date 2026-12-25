(() => {
  "use strict";

  const I18N = {
    zh: {
      navHome: "首页",
      navFeatures: "核心功能",
      navChangelog: "更新日志",
      navDownload: "下载中心",
      navCta: "免费下载",
      dd1t: "置顶与无抢焦点工具栏",
      dd1d: "任意窗口保持最前，顶边居中或融合标题栏呼出胶囊栏",
      dd2t: "无级透明度与鼠标穿透",
      dd2d: "3%–100% 透明调节，悬停渐显与隔窗点击底层内容",
      dd3t: "GPU 护眼滤镜与聚光灯",
      dd3d: "D3D11 智能暗黑、Paper 纸感与阅读聚焦光柱",
      dd4t: "WGC 画中画、裁剪与避让",
      dd4d: "高帧率迷你悬浮窗，靠近正文内容自动避让滑移",
      heroTag: "v0.1.0 · 免费 · 约 16 MB 极轻常驻内核",
      heroTitle: "让你需要的窗口，稳稳停在眼前。",
      heroLead: "为 Windows 打造的轻量窗口效率工具。随手置顶、半透穿透、截取画中画与护眼阅读——不抢焦点，不驻留后台浏览器，断电强退也绝不残留僵尸窗。",
      heroDlBtn: "免费下载 Windows 版",
      heroCopyLink: "复制中转下载直链",
      trust1: "开源透明 · SHA-256 校验",
      trust2: "0 后台 WebView2 常驻",
      trust3: "支持 Windows 10 & 11",
      tryItHint: "试试看：按住标题栏拖动窗口，或把鼠标移到窗口顶边点击小按钮",
      resetWins: "重置窗口位置",
      winATitle: "每日待办 — 底层窗口",
      winAHeading: "开启上方白窗的「鼠标穿透」直接点我：",
      chk1: "审阅 LumaPane v0.1.0 发布日志",
      chk2: "验证置顶边框不遮挡全屏应用",
      chk3: "拖拽测试 PiP 避让文字区域",
      chk4: "运行 SHA-256 校验文件完整性",
      winBTitle: "项目文档.docx — 置顶中",
      winBHeading: "悬浮工具栏直接控制当前窗口",
      winBP: "移动鼠标到本窗顶边，可实时切换置顶光框、透明度、穿透或护眼纸感。",
      c1Title: "一眼护眼，图文依然清晰",
      c1Desc: "60fps D3D11 单 Pass 着色器把刺眼白底转为温润 Paper 纸感或智能暗黑，自动保护网页图片不反色；需要专注阅读时可一键打开聚光灯。",
      shNormal: "原色画面",
      shDark: "智能暗黑",
      shPaper: "Paper 纸感",
      shMono: "黑白墨水",
      shSpot: "聚光灯",
      autoStatus: "自动演示中 · 点击工具即可切换",
      eyeDocH: "夜间读写长文档的正确姿势",
      eyeDocP1: "普通反色软件会把插图、头像和图表一起变成鬼片负片。LumaPane 在像素着色器内区分页面白底与彩色内容，确保阅读柔和且配图自然。",
      eyeDocP2: "拖动鼠标可体验聚光灯模式下，四周环境柔暗降噪的专注效果。",
      c2Title: "画中画迷你悬窗，还会自己让位",
      c2Desc: "用 WGC/DWM 高帧率把视频、终端或监控看板缩成角落迷你窗，还支持磁吸局部裁剪；靠近正文文字时，自动寻找屏幕留白位置滑移避让。",
      pipBoardTitle: "PiP 自动避让演示区",
      pipBoardSub: "拖着右下角小窗碰到左上角黄色区域再松手试试",
      pipObsTxt: "文档密集正文区：小窗遮挡这里时会自动避让滑走。",
      learnMore: "查看该功能详细介绍",
      allTitle: "不止这些，LumaPane 把窗口掌控交还给你",
      allSub: "点击下方任意真实 Windows 桌面验收卡片，查看该能力的详细说明与参数。",
      f1t: "Direct2D 圆角高亮边框",
      f1d: "紧贴系统窗口扩展外框绘制，最大化时自动智能退让。",
      f2t: "按需销毁的云母设置中心",
      f2d: "日常常驻 ~16 MB；关闭设置页立即销毁 WebView2 进程。",
      f3t: "WAL 崩溃安全恢复账本",
      f3d: "改任何外置窗口前先写恢复日志，意外崩溃重启自动还原。",
      backHome: "返回首页",
      chgTitle: "版本历程与更新日志",
      chgSub: "与仓库 CHANGELOG.md 及发版流水线产出的 versions.json 完全同步。",
      dlTitle: "下载 LumaPane (Windows x64)",
      dlSub: "所有二进制分发包均托管于 GitHub Release，网页端不消耗任何自建流量。",
      mirrorTitle: "选择 GitHub 下载加速通道",
      mirrorSub: "支持多个国内中转加速节点与官方直链，随时切换：",
      dlNote: "安装包由 GitHub Actions Windows Runner 自动编译打包，提供一致的 SHA-256 指纹。",
      dlCmdTitle: "PowerShell 完整性核验命令",
      footerTxt: "开源、轻量、永不强占焦点的 Windows 窗口工具"
    },
    en: {
      navHome: "Home",
      navFeatures: "Features",
      navChangelog: "Changelog",
      navDownload: "Download",
      navCta: "Free Download",
      dd1t: "Always on Top & Hover Toolbar",
      dd1d: "Keep key windows visible with a zero-focus top edge toolbar",
      dd2t: "Stepless Opacity & Click-Through",
      dd2d: "3%-100% transparency with hover restore and window piercing",
      dd3t: "GPU Eye-Care & Spotlight",
      dd3d: "D3D11 Smart Dark, Paper Tint, and focus reading mask",
      dd4t: "WGC PiP, Crop & Auto-Move",
      dd4d: "High-FPS mini window that politely glides away from text",
      heroTag: "v0.1.0 · Free · ~16 MB Native Win32 Core",
      heroTitle: "Keep the windows you need in view while you work.",
      heroLead: "A lightweight Windows utility built in native Rust. Pin, dim, click through, float PiP, and apply GPU eye-care shaders—with zero focus theft and zero idle WebView2 memory.",
      heroDlBtn: "Download Free for Windows",
      heroCopyLink: "Copy Mirror Link",
      trust1: "Open Source · SHA-256 Verified",
      trust2: "0 Idle WebView2 Processes",
      trust3: "Windows 10 & 11 (x64)",
      tryItHint: "Try it: Drag the windows around or hover the top edge toolbar icons",
      resetWins: "Reset Layout",
      winATitle: "Daily Checklist — Background",
      winAHeading: "Enable Click-Through on the front window to check items here:",
      chk1: "Review LumaPane v0.1.0 changelog",
      chk2: "Verify topmost frame yields when maximized",
      chk3: "Drag PiP into dense text to test Auto-Move",
      chk4: "Verify SHA-256 after proxy download",
      winBTitle: "DesignBrief.docx — Pinned",
      winBHeading: "Hover Top Edge Toolbar Controls",
      winBP: "Use the floating toolbar at the top of this window to toggle pin, opacity, click-through, Paper tint, or dark shader.",
      c1Title: "Gentle on your eyes. Crisp on every photo.",
      c1Desc: "60fps D3D11 shaders convert glaring white documents into warm Paper tint or Smart Dark mode while keeping embedded photos natural.",
      shNormal: "Original",
      shDark: "Smart Dark",
      shPaper: "Paper Tint",
      shMono: "Monochrome",
      shSpot: "Spotlight",
      autoStatus: "Auto-demo · Click any tool to inspect",
      eyeDocH: "Built for long late-night reading & coding",
      eyeDocP1: "Naive inversion breaks illustrations and photos. LumaPane separates glare from imagery directly in pixel shaders.",
      eyeDocP2: "Select Spotlight and move your cursor across this card to preview soft distraction dimming.",
      c2Title: "Picture-in-Picture that dodges your work.",
      c2Desc: "Shrink terminals, videos, or dashboards via WGC/DWM, crop magnetically to any region, and let Auto-Move glide out of the way of dense text.",
      pipBoardTitle: "PiP Auto-Move Sandbox",
      pipBoardSub: "Drag the PiP window onto the yellow zone and release",
      pipObsTxt: "Dense Text Obstacle: Drop the mini PiP here to see Auto-Move glide to whitespace.",
      learnMore: "More about this feature",
      allTitle: "Everything LumaPane does",
      allSub: "Verified on real Windows 11 desktops. Click any card to inspect specs and details.",
      f1t: "Direct2D Rounded Border",
      f1d: "Snaps tightly around DWM frame shadows and yields cleanly when maximized.",
      f2t: "On-Demand Mica Settings UI",
      f2d: "~16 MB idle Win32 core; destroys WebView2 immediately on close.",
      f3t: "Crash-Safe WAL Recovery Ledger",
      f3d: "Records original window styles before any change so crashes never leave zombie windows.",
      backHome: "Back to Home",
      chgTitle: "Changelog & Release History",
      chgSub: "Synced directly with CHANGELOG.md and release versions.json metadata.",
      dlTitle: "Download LumaPane (Windows x64)",
      dlSub: "Binaries hosted on GitHub Releases with zero origin bandwidth cost; switch proxy mirrors anytime.",
      mirrorTitle: "Select GitHub Proxy Mirror",
      mirrorSub: "Choose an acceleration mirror or direct GitHub download:",
      dlNote: "Built cleanly on GitHub Actions Windows runners with deterministic SHA-256 checksums.",
      dlCmdTitle: "PowerShell Integrity Verification",
      footerTxt: "Lightweight, crash-safe Windows desktop utility"
    }
  };

  const FEATURE_PAGES = {
    topmost: {
      img: "./assets/03-topmost-border-overlay.png",
      zhTitle: "窗口置顶与无抢焦点悬浮工具栏",
      enTitle: "Always on Top & Zero-Focus Hover Toolbar",
      zhSub: "无需记住复杂热键，鼠标轻触窗口顶部即可呼出精致胶囊工具栏，并在置顶时渲染贴合圆角的高亮提示边框。",
      enSub: "Pin any window smoothly without stealing foreground focus, framed by a subtle Direct2D rounded border.",
      specs: [
        ["原生圆角描边 / D2D Highlight", "依据 DWM 扩展外框精确定位绘制，支持自定义边框色与粗细。", "Renders strictly along DWM extended frame bounds with custom color & thickness."],
        ["最大化智能退让 / Maximized Smart-Yield", "当受管窗口最大化或全屏看视频时自动暂停顶层压盖，避免遮挡。", "Automatically suspends topmost forcing when the pinned window maximizes or enters fullscreen."],
        ["零焦点抢占 / WS_EX_NOACTIVATE", "点按钮或拖动滑块时，前台打字、快捷键与全屏游戏毫无中断。", "All toolbar and indicator windows enforce WS_EX_NOACTIVATE + MA_NOACTIVATE."]
      ]
    },
    opacity: {
      img: "./assets/01-settings-on-demand-webview2.png",
      zhTitle: "无级透明度调节与跨窗鼠标穿透",
      enTitle: "Stepless Opacity & Click-Through",
      zhSub: "自由把参考窗口调成半透明垫在工作区上方，并可打开鼠标穿透直接在底层应用内打字与点击。",
      enSub: "Dial opacity down to 3% with automatic hover fade-in, or enable click-through to work straight behind a pinned window.",
      specs: [
        ["悬停自动渐显 / Hover Opacity Fade", "鼠标移入半透明窗口时自动在 16ms 动画内平缓恢复清晰不透明。", "Smoothly fades window back to full opacity when hovered (exempting click-through windows)."],
        ["安全兜底与清场热键 / Safe Macro", "自带 3% 安全下限与全局一键重置热键，避免透明窗口操作失误找不到。", "Includes a 3% safety floor plus a global clear macro to instantly restore all windows."],
        ["极轻后台内存 / 15.98 MB Idle", "关闭设置中心即执行 WebView2 destroy()，日常仅保留 Win32 内核。", "Settings UI frees WebView2 completely on close so idle memory stays near ~16 MB."]
      ]
    },
    eyecare: {
      img: "./assets/09b-paper-eink-shader.png",
      zhTitle: "GPU 复合护眼滤镜、真·亚克力与聚光灯",
      enTitle: "GPU Eye-Care Shaders, True Acrylic & Spotlight",
      zhSub: "告别夜间阅读的刺眼白光——60fps D3D11 着色器精准识别白底文字并保护彩图原色，还能叠加圆形阅读聚光灯。",
      enSub: "60fps D3D11 shaders convert glaring pages into Paper Tint or Smart Dark without distorting photos, paired with Focus Spotlight.",
      specs: [
        ["图片原色保护 / Smart Dark", "单 Pass HLSL 算法区分高亮度背景与摄影图片，避免粗暴反色。", "Single-pass HLSL distinguishes bright glare from photography so visuals stay natural."],
        ["双层真·亚克力 / True Acrylic", "通过 DWM 合成真实背景模糊透光效果，文字锐利不糊。", "Dual-layer DWM backdrop composition keeps foreground typography razor sharp."],
        ["阅读聚光灯 / Focus Spotlight", "支持圆形高亮与阅读标尺两种模式，非活动区自动柔暗降噪。", "Supports both circular focus beam and reading ruler with automatic inactive dimming."]
      ]
    },
    pip: {
      img: "./assets/08-pip-cropped-window.png",
      zhTitle: "WGC 画中画、磁吸裁剪与自动避让",
      enTitle: "WGC PiP, Magnetic Crop & Auto-Move",
      zhSub: "只保留网页视频、编译日志或行情面板的精华区域，缩放成高帧率迷你浮窗并能在遮挡文字时主动躲开。",
      enSub: "Crop any region into a smooth WGC/DWM thumbnail window with inverse-transform interaction and obstacle avoidance.",
      specs: [
        ["边缘磁吸裁剪 / Magnetic Region Crop", "拖拽框选目标区块即可生成独立局部小窗。", "Snap cleanly around regions of interest to hide noisy sidebars and toolbars."],
        ["跨窗逆变换操作 / Interact Mode", "无需还原大窗，可直接穿透点击或滚动画中画内的原窗口按钮。", "Click or scroll directly inside the scaled PiP view via inverse coordinate mapping."],
        ["屏幕内容采样避让 / Auto-Move", "轻量检测画面文字密度区域，自动寻找留白角落平缓滑移让位。", "Samples underlying screen density cleanly and slides to open whitespace away from text."]
      ]
    }
  };

  const VERSIONS = {
    tag: "v0.1.0",
    date: "2026-12-25",
    notes: [
      ["Architecture", "零 WebView2 常驻底座", "Rust Win32 后台仅约 16 MB 内存；设置窗关闭即销毁。", "Zero-WebView2 Daemon", "~16 MB Win32 core; destroys WebView2 on close."],
      ["Core", "置顶边框、透明与穿透", "D2D 圆角光框、最大化退让与 3%–100% 悬停渐显。", "Topmost & Opacity", "D2D border, maximized smart yield, and hover fade."],
      ["Overlay", "双模式无抢焦点工具栏与锚点", "WS_EX_NOACTIVATE 胶囊与 Z-Order 分级桌面锚点。", "Toolbar & Anchors", "Dual-mode zero-focus toolbar and tiered edge anchors."],
      ["GPU", "D3D11 护眼滤镜、聚光灯与 PiP", "智能暗黑（图片保护）、Paper 纸感、真亚克力及自动避让。", "Shaders & PiP", "Smart Dark, Paper Tint, True Acrylic, and Auto-Move."]
    ],
    assets: [
      { id: "nsis", zh: "标准安装版（推荐）", en: "Windows Setup (Recommended)", name: "LumaPane_0.1.0_x64-setup.exe", size: "2.95 MB", sha: "8542fdbc4484f253e042f0a5b0fe4995b109c540bba24a57b30933c4065e16ac", featured: true },
      { id: "portable", zh: "免安装便携版", en: "Portable ZIP", name: "LumaPane_0.1.0_x64-portable.zip", size: "3.90 MB", sha: "17f14f3462f08285f8c2824b07143d0c0af1a69c107016eb2628cf05ed5b6192", featured: false },
      { id: "msi", zh: "MSI 部署包", en: "Enterprise MSI", name: "LumaPane_0.1.0_x64_en-US.msi", size: "4.24 MB", sha: "9aeb370e6262eff54d74106dbd665cbe765299972b69e423f26197ed5fca1bac", featured: false }
    ]
  };

  const MIRRORS = [
    { id: "ghfast", zh: "加速线路 A (ghfast)", en: "Mirror A (ghfast)", prefix: "https://ghfast.top/" },
    { id: "ghproxy", zh: "加速线路 B (gh-proxy)", en: "Mirror B (gh-proxy)", prefix: "https://gh-proxy.com/" },
    { id: "ghnet", zh: "加速线路 C (ghproxy.net)", en: "Mirror C (ghproxy.net)", prefix: "https://ghproxy.net/" },
    { id: "direct", zh: "GitHub 官方直链", en: "GitHub Direct", prefix: "" }
  ];

  let lang = "zh";
  let currentMirror = "ghfast";
  let currentFeature = "topmost";

  /* ==================== NAVIGATION & DROPDOWN ==================== */
  const featWrap = document.getElementById("featMenuWrap");
  document.getElementById("featMenuBtn").onclick = (e) => {
    e.stopPropagation();
    featWrap.classList.toggle("open");
  };
  document.addEventListener("click", () => featWrap.classList.remove("open"));

  function goRoute(name) {
    document.querySelectorAll(".route").forEach((r) => r.classList.toggle("active", r.id === `route-${name}`));
    document.querySelectorAll(".nav-link[data-go]").forEach((b) => b.classList.toggle("active", b.dataset.go === name));
    document.getElementById("featMenuBtn").classList.toggle("active", name === "feature");
    featWrap.classList.remove("open");
    window.scrollTo({ top: 0, behavior: "instant" });
  }

  function openFeature(key) {
    currentFeature = FEATURE_PAGES[key] ? key : "topmost";
    const f = FEATURE_PAGES[currentFeature];
    document.getElementById("featDetailTitle").textContent = lang === "zh" ? f.zhTitle : f.enTitle;
    document.getElementById("featDetailSub").textContent = lang === "zh" ? f.zhSub : f.enSub;
    document.getElementById("featDetailImg").src = f.img;
    document.getElementById("featDetailSpecs").innerHTML = f.specs.map(([t, zd, ed]) => `
      <div class="spec-item">
        <strong>${t}</strong>
        <span>${lang === "zh" ? zd : ed}</span>
      </div>
    `).join("");
    goRoute("feature");
    history.replaceState(null, "", `#feature-${currentFeature}`);
  }

  document.querySelectorAll("[data-go]").forEach((el) => {
    el.addEventListener("click", () => {
      goRoute(el.dataset.go);
      history.replaceState(null, "", `#${el.dataset.go}`);
    });
  });

  document.querySelectorAll("[data-feature]").forEach((el) => {
    el.addEventListener("click", () => openFeature(el.dataset.feature));
  });

  /* ==================== HERO REAL DRAGGABLE MULTI-WINDOW SANDBOX ==================== */
  const desktop = document.getElementById("sandboxDesktop");
  let topZ = 10;

  function setupDraggableWindow(winId) {
    const win = document.getElementById(winId);
    const bar = win.querySelector(".sim-titlebar");
    win.addEventListener("mousedown", () => {
      if (!win.classList.contains("is-topmost")) {
        topZ += 1;
        win.style.zIndex = String(topZ);
      }
    });

    let dragging = false, sx = 0, sy = 0, ox = 0, oy = 0;
    bar.addEventListener("mousedown", (e) => {
      if (e.target.closest(".win-toolbar-float")) return;
      dragging = true;
      sx = e.clientX;
      sy = e.clientY;
      ox = win.offsetLeft;
      oy = win.offsetTop;
      win.style.right = "auto";
    });
    window.addEventListener("mousemove", (e) => {
      if (!dragging) return;
      const nx = Math.max(8, Math.min(desktop.clientWidth - win.offsetWidth - 8, ox + (e.clientX - sx)));
      const ny = Math.max(8, Math.min(desktop.clientHeight - win.offsetHeight - 44, oy + (e.clientY - sy)));
      win.style.left = `${nx}px`;
      win.style.top = `${ny}px`;
    });
    window.addEventListener("mouseup", () => { dragging = false; });

    win.querySelectorAll(".tb-tool").forEach((btn) => {
      btn.addEventListener("click", (e) => {
        e.stopPropagation();
        const act = btn.dataset.act;
        btn.classList.toggle("on");
        if (act === "pin") {
          const on = win.classList.toggle("is-topmost");
          if (on) { topZ += 2; win.style.zIndex = String(topZ + 20); }
        } else if (act === "alpha") {
          win.style.opacity = btn.classList.contains("on") ? "0.58" : "1";
        } else if (act === "pierce") {
          win.classList.toggle("is-pierce", btn.classList.contains("on"));
        } else if (act === "dark") {
          win.classList.remove("is-paper");
          win.querySelector("[data-act='paper']")?.classList.remove("on");
          win.classList.toggle("is-dark", btn.classList.contains("on"));
        } else if (act === "paper") {
          win.classList.remove("is-dark");
          win.querySelector("[data-act='dark']")?.classList.remove("on");
          win.classList.toggle("is-paper", btn.classList.contains("on"));
        }
      });
    });
  }

  setupDraggableWindow("simWinA");
  setupDraggableWindow("simWinB");

  document.querySelectorAll(".sim-check").forEach((c) => {
    c.addEventListener("click", () => c.classList.toggle("done"));
  });

  document.getElementById("resetWinsBtn").onclick = () => {
    const a = document.getElementById("simWinA");
    const b = document.getElementById("simWinB");
    a.style.cssText = "left:22px;top:24px;width:305px;height:330px;z-index:2;opacity:1;";
    a.className = "sim-win";
    b.style.cssText = "right:22px;top:52px;width:335px;height:348px;z-index:5;opacity:1;";
    b.className = "sim-win is-topmost show-bar";
  };

  /* ==================== PIXPIN-STYLE AUTO-DEMO EYE-CARE STRIP ==================== */
  const eyeCanvas = document.getElementById("eyeCanvas");
  const spotOverlay = document.getElementById("spotOverlay");
  const eyeBtns = [...document.querySelectorAll("#eyeStrip .strip-btn")];
  const eyeSeq = ["normal", "dark", "paper", "mono", "spot"];
  let eyeIdx = 0;
  let eyeAuto = true;

  function applyEyeMode(mode) {
    eyeBtns.forEach((b) => b.classList.toggle("active", b.dataset.sh === mode));
    eyeCanvas.className = "eyecare-canvas" + (mode !== "normal" ? ` shader-${mode}` : "");
    if (mode === "spot") {
      spotOverlay.style.background = "radial-gradient(circle 125px at 56% 52%, transparent 0%, rgba(17,24,39,0.72) 100%)";
    }
  }

  setInterval(() => {
    if (!eyeAuto) return;
    eyeIdx = (eyeIdx + 1) % eyeSeq.length;
    applyEyeMode(eyeSeq[eyeIdx]);
  }, 2400);

  eyeBtns.forEach((btn) => {
    btn.onclick = () => {
      eyeAuto = false;
      document.getElementById("eyeAutoLabel").textContent = lang === "zh" ? "手动预览中" : "Manual preview";
      applyEyeMode(btn.dataset.sh);
    };
  });

  eyeCanvas.onmousemove = (e) => {
    if (!eyeCanvas.classList.contains("shader-spot")) return;
    const r = eyeCanvas.getBoundingClientRect();
    spotOverlay.style.background = `radial-gradient(circle 125px at ${e.clientX - r.left}px ${e.clientY - r.top}px, transparent 0%, rgba(17,24,39,0.74) 100%)`;
  };

  /* ==================== PIP AUTO-MOVE SANDBOX ==================== */
  const pipBoard = document.getElementById("pipBoard");
  const pipCard = document.getElementById("pipCard");
  const pipObs = document.getElementById("pipObs");
  let pDrag = false, px = 0, py = 0;

  pipCard.onmousedown = (e) => {
    pDrag = true;
    pipCard.classList.add("dragging");
    const r = pipCard.getBoundingClientRect();
    px = e.clientX - r.left;
    py = e.clientY - r.top;
  };
  window.addEventListener("mousemove", (e) => {
    if (!pDrag) return;
    const br = pipBoard.getBoundingClientRect();
    pipCard.style.left = `${Math.max(10, Math.min(br.width - pipCard.offsetWidth - 10, e.clientX - br.left - px))}px`;
    pipCard.style.top = `${Math.max(10, Math.min(br.height - pipCard.offsetHeight - 10, e.clientY - br.top - py))}px`;
    pipCard.style.right = "auto";
    pipCard.style.bottom = "auto";
  });
  window.addEventListener("mouseup", () => {
    if (!pDrag) return;
    pDrag = false;
    pipCard.classList.remove("dragging");
    const o = pipObs.getBoundingClientRect();
    const c = pipCard.getBoundingClientRect();
    if (!(c.right < o.left || c.left > o.right || c.bottom < o.top || c.top > o.bottom)) {
      pipCard.style.left = `${pipBoard.clientWidth - pipCard.offsetWidth - 26}px`;
      pipCard.style.top = `${pipBoard.clientHeight - pipCard.offsetHeight - 24}px`;
      document.getElementById("pipHintTxt").textContent = lang === "zh" ? "检测到文字区遮挡，已自动让位到右下角留白！" : "Obstacle detected — Auto-Moved to clear corner!";
    }
  });

  /* ==================== CHANGELOG & DOWNLOADS ==================== */
  function renderChangelog() {
    document.getElementById("changelogBody").innerHTML = `
      <div class="release-card">
        <div>
          <span class="ver-badge">${VERSIONS.tag} · LATEST</span>
          <div style="margin-top:10px;font-family:var(--mono);font-size:13px;color:var(--ink-3);">${VERSIONS.date}</div>
        </div>
        <div>
          <h2 style="margin:0 0 8px;font-size:22px;">${lang === "zh" ? "首个完整基线发行版" : "Initial Full Release"}</h2>
          <div class="notes-grid">
            ${VERSIONS.notes.map(([tag, zt, zd, et, ed]) => `
              <div class="note-card">
                <small>${tag.toUpperCase()}</small>
                <strong>${lang === "zh" ? zt : et}</strong>
                <span>${lang === "zh" ? zd : ed}</span>
              </div>
            `).join("")}
          </div>
        </div>
      </div>
    `;
  }

  function renderDownloads() {
    const mirrorPills = document.getElementById("mirrorPills");
    mirrorPills.innerHTML = MIRRORS.map((m) => `
      <button class="mirror-btn ${m.id === currentMirror ? "active" : ""}" data-mirror="${m.id}" type="button">${lang === "zh" ? m.zh : m.en}</button>
    `).join("");
    mirrorPills.querySelectorAll("button").forEach((b) => {
      b.onclick = () => { currentMirror = b.dataset.mirror; renderDownloads(); };
    });

    const prefix = MIRRORS.find((m) => m.id === currentMirror).prefix;
    document.getElementById("dlCards").innerHTML = VERSIONS.assets.map((a) => {
      const url = `${prefix}https://github.com/Adcage/LumaPane/releases/download/${VERSIONS.tag}/${a.name}`;
      return `
        <article class="dl-card ${a.featured ? "featured" : ""}">
          <div>
            <span class="ver-badge">${a.id.toUpperCase()} · ${a.size}</span>
            <h3 style="margin:14px 0 6px;font-size:19px;">${lang === "zh" ? a.zh : a.en}</h3>
            <div style="font-family:var(--mono);font-size:12px;color:var(--ink-3);">${a.name}</div>
          </div>
          <div>
            <div class="hash-row">
              <span>SHA256: ${a.sha.slice(0, 14)}...</span>
              <button class="learn-more-btn" style="font-size:12px;" data-sha="${a.sha}" type="button">${lang === "zh" ? "复制" : "Copy"}</button>
            </div>
            <a class="btn-primary" style="width:100%;justify-content:center;margin-top:12px;" href="${url}" target="_blank" rel="noopener">${lang === "zh" ? "点击下载" : "Download"}</a>
          </div>
        </article>
      `;
    }).join("");

    document.querySelectorAll("[data-sha]").forEach((b) => {
      b.onclick = () => {
        navigator.clipboard?.writeText(b.dataset.sha).catch(() => {});
        b.textContent = lang === "zh" ? "已复制" : "Copied";
        setTimeout(() => { b.textContent = lang === "zh" ? "复制" : "Copy"; }, 1200);
      };
    });
  }

  document.getElementById("heroCopyBtn").onclick = () => {
    const prefix = MIRRORS.find((m) => m.id === currentMirror).prefix;
    const url = `${prefix}https://github.com/Adcage/LumaPane/releases/download/v0.1.0/LumaPane_0.1.0_x64-setup.exe`;
    navigator.clipboard?.writeText(url).catch(() => {});
    const btn = document.getElementById("heroCopyBtn");
    btn.textContent = lang === "zh" ? "已复制中转下载链接" : "Copied Mirror URL";
    setTimeout(() => { btn.textContent = I18N[lang].heroCopyLink; }, 1600);
  };

  function applyI18n() {
    const t = I18N[lang];
    document.documentElement.lang = lang === "zh" ? "zh-CN" : "en";
    document.getElementById("langTxt").textContent = lang === "zh" ? "EN" : "中文";
    document.querySelectorAll("[data-t]").forEach((el) => {
      const k = el.getAttribute("data-t");
      if (t[k]) el.textContent = t[k];
    });
    renderChangelog();
    renderDownloads();
    if (document.getElementById("route-feature").classList.contains("active")) {
      openFeature(currentFeature);
    }
  }

  document.getElementById("langBtn").onclick = () => {
    lang = lang === "zh" ? "en" : "zh";
    applyI18n();
  };

  applyI18n();
  const h = (location.hash || "").replace(/^#/, "");
  if (h.startsWith("feature-")) {
    openFeature(h.replace("feature-", ""));
  } else if (["home", "changelog", "download"].includes(h)) {
    goRoute(h);
  }
})();
