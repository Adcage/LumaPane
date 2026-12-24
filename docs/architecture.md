# LumaPane — 总体架构与设计蓝图

> **状态声明**：本文描述 LumaPane 的整体系统分层、冷热分离架构边界与工程底座总纲，**不代表文中所有功能模块均已落地**。当前已落地的模块入口以 [.agent/code-map.md](<../.agent/code-map.md>) 为准；项目十大功能域全量目标与交互规范见 [docs/product-spec.md](<product-spec.md>)，各阶段具体任务的技术设计见 `docs/design/`，实施进展见 [docs/plans/README.md](<plans/README.md>)。

---

## 一、 项目定位与核心工程目标

* **核心使命**：使用 **纯 Rust 原生内核（Win32 / DWM / Direct2D / D3D11）+ Tauri v2 / React 19 按需设置中心**，打造一款零 .NET 依赖、无界面常驻内存 **8~15 MB**、后台空载 CPU **0.00%**、多屏异构 DPI 零偏移且视觉交互现代丝滑的 Windows 10/11 窗口效率增强工具。
* **四大工程底线**：
  1. **冷热彻底分离**：开机与日常后台运行绝不驻留 `msedgewebview2.exe` 进程；设置窗口点击托盘按需创建、关闭即 `destroy()` 彻底释放内存。
  2. **外部窗口可逆与崩溃账本兜底（P0 严重度红线）**：对外部应用窗口的任何样式、位置或任务栏槽位修改统一由 `WindowStateRegistry` 遵守 **WAL（先落盘再修改）** 写入 `recovery_ledger.json`（完整记录含 `had_toolwindow`/`had_appwindow` 基线），活窗口恢复失败或受 UIPI 权限限制时保留账本项待重试；**已知边界**：无独立 watchdog 进程且 Release 开启 `panic = "abort"`，若进程被强杀或崩溃且未重启 LumaPane，被改窗口在重新启动 LumaPane（同等或更高权限）或重启目标应用前仍保持修改态。
  3. **零焦点抢占与零输入卡顿**：所有原生高频浮层强制 `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW` 并拦截鼠标激活；全仓严禁挂载 `WH_MOUSE_LL` / `WH_KEYBOARD_LL` 全局低级输入钩子。
  4. **单向依赖与纯核心可测**：通过 Cargo Workspace 与静态门禁（`ARCH001/002`）物理隔离业务核心、Win32 原生层与 Tauri UI 宿主壳。

---

## 二、 冷热分离三层总体架构

```text
┌───────────────────────────────────────────────────────────────────────────────┐
│                      设置与管理中心（冷路径：按需生灭）                        │
│  React 19 + TypeScript + Tailwind CSS v4 + shadcn/ui + Zustand + @dnd-kit     │
│  • Win11 Mica 云母侧边栏 · 0ms 乐观更新 -> 50ms IPC 实时预览（零保存按钮）    │
│  • 关闭窗口即触发 WebviewWindow::destroy()，回收全部 WebView2 子进程内存       │
└───────────────────────────────────────┬───────────────────────────────────────┘
                                        │ Tauri IPC (统一收口于 src/lib/ipc/)
                                        ▼
┌───────────────────────────────────────────────────────────────────────────────┐
│                  Tauri v2 宿主壳（src-tauri · 主线程 tao 循环）               │
│  • 单实例锁 · 系统托盘菜单 · global-hotkey 全局快捷键与批量宏分发             │
│  • AppConfig 300ms 合并原子写盘 (config.json.tmp -> rename)                   │
│  • 拦截 RunEvent::ExitRequested 保持后台无窗常驻                              │
└───────────────────┬───────────────────────────────────────┬───────────────────┘
                    │ mpsc<KernelCommand> + PostMessageW    │ Arc<AppConfig> 快照
                    ▼ (HWND_MESSAGE 隐藏唤醒窗，不丢消息)   ▼ (同线程无锁指针替换)
┌───────────────────────────────────────────────────────────────────────────────┐
│             常驻原生内核与浮层引擎（热路径：独立 Win32 消息泵线程）            │
│                                                                               │
│  ┌──────────────────────────────────┐   ┌──────────────────────────────────┐  │
│  │       crates/lumapane-win32      │   │     crates/lumapane-overlay      │  │
│  │ • SetWinEventHook 窗口生命周期   │──►│ • WindowAttachments 一对多浮层表 │  │
│  │ • DWM 真实边界/Cloak/圆角/全屏   │同 │ • Phase 1/2: Direct2D + 32位DIB  │  │
│  │ • WindowStateRegistry 状态机     │线 │   UpdateLayeredWindow (移动0重绘)│  │
│  │ • recovery_ledger.json 崩溃恢复  │程 │ • Phase 3: DWM Thumbnail / WGC   │  │
│  │ • UIPI 提权 & 计划任务静默自启   │0延│ • Phase 4: D3D11 + DirectComp    │  │
│  └────────────────┬─────────────────┘迟 │   Pixel Shader (暗黑/纸感/墨水/降亮) │  │
│                   │                     └────────────────┬─────────────────┘  │
│                   └───────────────────┬──────────────────┘                    │
│                                       ▼                                       │
│                       crates/lumapane-core（纯内存模型）                      │
│         AppConfig Schema · 原子 JSON 读写 · 热键解析 · 应用规则匹配引擎       │
└───────────────────────────────────────────────────────────────────────────────┘
```

### Cargo Workspace 单向依赖约束（`ARCH002` 守护）

```text
crates/lumapane-core  ◄──  crates/lumapane-win32  ◄──  crates/lumapane-overlay  ◄──  src-tauri
  (零 Win32 / 零 Tauri)        (零 Tauri 依赖)             (零 Tauri 依赖)          (组装宿主与 IPC)
```

---

## 三、 四阶段演进路线与专题设计索引

| 阶段 | 核心交付范围 | 关键技术方案 | 专题设计文档状态 |
| --- | --- | --- | --- |
| **Phase 1** | 架构底座、无窗托盘与按需设置窗、置顶（含圆角高亮框+最大化退让）、透明度（含悬停渐显）、点击穿透、基础热键与批量取消置顶宏 | 双线程零锁架构、`WindowStateRegistry` + `recovery_ledger.json`、Direct2D `UpdateLayeredWindow` 外描边防切菜单 Z 序、Manifest `PerMonitorV2`、计划任务静默提权自启 | **已定稿**：[Phase 1 核心架构与基础窗口控制技术设计](<design/2026-12-23-phase1-core-architecture-design.md>) |
| **Phase 2** | 窗口顶部无抢焦点悬浮工具栏（居中箭头 / 最小化按钮融合）、桌面 Z-Order 分级悬浮锚点（含拖拽文件悬停唤起）、单应用配置记忆与黑白名单 | `WM_MOUSEACTIVATE -> MA_NOACTIVATE`、窗口矩形遮挡判定树、COM `IDropTarget` 300ms 拖放悬停唤醒、运行中进程图标拾取器 | **已定稿**：[Phase 2~4 高阶特性与全量真实 E2E 技术设计](<design/2026-12-23-phase2-4-advanced-features-and-e2e-design.md>) |
| **Phase 3** | 高帧率 PiP 画中画悬浮小窗、区块智能吸附局部裁剪（Crop）、跨窗口穿透交互（Interact Mode）、局部放大镜与智能拖拽 | DWM Thumbnail (`rcSource`) + WGC 双后端、原窗口非 `SW_HIDE` 保活防停绘 + `ITaskbarList` 摘槽、逆矩阵输入映射、`IDC_IBEAM`/UIA 智能拖拽 | **已定稿**：[Phase 2~4 高阶特性与全量真实 E2E 技术设计](<design/2026-12-23-phase2-4-advanced-features-and-e2e-design.md>) |
| **Phase 4** | 复合着色器滤镜组（智能暗黑/墨水屏/纸感/降亮自由叠加）、双层三明治真·亚克力、聚光灯专注模式（共享底层+单窗/全桌面双适配）、PiP 与锚点自动避让屏幕文字图片、全套真机点击 E2E | WGC 单窗口 `ID3D11Texture2D` 零拷贝 → D3D11 HLSL 单 Pass 复合着色器 + DirectComposition 覆盖层、后置 `LumaPane.AcrylicBackdrop` 双层背板、Direct2D 分显示器分片聚光灯、`WDA_EXCLUDEFROMCAPTURE` 无闪烁底层采样避让、双轨真机点击 E2E | **已定稿**：[Phase 2~4 高阶特性](<design/2026-12-23-phase2-4-advanced-features-and-e2e-design.md>) · [护眼滤镜与聚光灯专注模式技术设计](<design/2026-12-24-filters-and-focus-architecture-design.md>) |

---

## 四、 性能、资源与安全预算指标

| 维度 | 目标指标 | 架构保障手段 |
| --- | --- | --- |
| **后台空载内存** | **8 ~ 15 MB**（未打开设置窗时） | `windows: []` 启动零 WebView2；关闭设置窗 `destroy()` 彻底回收渲染子进程；直接调用原生 Direct2D / D3D11 零重型图形抽象层 |
| **后台静止 CPU** | **0.00%** | 事件驱动 `SetWinEventHook`；悬停透明度检测定时器仅在存在半透明窗口时按需创建，归零即销毁 |
| **窗口拖拽跟随延迟** | **0 帧跨线程延迟 / 移动 0 像素重绘** | Hook 与浮层 `HWND` 同处单一 Win32 线程；`UpdateLayeredWindow` 在宽高不变时仅调 `SetWindowPos` |
| **跨屏 DPI 精度** | **0 像素漂移** | 内嵌 `PerMonitorV2` Manifest + `DWMWA_EXTENDED_FRAME_BOUNDS` + `GetDpiForWindow` 动态换算 |
| **异常崩溃安全性** | **重启可对账恢复 · 失败留账不丢记录** | 严格 WAL 先落盘 `recovery_ledger.json`（含 `had_toolwindow`/`had_appwindow` 完整基线）再改外部窗口；下次启动校验 `(hwnd, pid, exe_name)` 自动恢复，活窗口恢复失败/权限不足保留账本项重试（**边界**：未重启 LumaPane 前修改态仍驻留目标窗口，详见 `.agent/engineering.md` P0/P1/P2 规范） |
