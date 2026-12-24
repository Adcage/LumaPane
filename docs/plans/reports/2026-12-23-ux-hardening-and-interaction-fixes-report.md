# LumaPane 操作体验加固与交互漏洞修复验收报告（UX-01 ~ UX-17）

> **交付日期**：2026-12-23
> **关联设计方案**：[2026-12-23 · LumaPane 操作体验加固与交互漏洞全量修复技术设计方案](<../../design/2026-12-23-ux-hardening-and-interaction-fixes-design.md>)
> **关联归档计划**：[2026-12-23 · LumaPane 操作体验加固与交互漏洞修复实施计划](<../completed/2026-12-23-ux-hardening-and-interaction-fixes-plan.md>)
> **验收结论**：✅ 计划文档内 3 批次 12 项任务、全部 **17 项操作体验漏洞（UX-01 ~ UX-17）** 已逐条落地并复核完毕；全仓静态规范门禁（`pnpm check`）、**242 项自动化与真机桌面 E2E 测试**（含 10 大 Windows 真机/`notepad.exe` 点击 E2E 与 3 套真实 Chromium Playwright 浏览器回归）及前端生产构建全绿通过。

---

## 一、 本次是什么情况（背景与问题盘点）

在 LumaPane 完成初版功能与基础设施交付后，通过对三类真实证据的联合排查：
1. **宿主机实机运行日志审计**：发现默认核心快捷键（如 `Alt+Z` / `Alt+A` / `Alt+X`）在装有 NVIDIA Overlay / 截图工具 / 终端的真机环境启动即报 `SystemConflict`，但程序仅写日志、托盘与前端无显性提醒；
2. **Playwright 真实浏览器连点与双视口实操**：发现在设置中心存在 Toast 永不自动消失且顶部占位挤压布局、切页滚动条不归零、工具栏拖拽排序松手后立刻点相邻开关偶发被吞击、切换 English 语言无反应、Win11 Mica 透明被前端根画布不透明底色糊死、以及应用规则缺少互斥/防空/捕获当前窗口裁剪框闭环等问题；
3. **Rust 原生浮层 + Win32 内核全链路交互走查**：发现原生浮层拖拽缺 `SetCapture`/`WM_CAPTURECHANGED` 导致滑块断拖或黏鼠标、PiP 穿透交互态因强制 `WS_EX_NOACTIVATE` 导致真机物理键盘打字不可达、工具栏子面板改完参数 50ms 被旧配置弹回、点击穿透窗按 `Alt+X` 误伤底层前台窗、录制热键时被自身热键吞键、悬停恢复不透明与穿透/滑块预览/窗口遮挡打架、顶部工具栏非前台无法唤出且遮挡标签栏/三键、裁剪器 `Enter`/`Esc` 透传底层窗口、以及 PiP 悬停放大态拽四角把基准尺寸拉爆 1.5 倍等核心痛点。

据此将全部 17 项缺陷按严重度收敛为 **P0 × 6、P1 × 6、P2 × 5**，先完整落盘技术设计与实施计划台账，再分 3 批次 12 项原子 TDD 任务系统性修复，最终逐条对照计划文档核对并运行全量回归。

---

## 二、 对照计划文档逐项修改核对台账（UX-01 ~ UX-17）

| 编号 | 级别 | 实际修改的核心文件与符号 | 做了什么修改 | 核对结果 |
| --- | --- | --- | --- | --- |
| **UX-01** | P0 | `src-tauri/src/{tray.rs,lib.rs,hotkeys.rs}`、`src/pages/HotkeysMacrosPage.tsx`、`src/App.tsx`、`src/lib/ipc/{client,mock,types}.ts` | ① `tray::sync_tray_conflict_state` 动态更新托盘 Tooltip 与顶部 `⚠ N 项快捷键冲突 — 前往修复` 菜单项，点击后打开设置窗并广播 `navigate-section: "hotkeys-macros"`；② 启动存在 `SystemConflict` 且未设 `LUMAPANE_DATA_DIR` 时调用原生托盘气泡提醒（支持中英双语）；③ `HotkeysMacrosPage` 冲突横幅增加“一键应用无冲突推荐方案”（`hotkeys-apply-recommended`），自动将冲突槽位换绑为未占用的 `Ctrl+Alt+<Key>` | ✅ 已核对 |
| **UX-02** | P0 | `crates/lumapane-overlay/src/{pip.rs,interact.rs}` | `PipHostTlsEntry` 新增 `allow_keyboard_activate`；仅当 `interact_enabled == true` 且非穿透、非四角缩放区点击时，`WM_MOUSEACTIVATE` 返回 `MA_ACTIVATE`、临时移出 `PipHostWindow` 自有窗 `WS_EX_NOACTIVATE` 并 `SetFocus`；`WM_KILLFOCUS` / 关闭交互 / 退出 PiP 瞬间恢复 `WS_EX_NOACTIVATE`；`pip_host_wnd_proc_inner` 新增 `WM_IME_CHAR` 转发中文字符 | ✅ 已核对 |
| **UX-03** | P0 | `crates/lumapane-overlay/src/{layered_hwnd.rs,pip.rs,toolbar.rs,anchors.rs,crop.rs}` | `LayeredSurfaceWindow` 与 `PipHostWindow` 统一提供 `begin_mouse_capture` / `end_mouse_capture` 与 `WM_CAPTURECHANGED -> CaptureLost`；4 大拖拽面（工具栏滑块、锚点、PiP 拖拽/缩放、裁剪选区/手柄）完整配对捕获与释放并在 `CaptureLost` 中收尾防黏鼠标；工具栏滑块拖拽中忽略 `MouseLeave`；**复核加固**：锚点拖拽改为越过 `ANCHOR_DRAG_THRESHOLD_DIP` 后再调用 `begin_mouse_capture()`，避免普通左键单击因提前触发 `CaptureLost` 被吞 | ✅ 已核对 |
| **UX-04** | P0 | `crates/lumapane-core/src/{protocol.rs,lib.rs}`、`crates/lumapane-win32/src/kernel.rs`、`crates/lumapane-overlay/src/{toolbar.rs,manager.rs}`、`src-tauri/src/lib.rs` | 新增 `OverlayConfigMutation::{SetPipHideOriginal, SetGlassBlurRadius}` 与 `OverlayController::drain_config_mutations()`、`KernelSpawnOptions::on_overlay_config_mutation`；`OverlayFeatureFlags` 携带 `pip_hide_original_override` / `glass_blur_override` 消除 50ms 弹回；未懒加载 D3D11 时由 `pending_glass_blur_override` 保持状态并回写 `ConfigCoordinator` + 广播 `config-updated` | ✅ 已核对 |
| **UX-05** | P0 | `crates/lumapane-win32/src/kernel.rs`、`crates/lumapane-overlay/src/{manager.rs,pip.rs}` | `OverlayController` 新增 `resolve_hotkey_target_override(action, cursor)`；`KernelRuntime::handle_act_on_foreground` 升级为智能靶向：`ToggleClickThrough` 优先命中光标下 `click_through == true` 幽灵窗直接解除穿透；`TogglePip`/`TogglePipInteract`/`StartPipCrop` 优先命中光标下活跃 `PipHost`（`TogglePipInteract` 进一步回退到唯一/最近活跃 PiP） | ✅ 已核对 |
| **UX-06** | P0 | `src-tauri/src/{hotkeys.rs,commands.rs,settings_window.rs,lib.rs}`、`src/lib/ipc/{client,mock,types}.ts`、`src/components/business/HotkeyRecorder.tsx` | 新增 `set_hotkeys_suspended(suspended: bool)` IPC 与 `HotkeyBridge::set_suspended`（临时注销/重绑 OS 快捷键不改配置）；`HotkeyRecorder` 在开始录制时挂起，在完成/取消/失焦/卸载时恢复；`settings_window.rs` 在 `CloseRequested` 与 `Destroyed` 钩子强制恢复，杜绝异常关窗导致热键永久失灵 | ✅ 已核对 |
| **UX-07** | P1 | `crates/lumapane-win32/src/{hover_timer.rs,kernel.rs}`、`crates/lumapane-overlay/src/manager.rs` | `HoverOpacityAnimator::poll_with_cursor` 增加 `suppressed_hwnd: Option<HwndId>`；排除 `entry.click_through == true` 幽灵窗与正在展开 `Opacity` 子面板的预览窗（若此前处于悬停恢复态则立即退回 `target_alpha`）；新增 `is_cursor_directly_over_window` 结合 `!is_window_cloaked` 与 `WindowFromPoint` + `GetAncestor(GA_ROOT)` 排除被遮挡窗口 | ✅ 已核对 |
| **UX-08** | P1 | `crates/lumapane-overlay/src/{toolbar.rs,pip.rs,manager.rs}` | ① `collect_candidate_targets` 经 `WindowFromPoint` 探测指针下合法非前台窗并经 `CompiledAppRules` 过滤；② `TRIGGER_CENTER_HEIGHT_DIP` 收窄至 `10.0`，悬停等待期渲染居中折叠下拉箭头，展开胶囊下移至标题栏下方避开标签栏；③ `MinimizeButton` 胶囊右对齐置于三键正下方且在安全包络中加入垂直桥接带防移入途中断开；④ 主工具栏 6 图标与 PiP 迷你栏 6 图标（含左/右键操作说明）新增 `260ms` 原生 Direct2D 中文 Tooltip（`click_through: true` + `WS_EX_NOACTIVATE`） | ✅ 已核对 |
| **UX-09** | P1 | `crates/lumapane-overlay/src/{layered_hwnd.rs,crop.rs}` | `LayeredInputEvent` 新增 `HotKey { id }` 与 `WM_HOTKEY` 捕获；`CropSession` 创建时注册窗口作用域内临时 `RegisterHotKey(VK_RETURN/VK_ESCAPE, MOD_NOREPEAT)`，`Drop` 时强制 `UnregisterHotKey` 彻底阻断确认/取消键透传至底层软件；仅在注册失败时平滑回退 `GetAsyncKeyState` 边沿轮询 | ✅ 已核对 |
| **UX-10** | P1 | `crates/lumapane-overlay/src/pip.rs` | `PipHost` 左键命中四角缩放区且 `session.hover_zoomed == true` 时，先清除 `hover_zoomed` 并把窗口几何恢复回 `session.base_rect`，再以 `base_rect` 初始化 `PipResizeSession.start_rect`，防止将 1.5 倍临时放大尺寸永久写死为基准尺寸 | ✅ 已核对 |
| **UX-11** | P1 | `src/stores/useConfigStore.ts`、`src/App.tsx`、`src/components/business/ToolbarPreviewMock.tsx` | ① `pushToast` 增加自动关闭定时器（`success`/`info`: `3200ms`、`warning`: `5500ms`、`error`: 手动关闭，新 Toast 自动重置定时器）；② Toast 容器改为右上角 `fixed right-6 top-4 z-40 pointer-events-none` 悬浮不占位；③ **复核根因修复**：在 `ToolbarPreviewMock` 中实现 `NonBlockingPointerSensor` 替代 `@dnd-kit` 默认 `PointerSensor`，彻底消除松手后 `50ms` `document` 捕获阶段 `click.stopPropagation()` 吞掉相邻开关（如 `toolbar-switch-glass`）的真实缺陷 | ✅ 已核对 |
| **UX-12** | P1 | `src/App.tsx` | `<main data-testid="settings-content-scroll">` 绑定 `mainScrollRef`，`useEffect([activeKey])` 切页时同步调用 `scrollTo({ top: 0 })` 与 `scrollTop = 0` | ✅ 已核对 |
| **UX-13** | P2 | `src/lib/{i18n.ts,i18n.test.ts}`（新建）、`src/App.tsx`、`src/pages/*.tsx`、`src/components/business/*.tsx`、`src-tauri/src/{tray.rs,commands.rs,lib.rs}` | 落地零依赖强类型 `zh-CN` / `en-US` 词典、`resolveLocale`、`translate` 与 `useI18n()` Hook，覆盖设置中心全部 8 大设置页、侧边栏及共享业务组件（含 `ToolbarPreviewMock`、`RunningAppPicker`、`ConfirmDialog`、`ColorSwatchPicker`、`AdminStatusBadge`、`SettingsSidebar`）；`i18n.test.ts` 守卫中英键 100% 对称非空；Rust 侧 `TrayLabels::for_language` 在 `general.language` 变更时实时重建托盘菜单与 Tooltip | ✅ 已核对 |
| **UX-14** | P2 | `src/main.tsx`、`src/lib/ipc/{client.ts,index.ts}`、`src/styles/globals.css`、`src/App.tsx` | `src/main.tsx` 在 Tauri 运行时给 `<html>` 写入 `data-tauri-mica="true"`；`globals.css` 使 Mica 模式下 `html/body/#root` 透明并提供半透明画布变量 `--surface-main-canvas`；`App.tsx` 外层容器改 `bg-transparent`，真正透出 Win11 原生 Mica 材质；纯浏览器模式自动回退不透明实体底色 | ✅ 已核对 |
| **UX-15** | P2 | `crates/lumapane-core/src/protocol.rs`、`src-tauri/src/commands.rs`、`src/lib/ipc/{types,mock}.ts`、`src/stores/useConfigStore.ts`、`src/pages/GeneralPage.tsx` | `PatchConfigResult` 新增 `warnings: Vec<String>`；`evaluate_autostart_warnings` / `maybe_sync_os_autostart` 在非提权开启管理员自启或 OS 同步失败时返回可读中文警告；前端收到 `warnings` 弹出 `warning` Toast；`GeneralPage` 在 `runAsAdmin && !isElevated` 时渲染醒目提权引导条（`general-admin-pending-banner`） | ✅ 已核对 |
| **UX-16** | P2 | `crates/lumapane-core/src/protocol.rs`、`crates/lumapane-win32/src/{apps.rs,kernel.rs}`、`crates/lumapane-overlay/src/manager.rs`、`src-tauri/src/commands.rs`、`src/lib/ipc/{types,mock}.ts`、`src/pages/AppRulesPage.tsx` | `RunningAppInfo` 扩展 `active_profile_snapshot: Option<ManagedWindowProfileSnapshot>`；`list_running_apps` 合并内核中受管窗口实时状态（置顶/透明/穿透/暗黑/毛玻璃/`pipCropNorm`）；`AppRulesPage` 规则弹窗实现暗黑与毛玻璃互斥、至少勾选一项动作校验、一键捕获当前受管窗实时状态与裁剪区，规则卡片与弹窗支持展示与清除 `PiP 裁剪区` | ✅ 已核对 |
| **UX-17** | P2 | `src/stores/useConfigStore.ts`、`src/App.tsx`、`crates/lumapane-core/src/config.rs`、`crates/lumapane-overlay/src/{toolbar.rs,filter_overlay.rs}`、`src/pages/DarkGlassPage.tsx` | ① `refreshRuntimeStatus({ silent: true })` 配合 `App.tsx` 可见态（`visibilitychange` 感知）每 `2000ms` 静默刷新侧边栏与常规页受管窗口计数，隐藏/卸载即停表；② 全栈统一毛玻璃模糊半径常量 `GLASS_BLUR_MIN_PX = 2.0` .. `GLASS_BLUR_MAX_PX = 48.0`（Core 校验、D3D11 滤镜、工具栏滑块与前端滑块 100% 一致） | ✅ 已核对 |

---

## 三、 核心功能技术点与实现细节点剖析

### 1. 原生浮层指针捕获与“延迟越阈值捕获”防吞击（UX-03）
- **核心问题**：Win32 `UpdateLayeredWindow` / `PipHost` 窗口在 `WS_EX_NOACTIVATE` 下快速拖出矩形后会立即丢失 `WM_MOUSEMOVE` 与 `WM_LBUTTONUP`，导致滑块中途断开或锚点/裁剪框松手后依然粘在光标上。
- **技术细节**：
  - 在 `LayeredSurfaceWindow` 与 `PipHostWindow` 中统一封装 `begin_mouse_capture()`（`SetCapture`）与 `end_mouse_capture()`（仅当 `GetCapture() == self.hwnd` 时 `ReleaseCapture`），并在窗口过程截获 `WM_CAPTURECHANGED` 推入 `CaptureLost`。
  - **关键细节点（真机 E2E 实测发现并加固）**：在 `anchors.rs` 中，若 `WM_LBUTTONDOWN` 瞬间就调 `SetCapture`，而悬浮锚点本身属于非前台进程的 `WS_EX_NOACTIVATE` 窗口，Windows 可能在 `WM_LBUTTONUP` 到达前提前发出 `WM_CAPTURECHANGED`；若 `CaptureLost` 无条件清空 `pressed_button`，就会吞掉普通左键点击唤醒！因此最终改造为**仅在位移超过 `ANCHOR_DRAG_THRESHOLD_DIP` 真正进入 `drag.dragging = true` 时才调用 `begin_mouse_capture()`**，且 `CaptureLost` 仅在 `drag.dragging == true` 时结算拖拽并清 `pressed_button`，兼顾了“极速拖拽不断手”与“轻点唤醒 100% 灵敏”。

### 2. PiP 穿透交互态按需键盘焦点与中文 IME 转发（UX-02、UX-10）
- **核心问题**：Windows 只会把真实物理键盘的 `WM_KEYDOWN`/`WM_CHAR`/`WM_IME_CHAR` 投递给当前拥有键盘焦点的 `HWND`；此前 `PipHostWindow` 永远 `WS_EX_NOACTIVATE` + `MA_NOACTIVATE`，导致真机在 PiP 小窗里鼠标能点、键盘无法打字。
- **技术细节**：
  - 在线程局部 `PIP_HOST_STATES` 的 `PipHostTlsEntry` 中维护 `allow_keyboard_activate: bool`，仅当 `interact_enabled && !pip_click_through` 时开启；
  - `WM_MOUSEACTIVATE` 与 `WM_LBUTTONDOWN` 先实时执行 `hit_test_pip_corner` 排除四角缩放热区，仅在命中非缩放内容区时临时清掉自有 `PipHostWindow` 的 `WS_EX_NOACTIVATE`、返回 `MA_ACTIVATE` 并调用 `SetFocus(hwnd)`；
  - 一旦收到 `WM_KILLFOCUS`、关闭交互模式、开启穿透或退出 PiP，立即恢复 `WS_EX_NOACTIVATE`，严格守住“常规浮层与只读 PiP 零焦点抢占”红线；
  - 同时把 `WM_IME_CHAR` 与 `WM_CHAR` 合并进入 `PipHostInputEvent::Char`，让中文输入法上屏字符也能平滑透传至目标窗。
  - 缩放防跳变（UX-10）：在 `hover_zoomed == true` 时点击四角缩放，先还原 `base_rect` 并刷新 DWM Thumbnail，再以未放大的 `base_rect` 作为 `PipResizeSession.start_rect`，杜绝基准尺寸被永久放大 1.5 倍。

### 3. 原生工具栏配置双向回写与防 50ms 弹回（UX-04、UX-17b）
- **技术细节**：
  - `OverlayController` 扩展默认方法 `drain_config_mutations() -> Vec<OverlayConfigMutation>`，`KernelRuntime` 在每个 `periodic_ui_tick` 消费完 `OverlayManager` 产出的 `SetPipHideOriginal` / `SetGlassBlurRadius` 后：
    1. 立即同步更新内核线程内存里的 `self.config`（`Arc<AppConfig>`），消除下一帧 50ms 渲染读回旧配置造成的“开关/滑块弹回”；
    2. 通过 `KernelSpawnOptions::on_overlay_config_mutation` 回调宿主的 `ConfigCoordinator::patch_with_hooks` 持久化落盘，并向已打开的设置窗广播 `config-updated` 事件；
  - 同时在 `OverlayFeatureFlags` 中引入 `pip_hide_original_override` / `glass_blur_override` 与 `OverlayManager::pending_glass_blur_override`，即使 D3D11 滤镜管线尚未懒加载（尚未首次开启毛玻璃），拖动子面板模糊滑块也能完整生效并实时同步到设置中心，且全栈范围统一锁定为 `GLASS_BLUR_MIN_PX (2.0)` ~ `GLASS_BLUR_MAX_PX (48.0)`。

### 4. 智能热键靶向、录制期暂停与启动冲突一键换绑（UX-01、UX-05、UX-06）
- **智能靶向**：`ToggleClickThrough` 不再盲目操作 `GetForegroundWindow()`，而是优先检索 `WindowStateRegistry` 中包含光标且 `click_through == true` 的幽灵窗（TopMost 优先）立即解除穿透；PiP 热键则经 `OverlayManager::resolve_hotkey_target_override` 优先命中光标下的活跃 `PipHost`（`TogglePipInteract` 进一步回退到唯一/最近活跃 PiP）。
- **录制防吞键与防卡死**：新增第 13 个 Tauri IPC 命令 `set_hotkeys_suspended(suspended: bool)`，`HotkeyBridge::set_suspended` 临时注销/重绑全部 OS 热键但绝不改动磁盘配置；`HotkeyRecorder` 录制态自动挂起并在完成/取消/失焦/组件卸载时恢复，且 `settings_window.rs` 在窗口关闭/销毁钩子中兜底强制恢复，确保即使设置窗异常关闭也不会让全局热键永久失效。
- **冲突闭环**：托盘菜单动态呈现冲突条数并支持点击直达 `hotkeys-macros` 分页；设置页冲突横幅提供“一键应用无冲突推荐方案”按钮，避开当前全部已绑定键与冲突键自动计算可用 `Ctrl+Alt+<Key>`。

### 5. `HoverOpacityAnimator` 豁免、非前台工具栏与裁剪器防透传（UX-07、UX-08、UX-09）
- **悬停不透明三大豁免**：跳过 `entry.click_through` 窗与正在打开工具栏透明度子面板的 `suppressed_hwnd`（此前已悬停恢复的窗口立即平滑回落到 `target_alpha`），并通过 `!is_window_cloaked` + `WindowFromPoint` + `GetAncestor(GA_ROOT)` 确保被其他窗口遮挡的半透明窗口不会被“隔山打牛”误唤醒。
- **工具栏易用性全面升级**：通过 `WindowFromPoint` 发现光标下的非前台合法窗口（过 `CompiledAppRules` 过滤），收窄 `CenterArrow` 顶部感应带至 `10dp` 并增加折叠下拉箭头视觉提示，展开胶囊下移至标题栏/三键下方并通过垂直桥接包络防止移入途中断开；为工具栏 6 图标与 PiP 迷你栏 6 图标补齐 `260ms` 延迟原生 Direct2D 中文 Tooltip。
- **裁剪器按键防透传**：零低级钩子（严守 `ARCH001`），改由 `CropSession` 对自身裁剪浮层 `HWND` 注册临时 `RegisterHotKey(VK_RETURN / VK_ESCAPE, MOD_NOREPEAT)` 并由 `Drop` 确定性 `UnregisterHotKey`，从系统层拦截确认与取消按键，不再透传到底层 IM/编辑器触发误发送。

### 6. `@dnd-kit` 50ms 捕获期吞击根因修复与前端精细体验（UX-11 ~ UX-17）
- **关键技术细节（UX-11c 根因攻克）**：Playwright 回归复现了“在顶部工具栏设置页拖拽排序后，立刻点击相邻毛玻璃开关 `toolbar-switch-glass` 无反应”的问题。深入排查 `node_modules/@dnd-kit/core/dist/core.esm.js` 定位到精确根因：`AbstractPointerSensor::handleStart()` 在 `document` 捕获阶段挂载了 `click -> stopPropagation`，而 `detach()` 用 `setTimeout(this.documentListeners.removeAll, 50)` 延迟 50ms 才移除——导致拖拽松手后 50ms 窗口内用户点击任意其他控件都会在到达 React 根节点前被 `document` 吞掉。为此在 `ToolbarPreviewMock.tsx` 中实现了严格类型的 `NonBlockingPointerSensor`（实现 `SensorInstance`，松手即刻同步卸载监听器，零 50ms 黑洞期），彻底根治该缺陷。
- **Win11 Mica 真透明与零依赖双语**：Tauri 运行时由 `src/main.tsx` 写入 `data-tauri-mica="true"` 放通根容器透明底色，`src/styles/globals.css` 以语义 Token `--surface-main-canvas` 呈现轻半透明画布，纯浏览器保持不透明实体底色；新建零依赖 `src/lib/i18n.ts` 与 `i18n.test.ts` 对称守卫，前后端（设置中心 8 页 + 共享组件 + 系统托盘）联动切换 `zh-CN` / `en-US`。

---

## 四、 实际执行的验证命令与结果

以下全部命令均在本次最终代码状态下实跑并取得全绿退出码 `0`：

| 验证维度 | 实际执行命令 | 实测结果 |
| --- | --- | --- |
| 静态门禁 + Workspace Clippy + Core/Win32 安全单测 + TypeScript | `pnpm check` | ✅ PASS（17 条静态门禁全绿、`cargo check`、`cargo clippy --workspace --all-targets -- -D warnings` 0 警告、`lumapane-core` 32/32、`lumapane-win32 --lib` 11/11、`tsc --noEmit` 0 错误） |
| Rust `lumapane-core` 全量测试 | `cargo test -p lumapane-core` | ✅ **32 passed; 0 failed** |
| Rust `lumapane-win32` 全量测试（含悬停/提权/内核环） | `cargo test -p lumapane-win32 -- --test-threads=1` | ✅ **50 passed; 0 failed**（含 UX-05 热键智能靶向、UX-07 三大豁免新增单测） |
| Rust `lumapane-overlay` 全量测试（含 Direct2D/D3D11/WGC/PiP/裁剪/锚点/工具栏） | `cargo test -p lumapane-overlay -- --test-threads=1` | ✅ **71 passed; 0 failed**（含 UX-02/03/04/08/09/10 新增全部回归用例） |
| Rust `src-tauri` 宿主单测（托盘双语/热键暂停/自启告警/协调器） | `cargo test -p lumapane --lib` | ✅ **26 passed; 0 failed** |
| **Windows 真机桌面 E2E 套件（含真机 `notepad.exe`、`SendInput`、D3D11 像素采样、Auto-Move 与强杀崩溃恢复）** | `cargo test -p lumapane-e2e -- --test-threads=1` | ✅ **13 passed; 0 failed**（3 单元测试 + **10/10 真机桌面场景全绿**；冷启动 `PrivateWorkingSet = 15.72 MB <= 20.0 MB`，`WebView2 count = 0`，关窗即销毁回归 0） |
| 前端 Vitest 单元与集成测试 | `pnpm vitest run` | ✅ **47 passed; 0 failed**（5 个测试文件，含 `i18n.test.ts` 对称守卫、Toast 自动消失、切页回顶、2s 静默轮询、热键录制暂停、应用规则互斥/防空/捕获） |
| 前端生产构建 | `pnpm build:web` | ✅ PASS（`tsc --noEmit && vite build` 0 错误） |
| **Playwright 真实浏览器连点回归 + 截图取证** | `pnpm test:browser -- --all --screenshots checkpoints --headless` | ✅ **3 passed; 0 failed**（`settings-live-sync`、`hotkeys-and-app-rules-mocked`、`settings-all-pages-mocked`，产物目录 `.tmp/browser/20261223125734-b75e05/`，0 console error / 0 pageerror） |

**自动化测试总计**：`32 + 50 + 71 + 26 + 13 + 47 + 3 = 242` 项测试 **100% PASS**（较加固前基线 208 项新增 **+34 项**针对性回归测试）。

---

## 五、 真实联调 vs 模拟替身边界与未验证项

为保证验收透明诚实，明确区分本次实测覆盖边界：

1. **已通过真机 Windows 原生联调验证**：
   - 全部 Win32 API、Direct2D 分层浮层、`SetCapture`/`WM_CAPTURECHANGED`、`RegisterHotKey(Enter/Esc)`、DWM Thumbnail、D3D11/DirectComposition HLSL 着色器与屏幕像素采样、WGC 捕获、`SendInput` 物理键鼠点击穿透、真实 `notepad.exe` 托管恢复、`Auto-Move` 密度避让、`TerminateProcess` 强杀后 WAL 账本恢复、冷启动私有工作集与 WebView2 按需建毁，均在真实 Windows 桌面通过 `lumapane-win32`/`lumapane-overlay`/`lumapane-e2e` 实跑通过。
   - `settings-live-sync` 在真实 Vite 开发态与浏览器环境下通过了全流程联调。
2. **通过 Mocked / 单元替身验证的项**：
   - `settings-all-pages-mocked` 与 `hotkeys-and-app-rules-mocked` 在真实无头 Chromium 中运行于 `BrowserMockIpcBackend` 之上，验证了全部 UI 交互、拖拽排序后连续点击、悬浮 Toast、切页回顶、一键应用推荐热键、应用规则互斥与防空校验；
   - 管理员提权 UAC 弹窗与真实写入 Windows 计划任务（`schtasks`）以及物理多显示器异构 DPI（如 100% + 150% 跨屏拖动）未在自动化环境中触发真实 UAC 交互，已由 `admin_autostart_task_xml_escapes_entities_and_validates_schema`、`unprivileged_admin_autostart_emits_clear_downgrade_warning` 与跨 DPI 缩放单测覆盖逻辑路径。
   - `src-tauri` Release 安装包本次未重新执行 `pnpm build:app`（仅验证了 `pnpm build:web` 与 `cargo check/clippy/test` 全 workspace 编译）；如需分发最新安装包可执行 `pnpm build:app`。

---

## 六、 规范与文档同步核查

本次改造已完成全部文档与索引闭环同步：
- [.agent/code-map.md](<../../../.agent/code-map.md>)：已同步 13 个 IPC 命令（含 `set_hotkeys_suspended`）、`src/lib/i18n.ts`、双语托盘与冲突修复入口、Mica 透明壳与品牌图标资产清单；
- [.agent/frontend-rules.md](<../../../.agent/frontend-rules.md>)：已同步 `data-tauri-mica="true"` 透明契约、`src/lib/i18n.ts` 双语守卫、`ToolbarPreviewMock` 的 `NonBlockingPointerSensor` 以及悬浮自动消失 Toast / 切页滚回顶部纪律；
- [docs/product-spec.md](<../../product-spec.md>)：已同步 §2.4 PiP 交互键入态按需焦点边界与 `WM_IME_CHAR` 转发、§2.10 智能热键靶向/录制期暂停/启动冲突提醒、§3.1 Mica 真透明与双语联动；
- [docs/design/2026-12-23-ux-hardening-and-interaction-fixes-design.md](<../../design/2026-12-23-ux-hardening-and-interaction-fixes-design.md>)：已更新关联计划为 `completed/` 路径并补充本验收报告链接；
- [docs/plans/completed/2026-12-23-ux-hardening-and-interaction-fixes-plan.md](<../completed/2026-12-23-ux-hardening-and-interaction-fixes-plan.md>)：已勾选全部 12 项任务与 UX-01 ~ UX-17 全部 17 项实现/复核状态，并从 `active/` 移动归档至 `completed/`；
- [docs/plans/README.md](<../README.md>)：已更新总索引表，清空 `active/` 并登记归档计划与本验收报告。
