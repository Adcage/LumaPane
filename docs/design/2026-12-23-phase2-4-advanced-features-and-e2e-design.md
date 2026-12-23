# LumaPane Phase 2~4 高阶特性与全量真实 E2E 测试技术设计方案

- **日期**：2026-12-23
- **阶段范围**：全项目完整交付扩展设计（悬浮工具栏 + 桌面锚点 + 应用规则 + PiP/裁剪/穿透交互/智能拖拽 + D3D11 暗黑/三层毛玻璃着色器 + 屏幕内容自动避让 + 全套真实应用点击与浏览器 E2E 测试）
- **关联总纲**：[docs/product-spec.md](<../product-spec.md>) · [docs/architecture.md](<../architecture.md>)
- **前置底座设计**：[Phase 1 核心架构与基础窗口控制技术设计方案](<2026-12-23-phase1-core-architecture-design.md>)
- **关联主实施计划**：[全项目完整实施计划（已归档）](<../plans/completed/2026-12-23-lumapane-full-project-plan.md>) · [交付验收报告](<../plans/reports/2026-12-23-lumapane-full-project-report.md>)

---

## 1. 全量 `AppConfig` JSON Schema 扩展（覆盖八大设置模块）

在 [Phase 1 技术设计](<2026-12-23-phase1-core-architecture-design.md>) 的 `general / topmost / opacity / hotkeys` 基础上，一次性在 `crates/lumapane-core/src/config.rs` 补齐八大功能域完整配置模型（全部带 `#[serde(default, rename_all = "camelCase")]`）：

```json
{
  "schemaVersion": 1,
  "general": {
    "launchAtStartup": false,
    "runAsAdmin": false,
    "pauseInFullscreen": true,
    "language": "zh-CN"
  },
  "hoverToolbar": {
    "enabled": true,
    "triggerMode": "centerArrow",
    "hoverDelayMs": 180,
    "theme": "dark",
    "buttons": [
      { "id": "pip", "visible": true },
      { "id": "dark", "visible": true },
      { "id": "topmost", "visible": true },
      { "id": "anchor", "visible": true },
      { "id": "glass", "visible": true },
      { "id": "opacity", "visible": true }
    ]
  },
  "topmost": {
    "borderEnabled": true,
    "borderColor": "#3B82F6",
    "borderWidth": 2,
    "borderOpacity": 0.9,
    "adaptRoundedCorners": true,
    "pauseWhenMaximized": true
  },
  "opacity": {
    "defaultOpacityPercent": 75,
    "restoreOnMouseHover": false,
    "hoverFadeDurationMs": 150
  },
  "pip": {
    "hideOriginalWindow": true,
    "hoverZoomScale": 1.5,
    "magnifierEnabled": false,
    "magnifierSizePx": 180,
    "magnifierZoom": 2.5,
    "smartDragEnabled": true,
    "autoMoveAvoidContent": false
  },
  "anchors": {
    "autoEnabled": false,
    "dockPreference": "minMovement",
    "scaleByZOrder": true,
    "highlightRingMru": true,
    "fadeByZOrder": true,
    "titleDisplayMode": "multiWindowOnly",
    "maxCount": 6,
    "rightClickAction": "minimize",
    "middleClickAction": "close",
    "autoMoveAvoidContent": false
  },
  "filters": {
    "darkAutoExemptNativeDark": true,
    "darkSmartPreserveImages": true,
    "glassBlurRadius": 18.0,
    "glassBgOpacity": 0.45,
    "glassTextOpacity": 1.0,
    "glassImageOpacity": 0.95
  },
  "hotkeys": {
    "toggleTopmost": "Alt+Z",
    "toggleOpacity": "Alt+A",
    "toggleClickThrough": "Alt+X",
    "togglePip": "Alt+Q",
    "togglePipInteract": "Alt+Shift+Q",
    "startPipCrop": "Alt+C",
    "toggleDark": "Alt+W",
    "toggleGlass": "Alt+G",
    "toggleAnchor": "Alt+S",
    "batchShrinkAll": "Alt+Shift+S",
    "batchMinimizeAllPip": "Alt+Shift+M",
    "batchExitAllPip": "Alt+Shift+E",
    "batchUntopAll": "Alt+Shift+Z",
    "batchToggleAnchors": "Alt+Shift+A"
  },
  "appRules": {
    "filterMode": "blacklist",
    "blacklist": ["cs2.exe", "valorant.exe", "mstsc.exe"],
    "whitelist": [],
    "savedProfiles": []
  }
}
```

---

## 2. Phase 2 核心技术设计：悬浮工具栏、桌面锚点与应用规则

### 2.1 窗口顶部悬浮工具栏（`crates/lumapane-overlay/src/toolbar.rs`）

1. **零焦点抢占窗口契约**：
   - 创建 `WS_POPUP` 分层窗口，扩展样式：`WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE | WS_EX_TOPMOST`（**不带** `WS_EX_TRANSPARENT` 以便响应鼠标悬停与点击）；
   - `WndProc` 处理 `WM_MOUSEACTIVATE` 固定返回 `MA_NOACTIVATE`，处理 `WM_NCACTIVATE` 防止激活转移，确保用户点击置顶/PiP/暗黑按钮或拖动二级透明度滑块时，**底下目标窗口 `GetForegroundWindow()` 始终不变、标题栏不变灰**。
2. **零 `WH_MOUSE_LL` 的按需顶边感应算法**：
   - 在 Win32 内核线程维护当前前台合法目标窗口 `active_target_hwnd`（及所有处于“点击穿透态”的受管窗口列表，保证穿透窗口同样能唤出工具栏解除穿透！）；
   - 仅当 `hoverToolbar.enabled == true` 且桌面非全屏免打扰态时，在 `HWND_MESSAGE` 上运行轻量 `50ms` 感应定时器读取 `GetCursorPos`：
     - **居中下拉箭头模式（`centerArrow`）**：感应热区为目标窗口 `DWMWA_EXTENDED_FRAME_BOUNDS` 顶边居中 `[center_x - 64dp .. center_x + 64dp, top .. top + 20dp]`；
     - **最小化按钮融合模式（`minimizeButton`）**：优先读取 `DwmGetWindowAttribute(hwnd, DWMWA_CAPTION_BUTTON_BOUNDS)` 获取右上三键总矩形，取其最左侧 1/3 作为最小化按钮感应热区；若自绘标题栏返回空，则回退至 `[right - 145dp .. right - 92dp, top .. top + 32dp]`。
   - 鼠标在感应热区停留满 `hoverDelayMs` 后平滑展开胶囊主栏；鼠标悬停 `OPACITY / PIP / GLASS` 图标时在主栏正下方挂载二级子面板 `SubPanelOverlay`。

### 2.2 桌面悬浮锚点（`crates/lumapane-overlay/src/anchors.rs`）

1. **Z-Order 矩形遮挡判定树**：
   - 在 `EVENT_SYSTEM_FOREGROUND`、`EVENT_OBJECT_LOCATIONCHANGE`（带 80ms 合并节流）与最小化/销毁事件后，按 `EnumWindows` Z-Order 从顶向下收集所有合法可见非最小化窗口的 `DWMWA_EXTENDED_FRAME_BOUNDS`；
   - 对任意窗口 $W_i$，计算排在它上方的窗口集合 $\bigcup_{j < i} R_j$ 对 $R_i$ 的遮挡面积比例（采用 `16×16` 网格采样点快速求覆盖率，耗时 `< 0.05ms`）：若覆盖率 $\ge 50\%$（且全局开启自动锚点或该窗口手动点亮了 `anchor`），则为其分配/更新桌面锚点，总数截断至 `maxCount`。
2. **三维视觉分级与多键交互**：
   - 设某锚点在受遮挡列表中的最近使用排名为 $k \in [0, N-1]$：
     - 尺寸：$S_k = \text{round}(48 - 14 \cdot \frac{k}{\max(1, N-1)})$（DIP）；
     - 不透明度：$\alpha_k = 1.0 - 0.5 \cdot \frac{k}{\max(1, N-1)}$；
     - 外环：$k = 0$（刚被盖住的上一个活动窗口）绘制主题色高亮外环；若同 `exe_name` 当前打开窗口数 $\ge 2$，底部附加 DirectWrite 截断微缩标题。
   - **左键单击**：执行可靠前台唤醒（`ShowWindow(SW_RESTORE)` 如需 + `AttachThreadInput` 辅助 `SetForegroundWindow`）；**右键单击**：`ShowWindow(SW_MINIMIZE)` 或弹快捷菜单；**中键单击**：`PostMessageW(target_hwnd, WM_CLOSE, 0, 0)`。
3. **跨窗口文件拖拽 300ms 悬停唤起（COM `IDropTarget`）**：
   - 为每个锚点 `HWND` 调用 `RegisterDragDrop(anchor_hwnd, &AnchorDropTarget)`（内核线程已初始化 STA COM，天然满足 `RegisterDragDrop` 要求）；
   - 当用户从资源管理器拖着文件经过锚点触发 `IDropTarget::DragEnter` 时，返回 `DROPEFFECT_COPY | DROPEFFECT_LINK` 并启动 `300ms` 一次性定时器；若 `300ms` 内未触发 `DragLeave`，立即将对应后台窗口唤醒置前并隐藏该锚点，用户无需松手即可将文件直接投递进目标窗口。

### 2.3 单应用记忆规则与运行中窗口一键拾取器

- **规则匹配器（`crates/lumapane-core/src/rules.rs`）**：
  - 黑/白名单判定：`is_process_allowed(exe_name, &app_rules)`，黑名单命中时跳过工具栏、锚点与快捷键处理；
  - 记忆配置自动套用：`SavedAppProfile { id, exe_name, class_pattern, title_regex, topmost, opacity_percent, click_through, dark_mode, glass_mode, pip_crop_norm }`。当 `EVENT_OBJECT_SHOW` 捕获到顶层主窗口显现时（延迟 `120ms` 待窗口初始化稳定），自动匹配并下发对应 `WindowAction`。
- **运行中窗口拾取 IPC 命令（`list_running_apps`）**：
  - 枚举当前桌面所有可见顶层主窗口，提取 `{ hwnd, pid, exeName, exePath, title, iconDataUrl }`（通过 `SHGetFileInfoW(..., SHGFI_ICON)` 提取 `HICON` 编码为 `32x32` PNG Base64 `data:image/png;base64,...`），供前端设置页一键点选加入黑/白名单。

---

## 3. Phase 3 核心技术设计：PiP 画中画、吸附裁剪与穿透操控

### 3.1 双管线 PiP 渲染与“非 `SW_HIDE` 原窗口保活隐藏”

1. **实时流与冻结帧双模式**：
   - **实时动态流（默认）**：使用 `DwmRegisterThumbnail(pip_hwnd, target_hwnd)` + `DwmUpdateThumbnailProperties`。DWM 原生支持 `DWM_TNP_RECTSOURCE | DWM_TNP_RECTDESTINATION | DWM_TNP_OPACITY`，**即使处于局部裁剪（Crop）态，只需将裁剪选区赋给 `rcSource`，即可由 Windows DWM 合成器在 GPU 内零额外拷贝、60/144fps 实时缩放渲染局部区域**！
   - **静态冻结模式 & 局部放大镜采样源**：通过 `PrintWindow(target_hwnd, hdc, PW_RENDERFULLCONTENT)` 或 WGC 单帧快照缓存位图，后台 0 GPU 合成消耗。
2. **原窗口非 `SW_HIDE` 合成保活隐藏（防画面卡死关键设计）**：
   - 若开启 `hideOriginalWindow == true`，**严禁**调用 `ShowWindow(target_hwnd, SW_HIDE)` 或 `SW_MINIMIZE`（否则系统会暂停目标窗口的 DWM 表面刷新，导致视频或网页冻结）！
   - **保活隐藏三步法**：
     1. 在 `WindowStateRegistry` 与 `recovery_ledger.json` 中记录原窗口当前屏幕坐标 `saved_rect: Rect`；
     2. 调用 COM `ITaskbarList::DeleteTab(target_hwnd)`（并临时附加 `WS_EX_TOOLWINDOW` 备份原位）使其从任务栏与 `Alt + Tab` 视图中消失；
     3. 将原窗口通过 `SetWindowPos` 移至虚拟桌面边缘仅保留 `1px` 极小透明可见锚边（或叠加 `WS_EX_LAYERED` `alpha = 1` + `WS_EX_TRANSPARENT` 置于底层），欺骗 DWM 判定窗口仍在屏幕上可见以维持满帧合成；退出 PiP（或崩溃重启对账）时按 `saved_rect` 与 `ITaskbarList::AddTab` 100% 原位恢复。

### 3.2 区块智能吸附裁剪器（`CropSelectorOverlay`）

- 触发裁剪时，先确保目标窗口处于可见位置，在其上方覆盖全窗口尺寸半透明暗色遮罩 `CropSelectorOverlay`；
- **智能边缘吸附候选框收集**：启动裁剪瞬间枚举目标窗口内所有可见子 `HWND`（`EnumChildWindows`）并通过 UI Automation（`IUIAutomation::CreateTrueCondition` 浅层遍历 `Pane / Group / Document / Image / Custom` 区块边界）生成候选矩形列表；鼠标移动时命中最小包围区块并以亮蓝色虚线框高亮吸附，按住左键拖拽则切换为自由拉框，确认后支持 8 控制点二次微调并将归一化相对比例 `[nx, ny, nw, nh]` 存入该 PiP 会话。

### 3.3 Interact 穿透交互、局部放大镜与 Smart Drag 智能拖拽

1. **坐标逆变换与输入转发**：
   - 设 PiP 客户区尺寸为 $(W_p, H_p)$，当前源裁剪客户区矩形为 $(X_c, Y_c, W_c, H_c)$，对 PiP 内鼠标点 $(x, y)$：
     $$x_{\text{target}} = X_c + \text{round}\left(x \cdot \frac{W_c}{W_p}\right), \quad y_{\text{target}} = Y_c + \text{round}\left(y \cdot \frac{H_c}{H_p}\right)$$
   - 鼠标滚轮、普通按键及兼容控件点击优先通过目标子句柄 `ChildWindowFromPointEx` + `PostMessageW`（`WM_MOUSEMOVE / WM_LBUTTONDOWN / WM_LBUTTONUP / WM_MOUSEWHEEL / WM_CHAR`）无感投递；对需真实物理点击的现代自绘窗口提供可选“瞬时光标映射点击（Warp-Click-Restore）”回退开关。
2. **交互阅读放大镜（`MagnifierOverlay`）**：
   - 开启后，当光标位于交互态 PiP 内部时，在光标旁偏移生成 `magnifierSizePx` 圆角放大浮层，按 `magnifierZoom`（2x~4x）从目标窗口对应局部源矩形截取未缩小的原始高清像素渲染，彻底看清微缩小字。
3. **智能拖拽（Smart Drag）**：
   - 在交互态 PiP 按下左键瞬间（`WM_LBUTTONDOWN`），探测逆变换目标点 $(x_{\text{target}}, y_{\text{target}})$ 处的元素语义：
     - 查询目标窗口线程 `GetGUIThreadInfo` 当前光标句柄是否等于系统 `LoadCursorW(IDC_IBEAM)`，或 UIA `ElementFromPoint` 是否属于 `Edit / Text / Document` 可选文本控件；
     - **命中文本区** → 将拖拽事件转发给目标窗口内部执行**划词选中文本**；
     - **命中空白/非文本背景区** → 转为驱动 PiP 悬浮窗自身平移位置！

---

## 4. Phase 4 核心技术设计：D3D11 着色器滤镜与屏幕内容自动避让

### 4.1 WGC 显存零拷贝 → D3D11 + DirectComposition 滤镜管线（`crates/lumapane-overlay/src/shader.rs`）

1. **硬件设备初始化**：
   - 创建单实例 `ID3D11Device`（开启 `D3D11_CREATE_DEVICE_BGRA_SUPPORT`）与 `IDXGIDevice` → `DCompositionCreateDevice` 获取 `IDCompositionDevice`；枚举 `IDXGIAdapter::GetDesc` 将当前 GPU 型号与显存信息暴露给设置界面。
2. **零自捕获死循环的独立覆盖层**：
   - 为开启 `DARK` 或 `GLASS` 的目标窗口创建紧贴其客户区的独立覆盖层 `FilterOverlay`（`WS_POPUP | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`），同样使用紧贴 Z 序控制并同步调用 `SetWindowDisplayAffinity(filter_hwnd, WDA_EXCLUDEFROMCAPTURE)`；
   - 使用 `IGraphicsCaptureItemInterop::CreateForWindow(target_hwnd)` 建立 `Direct3D11CaptureFramePool::CreateFreeThreaded`——WGC 直接从 DWM 读取 `target_hwnd` 自身合成表面 `ID3D11Texture2D`，**完全不含外部 `FilterOverlay`，零死循环、零 CPU 内存回读**！
3. **两套内置 HLSL Pixel Shaders（运行期 `D3DCompile` 或预编译字节码）**：
   - **`smart_dark.hlsl`（智能暗黑护眼着色器）**：
     - CPU/GPU 端每 `1s` 对 `16x16` 极小Mipmap采样平均背景亮度：若平均亮度 `< 0.28` 且 `darkAutoExemptNativeDark == true`，判定为原生深色软件自动透传豁免；
     - 像素级计算 RGB 最大最小差值（HSL 饱和度 $S$）与 $3\times 3$ 邻域色度方差：对高饱和彩色像素或连续自然纹理图像块保持原色输出（由 `image_preserve_mask` 平滑羽化过渡），对低饱和白底黑字 UI 像素执行舒适伽马灰阶反转（纯白 `1.0 -> 0.12` 深岩灰，纯黑 `0.0 -> 0.90` 柔和暖白）。
   - **`semantic_glass.hlsl`（三层语义分割毛玻璃着色器）**：
     - Pass 1（三层语义分类）：计算 $3\times 3$ 局部亮度梯度 $G$（Sobel 边缘强度）与色彩方差 $V$：
       - **纯色空白背景层**：$G < T_{\text{edge}}$ 且 $V < T_{\text{color}}$ → 输出 Alpha 乘以 `glassBgOpacity`（如 `0.45`）；
       - **文字与几何线条层**：$G \ge T_{\text{edge}}$ 且低饱和度 → 输出 Alpha 乘以 `glassTextOpacity`（默认 `1.0`，保持文字刀锋级清晰）；
       - **图片层**：高色度或连续自然纹理区 → 输出 Alpha 乘以 `glassImageOpacity`（默认 `0.95`）。
     - Pass 2（背景高斯磨砂混合）：对宿主覆盖层启用 DWM `DWMWA_SYSTEMBACKDROP_TYPE`（Acrylic/Transient）或 `DwmEnableBlurBehindWindow` / DirectComposition 高斯模糊混合，使被抠除半透明化的纯色背景区呈现细腻磨砂透视感，而前景 `Alpha = 1.0` 的代码文字完全不受背景模糊干扰！

### 4.2 屏幕内容自动避让（`crates/lumapane-win32/src/automove.rs`）

- **无闪烁穿透采样黑科技**：为所有 PiP 悬浮窗与桌面锚点窗口默认设置 `SetWindowDisplayAffinity(overlay_hwnd, WDA_EXCLUDEFROMCAPTURE)`；
- 当 `autoMoveAvoidContent == true` 时，每 `350ms` 使用桌面 DC `BitBlt`（降采样至 `64×64` 极小位图）截取当前 PiP / 锚点所在屏幕坐标及同屏周边 8 个候选停靠位——**由于浮层带 `WDA_EXCLUDEFROMCAPTURE`，`BitBlt` 直接拍到的是浮层正下方的底层编辑器/网页真实画面，浮层自身无需隐藏、绝不闪烁**！
- 计算当前位置下方的水平/垂直高频文本边缘密度分数 `density_score`：若 `density_score > THRESHOLD`（表明底层新打出了文字或滚出了图片），立即挑选距离当前位置欧氏距离最近且 `density_score` 最低的纯色留白候选区，通过 `180ms` 三次缓动（Cubic Ease-Out）平滑滑移过去。

---

## 5. 全量真实端到端（E2E）与系统应用点击测试架构

为满足夜间无人值守全自动验收，构建**“前端真实浏览器/WebView2 连点测试 + 原生 Windows 桌面与靶机应用真实点击 E2E 测试”**双轨自动化验证体系：

### 5.1 设置中心真实浏览器与 WebView2 连点测试（`/tests/browser/`）

统一通过 `pnpm test:browser`（`node tests/browser/cli.mjs`，复用本机 `msedge` 浏览器通道，产物落盘于 `.tmp/browser/<run-id>/`）执行：
1. **`mocked` 全量八大页面交互连点套件（`tests/browser/cases/mocked/`）**：
   - 逐页真实点击切换左侧八大导航模块（常规、顶部工具栏、置顶与透明度、画中画与裁剪、悬浮锚点、暗黑与毛玻璃、快捷键与批量宏、应用规则）；
   - 真实模拟拖动滑块验证 50ms 防抖合并调用、点击色板选色、使用 `@dnd-kit` 拖拽重排顶部工具栏按钮顺序、点击 `HotkeyRecorder` 按键录制并注入冲突热键断言红色气泡告警弹出、在应用规则页点击“运行中窗口拾取器”将进程加入黑名单并切换页签，全程截取 `checkpoints` 高清视觉证据截图。
2. **`live` 真实进程与 WebView2 CDP 端到端套件（`tests/browser/cases/live/`）**：
   - 以隔离数据目录环境变量 `LUMAPANE_DATA_DIR=.tmp/e2e-live` 启动真实编译产物 `lumapane.exe`（测试态附带 `--open-settings` 与 `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS="--remote-debugging-port=9229"`）；
   - 验证真实设置页修改配置后，磁盘 `.tmp/e2e-live/config.json` 原子落盘内容 100% 一致；
   - 关闭设置窗口后轮询进程表，断言 WebView2 子进程释放且 `lumapane.exe` 常驻内存达标。

### 5.2 Windows 原生桌面与系统应用真实点击 E2E 套件（`crates/lumapane-e2e`）

新增独立测试包 `crates/lumapane-e2e`，自带一个**真实 Win32 GUI 靶机程序 `lumapane-test-target.exe`**（拥有标准标题栏、最大化/最小化按钮、内部可点击计数的原生 `BUTTON` 控件、带 `IDC_IBEAM` 光标的 `EDIT` 文本输入框、大块纯白背景区以及一块高饱和彩色图像区），单线程顺序执行真实桌面交互断言（`cargo test -p lumapane-e2e -- --test-threads=1`）：

1. **冷启动零 WebView2 与内存预算断言**：启动 `lumapane.exe`，通过 `K32GetProcessMemoryInfo` 断言工作集内存处于允许阈值内且子进程无 `msedgewebview2.exe`。
2. **置顶、圆角外描边 Z 序与最大化退让实测**：对靶机窗口 A 触发置顶 → 断言 `WS_EX_TOPMOST` 生效、检测到紧贴 A 正后方的 Direct2D `BorderOverlay` `HWND`；将 A `SW_MAXIMIZE` → 断言 `WS_EX_TOPMOST` 自动临时解除且边框隐藏；`SW_RESTORE` → 断言置顶与边框自动恢复。
3. **无级透明度、悬停 150ms 渐显与点击穿透真机点击验证**：
   - 将靶机窗口 A 叠放在靶机窗口 B 的“点击计数按钮”正上方，对 A 开启 60% 透明度 + 点击穿透；
   - 使用系统鼠标坐标定位/真实点击消息点击重叠中心点 → **断言穿透了顶层窗口 A，底层窗口 B 的按钮点击计数器真实 `+1`**！
   - 开启悬停恢复不透明后将光标移入 A → 断言 200ms 后 `GetLayeredWindowAttributes` Alpha 恢复至 `255`，移出后回落至目标 Alpha。
4. **顶部悬浮工具栏零抢焦点点击实测**：移动光标至靶机窗口 A 顶边感应区 → 断言 `HoverToolbarOverlay` 弹出；真实点击工具栏上的“置顶”图标按钮 → **断言点击全程 `GetForegroundWindow() == hwnd_A`（零焦点丢失）** 且窗口 A 置顶状态成功切换！
5. **桌面悬浮锚点遮挡生成与点击/中键手势实测**：全屏放大窗口 B 盖住窗口 A → 断言屏幕生成窗口 A 的 `AnchorOverlay`；左键点击该锚点 → 断言窗口 A 切回最前台且锚点消失；再次遮挡后中键点击锚点 → 断言后台窗口 A 收到关闭指令优雅退出。
6. **PiP 画中画、局部裁剪与 Interact 穿透点击实测**：对靶机窗口触发局部裁剪 PiP（开启隐藏原窗口）→ 断言原窗口从任务栏槽位摘除但未 `SW_HIDE` 停绘，PiP 窗口正常显示；开启 Interact 模式并在微缩 PiP 画面内点击映射后的按钮坐标 → **断言原靶机窗口按钮计数器真实 `+1`**！
7. **D3D11 智能暗黑与毛玻璃像素级实测**：对含“纯白背景 + 黑色文字 + 高饱和彩图”的靶机窗口开启智能暗黑滤镜 → 截取屏幕合成像素断言：纯白背景区已变为深灰阶，而高饱和彩图区 RGB 色相保持原色未反成负片！切换至毛玻璃模式断言覆盖层正常合成且无崩溃或句柄泄漏。
8. **单应用记忆规则、批量清场宏与 `TerminateProcess` 强杀崩溃恢复实测**：
   - 写入针对 `lumapane-test-target.exe` 的自动置顶+80%透明记忆规则，新拉起一个靶机进程 → 断言无需人工操作即在 300ms 内自动挂上置顶与 80% 透明度；
   - 执行“一键解除所有置顶”批量宏 → 断言多置顶靶机同时解除置顶；
   - 对靶机开启点击穿透后，直接调用 `TerminateProcess` 强杀 `lumapane.exe` 模拟断电崩溃（此时靶机处于穿透锁死态且 `recovery_ledger.json` 留有记录）→ 重新启动 `lumapane.exe` → **断言启动对账后靶机窗口的 `WS_EX_TRANSPARENT` 被自动清除、100% 恢复正常可点击状态**！
