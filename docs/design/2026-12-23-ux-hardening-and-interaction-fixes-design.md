# LumaPane 操作体验加固与交互漏洞全量修复技术设计方案

> **文档定位**：本文位于 `docs/design/`，针对 2026-12-23 实机日志排查、真实浏览器（Playwright）设置中心连点与全仓交互源码审计发现的 **17 项操作体验漏洞（P0 × 6、P1 × 6、P2 × 5）**，给出统一的技术方案、架构取舍、接口契约变更与验收标准。
>
> **关联文档**：
> - 实施计划（已归档）：[2026-12-23 · LumaPane 操作体验加固与交互漏洞修复实施计划](<../plans/completed/2026-12-23-ux-hardening-and-interaction-fixes-plan.md>)
> - 验收报告：[2026-12-23 · LumaPane 操作体验加固与交互漏洞修复验收报告](<../plans/reports/2026-12-23-ux-hardening-and-interaction-fixes-report.md>)
> - 项目功能基线：[docs/product-spec.md](<../product-spec.md>)
> - 工程红线与静态门禁：[.agent/engineering.md](<../../.agent/engineering.md>)

---

## 一、 问题总览与分级矩阵

本次审计基于三类事实证据：**① 宿主机运行中 `lumapane.exe` 真实日志**、**② Playwright 无头 Edge 实操 8 大设置页（`960×660` 与 `800×560` 双视口）**、**③ Rust/React 全链路交互代码审查**。共收敛出 17 项缺陷，按影响面分为三批治理：

| 批次 | 编号 | 缺陷摘要 | 核心根因文件 | 严重度 |
| --- | --- | --- | --- | --- |
| **Batch 1 (P0)** | UX-01 | 核心默认热键（`Alt+Z`/`Alt+A`/`Alt+X`）真机启动即冲突，后台静默无提醒 | `src-tauri/src/{hotkeys.rs,tray.rs,lib.rs}` | **P0** |
| **Batch 1 (P0)** | UX-02 | PiP 穿透交互模式（Interact）真机物理键盘打字不可达 | `crates/lumapane-overlay/src/{pip.rs,interact.rs}` | **P0** |
| **Batch 1 (P0)** | UX-03 | 全仓原生浮层拖拽缺 `SetCapture`（滑块断拖、锚点黏鼠标、PiP/裁剪框脱手） | `crates/lumapane-overlay/src/{layered_hwnd.rs,toolbar.rs,anchors.rs,pip.rs,crop.rs}` | **P0** |
| **Batch 1 (P0)** | UX-04 | 顶部工具栏子面板“隐藏原窗”与“毛玻璃模糊滑块”不回写配置，50ms 弹回原状 | `crates/lumapane-overlay/src/{toolbar.rs,manager.rs}`, `crates/lumapane-win32/src/kernel.rs`, `src-tauri/src/{lib.rs,commands.rs}` | **P0** |
| **Batch 1 (P0)** | UX-05 | 单窗热键锁死 `GetForegroundWindow()`，穿透窗 `Alt+X` 误伤底层、PiP 热键失效 | `crates/lumapane-win32/src/kernel.rs`, `crates/lumapane-overlay/src/manager.rs` | **P0** |
| **Batch 1 (P0)** | UX-06 | 设置中心录制热键时被 LumaPane 自身全局热键吞键或误触批量宏 | `src-tauri/src/{hotkeys.rs,commands.rs,settings_window.rs}`, `src/components/business/HotkeyRecorder.tsx` | **P0** |
| **Batch 2 (P1)** | UX-07 | “移入恢复 100% 不透明”与点击穿透、滑块预览及窗口遮挡正面对撞 | `crates/lumapane-win32/src/{hover_timer.rs,kernel.rs}` | **P1** |
| **Batch 2 (P1)** | UX-08 | 顶部工具栏非前台窗无法唤出、位置遮挡标签页/三键、无折叠箭头与中文 Tooltip | `crates/lumapane-overlay/src/{toolbar.rs,pip.rs}` | **P1** |
| **Batch 2 (P1)** | UX-09 | 裁剪器轮询 `Enter`/`Esc` 会将按键透传给底层聚焦软件（误发消息/误提交） | `crates/lumapane-overlay/src/crop.rs` | **P1** |
| **Batch 2 (P1)** | UX-10 | PiP 悬停临时放大（`1.5×`）态下拽四角缩放会将基准尺寸永久拉爆至 1.5 倍 | `crates/lumapane-overlay/src/pip.rs` | **P1** |
| **Batch 2 (P1)** | UX-11 | 设置中心 Toast 永不自动消失、跨页吸顶遮挡内容且干扰连续点击 | `src/App.tsx`, `src/stores/useConfigStore.ts`, `src/components/business/ToolbarPreviewMock.tsx` | **P1** |
| **Batch 2 (P1)** | UX-12 | 切换侧边栏设置页不重置 `<main>` 滚动条位置 | `src/App.tsx` | **P1** |
| **Batch 3 (P2)** | UX-13 | “界面显示语言”下拉框为纯摆设（切换 English 无任何文案变化） | `src/lib/i18n.ts`, `src/App.tsx`, `src/pages/*`, `src/components/business/*`, `src-tauri/src/tray.rs` | **P2** |
| **Batch 3 (P2)** | UX-14 | Win11 Mica 透明窗口被前端 `html/body/#root` 不透明底色 100% 糊死 | `src/styles/globals.css`, `src/App.tsx` | **P2** |
| **Batch 3 (P2)** | UX-15 | “以管理员权限常驻”不提示提权，自启注册失败静默吞错或降级 | `src-tauri/src/commands.rs`, `src/pages/GeneralPage.tsx`, `src/stores/useConfigStore.ts` | **P2** |
| **Batch 3 (P2)** | UX-16 | 应用规则允许互斥滤镜同开、允许空规则、缺少“捕获当前窗口含 PiP 裁剪框”闭环 | `crates/lumapane-core/src/rules.rs`, `src-tauri/src/commands.rs`, `src/pages/AppRulesPage.tsx` | **P2** |
| **Batch 3 (P2)** | UX-17 | 侧边栏运行计数打开后不自动刷新；毛玻璃模糊滑块两处范围不一致（`2–48` vs `0–60`） | `src/stores/useConfigStore.ts`, `src/App.tsx`, `crates/lumapane-overlay/src/toolbar.rs`, `src/pages/DarkGlassPage.tsx` | **P2** |

---

## 二、 硬红线合规与边界审视（编码前锁定）

所有方案严格对齐 [AGENTS.md](<../../AGENTS.md>) 与 [.agent/engineering.md](<../../.agent/engineering.md>) 的不可触碰红线：

1. **零低级输入钩子（`ARCH001`）**：全仓仍严格禁止 `WH_MOUSE_LL` / `WH_KEYBOARD_LL`。裁剪器拦截 `Enter`/`Esc` 采用窗口生命周期内临时的 `RegisterHotKey` / `UnregisterHotKey`，绝不挂钩子。
2. **外部窗口修改 WAL 铁律（`SAFETY001~002`）**：本次不绕过 `WindowStateRegistry` 修改任何外部窗口，不影响 `OriginalWindowStyle` 与 `OriginalWindowSnapshot` 对称性。
3. **焦点保护边界澄清（针对 UX-02）**：
   - 常规浮层（顶部工具栏、子面板、置顶边框、悬浮锚点、裁剪器、只读态 PiP 与 PiP 迷你控制栏）**100% 保持 `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW` 且 `WM_MOUSEACTIVATE -> MA_NOACTIVATE`**；
   - **唯一例外（显式交互键盘态）**：仅当用户在 PiP 中主动开启 **穿透交互模式（`interact_enabled == true`）** 并左键点击 PiP 内容区域（非四角缩放、非迷你栏）意图打字时，允许 `PipHostWindow`（自身自有句柄，非外部窗口）临时去掉 `WS_EX_NOACTIVATE` 并返回 `MA_ACTIVATE` 获取键盘焦点，以接收真实物理键盘的 `WM_KEYDOWN`/`WM_CHAR`/`WM_IME_CHAR` 并转发至目标窗口；一旦关闭交互模式或失焦（`WM_KILLFOCUS`），立即恢复 `WS_EX_NOACTIVATE`。
   - **说明**：不修改 `AGENTS.md` 红线本身，而在 [docs/product-spec.md](<../product-spec.md>) §2.4 中明确说明 PiP 交互键入态的按需焦点接管语义。
4. **后台零 WebView2 常驻与空闲 0% CPU**：运行态计数 2s 轮询仅存在于已打开的 React 设置窗内（`document.visibilityState === 'visible'`），关闭设置窗即 `destroy()` 销毁，不影响常驻守护进程内存与 CPU。

---

## 三、 分模块详细技术设计

### 3.1 统一原生浮层指针捕获底座（解决 UX-03）

#### 现状缺陷
`LayeredSurfaceWindow` 与 `PipHostWindow` 在 `WM_LBUTTONDOWN` 时均未调用 `SetCapture(hwnd)`，也未处理 `WM_CAPTURECHANGED`。一旦 50ms 轮询窗口期内鼠标移出浮层矩形，就会丢失 `WM_MOUSEMOVE` 与 `WM_LBUTTONUP`。

#### 设计方案
1. **事件模型扩展**：
   - 在 `crates/lumapane-overlay/src/layered_hwnd.rs` 的 `LayeredInputEvent` 新增 `CaptureLost`；在 `overlay_wnd_proc_inner` 中处理 `WM_CAPTURECHANGED => record_input_event(hwnd, LayeredInputEvent::CaptureLost)`。
   - 为 `LayeredSurfaceWindow` 提供两个受控方法：
     - `pub fn begin_mouse_capture(&self)`：调用 `SetCapture(self.hwnd)`；
     - `pub fn end_mouse_capture(&self)`：仅当 `GetCapture() == self.hwnd` 时调用 `ReleaseCapture()`。
   - 在 `crates/lumapane-overlay/src/pip.rs` 的 `PipHostInputEvent` 同样新增 `CaptureLost`，并在 `PipHostWindow` 提供 `begin_mouse_capture()` / `end_mouse_capture()` 及 `WM_CAPTURECHANGED` 捕获。
2. **四大拖拽面接入与防粘兜底**：
   - **HoverToolbar 滑块（`toolbar.rs`）**：按下命中 `slider_hit_client` 时调用 `subpanel_window.begin_mouse_capture()`；`active_drag.is_some()` 时忽略 `MouseLeave`（不再断拖！）；在 `MouseUp`、`CaptureLost` 或 `hide_all` 时调用 `end_mouse_capture()` 并清理 `active_drag`。
   - **FloatingAnchor 拖拽（`anchors.rs`）**：`MouseDown(Left)`（非菜单项）时调用 `entry.window.begin_mouse_capture()`；`MouseUp(Left)` / `CaptureLost` 时调用 `end_mouse_capture()` 并清理 `drag_session`；同时在 `tick()` 开头补一道物理按键安全阀：若 `drag_session.is_some()` 且 `!is_left_button_down()` 且本批无 `MouseUp`，立即收尾并清空 `drag_session`。
   - **PiP 拖拽与四角缩放（`pip.rs`）**：进入 `resize_session` 或非交互 `drag_session` 时调用 `session.host.begin_mouse_capture()`；在 `MouseUp`、`CaptureLost` 或按键物理抬起兜底时调用 `end_mouse_capture()`。
   - **Crop 选区/8 手柄/平移（`crop.rs`）**：`on_left_down` 启动拖拽手势时调用 `session.window.begin_mouse_capture()`；`on_left_up` 或 `CaptureLost` 时调用 `end_mouse_capture()` 并终止手势。

---

### 3.2 PiP 穿透交互真实键盘路由与缩放防跳变（解决 UX-02、UX-10）

#### UX-02：PiP Interact 物理键盘真实可用
1. **按需激活状态同步**：
   - 在 `PipHostTlsEntry` 新增 `allow_keyboard_activate: bool`（默认 `false`），由 `PipManager::toggle_interact` 在切换 `interact_enabled` 时同步。
   - `pip_host_wnd_proc_inner`：
     - `WM_MOUSEACTIVATE`：仅当 `allow_keyboard_activate == true` 且光标**不在四角缩放区**时返回 `MA_ACTIVATE`，否则严格返回 `MA_NOACTIVATE`；
     - `WM_LBUTTONDOWN`：若 `allow_keyboard_activate == true` 且不在四角缩放区，移除自有窗口 `WS_EX_NOACTIVATE`（保留 `WS_EX_TOOLWINDOW | WS_EX_LAYERED | WS_EX_TOPMOST`）并调用 `SetFocus(hwnd)`；
     - `WM_KILLFOCUS`：立即恢复自有窗口 `WS_EX_NOACTIVATE`；
     - 新增处理 `WM_IME_CHAR`（将中文输入法提交的 UTF-16 字符转为 `PipHostInputEvent::Char` 转发，支持中英文真实输入！）。
   - `PipManager::toggle_interact(..., false)` 或退出 PiP 时，强制恢复 `WS_EX_NOACTIVATE`。
2. **输入转发验证**：
   - 在 `crates/lumapane-overlay/src/interact.rs` 中确保点击 PiP 内部后，`focused_leaf_by_target` 命中目标子控件（如 `Edit`），且 `WM_KEYDOWN` / `WM_CHAR` / `WM_KEYUP` 转发到 `focused_leaf` 时同步处理回车、退格与中文字符。

#### UX-10：悬停放大态下的四角缩放基准稳定
- 在 `crates/lumapane-overlay/src/pip.rs` 的 `MouseDown(Left)` 分支命中 `hit_test_pip_corner` 时：
  - 若当前 `session.hover_zoomed == true`，立即以 `session.base_rect`（而非放大后的 `displayed_rect`）恢复窗口尺寸并以此作为 `PipResizeSession.start_rect`，重新计算 `corner_offset_x/y` 并设置 `session.hover_zoomed = false`，确保从 1.5× 放大态拖拽边角时基准尺寸平滑连续、绝不突增。

---

### 3.3 顶部工具栏与子面板全量体验闭环（解决 UX-04、UX-08）

#### UX-04：子面板配置回写与双向真同步
1. **新增轻量配置回写回调通道**：
   - 在 `crates/lumapane-core/src/protocol.rs` 定义枚举：
     ```rust
     #[derive(Debug, Clone, PartialEq)]
     pub enum OverlayConfigMutation {
         SetPipHideOriginal(bool),
         SetGlassBlurRadius(f32),
     }
     ```
   - `KernelSpawnOptions` 新增可选回调 `pub on_overlay_config_mutation: Option<Arc<dyn Fn(OverlayConfigMutation) + Send + Sync>>`。
   - `OverlayController::on_periodic_ui_tick` 返回结构体 `PeriodicOverlayOutput { pub window_actions: Vec<(HwndId, WindowAction)>, pub config_mutations: Vec<OverlayConfigMutation> }`（保持 `lumapane-overlay` 零依赖 `tauri`，遵守 `ARCH002`）。
2. **消除 50ms 弹回**：
   - `OverlayFeatureFlags` 新增 `pub pip_hide_original_override: Option<bool>` 与 `pub glass_blur_override: Option<f32>`；`ToolbarTargetState::from_registry_and_overlays` 优先采用 override，其次读 `config`！
   - 当用户点击 PiP 子面板“隐藏原窗”或拖动 Glass 模糊滑块时：
     1. `OverlayManager` 立即更新 `pip.set_hide_original_override(hide)` / `overlay.pending_glass_blur_override = Some(radius)`（即使 `d3d_filters` 尚未懒加载也能保留值并更新渲染！）；
     2. 通过 `config_mutations` 通知 `src-tauri` 主宿主调用 `ConfigCoordinator::patch_with_hooks`（300ms 防抖落盘 + `emit("config-updated")` 广播前端设置中心）。
3. **统一模糊半径范围（同步解决 UX-17b）**：
   - `lumapane-core`、`toolbar.rs` 与 `DarkGlassPage.tsx` 统一将 `glass_blur_radius` 钳制与滑块区间对齐为 **`2.0..=48.0 px`**。

#### UX-08：非前台悬停、不挡标题栏、折叠下拉箭头与原生 Tooltip
1. **支持悬停任意可见窗口（含非前台/已置顶窗口）**：
   - 在 `crates/lumapane-overlay/src/toolbar.rs` 的 `collect_candidate_targets` 中，新增“指针正下方最顶层合法窗口”探测：
     - 通过 `WindowFromPoint(cursor)` → `GetAncestor(GA_ROOT)` 解析目标句柄 `under_cursor_hwnd`；
     - 经过 `is_eligible_toolbar_target`、非 `excluded_pid` 及 `CompiledAppRules::is_window_allowed` 校验后加入候选集（优先级：已展开目标 > 指针下点击穿透幽灵窗 > 指针下可见窗 > 前台窗）。
   - 效果：在左边编辑器打字时，鼠标滑到右边已置顶窗口顶部即可直接唤出工具栏，**全程零焦点抢占**。
2. **与设置页预览一致的几何排布 + 折叠下拉箭头**：
   - **`CenterArrow` 模式**：
     - 将顶边感应带收窄为紧贴上沿的 `TRIGGER_CENTER_HEIGHT_DIP = 10.0`（宽 `128dp`），大幅降低操作浏览器/VS Code 标签页时的误触发；
     - 指针进入感应带后（在 `hover_delay_ms` 等待期内）**立即在顶边居中渲染一个 `36×14dp` 的半透明下拉箭头指示翼**，提供明确的空间反馈；
     - 展开后的主胶囊定位在**标题栏下方**（`raw_y = target_bounds.top + scale_dip_to_px(34.0, dpi)`，保证与 `ToolbarPreviewMock` 视觉一致，不遮盖顶部标签栏/标题栏拖拽区）。
   - **`MinimizeButton` 模式**：
     - 展开后的主胶囊改为**右对齐挂在三键正下方**（`raw_x = target_bounds.right - total_w - pad`，`raw_y = trigger_zone.bottom + scale_dip_to_px(4.0, dpi)`），彻底避免遮挡最小化/最大化/关闭按钮。
   - **悬停桥接安全区**：`is_cursor_in_safe_envelope` 自动把 `trigger_zone` 与 `capsule_rect` 之间的垂直走廊纳入安全区，鼠标从顶边下拉进入胶囊绝不闪退。
3. **原生 Direct2D 中文 Tooltip**：
   - 在 `HoverToolbarOverlay` 与 `PipManager` 的 `PipMiniBar` 内置轻量 Tooltip 浮层（复用 `LayeredSurfaceWindow`，`click_through: true`，`WS_EX_NOACTIVATE`），悬停任意图标超过 `260ms` 即在按钮正上方/下方显示简洁中文说明：
     - 主工具栏：`画中画 (PiP)` / `智能暗黑` / `窗口置顶` / `悬浮锚点` / `毛玻璃滤镜` / `透明度与点击穿透`；
     - PiP 迷你栏：`还原原窗口` / `穿透交互模式` / `局部裁剪` / `冻结/恢复实时画面` / `左键半透明 · 右键点击穿透` / `关闭画中画`。

---

### 3.4 全局热键靶向修正、冲突启动提醒与录制期防吞键（解决 UX-01、UX-05、UX-06）

#### UX-01：启动热键冲突显性提醒与快捷修复入口
1. **动态托盘状态与菜单入口**（`src-tauri/src/tray.rs`）：
   - 每次 `HotkeyBridge::init` 或 `rebind_hotkeys` 后，统计 `SystemConflict` / `InternalConflict` / `Invalid` 数量 `conflict_count`；
   - `conflict_count > 0` 时：
     - 动态更新托盘 Tooltip 为 `"LumaPane — 检测到 {n} 项快捷键冲突（右键或双击修复）"`；
     - 在托盘右键菜单顶部动态插入 `"⚠ {n} 项快捷键冲突 — 前往修复"`（ID：`fix_hotkey_conflicts`），点击即打开设置中心并发送 `"navigate-section"` 事件直接跳转 `hotkeys-macros` 页。
2. **首次启动冲突原生提示**：
   - 启动完成若 `conflict_count > 0`，在非测试隔离环境（未设 `LUMAPANE_DATA_DIR`）下，通过轻量 Win32 `MessageBoxW` 非阻塞异步提示或系统托盘气泡通知（复用原生 `NOTIFYICONDATAW` / `NIF_INFO`，零新增外部依赖）提醒冲突键名（如 `Alt+Z、Alt+A、Alt+X 已被其他软件占用，请在设置中心修改`），点击气泡或托盘菜单直达热键设置页。
   - 保留现有默认热键兼容性（不破坏已有 `config.json` 与测试预期），但同时在 `HotkeysMacrosPage` 冲突横幅中提供**一键应用推荐无冲突预设**按钮（将冲突项自动换绑为 `Ctrl+Alt+Z` / `Ctrl+Alt+A` / `Ctrl+Alt+X` 等高可用组合）。

#### UX-05：智能热键靶向解析（不再盲目锁死 `GetForegroundWindow()`）
- 在 `KernelRuntime` 新增统一靶向函数 `resolve_target_for_foreground_action(&self, fg_action: ForegroundAction) -> Option<HwndId>`：
  1. **`ToggleClickThrough`**：优先查询鼠标指针当前命中的 `click_through == true` 受管窗口（按 TopMost 优先）；若命中则直接返回该幽灵窗口句柄将其解除穿透！若未命中指针下幽灵窗，再回退到 `GetForegroundWindow()`。
  2. **`TogglePipInteract`**：优先取指针所在的活跃 `PipHost` 对应源窗口；若指针不在任何 PiP 上，取最近一次交互/创建的唯一或最近活跃 PiP 源窗口；均无时再回退前台窗口。
  3. **`TogglePip` / `StartPipCrop`**：若指针正停留在某个活跃 `PipHost` 上，直接返回该 PiP 的源窗口（按 `Alt+Q` 即退出该 PiP、按 `Alt+C` 即重裁该 PiP）；否则回退 `GetForegroundWindow()`。
  4. **其余动作（`ToggleTopmost` / `ToggleOpacityPreset` / `ToggleDark` / `ToggleGlass` / `ToggleAnchor`）**：保持作用于 `GetForegroundWindow()`。

#### UX-06：录制热键期暂停全局 `RegisterHotKey`
1. **新增 IPC 命令**：`set_hotkeys_suspended(suspended: bool)`（注册在 `src-tauri/src/commands.rs` 与 `src/lib/ipc/`）。
2. **后端实现（`HotkeyBridge`）**：
   - `set_suspended(app, true)`：在主线程注销当前已注册的 OS 热键，但不改动 `AppConfig` 与 `coordinator.hotkey_statuses`；
   - `set_suspended(app, false)`：幂等重新注册当前 `config.hotkeys`；
   - **防卡死双保险**：在 `settings_window.rs` 的 `WindowEvent::CloseRequested` 及 `Destroyed` 钩子中**强制调用 `hotkeys.set_suspended(app, false)`**，即使前端异常崩溃或用户直接关窗也绝不遗留热键失灵。
3. **前端接入（`HotkeyRecorder.tsx`）**：
   - 进入 `recording = true` 时调 `ipcClient.setHotkeysSuspended(true)`；
   - 完成录制、按 `Esc` 取消、失焦（`onBlur`）或组件卸载（`useEffect` cleanup）时调 `ipcClient.setHotkeysSuspended(false)`。

---

### 3.5 悬停恢复不透明安全过滤与裁剪器键盘防透传（解决 UX-07、UX-09）

#### UX-07：`HoverOpacityAnimator` 三重防误触
修改 `crates/lumapane-win32/src/hover_timer.rs` 的 `poll_with_cursor`：
1. **穿透窗豁免**：`candidates` 过滤条件增加 `&& !entry.click_through`；当某窗口开启 `click_through` 时若正处于 `hover_restored == true`，立即取消动画轨并恢复 `target_alpha`，保证“置顶 + 半透明 + 穿透”对照底层操作绝不发白遮挡。
2. **滑块预览豁免**：`poll_with_cursor` 新增参数 `suppressed_hwnd: Option<HwndId>`；当 `OverlayManager` 检测到 `HoverToolbarOverlay` 正打开 `Opacity` 子面板或正在拖动透明度滑块时，将 `active_target_hwnd()` 传入 `suppressed_hwnd`，暂停对该窗口的“移入恢复 100%”，让拖拽滑块时实时看见真实半透明效果。
3. **遮挡/隐身检查**：除 `!is_window_minimized(hwnd)` 外，增加 `!is_window_cloaked(hwnd)` 及 `is_cursor_directly_over_window(hwnd, cursor)`（经 `WindowFromPoint` + `GetAncestor(GA_ROOT)` 确认指针所在最顶层非浮层窗口正是 `hwnd`），避免窗口被其他软件遮住时在背后偷偷变不透明。

#### UX-09：裁剪器 `Enter` / `Esc` 零透传拦截
- 修改 `crates/lumapane-overlay/src/crop.rs`：
  - 在 `CropSession` 创建时（`start_for_window`），调用 Win32 `RegisterHotKey(session.window.hwnd(), HOTKEY_ID_CROP_CONFIRM, HOT_KEY_MODIFIERS(0), VK_RETURN.0 as u32)` 与 `RegisterHotKey(session.window.hwnd(), HOTKEY_ID_CROP_CANCEL, HOT_KEY_MODIFIERS(0), VK_ESCAPE.0 as u32)`；
  - 在 `LayeredSurfaceWindow` 的 `overlay_wnd_proc_inner` 新增 `WM_HOTKEY` 捕获，记录 `LayeredInputEvent::HotKey { id }`；
  - 在 `CropSession::drop` 中强制调用 `UnregisterHotKey` 清理，确保 `Enter` / `Esc` **被操作系统级消费、绝不透传给底层窗口**，同时保持 `CropSelector` 零焦点抢占且零 `WH_KEYBOARD_LL`。
  - 若极端情况下 `RegisterHotKey` 失败（被他方占用），再安全降级回原有的边缘触发 `GetAsyncKeyState` 兜底。

---

### 3.6 设置中心前端体验全量修复（解决 UX-11 ~ UX-17）

1. **UX-11（Toast 自动消失 + 悬浮不占位 + 拖拽后连续点击稳定）**：
   - `useConfigStore.ts`：为 `pushToast` 挂载模块级定时器（`success` / `info` `3200ms` 自动关闭；`warning` `5500ms`；`error` 保持手动关闭），新 Toast 到来或手动关闭时清理旧定时器。
   - `App.tsx`：将 Toast 从 `<main>` 内的 `sticky top-0` 改为右上角悬浮 `fixed top-4 right-6 z-40 max-w-md pointer-events-none`（内卡片 `pointer-events-auto`），彻底消除布局挤压与遮挡滚动内容；
   - `ToolbarPreviewMock.tsx`：排查 `@dnd-kit` 拖拽释放后 200ms CSS 过渡导致紧邻开关点击漂移问题，在释放后禁用非拖拽行冗余位移动画并补充测试覆盖。
2. **UX-12（切页重置滚动条）**：
   - `App.tsx` 给 `<main>` 绑定 `mainScrollRef`，`useEffect` 监听 `activeKey` 变化调用 `mainScrollRef.current?.scrollTo({ top: 0 })`。
3. **UX-13（真正可用的中英双语 i18n）**：
   - 新建零依赖强类型词典 `src/lib/i18n.ts`（含 `zh-CN` / `en-US` 两套完整翻译表与 `useI18n()` Hook），覆盖侧边栏、8 大设置页、所有业务组件、Toast、弹窗与错误提示；
   - Rust 侧 `src-tauri/src/tray.rs` 提供 `update_tray_language(app, lang)`，配置 `general.language` 变更时实时重建托盘菜单与 Tooltip 的中/英文文案。
4. **UX-14（真正透出 Win11 Mica 材质）**：
   - `src/styles/globals.css`：新增 `--surface-window-root: transparent`（仅在 Tauri 环境给 `document.documentElement` 挂 `data-tauri-mica="true"` 时启用 `html, body, #root { background-color: transparent; }`，纯浏览器模式保持实体底色防白屏），并将 `<main>` 在 Mica 模式下使用轻半透明画布（浅色 `rgba(248, 250, 252, 0.80)` / 深色 `rgba(28, 28, 28, 0.80)`），让侧边栏与窗口主体真实透出 Windows 11 Mica 桌面色彩。
5. **UX-15（管理员常驻与自启诚实反馈）**：
   - `src-tauri/src/commands.rs`：`maybe_sync_os_autostart` 返回 `AutostartSyncReport { synced: bool, downgraded_to_user_run: bool, warning: Option<String> }` 并附加到 `PatchConfigResult.warnings: Vec<String>`（`#[serde(default)]` 向后兼容）；
   - `useConfigStore.ts`：收到 `warnings` 时弹出 `warning` Toast 明确告知原因（例如“当前为普通权限，已暂以普通用户模式登记自启；请点击「立即提权重启」升级为零 UAC 管理员计划任务自启”或注册失败原因）；
   - `GeneralPage.tsx`：开启 `runAsAdmin` 但 `!isElevated` 时，在卡片内直接高亮引导提示条与“立即提权重启”按钮。
6. **UX-16（应用规则完整闭环）**：
   - **互斥滤镜**：`AppRulesPage.tsx` 规则编辑弹窗中，开启 `darkMode` 自动关闭 `glassMode`（反之亦然），并显示“暗黑与毛玻璃滤镜互斥”说明；
   - **禁止保存空规则**：若 5 项动作开关全关且无 `pipCropNorm`，校验拦截并提示“请至少启用一项自动窗口动作”；
   - **一键捕获当前活跃/受管窗口（含 PiP 裁剪框 `pipCropNorm`）**：
     - 新增 IPC 命令 `list_managed_windows_for_profile()`（或扩展 `RunningAppInfo` 附带当前受管状态快照 `active_state: Option<ManagedWindowProfileSnapshot>`，含 `topmost`/`opacity_percent`/`click_through`/`dark_mode`/`glass_mode`/`pip_crop_norm`）；
     - 在 `AppRulesPage.tsx` “新增规则”弹窗的“快速从运行中窗口填充”区域，若该窗口当前已有 LumaPane 增强态（置顶/透明/滤镜/PiP 裁剪区），**一键回填其进程名、类名及全部实时状态与 `pipCropNorm`**，并在已保存规则卡片上展示 `PiP 裁剪 (x%, y%, w×h)` 徽章及单独清除裁剪框按钮。
7. **UX-17（运行态计数自动刷新 + 模糊范围统一）**：
   - `App.tsx`：挂载 `useEffect` 在设置窗可见时每 `2000ms` 静默调用 `refreshRuntimeStatus({ silent: true })`（静默失败不弹干扰 Toast），侧边栏与 `GeneralPage`、`DarkGlassPage` 实时反映桌面置顶/PiP/滤镜数量变化；窗口不可见或销毁即停止轮询。

---

## 四、 跨端契约与公共接口变更清单

| 层级 | 变更对象 | 变更内容（均向后兼容） |
| --- | --- | --- |
| `lumapane-core` | `OverlayConfigMutation` | 新增枚举：`SetPipHideOriginal(bool)`、`SetGlassBlurRadius(f32)` |
| `lumapane-core` | `PatchConfigResult` | 新增 `#[serde(default)] pub warnings: Vec<String>` |
| `lumapane-core` | `RunningAppInfo` | 新增 `#[serde(default)] pub active_profile_snapshot: Option<ManagedWindowProfileSnapshot>` |
| `lumapane-core` | `FiltersConfig` | 统一 `glass_blur_radius` 合法钳制范围为 `2.0..=48.0` |
| `lumapane-win32` | `OverlayController` | `on_periodic_ui_tick` 返回 `PeriodicOverlayOutput`；新增 `resolve_hotkey_target_override` 与 `opacity_hover_suppressed_hwnd` 查询钩子 |
| `lumapane-win32` | `HoverOpacityAnimator` | `poll_with_cursor` 增加 `suppressed_hwnd: Option<HwndId>`，过滤 `click_through` 与遮挡窗 |
| `lumapane-overlay` | `LayeredSurfaceWindow` / `PipHostWindow` | 新增 `begin_mouse_capture` / `end_mouse_capture`、`CaptureLost`、`HotKey`、`WM_IME_CHAR` 与 PiP 交互按需键盘焦点切换 |
| `src-tauri` | IPC Commands（12 → 13） | 新增 `set_hotkeys_suspended(suspended: bool)`；新增 `"navigate-section"` 事件；`tray.rs` 支持冲突警告与中英动态切换 |
| `src/` | `src/lib/i18n.ts`、`src/lib/ipc/` | 新增中英双语底座；`ipcClient` 增加 `setHotkeysSuspended` 与 `onNavigateSection` |

---

## 五、 验收与测试策略

1. **静态门禁与构建**：每次提交必跑 `pnpm check`（含 `ARCH001~002`、`SAFETY001~003`、`LOG001`、`FE001~003`、`BROWSER001~002`、`cargo clippy -- -D warnings`、`tsc --noEmit`）。
2. **Rust 单元与 Win32 真实窗口集成测试**：
   - `lumapane-core`：校验 `glass_blur_radius` 边界、`PatchConfigResult.warnings` 序列化与 `SavedAppProfile` 互斥/非空校验；
   - `lumapane-win32`：`hover_and_privilege_test` 新增用例验证 `click_through` 豁免、`suppressed_hwnd` 豁免、遮挡豁免，以及智能热键靶向（指针下幽灵窗优先解除穿透）；
   - `lumapane-overlay`：
     - `toolbar_overlay_test`：验证非前台窗口悬停触发、折叠下拉箭头态、标题栏下方/三键下方不遮挡几何、滑块捕获跨界不中断、子面板 `SetPipHideOriginal`/`SetGlassBlurRadius` 无弹回、Tooltip 显示；
     - `pip_overlay_test` & `interact_overlay_test`：验证 Interact 按需 `MA_ACTIVATE` + 物理 `WM_CHAR`/`WM_IME_CHAR` 路由、放大态拽角不拉爆基准尺寸、快拖 `CaptureLost` 收尾；
     - `anchor_overlay_test` & `crop_overlay_test`：验证 `SetCapture`/`CaptureLost` 防黏鼠标、裁剪器 `WM_HOTKEY` 消费 `Enter`/`Esc` 且销毁后反注册；
   - `src-tauri`：`cargo test -p lumapane --lib` 验证 `set_suspended`、冲突托盘文案与 `AutostartSyncReport` 警告回传。
3. **前端单测与真实浏览器连点测试**：
   - `pnpm vitest run`：覆盖 Toast 自动消失、切页滚动归零、i18n 中英切换、Mica 透明标记、互斥滤镜与空规则拦截、`HotkeyRecorder` 录制期调用 `setHotkeysSuspended(true/false)`、2s 静默轮询；
   - `pnpm test:browser -- --all --screenshots checkpoints --headless`：在真实无头 Edge 中修复并全绿通过 `settings-all-pages-mocked`、`hotkeys-and-app-rules-mocked`、`settings-live-sync` 及新增双语/Toast/滚动/冲突一键修复断言。
4. **真机桌面人工/解锁桌面 E2E 复核**：
   - 解锁物理桌面后执行 `cargo test -p lumapane-e2e -- --test-threads=1` 与 `pnpm build:app`，实机复核非前台工具栏、PiP 交互真实敲字、Mica 通透效果与托盘冲突提示。
