# LumaPane 操作体验加固与交互漏洞修复实施计划

> **For Agent:** REQUIRED SUB-SKILL: Use `executing-plans` / `test-driven-development` / `verification-before-completion` to execute this plan batch-by-batch and task-by-task. Every code task MUST write failing tests first, pass targeted tests + `pnpm check`, and sync `.agent/*` / `docs/*` in the same delivery before committing.

**Goal:** 分 3 个批次（12 个原子任务）系统性根治 2026-12-23 实机体验审计发现的 **17 项操作体验漏洞（UX-01 ~ UX-17）**，全面打通原生浮层指针捕获、PiP 真实键入、工具栏双向同步与防遮挡、热键防冲突/防误伤/防吞键，以及设置中心 Mica 材质、双语、Toast、滚动与规则闭环。

**Architecture:** 严格维持 `lumapane-core` ← `lumapane-win32` ← `lumapane-overlay` ← `src-tauri` 单向依赖与 `ui` → `business` → `pages` 前端分层；所有外部窗口属性仍 100% 经 `WindowStateRegistry` + WAL `recovery_ledger.json` 闭环；零 `WH_MOUSE_LL`/`WH_KEYBOARD_LL` 低级钩子；零后台常驻 WebView2。

**Tech Stack:** Rust (`windows` 0.58, Direct2D/DirectWrite, DWM, `tauri` v2, `global-hotkey`, `tracing`, `serde_json`) · Frontend (`React 19`, `TypeScript`, `Tailwind CSS v4`, `shadcn/ui`, `Zustand`, `@dnd-kit`, `Vitest`) · Real Browser E2E (`@playwright/test` via `tests/browser/cli.mjs`).

**关联设计文档：** [2026-12-23 · LumaPane 操作体验加固与交互漏洞全量修复技术设计方案](<../../design/2026-12-23-ux-hardening-and-interaction-fixes-design.md>)
**关联验收报告：** [2026-12-23 · LumaPane 操作体验加固与交互漏洞修复验收报告](<../reports/2026-12-23-ux-hardening-and-interaction-fixes-report.md>)
**计划状态：** ✅ 已全部完成、逐项核对并通过 242 项自动化验证与真机桌面 E2E 验收（2026-12-23 归档至 `docs/plans/completed/`）

---

## 进度追踪清单

### Batch 1 — P0 核心操作断层与卡死修复（Task 1 ~ Task 4）
- [x] **Task 1** (UX-03): 为 `LayeredSurfaceWindow` 与 `PipHostWindow` 建立统一 `SetCapture` / `WM_CAPTURECHANGED` 指针捕获与物理按键防粘兜底，全面修复滑块/锚点/PiP/裁剪拖拽
- [x] **Task 2** (UX-02, UX-10): 打通 PiP 穿透交互态按需键盘焦点与 `WM_IME_CHAR` 转发，并修复悬停放大态四角缩放基准跳变
- [x] **Task 3** (UX-04, UX-17b): 建立 `OverlayConfigMutation` 回写通道并统一模糊半径 `2–48 px`，彻底消除工具栏子面板 50ms 弹回与配置失步
- [x] **Task 4** (UX-01, UX-05, UX-06): 实现智能热键靶向（优先解除光标下幽灵窗/操控光标下 PiP）、录制期 `set_hotkeys_suspended` 防吞键及启动热键冲突托盘/一键换绑提醒

### Batch 2 — P1 高频交互顺手度与防误触修复（Task 5 ~ Task 8）
- [x] **Task 5** (UX-07): 升级 `HoverOpacityAnimator` 豁免点击穿透窗、透明度滑块预览窗与被遮挡窗口
- [x] **Task 6** (UX-08): 升级 `HoverToolbarOverlay` 与 `PipMiniBar`（支持悬停非前台窗、折叠下拉箭头、胶囊下移避开标签栏/三键、原生 Direct2D 中文 Tooltip）
- [x] **Task 7** (UX-09): 裁剪器接入生命周期隔离的 `RegisterHotKey(Enter/Esc)`，杜绝按键透传至底层软件
- [x] **Task 8** (UX-11, UX-12): 修复设置中心 Toast 自动消失与悬浮不占位、切页滚回顶部，以及工具栏拖拽排序后连续点击开关的稳定性

### Batch 3 — P2 精致度、真实能力闭环与总验收（Task 9 ~ Task 12）
- [x] **Task 9** (UX-14, UX-17a): 放通 Win11 Mica 真透明背景，并接入设置窗可见态 2s 静默运行计数自动刷新
- [x] **Task 10** (UX-15, UX-16): 实现管理员自启降级/失败诚实告警，补齐应用规则互斥滤镜、空规则拦截与一键捕获当前窗口实时状态（含 `pipCropNorm`）
- [x] **Task 11** (UX-13): 落地零依赖强类型 `zh-CN` / `en-US` 双语底座（设置中心全 8 页 + 托盘菜单实时联动）
- [x] **Task 12** (总验收): 全量 Rust / Vitest / Playwright 浏览器回归、桌面 E2E 复核、`.agent/*` 与 `docs/*` 规范同步及交付报告归档

---

## 全量修改点台账与逐项核对矩阵（UX-01 ~ UX-17）

> **执行与复核纪律**：每一项改造落地前对照本台账确认修改范围，全部 Task 完成后逐条对照本表核对实现与测试证据，全部打钩 `[x]` 后才允许归档并产出交付报告。

| 编号 | 级别 | 需修改的文件与核心符号 | 具体改造要求与技术细节点 | 验收测试项 | 实现状态 | 完工复核 |
| --- | --- | --- | --- | --- | --- | --- |
| **UX-01** | P0 | `src-tauri/src/{tray.rs,lib.rs,hotkeys.rs}`、`src/pages/HotkeysMacrosPage.tsx`、`src/App.tsx`、`src/lib/ipc/{client,mock,types}.ts` | ① 托盘 `sync_tray_conflict_state` 动态显示冲突 Tooltip 与顶部 `"⚠ N 项快捷键冲突 — 前往修复"` 菜单项，点击打开设置窗并派发 `"navigate-section": "hotkeys-macros"`；② 启动有 `SystemConflict` 且非测试隔离时发原生托盘提示；③ `HotkeysMacrosPage` 冲突横幅提供“一键应用无冲突推荐方案”（冲突槽位自动换绑为未被占用的 `Ctrl+Alt+<Key>`） | `cargo test -p lumapane --lib` + `pnpm vitest run` + `hotkeys-and-app-rules-mocked` | `[x]` | `[x]` |
| **UX-02** | P0 | `crates/lumapane-overlay/src/{pip.rs,interact.rs}` | `PipHostTlsEntry.allow_keyboard_activate` 仅在 `interact_enabled == true` 且非四角缩放区时允许 `WM_MOUSEACTIVATE -> MA_ACTIVATE`、临时移出自有窗 `WS_EX_NOACTIVATE` 并 `SetFocus`；`WM_KILLFOCUS` / 关闭交互 / 退出 PiP 立即恢复 `WS_EX_NOACTIVATE`；新增 `WM_IME_CHAR` 转发中文字符 | `pip_overlay_test` + `interact_overlay_test` | `[x]` | `[x]` |
| **UX-03** | P0 | `crates/lumapane-overlay/src/{layered_hwnd.rs,pip.rs,toolbar.rs,anchors.rs,crop.rs}` | `LayeredSurfaceWindow` 与 `PipHostWindow` 统一封装 `begin_mouse_capture` / `end_mouse_capture` 与 `WM_CAPTURECHANGED -> CaptureLost`；4 大拖拽面（工具栏滑块、锚点延迟越阈值捕获、PiP 拖拽/四角缩放、裁剪选区/8 手柄/平移）配对捕获/释放并在 `CaptureLost` 中防粘鼠标；工具栏滑块拖拽中忽略 `MouseLeave` | `toolbar_overlay_test` + `anchor_overlay_test` + `pip_overlay_test` + `crop_overlay_test` + `lumapane-e2e` | `[x]` | `[x]` |
| **UX-04** | P0 | `crates/lumapane-core/src/protocol.rs`、`crates/lumapane-win32/src/kernel.rs`、`crates/lumapane-overlay/src/{toolbar.rs,manager.rs}`、`src-tauri/src/{lib.rs,commands.rs}` | 新增 `OverlayConfigMutation::{SetPipHideOriginal, SetGlassBlurRadius}` 与 `drain_config_mutations()` 通道；`OverlayFeatureFlags` 携带 `pip_hide_original_override` / `glass_blur_override` 消除 50ms 弹回；未懒加载 D3D11 时亦保留模糊值并回写 `ConfigCoordinator` + 广播 `config-updated` | `toolbar_overlay_test` + `shader_and_manager_test` + `lumapane --lib` | `[x]` | `[x]` |
| **UX-05** | P0 | `crates/lumapane-win32/src/kernel.rs`、`crates/lumapane-overlay/src/manager.rs`、`crates/lumapane-overlay/src/pip.rs` | `KernelRuntime` 升级 `handle_act_on_foreground` 智能靶向：`ToggleClickThrough` 优先命中指针下 `click_through == true` 幽灵窗解除穿透；`TogglePip`/`TogglePipInteract`/`StartPipCrop` 优先命中指针下活跃 `PipHost`（`TogglePipInteract` 再回退唯一/最近活跃 PiP） | `kernel_loop_test` + `shader_and_manager_test` | `[x]` | `[x]` |
| **UX-06** | P0 | `src-tauri/src/{hotkeys.rs,commands.rs,settings_window.rs,lib.rs}`、`src/lib/ipc/{client,mock,types}.ts`、`src/components/business/HotkeyRecorder.tsx` | 新增 `set_hotkeys_suspended(suspended: bool)` IPC；`HotkeyBridge::set_suspended` 临时注销/重绑 OS 热键不改配置；`HotkeyRecorder` 录制开始暂停、结束/取消/失焦/卸载恢复；`settings_window.rs` 关窗与销毁钩子强制恢复防卡死 | `lumapane --lib` + `business-components.test.tsx` | `[x]` | `[x]` |
| **UX-07** | P1 | `crates/lumapane-win32/src/{hover_timer.rs,kernel.rs}`、`crates/lumapane-overlay/src/manager.rs` | `HoverOpacityAnimator` 豁免 `entry.click_through` 窗（开启穿透立即回归 `target_alpha`）、豁免正在打开 `Opacity` 子面板的 `suppressed_hwnd`，并经 `WindowFromPoint`+`GetAncestor(GA_ROOT)`+`!is_window_cloaked` 排除被其他窗口遮挡的窗口 | `hover_and_privilege_test` | `[x]` | `[x]` |
| **UX-08** | P1 | `crates/lumapane-overlay/src/{toolbar.rs,pip.rs,manager.rs}` | ① `collect_candidate_targets` 经 `WindowFromPoint` 探测指针下合法非前台窗（含已置顶窗）并经 `CompiledAppRules` 过滤；② `CenterArrow` 感应带收窄至 `10dp`、悬停等待期绘制 `36×14dp` 居中折叠下拉箭头、展开胶囊置于标题栏下方（`+34dp`）；③ `MinimizeButton` 胶囊右对齐置于三键正下方（`trigger.bottom + 4dp`）；④ 主工具栏 6 图标与 PiP 迷你栏 6 图标（含左右键说明）增加 `260ms` 原生 Direct2D 中文 Tooltip | `toolbar_overlay_test` + `pip_overlay_test` | `[x]` | `[x]` |
| **UX-09** | P1 | `crates/lumapane-overlay/src/{layered_hwnd.rs,crop.rs}` | `LayeredInputEvent` 新增 `HotKey { id }` 与 `WM_HOTKEY` 捕获；`CropSession` 创建时注册临时 `RegisterHotKey(VK_RETURN/VK_ESCAPE)`、`Drop` 时强制 `UnregisterHotKey`，拦截确认/取消键杜绝透传底层窗口（注册失败时平滑回退 `GetAsyncKeyState`） | `crop_overlay_test` | `[x]` | `[x]` |
| **UX-10** | P1 | `crates/lumapane-overlay/src/pip.rs` | `MouseDown` 命中 `hit_test_pip_corner` 且 `session.hover_zoomed == true` 时，先恢复 `base_rect` 并以 `base_rect` 初始化 `PipResizeSession.start_rect`，防止拖拽边角将基准尺寸拉爆 1.5 倍 | `pip_overlay_test` | `[x]` | `[x]` |
| **UX-11** | P1 | `src/stores/useConfigStore.ts`、`src/App.tsx`、`src/components/business/ToolbarPreviewMock.tsx` | `pushToast` 挂载自动关闭定时器（`success`/`info` `3200ms`，`warning` `5500ms`，`error` 手动关）；Toast 容器改为右上角 `fixed top-4 right-6 z-40 pointer-events-none` 不占位不遮挡内容；`ToolbarPreviewMock` 换用 `NonBlockingPointerSensor` 根治 `@dnd-kit` 松手后 `50ms` `document` 捕获期吞击开关 | `useConfigStore.test.ts` + `App.test.tsx` + `settings-all-pages-mocked` | `[x]` | `[x]` |
| **UX-12** | P1 | `src/App.tsx` | `<main data-testid="settings-content-scroll">` 绑定 `mainScrollRef`，监听 `activeKey` 变化调用 `scrollTo({ top: 0 })` | `App.test.tsx` + `settings-all-pages-mocked` | `[x]` | `[x]` |
| **UX-13** | P2 | `src/lib/i18n.ts`（新建）、`src/App.tsx`、`src/pages/*.tsx`、`src/components/business/*.tsx`、`src/stores/useConfigStore.ts`、`src-tauri/src/{tray.rs,commands.rs,lib.rs}` | 落地零依赖强类型 `zh-CN` / `en-US` 词典与 `useI18n()` Hook，覆盖设置中心全部 8 页/侧边栏/业务组件；Rust 侧 `TrayLabels::for_language` 在 `general.language` 变更时实时重建托盘菜单与 Tooltip | `i18n.test.ts` + `App.test.tsx` + `lumapane --lib` | `[x]` | `[x]` |
| **UX-14** | P2 | `src/main.tsx`、`src/lib/ipc/{client,index}.ts`、`src/styles/globals.css`、`src/App.tsx` | Tauri 运行时给 `document.documentElement` 打 `data-tauri-mica="true"`，使 `html/body/#root` 透明、外层去不透明底色、`<main>` 改轻半透明画布，真正透出 Win11 Mica 材质；纯浏览器模式保留实体底色 | `App.test.tsx` + Playwright 检查 | `[x]` | `[x]` |
| **UX-15** | P2 | `crates/lumapane-core/src/protocol.rs`、`src-tauri/src/commands.rs`、`src/lib/ipc/{types,mock}.ts`、`src/stores/useConfigStore.ts`、`src/pages/GeneralPage.tsx` | `PatchConfigResult` 新增 `warnings: Vec<String>`；`maybe_sync_os_autostart` 返回降级/失败中文告警；前端收到 `warnings` 弹 `warning` Toast，且 `runAsAdmin && !isElevated` 时在卡片内展示醒目提权引导条 | `lumapane --lib` + `App.test.tsx` | `[x]` | `[x]` |
| **UX-16** | P2 | `crates/lumapane-core/src/protocol.rs`、`crates/lumapane-win32/src/kernel.rs`、`crates/lumapane-overlay/src/manager.rs`、`src-tauri/src/commands.rs`、`src/lib/ipc/{types,mock}.ts`、`src/pages/AppRulesPage.tsx` | `RunningAppInfo` 扩展可选 `active_profile_snapshot`（含受管窗的置顶/透明/穿透/暗黑/毛玻璃/PiP 裁剪区）；弹窗实现暗黑与毛玻璃互斥、至少开启一项动作校验、一键捕获当前受管窗实时状态与 `pipCropNorm`、卡片展示并支持清除裁剪区 | `lumapane --lib` + `App.test.tsx` + `hotkeys-and-app-rules-mocked` | `[x]` | `[x]` |
| **UX-17** | P2 | `src/stores/useConfigStore.ts`、`src/App.tsx`、`crates/lumapane-core/src/config.rs`、`crates/lumapane-overlay/src/toolbar.rs`、`src/pages/DarkGlassPage.tsx` | ① 设置窗可见时每 `2000ms` 静默刷新 `refreshRuntimeStatus({ silent: true })`，不可见/关窗停表；② 统一前后端及工具栏子面板毛玻璃模糊半径为 `2.0..=48.0 px` | `useConfigStore.test.ts` + `App.test.tsx` + `toolbar_overlay_test` | `[x]` | `[x]` |

---

## Batch 1：P0 核心操作断层与卡死修复

### Task 1: 统一原生浮层 `SetCapture` / `WM_CAPTURECHANGED` 指针捕获底座（UX-03）

**Files:**
- Modify: `crates/lumapane-overlay/src/layered_hwnd.rs`
- Modify: `crates/lumapane-overlay/src/pip.rs`
- Modify: `crates/lumapane-overlay/src/toolbar.rs`
- Modify: `crates/lumapane-overlay/src/anchors.rs`
- Modify: `crates/lumapane-overlay/src/crop.rs`
- Test: `crates/lumapane-overlay/tests/toolbar_overlay_test.rs`, `crates/lumapane-overlay/tests/anchor_overlay_test.rs`, `crates/lumapane-overlay/tests/pip_overlay_test.rs`, `crates/lumapane-overlay/tests/crop_overlay_test.rs`

**Step 1: 编写失败测试覆盖 4 类脱手/黏鼠标回归场景**
- `toolbar_overlay_test.rs`：新增 `opacity_slider_drag_survives_mouse_leave_and_clears_on_capture_lost`，模拟按下滑块后收到 `MouseLeave` 再收到越界 `MouseMove`，断言拖拽继续生效；收到 `CaptureLost` 后清零 `active_drag`。
- `anchor_overlay_test.rs`：新增 `anchor_drag_clears_on_capture_lost_without_sticking_to_cursor`，模拟锚点拖拽中断触发 `CaptureLost`，断言后续普通 `MouseMove` 不会移动锚点。
- `pip_overlay_test.rs`：新增 `pip_drag_and_resize_finalize_cleanly_on_capture_lost`。
- `crop_overlay_test.rs`：新增 `crop_drag_releases_cleanly_on_capture_lost_outside_bounds`。

**Step 2: 运行测试确认失败**
- Run: `cargo test -p lumapane-overlay --tests`
- Expected: FAIL（`CaptureLost` 变体尚未定义或 `MouseLeave` 提前中止滑块拖拽）。

**Step 3: 最小完备实现**
1. 在 `layered_hwnd.rs` 导入 `GetCapture`, `ReleaseCapture`, `SetCapture`, `WM_CAPTURECHANGED`：
   - `LayeredInputEvent` 新增 `CaptureLost`；
   - `overlay_wnd_proc_inner` 捕获 `WM_CAPTURECHANGED` 推入 `CaptureLost`；
   - `LayeredSurfaceWindow` 新增 `begin_mouse_capture(&self)` 与 `end_mouse_capture(&self)`。
2. 在 `pip.rs` 为 `PipHostInputEvent` 新增 `CaptureLost`、`WM_CAPTURECHANGED` 分支及 `PipHostWindow::{begin_mouse_capture, end_mouse_capture}`。
3. 在 `toolbar.rs`、`anchors.rs`、`pip.rs`、`crop.rs` 的全部拖拽起点/终点/取消点配对调用 `begin_mouse_capture()` / `end_mouse_capture()`；`toolbar.rs` 在 `active_drag.is_some()` 时忽略 `MouseLeave`；各模块在 `CaptureLost` 与 `hide_all`/`Drop` 中彻底清理拖拽状态。

**Step 4: 验证通过并提交**
- Run: `cargo test -p lumapane-overlay --tests && pnpm check`
- Expected: 全部新增与既有测试 PASS，`pnpm check` 全绿。
- Commit: `fix(overlay): add SetCapture and WM_CAPTURECHANGED lifecycle to all overlay drags`

---

### Task 2: PiP 穿透交互真实键盘焦点路由与放大态缩放防跳变（UX-02、UX-10）

**Files:**
- Modify: `crates/lumapane-overlay/src/pip.rs`
- Modify: `crates/lumapane-overlay/src/interact.rs`
- Test: `crates/lumapane-overlay/tests/pip_overlay_test.rs`, `crates/lumapane-overlay/tests/interact_overlay_test.rs`

**Step 1: 编写失败测试**
- `pip_overlay_test.rs`：
  - 新增 `pip_interact_mode_enables_keyboard_activation_and_restores_noactivate_on_exit`：验证只读态 `WM_MOUSEACTIVATE` 返回 `MA_NOACTIVATE`；开启 Interact 后点击非边角区返回 `MA_ACTIVATE`；关闭 Interact 后恢复 `WS_EX_NOACTIVATE` 与 `MA_NOACTIVATE`。
  - 新增 `pip_corner_resize_from_hover_zoom_starts_from_base_rect`：验证在 `hover_zoom_scale = 1.5` 放大态点击四角缩放时，`base_rect` 不会瞬间跃升 1.5 倍。
- `interact_overlay_test.rs`：新增 `pip_interact_forwards_ime_char_unicode_text`，验证 `WM_IME_CHAR` 投递中文字符正确转发至目标 `Edit` 控件。

**Step 2: 运行测试确认失败**
- Run: `cargo test -p lumapane-overlay --test pip_overlay_test --test interact_overlay_test`
- Expected: FAIL。

**Step 3: 最小完备实现**
1. 在 `pip.rs` 的 `PipHostTlsEntry` 新增 `allow_keyboard_activate: bool`，`PipHostWindow::set_keyboard_activation_allowed(&mut self, allow: bool)` 同步 TLS 状态并在 `allow == false` 时强制补回自有窗口 `WS_EX_NOACTIVATE`。
2. `pip_host_wnd_proc_inner`：
   - `WM_MOUSEACTIVATE`：当 `allow_keyboard_activate && !cursor_on_corner(hwnd)` 返回 `MA_ACTIVATE`，否则返回 `MA_NOACTIVATE`；
   - `WM_LBUTTONDOWN`：若允许键盘激活且不在边角区，临时清除自有 `PipHost` 的 `WS_EX_NOACTIVATE` 并 `SetFocus(hwnd)`；
   - `WM_KILLFOCUS`：立即恢复自有 `PipHost` 的 `WS_EX_NOACTIVATE`；
   - `WM_IME_CHAR`：记录为 `PipHostInputEvent::Char`。
3. `pip.rs` 在 `hit_test_pip_corner` 命中且 `session.hover_zoomed == true` 时，以 `session.base_rect` 重置 `displayed_rect` 与 `start_rect`，并将 `session.hover_zoomed = false`。

**Step 4: 验证通过并提交**
- Run: `cargo test -p lumapane-overlay --test pip_overlay_test --test interact_overlay_test && pnpm check`
- Expected: 全部 PASS，`ARCH001` 静态检查通过。
- Commit: `fix(pip): enable on-demand keyboard focus in interact mode and prevent zoom-resize jump`

---

### Task 3: 建立工具栏子面板配置回写通道与统一模糊半径范围（UX-04、UX-17b）

**Files:**
- Modify: `crates/lumapane-core/src/protocol.rs`
- Modify: `crates/lumapane-core/src/config.rs`
- Modify: `crates/lumapane-win32/src/kernel.rs`
- Modify: `crates/lumapane-overlay/src/toolbar.rs`
- Modify: `crates/lumapane-overlay/src/manager.rs`
- Modify: `src-tauri/src/lib.rs`
- Modify: `src-tauri/src/commands.rs`
- Modify: `src/pages/DarkGlassPage.tsx`
- Test: `crates/lumapane-overlay/tests/toolbar_overlay_test.rs`, `crates/lumapane-overlay/tests/shader_and_manager_test.rs`, `src-tauri/src/commands.rs` (unit test)

**Step 1: 编写失败测试**
- `toolbar_overlay_test.rs`：新增 `subpanel_pip_hide_original_and_glass_blur_retain_state_across_ticks`，断言点击“隐藏原窗”或拖动模糊滑块后，下一帧 50ms tick 状态不再弹回，且模糊值统一钳制在 `2.0..=48.0`。
- `shader_and_manager_test.rs`：新增 `toolbar_subpanel_mutations_emit_overlay_config_mutations_even_when_d3d_lazy_uninitialized`，验证未激活滤镜时拖动模糊滑块仍输出 `OverlayConfigMutation::SetGlassBlurRadius(v)` 且保留最新值。

**Step 2: 运行测试确认失败**
- Run: `cargo test -p lumapane-overlay --test toolbar_overlay_test --test shader_and_manager_test`
- Expected: FAIL。

**Step 3: 最小完备实现**
1. `lumapane-core/src/protocol.rs` 新增 `OverlayConfigMutation { SetPipHideOriginal(bool), SetGlassBlurRadius(f32) }`；`config.rs` 将 `glass_blur_radius` 合法范围统一为 `2.0..=48.0`。
2. `lumapane-win32/src/kernel.rs`：
   - 定义 `PeriodicOverlayOutput { pub window_actions: Vec<(HwndId, WindowAction)>, pub config_mutations: Vec<OverlayConfigMutation> }`；
   - `KernelSpawnOptions` 新增 `pub on_overlay_config_mutation: Option<Arc<dyn Fn(OverlayConfigMutation) + Send + Sync>>`；
   - `KernelRuntime` 在处理 `on_periodic_ui_tick` 返回的 `config_mutations` 时同步更新本地 `Arc<AppConfig>` 副本并回调宿主。
3. `lumapane-overlay/src/{toolbar.rs,manager.rs}`：
   - `OverlayFeatureFlags` 增加 `pip_hide_original_override: Option<bool>` 与 `glass_blur_override: Option<f32>`；
   - `OverlayManager` 缓存 `pending_glass_blur_override: Option<f32>`（即使 `d3d_filters` 为 `None` 亦保存），并将 `SetPipHideOriginal` / `SetGlassBlurRadius` 同时应用本地与推入 `config_mutations`；
   - `toolbar.rs` 的 `map_x_to_blur_radius` 与渲染比例统一使用 `2.0..=48.0`。
4. `src-tauri/src/lib.rs`：在 `KernelSpawnOptions` 注入 `on_overlay_config_mutation` 回调，调用 `ConfigCoordinator::patch_with_hooks`（走 300ms 防抖保存）并 `emit_config_updated`。

**Step 4: 验证通过并提交**
- Run: `cargo test -p lumapane-core -p lumapane-win32 -p lumapane-overlay && cargo test -p lumapane --lib && pnpm check`
- Expected: 全部 PASS。
- Commit: `fix(toolbar): persist subpanel PiP/Glass mutations back to AppConfig and unify blur range`

---

### Task 4: 智能热键靶向、录制期暂停热键与启动冲突提醒（UX-01、UX-05、UX-06）

**Files:**
- Modify: `crates/lumapane-win32/src/kernel.rs`
- Modify: `crates/lumapane-overlay/src/manager.rs`
- Modify: `src-tauri/src/hotkeys.rs`
- Modify: `src-tauri/src/commands.rs`
- Modify: `src-tauri/src/settings_window.rs`
- Modify: `src-tauri/src/tray.rs`
- Modify: `src-tauri/src/lib.rs`
- Modify: `src/lib/ipc/{client.ts,mock.ts,types.ts}`
- Modify: `src/components/business/HotkeyRecorder.tsx`
- Modify: `src/pages/HotkeysMacrosPage.tsx`
- Modify: `src/App.tsx`
- Test: `crates/lumapane-win32/tests/kernel_loop_test.rs`, `src-tauri/src/hotkeys.rs`, `src/components/business/business-components.test.tsx`

**Step 1: 编写失败测试**
- `crates/lumapane-win32/tests/kernel_loop_test.rs`：新增 `hotkey_toggle_click_through_rescues_ghost_window_under_cursor_instead_of_foreground` 与 `hotkey_toggle_pip_interact_targets_active_pip_when_not_foreground`。
- `src-tauri/src/hotkeys.rs`：新增单测 `hotkey_bridge_suspend_and_resume_unregisters_without_losing_config`。
- `src/components/business/business-components.test.tsx`：新增测试断言 `HotkeyRecorder` 开始录制时调用 `ipcClient.setHotkeysSuspended(true)`，取消/完成/失焦/卸载时调用 `setHotkeysSuspended(false)`。

**Step 2: 运行测试确认失败**
- Run: `cargo test -p lumapane-win32 --test kernel_loop_test && pnpm vitest run src/components/business/business-components.test.tsx`
- Expected: FAIL。

**Step 3: 最小完备实现**
1. **智能热键靶向（UX-05）**：
   - `OverlayController` 新增默认方法 `resolve_hotkey_target_override(&self, action: ForegroundAction, cursor: (i32, i32)) -> Option<HwndId>`；
   - `OverlayManager` 实现：`TogglePip` / `TogglePipInteract` / `StartPipCrop` 若光标命中某活跃 `PipHost` 则返回其源 `HwndId`；`TogglePipInteract` 若光标未命中任何 PiP 则返回唯一或最近活跃 PiP 源 `HwndId`；
   - `KernelRuntime::handle_act_on_foreground`：对于 `ToggleClickThrough`，优先在 `registry` 中查找包含当前 `GetCursorPos` 的 `click_through == true` 窗口（TopMost 优先）直接解除穿透；其余按 `overlay.resolve_hotkey_target_override` → `GetForegroundWindow()` 回退。
2. **录制期防吞键（UX-06）**：
   - `HotkeyBridge` 新增 `set_suspended(&self, app: &AppHandle, suspended: bool) -> Result<(), IpcError>`；
   - `commands.rs` 注册 `#[tauri::command] pub async fn set_hotkeys_suspended(app: AppHandle, state: State<'_, AppState>, suspended: bool)` 并在 `lib.rs` `generate_handler!` 登记；
   - `settings_window.rs` 在 `CloseRequested` 与 `Destroyed` 时无条件调用 `state.hotkeys.set_suspended(&app_handle, false)`；
   - `src/lib/ipc/` 暴露 `setHotkeysSuspended(suspended: boolean)`；`HotkeyRecorder.tsx` 接入录制生命周期与卸载清理。
3. **启动冲突显性提醒与一键换绑（UX-01）**：
   - `tray.rs` 新增 `sync_tray_conflict_state(app, conflict_count)`：更新 Tooltip 文案并在有冲突时于菜单顶部展示 `"⚠ {n} 项快捷键冲突 — 前往修复"`（点击后打开设置窗并 `emit("navigate-section", "hotkeys-macros")`）；
   - `lib.rs` 启动完成若存在 `SystemConflict` 且未设 `LUMAPANE_DATA_DIR`，调用 Win32 托盘气泡通知提醒用户哪些快捷键被占用；
   - `HotkeysMacrosPage.tsx` 冲突横幅右侧新增“一键应用无冲突推荐方案”按钮，将处于 `systemConflict` / `internalConflict` 的槽位自动替换为未被占用的 `Ctrl+Alt+<Key>` 组合。

**Step 4: 验证通过并提交**
- Run: `cargo test -p lumapane-win32 -p lumapane-overlay && cargo test -p lumapane --lib && pnpm vitest run && pnpm check`
- Expected: 全部 PASS。
- Commit: `fix(hotkeys): smart ghost/PiP targeting, suspend during recording, and startup conflict alerts`

---

## Batch 2：P1 高频交互顺手度与防误触修复

### Task 5: 升级 `HoverOpacityAnimator` 豁免穿透窗、滑块预览与遮挡窗（UX-07）

**Files:**
- Modify: `crates/lumapane-win32/src/hover_timer.rs`
- Modify: `crates/lumapane-win32/src/kernel.rs`
- Modify: `crates/lumapane-overlay/src/manager.rs`
- Test: `crates/lumapane-win32/tests/hover_and_privilege_test.rs`

**Step 1: 编写失败测试**
- `hover_and_privilege_test.rs`：新增三个确定性测试：
  1. `hover_opacity_ignores_click_through_ghost_window_and_restores_target_alpha`；
  2. `hover_opacity_suppresses_window_while_opacity_slider_preview_is_active`；
  3. `hover_opacity_ignores_window_occluded_by_another_top_level_window`。

**Step 2: 运行测试确认失败**
- Run: `cargo test -p lumapane-win32 --test hover_and_privilege_test`
- Expected: FAIL。

**Step 3: 最小完备实现**
1. `HoverOpacityAnimator::poll_with_cursor` 扩展为接收 `suppressed_hwnd: Option<HwndId>`（保留原有默认/兼容包装器以减少外部测试改动或同步更新调用方）；
2. 候选窗口排除 `entry.click_through` 与 `Some(entry.hwnd) == suppressed_hwnd`；对被排除但当前 `hover_restored == true` 的窗口立即回归 `target_alpha`；
3. 新增 `is_cursor_directly_over_window(hwnd, cursor)`，检查 `!is_window_cloaked(hwnd)` 且 `WindowFromPoint` 归属根窗为 `hwnd`；
4. `OverlayController` 新增 `opacity_hover_suppressed_hwnd(&self) -> Option<HwndId>`，`OverlayManager` 在 `toolbar.active_subpanel_kind() == Some(ToolbarSubPanelKind::Opacity)` 时返回 `toolbar.active_target_hwnd()`。

**Step 4: 验证通过并提交**
- Run: `cargo test -p lumapane-win32 --test hover_and_privilege_test && cargo test -p lumapane-overlay && pnpm check`
- Expected: 全部 PASS。
- Commit: `fix(opacity): exempt click-through, active slider preview, and occluded windows from hover restore`

---

### Task 6: 顶部工具栏非前台唤出、防遮挡定位、折叠箭头与双端原生 Tooltip（UX-08）

**Files:**
- Modify: `crates/lumapane-overlay/src/toolbar.rs`
- Modify: `crates/lumapane-overlay/src/pip.rs`
- Modify: `crates/lumapane-overlay/src/manager.rs`
- Test: `crates/lumapane-overlay/tests/toolbar_overlay_test.rs`, `crates/lumapane-overlay/tests/pip_overlay_test.rs`

**Step 1: 编写失败测试**
- `toolbar_overlay_test.rs`：
  - 新增 `hover_toolbar_triggers_on_unfocused_visible_window_under_cursor`（非前台窗口悬停也能唤出，且前台焦点不变）；
  - 新增 `center_arrow_shows_collapsed_indicator_before_expand_and_positions_capsule_below_titlebar`（验证折叠指示器及展开胶囊 Y 坐标 `>= bounds.top + 32dp` 不遮标签栏）；
  - 新增 `minimize_mode_positions_capsule_below_caption_buttons_without_overlap`（验证胶囊不与 `trigger_zone` 重叠，避免盖住三键）；
  - 新增 `hovering_toolbar_button_displays_chinese_tooltip_after_delay`。
- `pip_overlay_test.rs`：新增 `hovering_pip_minibar_ghost_button_displays_left_right_click_tooltip`。

**Step 2: 运行测试确认失败**
- Run: `cargo test -p lumapane-overlay --test toolbar_overlay_test --test pip_overlay_test`
- Expected: FAIL。

**Step 3: 最小完备实现**
1. **非前台候选探测**：`collect_candidate_targets` 接收 `cursor_screen`、`excluded_pid`、`rules`，通过 `WindowFromPoint` + `GetAncestor(GA_ROOT)` 解析指针下最顶层合法且通过规则过滤的窗口并加入候选列表。
2. **折叠指示翼与防遮挡布局**：
   - `TRIGGER_CENTER_HEIGHT_DIP` 调整为 `10.0`；在 `dwell_target.is_some() && !expanded`（`CenterArrow` 模式）期间复用主窗口或轻量 `trigger_window` 绘制 `36×14dp` 居中半透明下拉箭头；
   - `compute_capsule_layout`：`CenterArrow` 将胶囊置于 `target_bounds.top + scale_dip_to_px(34.0, dpi)`；`MinimizeButton` 将胶囊右对齐置于 `trigger_zone.bottom + scale_dip_to_px(4.0, dpi)`（且保证不超出 `work_rect`）；
   - `is_cursor_in_safe_envelope` 加入 `trigger_zone` 到 `capsule_rect` 的垂直桥接矩形，防止指针下移进入胶囊途中意外关闭。
3. **原生 Direct2D Tooltip**：
   - 在 `HoverToolbarOverlay` 与 `PipManager` 中添加 `tooltip_window: Option<LayeredSurfaceWindow>`（`click_through: true`，`WS_EX_NOACTIVATE`），悬停同一按钮超过 `260ms` 渲染清晰中文标签胶囊，离开或点击立即隐藏。

**Step 4: 验证通过并提交**
- Run: `cargo test -p lumapane-overlay --test toolbar_overlay_test --test pip_overlay_test && pnpm check`
- Expected: 全部 PASS。
- Commit: `feat(overlay): support unfocused toolbar hover, non-occluding layout, chevron cue, and native tooltips`

---

### Task 7: 裁剪器 `Enter` / `Esc` 系统级防透传拦截（UX-09）

**Files:**
- Modify: `crates/lumapane-overlay/src/layered_hwnd.rs`
- Modify: `crates/lumapane-overlay/src/crop.rs`
- Test: `crates/lumapane-overlay/tests/crop_overlay_test.rs`

**Step 1: 编写失败测试**
- `crop_overlay_test.rs`：新增 `crop_session_registers_and_cleans_up_enter_escape_hotkeys_on_confirm_and_cancel`，验证开启裁剪后 `LayeredInputEvent::HotKey` 可直接触发确认/取消，且关闭后 `RegisterHotKey` 已彻底释放（可被重新注册）。

**Step 2: 运行测试确认失败**
- Run: `cargo test -p lumapane-overlay --test crop_overlay_test`
- Expected: FAIL。

**Step 3: 最小完备实现**
1. `layered_hwnd.rs`：`LayeredInputEvent` 新增 `HotKey { id: i32 }`，`overlay_wnd_proc_inner` 捕获 `WM_HOTKEY` 入队。
2. `crop.rs`：`CropSession` 新增 `registered_enter_hotkey: bool` 与 `registered_esc_hotkey: bool`；在 `start_for_window` 中对 `session.window.hwnd()` 注册无修饰键 `VK_RETURN` 与 `VK_ESCAPE`；在 `Drop` 中强制 `UnregisterHotKey`；在 `tick_with_cursor` 优先消费 `LayeredInputEvent::HotKey`，仅在注册失败时回退 `GetAsyncKeyState`。

**Step 4: 验证通过并提交**
- Run: `cargo test -p lumapane-overlay --test crop_overlay_test && pnpm check`
- Expected: 全部 PASS，`ARCH001` 零低级钩子检查通过。
- Commit: `fix(crop): intercept Enter and Escape with scoped RegisterHotKey to prevent key leaks`

---

### Task 8: 设置中心 Toast 自动消失/悬浮化、切页滚动归零与拖拽后点击稳固（UX-11、UX-12）

**Files:**
- Modify: `src/stores/useConfigStore.ts`
- Modify: `src/App.tsx`
- Modify: `src/components/business/ToolbarPreviewMock.tsx`
- Test: `src/stores/useConfigStore.test.ts`, `src/App.test.tsx`, `tests/browser/cases/mocked/settings-all-pages.spec.ts`

**Step 1: 编写失败测试**
- `src/stores/useConfigStore.test.ts`：新增测试使用 fake timers 验证 `success`/`info` Toast 在 `3200ms` 后自动消失，新 Toast 重置计时器，`error` Toast 保持手动关闭。
- `src/App.test.tsx`：新增测试验证切换侧边栏页面时 `settings-content-scroll` 的 `scrollTop` 归零，且 Toast 采用 `fixed` 悬浮定位不再占位。

**Step 2: 运行测试确认失败**
- Run: `pnpm vitest run src/stores/useConfigStore.test.ts src/App.test.tsx`
- Expected: FAIL。

**Step 3: 最小完备实现**
1. `useConfigStore.ts`：为 `pushToast` 增加模块级 `toastAutoDismissTimer`（`success`/`info`: 3200ms、`warning`: 5500ms、`error`: 不自动消失），在 `dismissToast` / `clearError` / 新 `pushToast` 时清理定时器。
2. `App.tsx`：
   - `<main>` 绑定 `mainScrollRef`，`useEffect(() => { mainScrollRef.current?.scrollTo({ top: 0 }); }, [activeKey])`；
   - 将 Toast 渲染为右上角 `fixed top-4 right-6 z-40 max-w-md pointer-events-none` 容器（内卡片 `pointer-events-auto`），不挤占正文流。
3. `ToolbarPreviewMock.tsx`：在 `@dnd-kit` 拖拽释放后确保行位置无冗余残余过渡阻塞点击，同时验证 `settings-all-pages-mocked` 连续执行拖拽 + 开关切换 100% 稳定。

**Step 4: 验证通过并提交**
- Run: `pnpm vitest run && node tests/browser/cli.mjs --case settings-all-pages-mocked --suite mocked --headless && pnpm check`
- Expected: Vitest 与 `settings-all-pages-mocked` 全部 PASS。
- Commit: `fix(ui): auto-dismiss floating toast, reset scroll on nav switch, and stabilize toolbar reorder clicks`

---

## Batch 3：P2 精致度、真实能力闭环与总验收

### Task 9: 放通 Win11 Mica 透明质感 & 设置窗 2s 静默运行计数自动刷新（UX-14、UX-17a）

**Files:**
- Modify: `src/main.tsx`
- Modify: `src/styles/globals.css`
- Modify: `src/App.tsx`
- Modify: `src/stores/useConfigStore.ts`
- Test: `src/App.test.tsx`, `src/stores/useConfigStore.test.ts`

**Step 1: 编写失败测试**
- `src/stores/useConfigStore.test.ts`：新增 `refreshRuntimeStatus({ silent: true })` 静默模式测试（失败不覆盖当前 Toast）。
- `src/App.test.tsx`：新增测试验证页面挂载后每 `2000ms` 自动触发一次静默 `getRuntimeStatus`，且卸载时清理定时器。

**Step 2: 运行测试确认失败**
- Run: `pnpm vitest run src/App.test.tsx src/stores/useConfigStore.test.ts`
- Expected: FAIL。

**Step 3: 最小完备实现**
1. `src/main.tsx`：检测 Tauri 运行时（`isTauriRuntime()` 经 `src/lib/ipc/` 暴露）时给 `document.documentElement.setAttribute('data-tauri-mica', 'true')`。
2. `src/styles/globals.css` 与 `src/App.tsx`：
   - `html[data-tauri-mica='true'], html[data-tauri-mica='true'] body, html[data-tauri-mica='true'] #root` 设为 `background-color: transparent;`；
   - 定义 `--surface-canvas-mica`（浅色 `rgba(248, 250, 252, 0.80)`、深色 `rgba(28, 28, 28, 0.80)`），`App.tsx` 外层容器改为 `bg-transparent`，`<main>` 在 Mica 模式下使用 `var(--surface-canvas-mica)`，让侧边栏与窗口真实透出 Win11 云母背景。
3. `useConfigStore.ts` + `App.tsx`：`refreshRuntimeStatus(options?: { silent?: boolean })` 支持静默拉取；`App.tsx` 挂载可见态 `2000ms` 轮询（监听 `visibilitychange`，隐藏时暂停，卸载/关窗清理）。

**Step 4: 验证通过并提交**
- Run: `pnpm vitest run && pnpm check`
- Expected: 全部 PASS。
- Commit: `fix(ui): enable true Win11 Mica translucency and auto-refresh runtime status counters`

---

### Task 10: 管理员自启诚实告警 & 应用规则闭环（互斥滤镜、防空规则、一键捕获当前窗含裁剪区）（UX-15、UX-16）

**Files:**
- Modify: `crates/lumapane-core/src/protocol.rs`
- Modify: `crates/lumapane-win32/src/apps.rs`
- Modify: `crates/lumapane-win32/src/kernel.rs`
- Modify: `crates/lumapane-overlay/src/manager.rs`
- Modify: `src-tauri/src/commands.rs`
- Modify: `src/lib/ipc/{types.ts,mock.ts}`
- Modify: `src/stores/useConfigStore.ts`
- Modify: `src/pages/GeneralPage.tsx`
- Modify: `src/pages/AppRulesPage.tsx`
- Test: `src-tauri/src/commands.rs`, `src/App.test.tsx`, `tests/browser/cases/mocked/hotkeys-and-app-rules.spec.ts`

**Step 1: 编写失败测试**
- `src-tauri/src/commands.rs`：新增单测验证非提权态开启 `run_as_admin + launch_at_startup` 时 `PatchConfigResult.warnings` 包含明确中文降级提示。
- `src/App.test.tsx`：
  - 验证 `AppRulesPage` 规则弹窗内开启“自动智能暗黑”会自动关闭“自动毛玻璃”；
  - 验证未勾选任何动作时点击保存会显示中文错误提示并阻止保存；
  - 验证从带有 `activeProfileSnapshot`（含 `pipCropNorm`）的运行中应用快速填充时，自动带入实时状态与裁剪区徽章并支持清除裁剪区。

**Step 2: 运行测试确认失败**
- Run: `cargo test -p lumapane --lib && pnpm vitest run src/App.test.tsx`
- Expected: FAIL。

**Step 3: 最小完备实现**
1. **管理员与自启告警（UX-15）**：
   - `PatchConfigResult` 新增 `#[serde(default)] pub warnings: Vec<String>`；
   - `maybe_sync_os_autostart` 返回 `Vec<String>` 告警（包含“非管理员降级提示”与 OS 写入失败原因）；
   - `useConfigStore.ts` 在 `result.warnings` 非空时展示 `warning` Toast；`GeneralPage.tsx` 在 `general.runAsAdmin && !isElevated` 时渲染醒目引导提示条。
2. **应用规则完整闭环（UX-16）**：
   - `RunningAppInfo` 新增 `#[serde(default)] pub active_profile_snapshot: Option<ManagedWindowProfileSnapshot>`；
   - `list_running_apps` 合并内核中受管窗口的实时状态（`topmost` / `opacity_percent` / `click_through` / `dark_mode` / `glass_mode` / `pip_crop_norm`）；
   - `AppRulesPage.tsx`：实现 `darkMode` 与 `glassMode` 互斥切换、至少启用一项动作校验、一键从受管窗口回填全部实时状态与 `pipCropNorm`、规则卡片展示 `PiP 裁剪区` 徽章并提供“清除裁剪框”按钮。

**Step 4: 验证通过并提交**
- Run: `cargo test -p lumapane-core -p lumapane-win32 -p lumapane-overlay && cargo test -p lumapane --lib && pnpm vitest run && pnpm check`
- Expected: 全部 PASS。
- Commit: `feat(rules,general): add honest admin-autostart warnings and complete app-rule capture closure`

---

### Task 11: 零依赖中英双语（`zh-CN` / `en-US`）完整落地（UX-13）

**Files:**
- Create: `src/lib/i18n.ts`
- Modify: `src/App.tsx`
- Modify: `src/components/business/{SettingsSidebar,AdminStatusBadge,HotkeyRecorder,RunningAppPicker,ToolbarPreviewMock,ColorSwatchPicker,ConfirmDialog}.tsx`
- Modify: `src/pages/{GeneralPage,HoverToolbarPage,TopmostOpacityPage,PipCropPage,AnchorsPage,DarkGlassPage,HotkeysMacrosPage,AppRulesPage}.tsx`
- Modify: `src/stores/useConfigStore.ts`
- Modify: `src-tauri/src/{tray.rs,commands.rs,lib.rs}`
- Test: `src/lib/i18n.test.ts`, `src/App.test.tsx`, `src-tauri/src/tray.rs`

**Step 1: 编写失败测试**
- `src/lib/i18n.test.ts`：验证 `zh-CN` 与 `en-US` 词典键集合 100% 对称、无空串。
- `src/App.test.tsx`：新增测试验证在 `GeneralPage` 切换语言为 `en-US` 后，侧边栏、页面标题与设置卡片文案立即切换为英文，切回 `zh-CN` 恢复中文。
- `src-tauri/src/tray.rs`：新增单测 `tray_labels_resolve_for_zh_and_en`。

**Step 2: 运行测试确认失败**
- Run: `pnpm vitest run src/lib/i18n.test.ts src/App.test.tsx && cargo test -p lumapane --lib tray`
- Expected: FAIL。

**Step 3: 最小完备实现**
1. 创建 `src/lib/i18n.ts`（导出 `AppLanguage = 'zh-CN' | 'en-US'`、`translate(lang, key, vars?)` 与 `useI18n()` Hook）。
2. 将侧边栏、8 大设置页、业务组件与 Store Toast 接入 `useI18n()` / `translate(...)`（保持全部既有 `data-testid` 不变以兼容所有浏览器回归用例）。
3. `src-tauri/src/tray.rs` 抽取 `TrayLabels::for_language(lang: &str)`，并在 `commands.rs` 配置变更检测到 `general.language` 变化时重建托盘菜单与 Tooltip。

**Step 4: 验证通过并提交**
- Run: `pnpm vitest run && cargo test -p lumapane --lib && pnpm check`
- Expected: 全部 PASS。
- Commit: `feat(i18n): implement full zh-CN and en-US localization for Settings Center and system tray`

---

### Task 12: 全量回归验证、Release 复建、规范同步与报告归档

**Files:**
- Modify: `tests/browser/cases/mocked/settings-all-pages.spec.ts`
- Modify: `tests/browser/cases/mocked/hotkeys-and-app-rules.spec.ts`
- Modify: `.agent/code-map.md`, `.agent/frontend-rules.md`, `docs/product-spec.md`, `docs/plans/README.md`
- Create: `docs/plans/reports/2026-12-23-ux-hardening-and-interaction-fixes-report.md`
- Move: `docs/plans/active/2026-12-23-ux-hardening-and-interaction-fixes-plan.md` → `docs/plans/completed/2026-12-23-ux-hardening-and-interaction-fixes-plan.md`

**Step 1: 补充并运行全套自动化回归**
- Run:
  1. `pnpm check`
  2. `cargo test -p lumapane-core && cargo test -p lumapane-win32 && cargo test -p lumapane-overlay && cargo test -p lumapane --lib`
  3. `pnpm vitest run && pnpm build:web`
  4. `pnpm test:browser -- --all --screenshots checkpoints --headless`
  5. 若物理桌面已解锁：`cargo test -p lumapane-e2e -- --test-threads=1`（若仍锁屏须在报告“未验证项”如实记录，绝不宣称通过）

**Step 2: 实时同步规范文档并归档**
- 同步更新 `.agent/code-map.md`（新增 `set_hotkeys_suspended`、13 个 IPC 命令、`src/lib/i18n.ts`）、`.agent/frontend-rules.md` 与 `docs/product-spec.md`（补充 PiP 交互键入态按需焦点边界与冲突提醒说明）；
- 编写实证交付报告 `docs/plans/reports/2026-12-23-ux-hardening-and-interaction-fixes-report.md`，移动本计划至 `completed/`，更新 `docs/plans/README.md` 索引；
- Run: `pnpm check:rules && git diff --check`
- Commit: `docs(plans): archive UX hardening implementation plan and verification report`
