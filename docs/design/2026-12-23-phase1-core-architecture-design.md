# LumaPane Phase 1 核心架构与基础窗口控制技术设计方案

- **日期**：2026-12-23
- **阶段范围**：Phase 1（冷热分离底座 + 窗口置顶与圆角高亮框 + 无级透明度与点击穿透 + 全局热键 + 按需销毁设置中心）
- **关联总纲**：[docs/product-spec.md](<../product-spec.md>)（项目全量功能目标） · [docs/architecture.md](<../architecture.md>)（总体技术架构）
- **关联实施计划**：[全项目完整实施计划（已归档）](<../plans/completed/2026-12-23-lumapane-full-project-plan.md>) · [交付验收报告](<../plans/reports/2026-12-23-lumapane-full-project-report.md>)

---

## 1. 设计目标与本期范围边界（Scope & Non-Goals）

### 1.1 Phase 1 必达目标
1. **冷热分离常驻底座**：单文件 `lumapane.exe` 启动后默认无主窗口、不拉起任何 `msedgewebview2.exe` 子进程（常驻内存控制在 **8~15 MB**），驻留系统托盘；点击托盘“设置”秒开 React 19 + Win11 Mica 设置中心，关闭窗口即 `destroy()` 销毁 WebView2 进程。
2. **双线程零锁内核**：Tauri 主线程与独立 Win32 消息泵线程物理隔离，通过 `mpsc` 通道 + `HWND_MESSAGE` 隐藏消息窗唤醒传输指令，高频窗口跟随回调内零互斥锁竞争。
3. **外部窗口安全托管与防锁死恢复**：建立全仓唯一的 `WindowStateRegistry` 与崩溃恢复账本 `recovery_ledger.json`，完整保护原窗口固有扩展样式（如原生 `WS_EX_LAYERED`），提供正常退出自动还原、异常崩溃重启自动恢复、以及托盘“一键还原全部窗口”三重兜底。
4. **三大核心窗口控制闭环**：
   - **窗口置顶（Always on Top）**：支持多窗口置顶、Direct2D 抗锯齿圆角高亮跟随外框（移动零像素重绘、外侧紧贴目标后方 Z 序防截断右键菜单）、以及**最大化时自动临时暂停置顶**。
   - **无级透明度（10%~100%）**：支持快捷预设透明度切换，以及**零 `WH_MOUSE_LL` 钩子的按需定时检测鼠标移入 150ms 平滑恢复不透明**。
   - **点击穿透（Click-Through / 幽灵模式）**：一键切换 `WS_EX_TRANSPARENT | WS_EX_LAYERED`，支持全局热键与托盘紧急解除。
5. **全局快捷键、多屏 DPI V2 与 UIPI 静默提权自启**：接入 `global-hotkey` 支持单窗口动作与“一键解除所有置顶”批量宏（含热键录制与冲突检测）；内嵌 `PerMonitorV2` Manifest；支持一键 `runas` 管理员提权重启及计划任务（Task Scheduler）零 UAC 弹窗开机自启。

### 1.2 明确不在 Phase 1 范围内的事项（YAGNI 边界）
- **不在本期实现**：窗口顶部鼠标悬停滑出工具栏、桌面 Z-Order 悬浮锚点、单应用记忆规则与进程黑白名单（属 **Phase 2**，但本期 `OverlayManager` 预留 `target_hwnd -> WindowAttachments` 一对多挂载结构，`AppConfig` 预留 `schemaVersion: 1` 平滑扩展能力）。
- **不在本期实现**：DWM/WGC 画中画（PiP）、局部裁剪与穿透交互（属 **Phase 3**）。
- **不在本期实现**：D3D11 着色器暗黑滤镜、三层毛玻璃与屏幕文字避让（属 **Phase 4**）。

---

## 2. 仓库与 Cargo Workspace 模块拓扑

```text
LumaPane/
├── Cargo.toml                      # Workspace 根配置 (resolver = "2")
├── package.json                    # 前端依赖与统一检查脚本 (pnpm check)
├── vite.config.ts                  # React 19 + Tailwind CSS v4 + designDemosPlugin
├── crates/
│   ├── lumapane-core/              # 纯领域模型层（零 Win32 / 零 Tauri 依赖）
│   │   └── src/
│   │       ├── config.rs           # AppConfig v1 Schema、默认值、ConfigPatch 合并与校验
│   │       ├── store.rs            # config.json 便携路径解析与 .tmp -> rename 原子持久化
│   │       ├── hotkey.rs           # 快捷键组合规范化解析、显示格式化与冲突检测
│   │       ├── protocol.rs         # KernelCommand / KernelEvent / RuntimeStatus / IpcError
│   │       └── ledger.rs           # RecoveryLedger 纯数据结构与原子序列化
│   ├── lumapane-win32/             # Win32 原生系统层（仅依赖 lumapane-core + windows-rs）
│   │   └── src/
│   │       ├── dpi.rs              # GetDpiForWindow 换算与显示器工作区探测
│   │       ├── window.rs           # DWM 真实边界、Cloak 判定、圆角偏好、最大化/全屏检测
│   │       ├── registry.rs         # WindowStateRegistry 状态机、样式变更与恢复账本同步
│   │       ├── hook.rs             # SetWinEventHook 封装与 HWND_MESSAGE 消息泵线程调度基元
│   │       ├── hover_timer.rs      # 按需启停的半透明窗口鼠标移入探测与 150ms Alpha 插值器
│   │       └── privilege.rs        # TokenElevation 检测、runas 提权重启、注册表/计划任务自启
│   └── lumapane-overlay/           # 原生浮层渲染层（依赖 lumapane-core + lumapane-win32）
│       └── src/
│           ├── d2d.rs              # Direct2D Factory + 32位预乘 Alpha DIB + ID2D1DCRenderTarget
│           ├── border.rs           # 置顶圆角高亮外框 HWND 创建、UpdateLayeredWindow 绘制与 Z 序对齐
│           └── manager.rs          # OverlayManager (HashMap<HwndId, WindowAttachments>)
├── src-tauri/                      # Tauri v2 宿主壳（组装内核线程、托盘、热键与按需设置窗）
│   ├── build.rs                    # tauri_build + 内嵌 PerMonitorV2 Windows Manifest
│   ├── app.manifest                # PerMonitorV2 DPI 与 Win10/11 兼容性声明
│   ├── tauri.conf.json             # windows: [] 默认无窗启动配置
│   └── src/
│       ├── main.rs                 # 单实例入口
│       ├── lib.rs                  # Tauri Builder、ExitRequested 拦截、内核线程拉起
│       ├── logging.rs              # tracing 双路滚动日志与敏感词脱敏初始化
│       ├── tray.rs                 # 系统托盘菜单（打开设置 / 一键解除所有置顶 / 还原所有窗口 / 退出）
│       ├── hotkeys.rs              # global-hotkey 动态注册、热更新与冲突状态上报
│       ├── settings_window.rs      # WebviewWindowBuilder 按需建窗、Mica 云母材质与关闭即 destroy()
│       └── commands.rs             # Tauri IPC Commands 强类型入口
└── src/                            # React 19 设置中心前端
    ├── styles/globals.css          # Tailwind v4 + Win11 云母浅/深色 CSS Variables Token
    ├── lib/
    │   ├── ipc/                    # 唯一允许调用 @tauri-apps/api 的强类型 IPC 网关
    │   └── logger.ts               # 前端唯一受控日志封装
    ├── stores/useConfigStore.ts    # Zustand 配置状态 + 50ms 防抖同步队列
    ├── components/
    │   ├── ui/                     # shadcn/ui 基础原语层 (Switch, Slider, Popover, Tabs, Dialog...)
    │   └── business/               # SettingCard, HotkeyRecorder, ColorSwatchPicker, AdminStatusBadge
    └── pages/                      # GeneralPage, TopmostOpacityPage, HotkeysPage (+ Phase 2~4 预留导航)
```

> **静态门禁保障**：`crates/lumapane-core` 禁止引用 `windows` 或 `tauri`；`crates/lumapane-win32` 与 `crates/lumapane-overlay` 禁止反向引用 `tauri`（均由 [scripts/rules.config.mjs](<../../scripts/rules.config.mjs>) `ARCH002` 自动守护）。

---

## 3. 单进程双事件循环与零锁通信设计

### 3.1 线程职责与物理隔离

1. **主线程（Tauri / `tao` 事件循环）**：
   - 持有 `ConfigManager`（负责合并 `ConfigPatch` 与 300ms 防抖原子写盘）、`GlobalHotkeyManager`、系统托盘 `TrayIcon` 以及按需存活的 `settings` `WebviewWindow`。
   - 向内核线程发送控制指令：`mpsc::Sender<KernelCommand>` 推入消息后，立即调用 `PostMessageW(wake_hwnd, WM_APP_WAKE_KERNEL, 0, 0)`。
   - **为什么必须用 `HWND_MESSAGE` 窗口而非 `PostThreadMessageW`**：Win32 中若目标线程处于任意系统内部模态消息嵌套期，`PostThreadMessageW` 投递的线程消息会被操作系统直接丢弃；而创建 `CreateWindowExW(..., HWND_MESSAGE, ...)` 仅消息窗口并对其 `PostMessageW`，消息必定由 `DispatchMessageW` 可靠派发至 `WndProc`，绝不丢包。

2. **Win32 内核线程（`lumapane-kernel-win32` 独立 `std::thread`）**：
   - 线程启动顺序：
     1. `CoInitializeEx(None, COINIT_APARTMENTTHREADED)` 初始化 STA COM 环境；
     2. 初始化 `D2dContext`（单例 `ID2D1Factory1` + 共享 `ID2D1DCRenderTarget`）；
     3. 启动时扫描并执行一次 `recovery_ledger.json` 崩溃残留清理；
     4. 创建 `HWND_MESSAGE` 指令唤醒窗口，将 `(wake_hwnd, cmd_tx)` 回传主线程；
     5. 调用 `SetWinEventHook`（标志位 `WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS`）挂载系统窗口事件；
     6. 进入原生阻塞式 `GetMessageW` 循环（无事件时线程 100% 内核态休眠，0% CPU 占用）。

### 3.2 高频路径零锁配置读取

- 内核线程在栈上直接持有 `config: Arc<AppConfig>` 本地智能指针副本。
- 当用户在设置界面拖动边框宽度滑块时：主线程生成全新的 `Arc<AppConfig>`，通过 `KernelCommand::UpdateConfig(Arc::clone(&new_cfg))` 发送给内核线程；内核线程在 `WM_APP_WAKE_KERNEL` 中直接替换本地 `self.config = new_cfg` 并批量刷新当前置顶边框。
- 在每秒触发数百次的 `EVENT_OBJECT_LOCATIONCHANGE` 拖拽回调中，内核线程直接解引用线程本地 `self.config`，**零 `Mutex` / `RwLock` 加锁开销，彻底根除跨线程死锁风险**。

### 3.3 核心指令枚举（`KernelCommand`）

```rust
pub enum KernelCommand {
    /// 配置热更新（替换本地无锁快照并实时重绘活跃浮层/定时器）
    UpdateConfig(Arc<AppConfig>),
    /// 对当前前台活动窗口（排除本进程与桌面 Shell 窗口）执行动作
    ActOnForeground(ForegroundAction),
    /// 对指定窗口句柄执行动作（供后续悬浮条或规则调用）
    ActOnWindow { hwnd: HwndId, action: WindowAction },
    /// 批量宏：一键解除桌面上所有受管窗口的置顶状态
    UntopAllWindows,
    /// 应急/退出兜底：还原所有受管外部窗口原始样式并清空浮层
    RestoreAllWindows,
    /// 查询内核实时状态快照（受管窗口数、活跃置顶数等）
    QueryRuntimeStats(std::sync::mpsc::SyncSender<KernelStats>),
    /// 优雅退出：先执行 RestoreAllWindows，卸载全部 Hook 与 D2D 资源，再 PostQuitMessage(0)
    Shutdown(std::sync::mpsc::SyncSender<()>),
}

pub enum ForegroundAction {
    ToggleTopmost,
    ToggleOpacityPreset,
    SetOpacityAlpha(u8),
    ToggleClickThrough,
}
```

### 3.4 设置窗口“即用即建、即关即毁”生命周期

1. `src-tauri/tauri.conf.json` 中显式配置 `"app": { "windows": [] }`。开机启动后仅驻留托盘，任务管理器中无任何 `msedgewebview2.exe` 进程。
2. 点击托盘“设置”或双击托盘图标时：
   - 若 `app.get_webview_window("settings")` 已存在：解除最小化并调用 `set_focus()` 置前；
   - 若不存在：通过 `WebviewWindowBuilder::new(app, "settings", WebviewUrl::App("index.html".into()))` 动态创建（尺寸默认 `920x640`，最小 `780x540`，透明无边框或自定义标题栏，调用 `window_vibrancy::apply_mica` 启用 Win11 云母效果）。
3. 用户点击设置窗关闭按钮时：
   - 不拦截关闭改为 `hide()`，而是允许并确保调用 `WebviewWindow::destroy()` 彻底销毁 WebView2 控制器与关联渲染子进程；
   - 在 `tauri::Builder::build().run(|app_handle, event| ...)` 中拦截 `RunEvent::ExitRequested { api, .. }`：仅当全局原子标志 `EXPLICIT_QUIT_REQUESTED == true`（用户点击托盘“退出”或提权重启）时放行退出，否则一律调用 `api.prevent_exit()` 维持后台内核常驻。

---

## 4. 外部窗口状态机与崩溃防锁死恢复机制（`lumapane-win32`）

### 4.1 目标窗口合法性过滤规则

在响应前台热键（如 `Alt+Z`）前，必须过滤掉不可操作的系统特殊窗口，防止误把任务栏或桌面壁纸置顶/穿透：
- 排除本进程（`GetWindowThreadProcessId == current_pid`）及所有 LumaPane 自建浮层窗口；
- 排除无效或不可见窗口（`!IsWindow(hwnd)` || `!IsWindowVisible(hwnd)`）及被 DWM 隐蔽的窗口（`DWMWA_CLOAKED != 0`）；
- 排除系统 Shell 类名黑名单：`Progman`、`WorkerW`（桌面壁纸宿主）、`Shell_TrayWnd`、`Shell_SecondaryTrayWnd`（主副屏任务栏）、`Windows.UI.Core.CoreWindow` 系统级开始菜单/通知中心、`MultitaskingViewFrame`（`Alt+Tab` 视图）。
- **全屏免打扰拦截**：当 `config.general.pause_in_fullscreen == true` 且检测到当前前台窗口为独占全屏或无边框覆盖整个显示器物理分辨率（`GetMonitorInfoW` `rcMonitor` 完全相等且非桌面窗口）时，自动静默跳过热键或浮层干扰（用户显式对当前窗口按置顶热键除外，具体策略在热键处理器可控）。

### 4.2 受管窗口状态条目（`ManagedWindowEntry`）

```rust
pub struct OriginalWindowStyle {
    pub had_topmost: bool,      // 首次接管前是否原本就带 WS_EX_TOPMOST
    pub had_layered: bool,      // 首次接管前是否原本就带 WS_EX_LAYERED
    pub had_transparent: bool,  // 首次接管前是否原本就带 WS_EX_TRANSPARENT
    pub initial_alpha: u8,      // 若原本带 WS_EX_LAYERED 且可读 GetLayeredWindowAttributes，记录原 Alpha，默认 255
}

pub struct ManagedWindowEntry {
    pub hwnd: HwndId,
    pub pid: u32,
    pub exe_name: String,
    pub original: OriginalWindowStyle,
    // 当前 LumaPane 施加的功能状态
    pub topmost_enabled: bool,
    pub topmost_paused_by_maximize: bool,
    pub opacity_enabled: bool,
    pub target_alpha: u8,       // 26..=255 (对应 10%~100%)
    pub current_alpha: u8,      // 当前实际渲染 Alpha（用于悬停渐显平滑插值）
    pub hover_restored: bool,   // 当前鼠标是否正悬停在该窗口上处于临时不透明态
    pub click_through: bool,
}
```

#### 关键状态转换不变量
1. **原生 `WS_EX_LAYERED` 保护**：部分现代自绘软件原生已挂载 `WS_EX_LAYERED`。当用户关闭 LumaPane 的透明度且关闭点击穿透时：
   - 若 `original.had_layered == false`：先将 Alpha 恢复为 `255`，再安全移除 `WS_EX_LAYERED` 位（释放 DWM 分层合成开销）；
   - 若 `original.had_layered == true`：**严禁剥离 `WS_EX_LAYERED`**，仅将 Alpha 恢复为 `original.initial_alpha`；
   - 当某受管窗口的 `topmost_enabled == false && !opacity_enabled && !click_through` 时，完整核验还原其 `OriginalWindowStyle`，并从 `WindowStateRegistry` 与 `recovery_ledger.json` 中移除该条目（防内存泄漏；窗口收到 `EVENT_OBJECT_DESTROY` 时同样自动清理）。
2. **最大化自动临时暂停置顶**：
   - 当 `entry.topmost_enabled == true` 且 `config.topmost.pause_when_maximized == true`：
   - 在 `EVENT_OBJECT_LOCATIONCHANGE` 中检测到 `IsZoomed(hwnd)` 变为 `true` 且 `!entry.topmost_paused_by_maximize`：将 `topmost_paused_by_maximize = true`，调用 `SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE)` 并通知 `OverlayManager` 隐藏该窗口的高亮边框。
   - 当后续检测到 `!IsZoomed(hwnd)`（窗口还原为常规尺寸）且 `entry.topmost_paused_by_maximize == true`：自动清除暂停标记，重新置为 `HWND_TOPMOST` 并恢复显示高亮边框。
3. **鼠标悬停恢复不透明（按需定时器 + 150ms 插值，零全局鼠标钩子）**：
   - **触发条件**：仅当 `config.opacity.restore_on_mouse_hover == true` 且注册表中满足 `opacity_enabled && target_alpha < 255` 的窗口数量 `> 0` 时，在 `HWND_MESSAGE` 窗口上开启 `TIMER_HOVER_POLL`（间隔 `40ms`）；一旦满足条件的窗口归零，立即 `KillTimer`，静止 CPU 严格回到 `0.00%`。
   - **判定与过渡**：每次采样一次 `GetCursorPos(&pt)`，与上述半透明窗口缓存的 `DWMWA_EXTENDED_FRAME_BOUNDS` 做内存矩形包含判断（同时确认该窗口未被最小化 `!IsIconic(hwnd)`）。当鼠标进入/离开状态翻转时，启动 `16ms` 帧定时器在 `hover_fade_duration_ms`（默认 `150ms`）内对 `current_alpha` 在 `target_alpha` 与 `255` 之间线性平滑过渡并调用 `SetLayeredWindowAttributes`，过渡到位后立即停掉 `16ms` 动画定时器。

### 4.3 崩溃恢复账本（`recovery_ledger.json`）

防止因断电、任务管理器强杀或进程 Panic 导致外部窗口卡死在“半透明 + 点击穿透（幽灵无法点击）”状态：

- **落盘时机**：仅在受管窗口集合增删或 `original` 关键扩展样式首次被改写时（非 16ms 动画帧期间），原子更新 `%APPDATA%\LumaPane\recovery_ledger.json`（便携模式下为程序目录）。
- **账本结构**：
  ```json
  {
    "schemaVersion": 1,
    "updatedAtEpochMs": 1766420000000,
    "entries": [
      {
        "hwnd": 1312456,
        "pid": 18420,
        "exeName": "notepad.exe",
        "hadTopmost": false,
        "hadLayered": false,
        "hadTransparent": false,
        "initialAlpha": 255
      }
    ]
  }
  ```
- **启动对账恢复算法**：
  LumaPane 每次启动进入内核线程后，若发现 `recovery_ledger.json` 的 `entries` 非空：
  1. 逐条检查 `IsWindow(hwnd)` 是否为真；
  2. 通过 `GetWindowThreadProcessId(hwnd, &live_pid)` 核对 `live_pid == entry.pid`；
  3. 通过 `OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION)` + `QueryFullProcessImageNameW` 提取文件名核对 `live_exe.eq_ignore_ascii_case(&entry.exe_name)`；
  4. **三项校验全部吻合**（确认该 `HWND` 仍是崩溃前那同一个窗口，而非操作系统回收复用的新窗口句柄）时，按 `hadTopmost / hadLayered / hadTransparent / initialAlpha` 恢复其窗口属性；
  5. 全部处理完毕后将 `recovery_ledger.json` 清空重置为空列表。

---

## 5. Direct2D 原生浮层渲染架构（`lumapane-overlay`）

### 5.1 为什么 Phase 1~2 选择 `Direct2D + UpdateLayeredWindow` 而非每窗口 DXGI SwapChain

| 对比维度 | 每置顶窗口建 DXGI `DirectComposition` 交换链 | 本方案：32位预乘 DIB + `ID2D1DCRenderTarget` + `UpdateLayeredWindow` |
| --- | --- | --- |
| **多窗口显存占用** | 4 个 2K 置顶窗口约占 **55~110 MB** 双缓冲纹理（99% 中心像素为空白透明浪费） | 位图提交给 DWM 后本地临时 DIB 可按需复用/释放，内存开销极低 |
| **窗口拖拽移动开销** | 每次位置同步需驱动合成器提交 | **拖拽移动 0 像素重绘**：宽高未变时仅调 `SetWindowPos` 平移坐标，无需触发任何 Direct2D 绘制指令 |
| **抗锯齿圆角品质** | 硬件抗锯齿 | Direct2D `DrawRoundedRectangle` 原生矢量抗锯齿 + Per-Pixel Alpha 边缘丝滑无毛刺 |

*(注：Phase 4 需要 60fps 实时处理 WGC 捕获纹理的暗黑/毛玻璃 Pixel Shader 时，再在 `WindowAttachments::filter` 槽位挂载 D3D11 + DirectComposition 表面，两者职责互补。)*

### 5.2 真实边界计算、圆角适配与“外描边防切菜单” Z-Order 算法

1. **浮层窗口样式**：
   - 扩展样式：`WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`（自身 100% 鼠标穿透、不出现在任务栏与 `Alt+Tab`、绝不抢焦点）；
   - 基础样式：`WS_POPUP`。
2. **DWM 精确可见边界与外扩几何**：
   - 调用 `DwmGetWindowAttribute(target_hwnd, DWMWA_EXTENDED_FRAME_BOUNDS, &rect)` 获取不含 Win10/11 隐形阴影的真实可见物理像素矩形 `[L, T, R, B]`；
   - 按目标窗口当前 DPI：`stroke_px = round(config.border_width * dpi / 96.0).max(1)`；
   - 浮层外框矩形向外扩展 `pad = stroke_px`：`overlay_rect = [L - pad, T - pad, R + pad, B + pad]`，在 Direct2D 画布内以 `stroke_px / 2.0` 内缩半线宽绘制空心圆角描边，使边框内沿与目标窗口外边缘严丝合缝贴合，不遮挡目标窗口内部任何 1px 内容（如窗口右侧窄滚动条或顶部关闭按钮边缘）。
3. **Win11 圆角自适应**：
   - 当 `adapt_rounded_corners == true` 且 `!IsZoomed(target_hwnd)` 且系统为 Windows 11（Build >= 22000）时，查询 `DWMWA_WINDOW_CORNER_PREFERENCE`：
     - 默认 / `DWMWCP_ROUND`：内圆角半径 `8.0 * (dpi / 96.0)`，外描边中心线半径 `inner_r + stroke_px / 2.0`；
     - `DWMWCP_ROUNDSMALL`：内圆角半径 `4.0 * (dpi / 96.0)`；
     - `DWMWCP_DONOTROUND` 或 Win10：直角（半径 `0`）。
4. **Z-Order 紧贴后置防遮挡算法（关键体验细节）**：
   - **经典痛点**：若把窗口 A 的高亮边框简单设为 `HWND_TOPMOST` 顶在窗口 A **正上方**：
     1) 用户在窗口 A 内点右键弹出跨出窗口边缘的上下文菜单或下拉框时，彩色边框线会生硬地把菜单“拦腰切一刀”；
     2) 当桌面上同时置顶了窗口 A 和窗口 B，且窗口 B 叠在窗口 A 上方时，窗口 A 的边框可能会穿透画在窗口 B 脸上。
   - **解法**：因为外描边画在目标窗口可见边界**外侧** `[L - pad .. R + pad]`，调用 `SetWindowPos(border_hwnd, target_hwnd, x, y, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW)`——将 `hwndInsertAfter` 指定为 `target_hwnd`，使边框在 `TOPMOST` Z 段中**紧贴排在 `target_hwnd` 正后方一层**！
     - 目标窗口本体与它弹出的顶层菜单天然压在边框之上，绝不切菜单；
     - 更上层的另一个置顶窗口 B 也天然盖住下层窗口 A 的被遮挡边框段；
     - 而所有非置顶的普通窗口全部位于 `TOPMOST` Z 段下方，依然被高亮外框完整压在底下。
   - 当目标窗口最小化（`IsIconic`）、隐藏或因最大化触发自动暂停置顶时，同步调用 `ShowWindow(border_hwnd, SW_HIDE)` 隐藏边框。

---

## 6. JSON 配置 Schema、原子持久化与 Tauri IPC 契约

### 6.1 配置文件定位与便携模式（Portable Mode）
1. 启动时获取当前可执行文件所在目录 `exe_dir`：
   - 若 `exe_dir.join("portable.flag").exists()`：进入**便携模式**，配置文件、恢复账本与运行日志分别存放于 `exe_dir/config.json`、`exe_dir/recovery_ledger.json`、`exe_dir/logs/`；
   - 否则进入**标准安装模式**：配置与账本存放于 `%APPDATA%\LumaPane\`，日志存放于 `%LOCALAPPDATA%\LumaPane\logs\`（开发态 `APP_ENV=development` 默认输出至仓库根目录 `./logs/`）。
2. **原子写盘与损坏自愈**：
   - 写入时先序列化格式化 JSON（2 空格缩进）写入同目录 `config.json.tmp` 并 `sync_all()`，随后原位替换至 `config.json`（Windows 下使用 `MoveFileExW(..., MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH)` 确保目标已存在时原子覆盖不报错）；
   - 读取时若 JSON 语法损坏，自动将坏文件备份重命名为 `config.corrupt.<timestamp>.json`，回退加载默认配置并记录一条 `warn` 日志（绝不静默删掉用户手改坏的配置）。

### 6.2 Phase 1 `AppConfig` JSON Schema（`schemaVersion = 1`）

所有结构体与字段均标注 `#[serde(default, rename_all = "camelCase")]`，保证缺失字段自动补齐默认值，且后续 Phase 2~4 新增顶层对象完全向后兼容：

```json
{
  "schemaVersion": 1,
  "general": {
    "launchAtStartup": false,
    "runAsAdmin": false,
    "pauseInFullscreen": true,
    "language": "zh-CN"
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
  "hotkeys": {
    "toggleTopmost": "Alt+Z",
    "toggleOpacity": "Alt+A",
    "toggleClickThrough": "Alt+X",
    "untopAllWindows": "Alt+Shift+Z"
  }
}
```

#### 字段合法性边界校验（Rust 侧入口兜底 Clamp / 拒绝非法值）
- `topmost.borderColor`：严格匹配 `#RRGGBB` 十六进制格式；
- `topmost.borderWidth`：`1..=8`（逻辑 DIP 像素）；
- `topmost.borderOpacity`：`0.1..=1.0`；
- `opacity.defaultOpacityPercent`：`10..=100`（严禁 `< 10%` 防止用户把窗口调成全透明找不到）；
- `opacity.hoverFadeDurationMs`：`0..=1000`。

### 6.3 Tauri IPC 命令与事件契约（唯一封装于 `src/lib/ipc/`）

| 命令名 (`invoke`) | 请求参数 | 返回值 | 说明 |
| --- | --- | --- | --- |
| `get_config` | 无 | `AppConfig` | 设置窗打开时拉取当前内存权威配置 |
| `patch_config` | `{ patch: DeepPartial<AppConfig> }` | `PatchConfigResult { config: AppConfig, hotkeyStatuses: Record<HotkeyAction, HotkeyBindStatus> }` | 前端 50ms 防抖调用；立即合并内存、同步内核线程与重绑变更热键，后台触发 300ms 防抖原子落盘 |
| `reset_config` | 无 | `AppConfig` | 二次确认后恢复出厂默认配置并同步内核与热键 |
| `export_config_json` | 无 | `string` | 导出当前格式化 JSON 配置文本（或配合文件对话框保存） |
| `import_config_json` | `{ rawJson: string }` | `PatchConfigResult` | 校验并导入外部 JSON 配置，失败返回可读中文字段错误 |
| `get_runtime_status` | 无 | `RuntimeStatus` | 返回 `{ isElevated: boolean, isPortable: boolean, managedWindowCount: number, topmostWindowCount: number, hotkeyStatuses: ... }` |
| `request_admin_restart` | 无 | `void` | 触发 `ShellExecuteExW("runas")` 提权启动新进程；用户确认 UAC 后当前进程优雅还原窗口并退出，用户点取消则返回明确提示错误码 `UAC_CANCELLED` |
| `restore_all_windows` | 无 | `{ restoredCount: number }` | 手动触发还原桌面上所有被 LumaPane 修改过的窗口 |

---

## 7. Per-Monitor DPI V2、UIPI 管理员提权与静默开机自启

### 7.1 内嵌 Manifest 声明 `PerMonitorV2`
在 `src-tauri/app.manifest` 中配置并通过 `src-tauri/build.rs` 嵌入最终 `.exe`：
- 显式声明 `<dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>` 与 `<dpiAware>true/pm</dpiAware>`。
- 优势：早于 `main()` 和 Tauri/WebView2 任何 DLL 初始化生效，避免运行期动态调用 `SetProcessDpiAwarenessContext` 返回 `E_ACCESSDENIED`。

### 7.2 UIPI 权限探测与优雅提权流转
1. **权限检测**：通过 `OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY)` + `GetTokenInformation(..., TokenElevation)` 精确获取当前进程是否具备管理员令牌。
2. **提权重启闭环**：
   - 由于仓库启用了 `tauri-plugin-single-instance` 单实例锁，提权重启时不能在旧进程未释放锁前让新进程被单实例锁直接拦截退出！
   - **安全握手流程**：旧进程调用 `ShellExecuteExW` 时向新进程传入命令行参数 `--elevated-relaunch --wait-pid=<old_pid>`；用户在 UAC 弹窗点击“是”后，`ShellExecuteExW` 返回成功，旧进程立即执行 `RestoreAllWindows` 并主动退出释放单实例互斥体；新管理员进程等待 `<old_pid>` 句柄退出（最长超时 3 秒）后再接管单实例锁启动。若用户在 UAC 弹窗点“否”，`ShellExecuteExW` 返回 `ERROR_CANCELLED (1223)`，旧进程保持无损继续运行并通知前端将开关回拨、提示“已取消管理员授权”。

### 7.3 双策略开机自启矩阵（解决管理员自启弹 UAC 或失效痛点）

| `launchAtStartup` | `runAsAdmin` | 采用的系统注册机制 | 开机表现 |
| --- | --- | --- | --- |
| `false` | 任意 | 同时清理注册表 `HKCU\...\Run\LumaPane` 与计划任务 `\LumaPane\Autostart` | 不自启 |
| `true` | `false` | 写入当前用户注册表 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`（清理计划任务） | 普通权限快速自启 |
| `true` | `true`（当前已提权） | 清理注册表 `Run` 项，注册 Windows 计划任务 `\LumaPane\Autostart`（当前用户 `LogonTrigger`、`RunLevel = HighestAvailable`、不限电池供电、不限执行时长） | **开机静默以管理员权限常驻，零 UAC 黑屏弹窗** |
| `true` | `true`（当前未提权） | 引导用户先确认一次 UAC 提权以完成 `HighestAvailable` 计划任务写入 | 授权一次后永久静默提权自启 |

---

## 8. React 19 + `shadcn/ui` 设置中心 UI 架构

### 8.1 窗口布局与主题视觉
- **整体骨架**：左侧固定 `220px` 半透明 Mica 云母导航栏（显示 LumaPane 品牌徽标、权限状态微章与分类导航项）+ 右侧自适应平滑滚动内容区（自定义 `6px` 精致细滚动条）。
- **导航规划与阶段显隐**：
  - Phase 1 完整激活并可交互的三大核心页：
    1. **常规与系统（General）**：开机自启开关、管理员权限常驻开关（配实时 `普通权限 / 管理员已激活` 徽标与一键提权按钮）、全屏游戏/视频自动免打扰开关、界面语言、配置导入/导出/一键还原受管窗口/重置默认。
    2. **置顶与透明度（TopMost & Opacity）**：顶部配实时迷你边框样式预览卡片；高亮边框总开关、预设色板 + `#RRGGBB` 取色器、边框线宽滑块（`1~8px`）、边框不透明度滑块、Win11 圆角适配开关、最大化自动暂停置顶开关；默认快捷透明度滑块（`10%~100%`）、鼠标移入恢复不透明开关与渐变时长微调。
    3. **快捷键与批量宏（Hotkeys & Macros）**：分“当前焦点窗口动作”（置顶切换、透明度切换、点击穿透切换）与“全桌面批量整理宏”（一键解除所有置顶）两组；采用点击即捕获的 `HotkeyRecorder` 组件（支持 `Ctrl/Alt/Shift/Win + 主键` 组合，按 `Esc` 取消，点 `×` 清空绑定；若本应用内重复或系统 `RegisterHotKey` 报占用冲突，立即显示红色冲突气泡说明）。
  - Phase 2~4 规划模块（顶部工具栏、画中画与裁剪、悬浮锚点、暗黑与毛玻璃、应用规则）：不在 Phase 1 塞无法生效的假开关欺骗用户（遵循 YAGNI），可在侧边栏底部折叠展示为带 `Phase 2~4 路线规划` 标签的只读路线预览或按阶段逐步解锁上架。

---

## 9. 验证策略与 Phase 1 完成度验收清单

### 9.1 自动化测试分层
1. **静态门禁（`pnpm check:rules`）**：100% 通过 `ENV001`、`DOC001/002`、`COMMENT001`、`LOG001`、`RULES001/002`、`FE001~003`、`ARCH001/002`。
2. **`lumapane-core` 单元测试（`cargo test -p lumapane-core`）**：
   - 默认配置序列化与缺失字段 `#[serde(default)]` 向后兼容反序列化；
   - `ConfigPatch` 边界值校验（如透明度 `< 10%` 钳制或报错、非法颜色码拒绝）；
   - `.tmp -> MoveFileExW/rename` 原子写盘与损坏 JSON 自动备份自愈；
   - 热键字符串解析（`Alt+Shift+Z` 大小写/顺序归一化）与重复冲突判定。
3. **`lumapane-win32` 真实窗口集成测试（`cargo test -p lumapane-win32`）**：
   - 测试用例在当前线程创建真实的测试专用 `WS_OVERLAPPEDWINDOW` 窗口：
     - 验证置顶开启后 `GWL_EXSTYLE & WS_EX_TOPMOST != 0`，模拟 `ShowWindow(SW_MAXIMIZE)` 后自动解除 `TOPMOST`，`SW_RESTORE` 后自动恢复 `TOPMOST`；
     - 验证目标窗口原本已带 `WS_EX_LAYERED` 时，开启再关闭 LumaPane 透明度不会误删其原生 `WS_EX_LAYERED`；
     - 验证点击穿透开启后带 `WS_EX_TRANSPARENT | WS_EX_LAYERED`，调用 `restore_all()` 后 100% 还原；
     - 构造模拟崩溃残留的 `recovery_ledger.json`：分别测试 `(hwnd, pid, exe_name)` 匹配时成功还原、以及篡改 `exe_name` 模拟句柄被其他进程复用时**安全跳过不误伤**。
4. **前端单测与类型检查（`tsc --noEmit` & Vitest）**：
   - 验证 Zustand Store 0ms 乐观更新与 50ms 合并防抖只向 `ipc.patchConfig` 发送最新聚合 Patch。

### 9.2 真机桌面验收标准（Definition of Done）
- [ ] 冷启动 `lumapane.exe` 后不弹出任何窗口，任务管理器中无 `msedgewebview2.exe`，`lumapane.exe` 工作集内存处于 **8~15 MB** 范围，静止时 CPU 为 **0%**。
- [ ] 点击托盘“设置”打开 Mica 云母设置窗；关闭设置窗后 3~5 秒内 `msedgewebview2.exe` 进程彻底消失，主进程继续常驻托盘响应热键。
- [ ] 对任意常规窗口按 `Alt+Z` 置顶：四周出现抗锯齿圆角彩色外框，拖拽缩放窗口时边框 0 延迟贴合无残影，在窗口边缘点右键弹跨界菜单不被边框线条截断；最大化该窗口时自动退让允许切出其他窗口，还原尺寸后自动恢复置顶。
- [ ] 按 `Alt+A` 切换半透明，开启“鼠标移入恢复不透明”后光标进出窗口呈现 150ms 丝滑淡入淡出；按 `Alt+X` 开启点击穿透后鼠标点击直接操作底层窗口，再按 `Alt+X` 或点托盘“还原所有窗口”立即解除。
- [ ] 在设置窗拖动边框粗细/颜色/默认透明度滑块时，旁边已置顶/半透明的真实窗口在 ~50ms 内实时响应变化。
- [ ] 强制在任务管理器结束 `lumapane.exe` 进程模拟崩溃（此时留一个穿透半透明窗口），重新启动 `lumapane.exe` 后该残留窗口被自动恢复为正常可点击不透明状态。
