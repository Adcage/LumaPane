# LumaPane 全量功能与真实 E2E 交付完整实施计划 (Full-Project Implementation Plan)

> **For Agent:** REQUIRED SUB-SKILL: Use `executing-plans` / `test-driven-development` / `verification-before-completion` to execute this plan stage-by-stage and task-by-task. Every code task MUST pass unit/integration tests and `pnpm check` before committing. Never skip real desktop E2E or browser click tests.

**Goal:** 在单次长周期自动化研发任务中，从零完整实现 [docs/product-spec.md](<../../product-spec.md>) 定义的 **LumaPane 全量十大核心功能域（Phase 1 ~ Phase 4）与八大设置中心模块**，并通过全套 Rust 单元测试、Win32 真实窗口集成测试、`/tests/browser/` 真实浏览器/WebView2 连点测试以及 `crates/lumapane-e2e` 原生桌面与系统应用真实点击 E2E 验收（常驻空载内存控制在 8~15 MB、零 WebView2 后台驻留、异常强杀 100% 恢复外部窗口）。

**Architecture:** 采用“纯 Rust Win32 常驻内核 + Direct2D/D3D11 原生分层浮层 + Tauri v2 / React 19 按需建毁设置中心”的冷热分离单进程双事件循环架构。Cargo Workspace 按 `lumapane-core`（纯业务零耦合）← `lumapane-win32`（系统窗口与状态账本）← `lumapane-overlay`（Direct2D/DWM/WGC/D3D11 浮层）← `src-tauri`（托盘/热键/按需 WebView2 宿主壳）严格单向依赖，并独立配备 `lumapane-e2e` 真机桌面与系统应用点击测试靶机套件。

**Tech Stack:** Rust 1.91 (`windows` crate Win32/DWM/Direct2D/D3D11/DirectComposition/WGC/COM/UIAutomation/TaskScheduler, `tauri` v2, `window-vibrancy`, `global-hotkey`, `tracing`, `serde_json`, `regex`) · Frontend (`React 19`, `TypeScript`, `Vite`, `Tailwind CSS v4`, `shadcn/ui` / `@radix-ui/*`, `Zustand`, `@dnd-kit/*`, `lucide-react`, `Vitest`) · Real GUI E2E (`@playwright/test` via `tests/browser/cli.mjs` on local `msedge` + WebView2 CDP, and native Win32 GUI Target + `notepad.exe` system app click runner).

**关联设计基线与验收报告：**
- 全量功能目标：[docs/product-spec.md](<../../product-spec.md>)
- 总体系统架构：[docs/architecture.md](<../../architecture.md>)
- Phase 1 技术设计：[2026-12-23-phase1-core-architecture-design.md](<../../design/2026-12-23-phase1-core-architecture-design.md>)
- Phase 2~4 与 E2E 技术设计：[2026-12-23-phase2-4-advanced-features-and-e2e-design.md](<../../design/2026-12-23-phase2-4-advanced-features-and-e2e-design.md>)
- **完成状态与验收报告**：已全部达成并归档（24 / 24 项全部勾选 `[x]`）→ [2026-12-23-lumapane-full-project-report.md](<../reports/2026-12-23-lumapane-full-project-report.md>)

---

## 0. 执行总纲、本地下载授权与长任务推进纪律

1. **本地依赖下载策略（已获用户明确授权）**：
   - 允许直接使用 `pnpm add / pnpm install` 下载前端、Tauri CLI、Vitest 与 `@playwright/test` 依赖到本地 `node_modules/`；
   - 允许使用 `cargo fetch / cargo build / cargo test` 下载编译全部 Rust crates；
   - 浏览器测试优先使用本机已安装的 `msedge`（`--channel msedge`）及系统自带 Edge WebView2 Runtime；若无头环境需要标准 Chromium 内核，允许执行 `pnpm exec playwright install chromium`。
2. **七大阶段（24 个原子任务）推进门禁**：
   - 每个 Task 严格遵守：**先写失败测试 → 运行确认失败 → 写最小完备实现 → 运行测试全绿 → 跑 `pnpm check` 静态门禁全绿 → 同步更新 `.agent/*` 登记表（若新增模块/组件）→ Git 提交**。
   - **严禁违反物理红线**：`lumapane-core` 零 `windows/tauri` 依赖；`lumapane-win32/overlay` 零 `tauri` 依赖；全仓零 `WH_MOUSE_LL / WH_KEYBOARD_LL`；外部窗口属性修改 100% 走 `WindowStateRegistry` + `recovery_ledger.json`；前端仅 `src/lib/ipc/` 允许导入 `@tauri-apps/*`；关闭设置窗必须 `destroy()` 彻底销毁 WebView2。
3. **阶段总览地图**：
   - **Stage 1（Task 1 ~ 4）**：Workspace 工程骨架、全量 JSON 配置/规则/热键核心引擎（`lumapane-core`）与前后端日志/IPC 底座
   - **Stage 2（Task 5 ~ 8）**：Win32 常驻内核、窗口控制状态机、崩溃防锁死账本、按需悬停定时器与 UIPI 提权/计划任务静默自启（`lumapane-win32`）
   - **Stage 3（Task 9 ~ 12）**：Direct2D 原生浮层引擎 —— 置顶圆角高亮外框、顶部无抢焦点悬浮工具栏、桌面 Z-Order 悬浮锚点与拖放唤起（`lumapane-overlay`）
   - **Stage 4（Task 13 ~ 15）**：高帧率 PiP 画中画（DWM Thumbnail + WGC + 原窗口非 `SW_HIDE` 保活隐藏）、智能吸附裁剪（Crop）、Interact 穿透操控、局部放大镜与 Smart Drag
   - **Stage 5（Task 16 ~ 18）**：WGC → Direct3D 11 + DirectComposition 零拷贝着色器滤镜（智能暗黑原色保护 + 三层语义毛玻璃）与 `WDA_EXCLUDEFROMCAPTURE` 屏幕内容自动避让（Auto-Move）
   - **Stage 6（Task 19 ~ 21）**：Tauri v2 零 WebView2 常驻宿主壳、全局热键与五大批量宏、以及 React 19 + `shadcn/ui` + Mica 八大设置中心页面完整联调
   - **Stage 7（Task 22 ~ 24）**：真实浏览器/WebView2 连点回归（`/tests/browser/`）、原生桌面靶机 + Windows 系统应用（如 `notepad.exe`）真实点击 E2E 验收（`crates/lumapane-e2e`）、Release 构建与最终证据报告归档

### 0.1 防上下文压缩跑偏协议 & 按阶段按需读档路由表

> **长任务防失忆铁律**：在跨小时自动续轮或发生上下文压缩（Compaction）后，**严禁凭残存记忆猜进度，也严禁一次性通读全仓所有文档撑爆上下文**！每一轮唤醒或压缩恢复后固定执行以下 3 步定位：
> 1. 执行 `git status --short` 与 `git log -n 5 --oneline`；
> 2. 读取**本文件第 1 ~ 125 行**（即下方「24 任务实时执行台账」与本读档路由表）+ [.agent-memory/MEMORY.md](<../../../.agent-memory/MEMORY.md>)，锁定第一个状态为 `[ ]` 或 `[~]` 的 `Task N`；
> 3. **仅按下方路由表按需局部读取**当前 `Task N` 正文段落及该阶段绑定的设计文档章节（绝不重读已完成阶段的细节，绝不把未完成功能擅自挪入 `docs/features/backlog.md` 逃避实现！）：

| 当前所处阶段 | 仅需读取的规范与设计章节（按需精准读取） | 阶段收尾必须同步回写的文档 |
| --- | --- | --- |
| **Stage 1 (Task 1~4)** | [.agent/code-map.md](<../../../.agent/code-map.md>)、[Phase 1 设计第 2 & 6 节](<../../design/2026-12-23-phase1-core-architecture-design.md>)、[Phase 2~4 设计第 1 & 2.3 节](<../../design/2026-12-23-phase2-4-advanced-features-and-e2e-design.md>) | 本台账勾选 `[x]` + 更新 `.agent/code-map.md` 已初始化状态 |
| **Stage 2 (Task 5~8)** | [Phase 1 设计第 3, 4 & 7 节](<../../design/2026-12-23-phase1-core-architecture-design.md>)（双线程通信、状态注册表、崩溃账本、DPI 与提权自启） | 本台账勾选 `[x]` + 如有 Win32 踩坑记入 `.agent-memory/MEMORY.md` |
| **Stage 3 (Task 9~12)** | [Phase 1 设计第 5 节](<../../design/2026-12-23-phase1-core-architecture-design.md>)（置顶圆角外框后置 Z 序）、[Phase 2~4 设计第 2.1 & 2.2 节](<../../design/2026-12-23-phase2-4-advanced-features-and-e2e-design.md>)（悬浮条、锚点与 `IDropTarget`） | 本台账勾选 `[x]` + 更新 `.agent/code-map.md` 浮层入口 |
| **Stage 4 (Task 13~15)** | [docs/product-spec.md 第 2.4 节](<../../product-spec.md>)、[Phase 2~4 设计第 3 节](<../../design/2026-12-23-phase2-4-advanced-features-and-e2e-design.md>)（PiP 保活隐藏、吸附裁剪、Interact 放大镜与 Smart Drag） | 本台账勾选 `[x]` |
| **Stage 5 (Task 16~18)** | [docs/product-spec.md 第 2.6~2.8 节](<../../product-spec.md>)、[Phase 2~4 设计第 4 节](<../../design/2026-12-23-phase2-4-advanced-features-and-e2e-design.md>)（WGC→D3D11 HLSL 暗黑/毛玻璃、`WDA_EXCLUDEFROMCAPTURE` 自动避让） | 本台账勾选 `[x]` + 记录 D3D11/WGC 注意事项至 `MEMORY.md` |
| **Stage 6 (Task 19~21)** | [.agent/frontend-rules.md](<../../../.agent/frontend-rules.md>)、[docs/product-spec.md 第 3 节](<../../product-spec.md>)、[Phase 1 设计第 3.4 & 8 节](<../../design/2026-12-23-phase1-core-architecture-design.md>) | 本台账勾选 `[x]` + **实时更新 `.agent/frontend-rules.md` 共享组件登记表** |
| **Stage 7 (Task 22~24)** | [tests/browser/README.md](<../../../tests/browser/README.md>)、[Phase 2~4 设计第 5 节](<../../design/2026-12-23-phase2-4-advanced-features-and-e2e-design.md>)、[docs/product-spec.md 全文逐项核对](<../../product-spec.md>)、[docs/plans/README.md 归档五步法](<../README.md>) | 写 `docs/plans/reports/` 证据报告 + 将本计划 `git mv` 至 `completed/` + 更新 `docs/plans/README.md` |

### 0.2 24 任务实时执行台账（上下文压缩恢复唯一进度锚点）

> **强制更新纪律**：开始某任务时可将 `[ ]` 改为 `[~]`；该任务测试与 `pnpm check` 全绿准备提交 Git 时，**必须在同一次 Commit 内将对应行改为 `[x]`**。严禁跨过失败测试勾选 `[x]`！

- [x] **Task 1** (Stage 1): 初始化 Cargo Workspace 五包骨架与 React 19 + Vite + Tailwind v4 前端工程
- [x] **Task 2** (Stage 1): 实现全量 `AppConfig` v1 Schema、边界校验与原子 JSON 持久化（`lumapane-core`）
- [x] **Task 3** (Stage 1): 实现快捷键规范化冲突引擎、单应用规则匹配器与崩溃恢复账本模型（`lumapane-core`）
- [x] **Task 4** (Stage 1): 落地 Rust 双路脱敏滚动日志底座与前端唯一日志 / Tauri IPC 网关
- [x] **Task 5** (Stage 2): 实现 DWM 窗口几何/圆角/Cloak/全屏探测与运行中应用图标枚举器（`lumapane-win32`）
- [x] **Task 6** (Stage 2): 实现 `WindowStateRegistry` 外部窗口状态机与 `recovery_ledger.json` 崩溃对账恢复
- [x] **Task 7** (Stage 2): 实现按需启停悬停透明度渐显定时器与 UIPI 提权 / 计划任务静默自启（`lumapane-win32`）
- [x] **Task 8** (Stage 2): 实现独立 Win32 内核消息泵线程、`HWND_MESSAGE` 唤醒与 `SetWinEventHook` 调度器
- [x] **Task 9** (Stage 3): 搭建 Direct2D + 32 位预乘 Alpha DIB + `UpdateLayeredWindow` 通用分层窗口底座
- [x] **Task 10** (Stage 3): 实现置顶圆角高亮外框（`BorderOverlay`）与紧贴后置防切菜单 Z-Order 算法
- [x] **Task 11** (Stage 3): 实现窗口顶部无抢焦点悬浮工具栏（`HoverToolbarOverlay`）与二级悬停滑块子面板
- [x] **Task 12** (Stage 3): 实现桌面悬浮锚点（`AnchorOverlayManager`）—— Z-Order 三维分级、多键手势与 COM 拖拽唤起
- [x] **Task 13** (Stage 4): 实现高帧率 PiP 悬浮小窗（DWM Thumbnail + 冻结帧 + 原窗口保活隐藏 + 顶部微控栏）
- [x] **Task 14** (Stage 4): 实现区块边缘智能吸附局部裁剪器（`CropSelectorOverlay`）
- [x] **Task 15** (Stage 4): 实现 PiP Interact 穿透操控管线、光标跟随放大镜与 Smart Drag 智能拖拽
- [x] **Task 16** (Stage 5): 搭建 WGC 单窗零拷贝 → Direct3D 11 + DirectComposition 穿透滤镜覆盖层管线
- [x] **Task 17** (Stage 5): 编写 HLSL 着色器实现智能暗黑模式（图片原色保护）与三层语义分割毛玻璃模式
- [x] **Task 18** (Stage 5): 实现基于 `WDA_EXCLUDEFROMCAPTURE` 底层采样的 PiP 与悬浮锚点自动避让（Auto-Move）
- [x] **Task 19** (Stage 6): 完成 `src-tauri` 宿主组装 —— 零 WebView2 启动、托盘、热键/批量宏、按需建毁 Mica 设置窗与全量 IPC
- [x] **Task 20** (Stage 6): 构建 React 19 + `shadcn/ui` 基础原语层、领域业务组件库与 50ms 防抖 Zustand Store
- [x] **Task 21** (Stage 6): 完整实现设置中心左侧云母导航壳与全部八大功能设置页面
- [x] **Task 22** (Stage 7): 编写并实跑 `/tests/browser/` 设置中心八大页面真实浏览器与 Live IPC 连点测试套件
- [x] **Task 23** (Stage 7): 构建并实跑 `crates/lumapane-e2e` 原生桌面靶机 + `notepad.exe` 系统应用真实点击 E2E 套件
- [x] **Task 24** (Stage 7): Release 优化构建、全量门禁总验收、规范文档同步与交付报告归档

---

## Stage 1：工程脚手架、全量核心模型（`lumapane-core`）与日志/IPC 底座

### Task 1: 初始化 Cargo Workspace 五包骨架与 React 19 + Vite + Tailwind v4 前端工程

**Files:**
- Create: `Cargo.toml`
- Create: `crates/lumapane-core/Cargo.toml`, `crates/lumapane-core/src/lib.rs`
- Create: `crates/lumapane-win32/Cargo.toml`, `crates/lumapane-win32/src/lib.rs`
- Create: `crates/lumapane-overlay/Cargo.toml`, `crates/lumapane-overlay/src/lib.rs`
- Create: `crates/lumapane-e2e/Cargo.toml`, `crates/lumapane-e2e/src/lib.rs`
- Create: `src-tauri/Cargo.toml`, `src-tauri/build.rs`, `src-tauri/app.manifest`, `src-tauri/tauri.conf.json`, `src-tauri/capabilities/default.json`, `src-tauri/icons/icon.ico`, `src-tauri/src/main.rs`, `src-tauri/src/lib.rs`
- Create: `tsconfig.json`, `vite.config.ts`, `vitest.config.ts`, `index.html`, `src/main.tsx`, `src/App.tsx`, `src/styles/globals.css`
- Modify: `package.json`, `scripts/run-checks.mjs`, `.agent/code-map.md`

**Step 1: 配置根 `Cargo.toml` 与各子包依赖边界**
- 根 `Cargo.toml` 设置 `members = ["crates/lumapane-core", "crates/lumapane-win32", "crates/lumapane-overlay", "crates/lumapane-e2e", "src-tauri"]`，`resolver = "2"`，统一 `[workspace.dependencies]`：
  - `serde = { version = "1", features = ["derive"] }`、`serde_json = "1"`、`thiserror = "2"`、`regex = "1"`、`tracing = "0.1"`、`tracing-subscriber = { version = "0.3", features = ["env-filter", "fmt", "json"] }`、`tracing-appender = "0.2"`；
  - `windows = { version = "0.58", features = [...] }`（包含 `Win32_Foundation`, `Win32_UI_WindowsAndMessaging`, `Win32_UI_Accessibility`, `Win32_UI_HiDpi`, `Win32_UI_Shell`, `Win32_UI_Input_KeyboardAndMouse`, `Win32_Graphics_Gdi`, `Win32_Graphics_Dwm`, `Win32_Graphics_Direct2D`, `Win32_Graphics_Direct2D_Common`, `Win32_Graphics_DirectWrite`, `Win32_Graphics_Direct3D`, `Win32_Graphics_Direct3D11`, `Win32_Graphics_Direct3D_Fxc`, `Win32_Graphics_Dxgi`, `Win32_Graphics_Dxgi_Common`, `Win32_Graphics_DirectComposition`, `Win32_System_Com`, `Win32_System_Ole`, `Win32_System_Threading`, `Win32_System_ProcessStatus`, `Win32_System_Registry`, `Win32_System_TaskScheduler`, `Win32_System_WinRT`, `Win32_System_WinRT_Direct3D11`, `Win32_System_WinRT_Graphics_Capture`, `Win32_Security`, `Graphics_Capture`, `Graphics_DirectX`, `Graphics_DirectX_Direct3D11`）；
  - `tauri = { version = "2", features = ["tray-icon"] }`、`tauri-plugin-single-instance = "2"`、`window-vibrancy = "0.5"`、`global-hotkey = "0.6"`、`png = "0.17"`、`base64 = "0.22"`。
- `src-tauri/tauri.conf.json` 必须配置 `"app": { "windows": [] }` 确保启动时 0 WebView2 窗口创建；`src-tauri/app.manifest` 声明 `PerMonitorV2` DPI Awareness 并由 `build.rs` 嵌入资源。

**Step 2: 安装前端与测试依赖并配置 Vite（遵循根目录唯一 `.env` 与 `designDemosPlugin`）**
- 在 `package.json` 安装：`react@^19`, `react-dom@^19`, `@tauri-apps/api@^2`, `zustand@^5`, `lucide-react`, `clsx`, `tailwind-merge`, `class-variance-authority`, `@radix-ui/react-switch`, `@radix-ui/react-slider`, `@radix-ui/react-select`, `@radix-ui/react-tabs`, `@radix-ui/react-popover`, `@radix-ui/react-dialog`, `@radix-ui/react-tooltip`, `@dnd-kit/core`, `@dnd-kit/sortable`, `@dnd-kit/utilities`；开发依赖安装：`typescript`, `vite`, `@vitejs/plugin-react`, `tailwindcss@^4`, `@tailwindcss/vite`, `@tauri-apps/cli@^2`, `vitest`, `jsdom`, `@testing-library/react`, `@playwright/test`。
- `vite.config.ts` 配置 `envDir: __dirname`、接入 `designDemosPlugin`、监听排除 `.git / .worktrees / target / logs / .tmp / design-demos`。

**Step 3: 运行编译与门禁验证**
- Run: `pnpm install && cargo check --workspace && pnpm check`
- Expected: Rust 全五包编译通过、TypeScript `tsc --noEmit` 通过、静态门禁 `check-rules.mjs` + `check-browser-rules.mjs` 全绿。

**Step 4: 同步更新 `.agent/code-map.md` 状态说明并提交**
- Run: `git add . && git commit -m "chore: scaffold Cargo workspace, Tauri v2 shell, and React 19 Vite frontend"`

---

### Task 2: 实现全量 `AppConfig` v1 Schema、边界校验与原子 JSON 持久化（`lumapane-core`）

**Files:**
- Create: `crates/lumapane-core/src/config.rs`
- Create: `crates/lumapane-core/src/store.rs`
- Modify: `crates/lumapane-core/src/lib.rs`

**Step 1: 先编写配置序列化、默认值回填、非法参数钳制/拒绝与原子写盘损坏备份单元测试**
- 在 `config.rs` 与 `store.rs` 的 `#[cfg(test)]` 中编写失败测试：
  1. 空 JSON `{}` 反序列化自动补齐八大模块全部默认值（`schemaVersion == 1`, `opacity.default_opacity_percent == 75`, `hover_toolbar.buttons.len() == 6` 等）；
  2. `validate_and_clamp()` 将 `< 10` 的透明度钳制到 `10`、`border_width` 限制在 `1..=8`，拒绝非 `#RRGGBB` 颜色串并返回可读中文 `CoreError::Validation`；
  3. `ConfigStore::save_atomic` 写入格式化 JSON 且不残留 `.tmp`；当 `config.json` 内容被人为破坏为 `{bad json` 时，`load_or_recover` 自动备份为 `config.corrupt.*.json` 并安全返回默认配置；
  4. `resolve_data_paths(exe_dir, env_override)` 优先尊重 `LUMAPANE_DATA_DIR`（供自动化 E2E 隔离），其次检测 `portable.flag`，默认返回 `%APPDATA%\LumaPane`。

**Step 2: 运行单测确认失败**
- Run: `cargo test -p lumapane-core`
- Expected: FAIL（未实现函数/结构体）

**Step 3: 实现完整 `AppConfig` / `ConfigPatch` 与跨平台安全原子替换写盘**
- 实现 [Phase 2~4 技术设计第 1 节](<../../design/2026-12-23-phase2-4-advanced-features-and-e2e-design.md>) 定义的全部配置结构体及 `ConfigPatch` 深度合并逻辑；
- 原子写盘：写入同目录 `.config.json.tmp`、`File::sync_all()` 后原位替换目标文件（保持 `lumapane-core` 仅用 `std::fs` 标准库实现安全覆盖，零 `windows` crate 依赖以遵守 `ARCH002`）。

**Step 4: 运行单测与静态门禁验证**
- Run: `cargo test -p lumapane-core && pnpm check`
- Expected: 全部单测 PASS，`ARCH002` 零越界依赖检查 PASS。

**Step 5: 提交**
- Run: `git add . && git commit -m "feat(core): implement full AppConfig v1 schema and atomic JSON store"`

---

### Task 3: 实现快捷键规范化冲突引擎、单应用规则匹配器与崩溃恢复账本模型（`lumapane-core`）

**Files:**
- Create: `crates/lumapane-core/src/hotkey.rs`
- Create: `crates/lumapane-core/src/rules.rs`
- Create: `crates/lumapane-core/src/ledger.rs`
- Create: `crates/lumapane-core/src/protocol.rs`
- Modify: `crates/lumapane-core/src/lib.rs`

**Step 1: 先编写热键解析冲突检测、黑白名单/正则匹配与恢复账本增删单测**
- 测试点：
  1. `"alt + shift + z"` 与 `"Shift+Alt+Z"` 归一化为同一标准串 `"Alt+Shift+Z"`；检测 `HotkeysConfig` 内两个动作绑定相同组合键时精准产出冲突映射表；空字符串视为禁用该热键不报冲突；
  2. `AppRuleEngine` 在 `Blacklist` 模式下拦截 `"mstsc.exe"`（大小写无关），在 `Whitelist` 模式下仅放行白名单进程；`SavedAppProfile` 支持 `exe_name` + 可选 `class_pattern` + 可选 `title_regex` 匹配并返回需自动套用的窗口状态；
  3. `RecoveryLedger` 支持按 `HwndId(isize)` 幂等登记首次原始窗口状态（含 `had_topmost, had_layered, had_transparent, initial_alpha, saved_rect, taskbar_removed`），二次修改同一 `HWND` 绝不覆盖首次备份的 `OriginalWindowSnapshot`！
  4. `protocol.rs` 定义跨层共享的纯数据类型：`HwndId`, `RectI32`, `WindowAction`, `ForegroundAction`, `BatchMacroAction`, `KernelCommand`, `RuntimeStatus`, `RunningAppInfo`, `GpuAdapterInfo`, `IpcError`（含可读中文 `message` 与 `trace_id`）。

**Step 2: 运行单测确认失败后完成实现**
- Run: `cargo test -p lumapane-core` → 实现全部四个模块 → 再次运行 `cargo test -p lumapane-core && pnpm check` 确认全绿。

**Step 3: 提交**
- Run: `git add . && git commit -m "feat(core): add hotkey conflict engine, app rules matcher, recovery ledger, and IPC types"`

---

### Task 4: 落地 Rust 双路脱敏滚动日志底座与前端唯一日志 / Tauri IPC 网关

**Files:**
- Create: `src-tauri/src/logging.rs`
- Create: `src/lib/logger.ts`
- Create: `src/lib/ipc/types.ts`
- Create: `src/lib/ipc/client.ts`
- Create: `src/lib/ipc/index.ts`
- Test: `src/lib/ipc/client.test.ts`

**Step 1: 编写前端 IPC 网关与错误解包/浏览器开发态 Mock 回退单测（Vitest）**
- 在 `src/lib/ipc/client.test.ts` 编写测试：
  1. 在 Tauri WebView 环境下（存在 `window.__TAURI_INTERNALS__`）走 `@tauri-apps/api/core` `invoke`，自动生成 `traceId` 并将后端 `IpcError` 归一化为可读中文错误；
  2. 在纯浏览器环境（供 `design-demos` 或 `/tests/browser/` `mocked` 套件在无 Tauri 宿主时运行）自动启用内置内存状态 Mock IPC Adapter（支持 `window.__LUMAPANE_MOCK_IPC__` 注入拦截），保证全部 8 个设置页在纯 Edge 浏览器下同样 100% 可交互可测试；
  3. `src/lib/logger.ts` 对 `token/secret/password/key` 自动掩码 `[REDACTED]`。

**Step 2: 实现 `src-tauri/src/logging.rs` 与 `src/lib/{logger,ipc}`**
- Rust 侧使用 `tracing_appender::rolling::daily` 输出至 `logs/lumapane.log` + 开发态 `stdout`，附带敏感键值掩码辅助工具；
- 前端所有 `@tauri-apps/api` 导入 100% 收口于 `src/lib/ipc/client.ts`。

**Step 3: 运行 Vitest、Cargo Check 与静态门禁（重点验证 `LOG001`、`FE001`、`ARCH001`）**
- Run: `pnpm vitest run && cargo check --workspace && pnpm check`
- Expected: PASS

**Step 4: 提交**
- Run: `git add . && git commit -m "feat(infra): add sanitized rolling tracing logger and unified frontend Tauri IPC gateway"`

---

## Stage 2：Win32 常驻内核、状态恢复机与提权自启（`lumapane-win32`）

### Task 5: 实现 DWM 窗口几何/圆角/Cloak/全屏探测与运行中应用图标枚举器（`lumapane-win32`）

**Files:**
- Create: `crates/lumapane-win32/src/dpi.rs`
- Create: `crates/lumapane-win32/src/window.rs`
- Create: `crates/lumapane-win32/src/apps.rs`
- Modify: `crates/lumapane-win32/src/lib.rs`

**Step 1: 编写当前进程创建测试窗口的几何、DPI 与枚举集成测试**
- 在 `crates/lumapane-win32/tests/window_inspect_test.rs` 创建真实隐藏/可见 Win32 `WS_OVERLAPPEDWINDOW` 窗口：
  - 验证 `get_extended_frame_bounds(hwnd)` 返回有效非零物理矩形；
  - 验证 `is_eligible_target_window(hwnd)` 正确过滤桌面 `Progman`/`WorkerW`、`Shell_TrayWnd`、Cloaked 窗口及本进程浮层窗口；
  - 验证 `get_caption_minimize_rect(hwnd)` 返回右上最小化按钮热区；
  - 验证 `enumerate_running_apps()` 能提取当前可见应用列表并生成合法的 `data:image/png;base64,...` 图标字符串。

**Step 2: 实现 `dpi.rs`、`window.rs` 与 `apps.rs` 并跑通测试**
- 使用 `DwmGetWindowAttribute`（`DWMWA_EXTENDED_FRAME_BOUNDS`, `DWMWA_CLOAKED`, `DWMWA_WINDOW_CORNER_PREFERENCE`, `DWMWA_CAPTION_BUTTON_BOUNDS`）、`GetDpiForWindow`、`GetMonitorInfoW` 全屏判定，以及 `SHGetFileInfoW` / `GetDIBits` 提取 32 位 BGRA 图标转 RGBA PNG Base64。
- Run: `cargo test -p lumapane-win32 && pnpm check`
- Expected: PASS

**Step 3: 提交**
- Run: `git add . && git commit -m "feat(win32): implement DWM bounds/cloak/fullscreen inspector and running app icon enumerator"`

---

### Task 6: 实现 `WindowStateRegistry` 外部窗口状态机与 `recovery_ledger.json` 崩溃对账恢复

**Files:**
- Create: `crates/lumapane-win32/src/registry.rs`
- Test: `crates/lumapane-win32/tests/registry_recovery_test.rs`
- Modify: `crates/lumapane-win32/src/lib.rs`

**Step 1: 先编写覆盖全部边界不变量的真实 Win32 窗口状态与崩溃恢复测试**
- 在 `registry_recovery_test.rs` 创建真实测试窗口断言：
  1. **置顶与最大化退让**：`toggle_topmost` 开启后 `WS_EX_TOPMOST` 置位；模拟最大化（或 `on_window_maximized_changed(true)`）后自动退回非置顶且标记 `paused_by_maximize = true`；还原后自动恢复 `WS_EX_TOPMOST`；
  2. **原生 `WS_EX_LAYERED` 保护**：对预先手动设置了 `WS_EX_LAYERED` 的测试窗口开启 70% 透明度再关闭透明度，断言其 `WS_EX_LAYERED` 标志依然保留且 Alpha 还原为初始值；对原本无 `WS_EX_LAYERED` 的普通窗口关闭透明度且无穿透时，安全剥离 `WS_EX_LAYERED`；
  3. **点击穿透与一键全还原**：开启点击穿透后 `WS_EX_TRANSPARENT | WS_EX_LAYERED` 生效；调用 `restore_all_windows()` 后所有测试窗口 100% 回到初始样式且账本文件清空；
  4. **崩溃账本安全对账**：人为构造一份含当前测试窗口 `(hwnd, current_pid, current_exe)` + `WS_EX_TRANSPARENT` 脏状态的 `recovery_ledger.json`：
     - 当 `pid + exe_name` 匹配时，`reconcile_crash_ledger_on_startup()` 自动清除该窗口的残留穿透与半透明；
     - 当篡改账本中的 `exe_name = "other_reused.exe"` 模拟操作系统句柄复用时，对账器**安全跳过绝不误改该窗口**！
  5. **PiP 保活隐藏与原位恢复**：测试 `enter_pip_keepalive_hide`（记录原 `Rect`、摘除任务栏槽位、移至边缘保活位置）与 `exit_pip_restore`（100% 还原原屏幕矩形与任务栏状态）。

**Step 2: 实现 `WindowStateRegistry` 全部状态迁移并跑通测试**
- Run: `cargo test -p lumapane-win32 --test registry_recovery_test && pnpm check`
- Expected: 全部测试 PASS。

**Step 3: 提交**
- Run: `git add . && git commit -m "feat(win32): implement WindowStateRegistry state machine and crash-safe recovery ledger"`

---

### Task 7: 实现按需启停悬停透明度渐显定时器与 UIPI 提权 / 计划任务静默自启（`lumapane-win32`）

**Files:**
- Create: `crates/lumapane-win32/src/hover_timer.rs`
- Create: `crates/lumapane-win32/src/privilege.rs`
- Modify: `crates/lumapane-win32/src/lib.rs`

**Step 1: 编写悬停 Alpha 线性/缓动插值器与自启命令构造测试**
- 测试 `HoverOpacityAnimator`：在 `150ms` 周期内鼠标移入时 Alpha 从 `180` 平滑推进至 `255`，移出时平滑回落至 `180`；无活跃半透明窗口时 `needs_polling_timer() == false`；
- 测试 `privilege.rs`：`is_current_process_elevated()` 正常返回布尔值；普通自启使用 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` 键值读写（支持测试专用注册表子键隔离测试不污染宿主真实自启项！），管理员自启封装计划任务 `\LumaPane\Autostart`（`HighestAvailable` LogonTrigger）；实现 `--elevated-relaunch --wait-pid=<pid>` `ShellExecuteExW("runas")` 提权握手。

**Step 2: 运行测试与静态门禁（确认零 `WH_MOUSE_LL` 违规）**
- Run: `cargo test -p lumapane-win32 && pnpm check`
- Expected: PASS

**Step 3: 提交**
- Run: `git add . && git commit -m "feat(win32): add zero-hook hover opacity animator, UIPI elevation handoff, and dual-mode autostart"`

---

### Task 8: 实现独立 Win32 内核消息泵线程、`HWND_MESSAGE` 唤醒与 `SetWinEventHook` 调度器

**Files:**
- Create: `crates/lumapane-win32/src/hook.rs`
- Create: `crates/lumapane-win32/src/kernel.rs`
- Modify: `crates/lumapane-win32/src/lib.rs`

**Step 1: 设计 `OverlayController` Trait 解耦内核线程与上层浮层渲染**
- 在 `lumapane-win32` 定义 `pub trait OverlayController: 'static`（包含 `on_config_updated`, `sync_topmost_border`, `hide_border`, `on_foreground_changed`, `on_window_rect_changed`, `on_window_destroyed`, `on_hover_tick`, `toggle_pip`, `start_pip_crop`, `toggle_pip_interact`, `toggle_filter_dark`, `toggle_filter_glass`, `toggle_anchor`, `run_batch_macro`, `shutdown_all`），使 `lumapane-overlay` 实现该 Trait 注入到同一 Win32 内核线程内同步执行，达到**跨 Crate 解耦 + 同线程 0 延迟跟随**！
- 内核线程启动 STA COM、创建 `HWND_MESSAGE` 指令接收窗、挂载 `SetWinEventHook`（`FOREGROUND`, `LOCATIONCHANGE`, `SHOW/HIDE/DESTROY`, `MINIMIZESTART/END`），无锁持有 `Arc<AppConfig>`。

**Step 2: 编写内核线程启停、指令往返与配置快照无锁热替换集成测试**
- 拉起 `KernelHandle::spawn_with_noop_overlay(...)`，发送 `UpdateConfig`、`ActOnWindow`、`QueryRuntimeStats`、`Shutdown`，断言毫秒级响应且线程干净退出零句柄残留。
- Run: `cargo test -p lumapane-win32 && pnpm check`
- Expected: PASS

**Step 3: 提交**
- Run: `git add . && git commit -m "feat(win32): implement dedicated Win32 message loop thread, SetWinEventHook, and OverlayController port"`

---

## Stage 3：Direct2D 原生浮层引擎 —— 高亮外框、顶部悬浮条与桌面锚点（`lumapane-overlay`）

### Task 9: 搭建 Direct2D + 32 位预乘 Alpha DIB + `UpdateLayeredWindow` 通用分层窗口底座

**Files:**
- Create: `crates/lumapane-overlay/src/d2d.rs`
- Create: `crates/lumapane-overlay/src/layered_hwnd.rs`
- Modify: `crates/lumapane-overlay/src/lib.rs`

**Step 1: 实现 `D2dContext` 与 `LayeredSurfaceWindow`**
- 封装 `D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED)`、`DWriteCreateFactory`（供工具栏提示与锚点微缩标题渲染文字）及绑定 32-bit BGRA 预乘 Alpha `CreateDIBSection` 的 `ID2D1DCRenderTarget`；
- 封装 `LayeredSurfaceWindow`：支持传入闭包 `|rt: &ID2D1RenderTarget, dwrite: &IDWriteFactory, size_px| -> Result<()>` 完成矢量抗锯齿绘制后一次性提交 `UpdateLayeredWindow`；提供 `move_without_redraw(x, y, insert_after)` 仅调用 `SetWindowPos` 实现**平移 0 像素重绘**；
- 强制所有浮层创建时带 `WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` 并在 `WndProc` 处理 `WM_MOUSEACTIVATE -> MA_NOACTIVATE`。

**Step 2: 编写真实分层窗口创建、离屏矢量绘制提交与销毁测试**
- Run: `cargo test -p lumapane-overlay && pnpm check`
- Expected: PASS

**Step 3: 提交**
- Run: `git add . && git commit -m "feat(overlay): build Direct2D + 32-bit DIB UpdateLayeredWindow foundation"`

---

### Task 10: 实现置顶圆角高亮外框（`BorderOverlay`）与紧贴后置防切菜单 Z-Order 算法

**Files:**
- Create: `crates/lumapane-overlay/src/border.rs`
- Modify: `crates/lumapane-overlay/src/lib.rs`

**Step 1: 实现 `BorderOverlayManager` 并编写多窗口 Z 序与尺寸缓存测试**
- 按目标窗口 `DWMWA_EXTENDED_FRAME_BOUNDS` 向外扩展 `stroke_px = round(border_width * dpi / 96.0)`；
- 根据 `adapt_rounded_corners` 与 `DWMWA_WINDOW_CORNER_PREFERENCE` 计算内外抗锯齿圆角半径；
- **尺寸缓存优化**：若 `(width, height, stroke_px, color, opacity, corner_radius)` 未变（纯拖拽平移窗口），绝不重新调用 Direct2D 重绘，直接调用 `SetWindowPos(border_hwnd, target_hwnd, x, y, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW)` 将边框在 `TOPMOST` Z 段中紧贴排在 `target_hwnd` 正后方！
- 在集成测试中创建测试目标窗并开启置顶边框，断言 `GetWindow(target_hwnd, GW_HWNDNEXT) == border_hwnd`（紧贴正后方 Z 序成立）且窗口最小化时边框自动隐藏。
- Run: `cargo test -p lumapane-overlay && pnpm check`

**Step 2: 提交**
- Run: `git add . && git commit -m "feat(overlay): implement Direct2D rounded highlight border with behind-target Z-order"`

---

### Task 11: 实现窗口顶部无抢焦点悬浮工具栏（`HoverToolbarOverlay`）与二级悬停滑块子面板

**Files:**
- Create: `crates/lumapane-overlay/src/toolbar.rs`
- Modify: `crates/lumapane-overlay/src/lib.rs`

**Step 1: 实现双模式触发器、胶囊主栏与二级子面板**
- 支持 **居中下拉箭头（`centerArrow`）** 与 **右上最小化按钮融合（`minimizeButton`）** 两种折叠感应态；
- 展开态按 `config.hover_toolbar.buttons` 顺序与 `visible` 过滤动态排版矢量图标（`PIP`, `DARK`, `TOP`, `ANCHOR`, `GLASS`, `OPACITY`），支持 `Dark / Light / Accent` 三套磨砂胶囊配色，已启用功能点亮高亮底色；
- 鼠标悬停 `OPACITY` 弹出无级透明度滑块（`10%~100%` 实时拖动）+ “点击穿透”复选框（即使底下窗口处于穿透态，工具栏自身具有独立可交互句柄，点击复选框可直接解除底下窗口穿透！）；悬停 `PIP` 弹出“局部裁剪 / 交互模式 / 保留原窗”快捷开关；悬停 `GLASS` 弹出高斯模糊度滑块；
- 编写点击命中与零焦点抢占测试：向工具栏按钮区发送鼠标点击事件，断言触发对应 `WindowAction` 且原前台测试窗口 `GetForegroundWindow()` 未发生焦点转移。
- Run: `cargo test -p lumapane-overlay && pnpm check`

**Step 2: 提交**
- Run: `git add . && git commit -m "feat(overlay): implement non-activating top hover toolbar with dual trigger modes and sub-panels"`

---

### Task 12: 实现桌面悬浮锚点（`AnchorOverlayManager`）—— Z-Order 三维分级、多键手势与 COM 拖拽悬停唤起

**Files:**
- Create: `crates/lumapane-overlay/src/anchors.rs`
- Modify: `crates/lumapane-overlay/src/lib.rs`

**Step 1: 实现遮挡判定树、三维分级渲染、鼠标多键手势与 `IDropTarget` 拖放唤醒**
- 实现 `16×16` 采样网格遮挡覆盖率算法（被上方非 Cloak 窗口遮挡 `>= 50%` 且未最小化时生成锚点，上限 `maxCount`）；
- Direct2D 渲染应用真实图标 + MRU #1 主题色外环 + 按 Z-Order 阶梯缩放尺寸（`48dp -> 34dp`）与透明度（`1.0 -> 0.5`）+ 同名多窗口微缩标题标签 + PiP 专属角标；
- 支持三种停靠策略（靠左边缘、靠右边缘、最小移动距离 `minMovement`）及拖拽手动挪位；
- 左键点击唤出目标窗口置前，右键最小化/菜单，中键发送 `WM_CLOSE` 关闭后台窗口；
- 使用 `windows::core::implement(IDropTarget)` 为锚点窗口挂载 `RegisterDragDrop`：文件拖入悬停满 `300ms` 自动唤醒对应后台窗口置前。
- 编写两个重叠测试窗口遮挡自动生灭锚点与左/中键动作集成测试。
- Run: `cargo test -p lumapane-overlay && pnpm check`

**Step 2: 提交**
- Run: `git add . && git commit -m "feat(overlay): implement Z-order desktop floating anchors with 3D hierarchy and OLE drag-hover wakeup"`

---

## Stage 4：画中画（PiP）、智能吸附裁剪、穿透交互与智能拖拽

### Task 13: 实现高帧率 PiP 悬浮小窗（DWM Thumbnail + 冻结帧 + 原窗口保活隐藏 + 顶部微控栏）

**Files:**
- Create: `crates/lumapane-overlay/src/pip.rs`
- Modify: `crates/lumapane-overlay/src/lib.rs`

**Step 1: 实现 `PipWindow` 与 `PipManager`**
- 创建带圆角阴影的无边框置顶 `PipWindow`，通过 `DwmRegisterThumbnail` + `DwmUpdateThumbnailProperties`（支持完整窗口或 `rcSource` 局部裁剪区零拷贝硬件实时合成）以及 `PrintWindow` 静态截图冻结省电模式切换；
- 联动 `WindowStateRegistry::enter_pip_keepalive_hide`（开启隐藏原窗时摘除任务栏/`Alt+Tab` 槽位并保持 DWM 持续合成，退出或崩溃时 100% 原位恢复）；
- 实现四角等比例拖拽缩放、非交互态鼠标悬停临时放大（`hoverZoomScale`）与顶部边缘滑出微型控制栏（一键还原大窗、切换交互锁、开启局部裁剪、冻结/实时切换、独立半透明/穿透、关闭）；
- 支持批量宏：`ShrinkAllNonMinimized`、`MinimizeAllPip`、`ExitAllPip`。
- Run: `cargo test -p lumapane-overlay && pnpm check`

**Step 2: 提交**
- Run: `git add . && git commit -m "feat(overlay): implement DWM hardware PiP window with keep-alive original window hide and batch controls"`

---

### Task 14: 实现区块边缘智能吸附局部裁剪器（`CropSelectorOverlay`）

**Files:**
- Create: `crates/lumapane-overlay/src/crop.rs`
- Modify: `crates/lumapane-overlay/src/pip.rs`, `crates/lumapane-overlay/src/lib.rs`

**Step 1: 实现视觉区块枚举吸附与 8 控制点自由选区遮罩**
- 启动裁剪时扫描目标窗口子 `HWND` 边界与浅层 UI Automation 区块矩形作为磁吸候选集；
- 绘制半透明暗色遮罩与高亮镂空选区框：移动鼠标自动吸附下方独立视觉面板，按住左键拉框切换为自由框选，松手后支持拖动 8 个边缘控制点微调选区，按 `Enter` / 点击确认按钮立即将归一化裁剪矩形应用到 PiP 的 `DWM_TNP_RECTSOURCE`（按 `Esc` 取消）；
- 编写归一化裁剪坐标 ↔ 物理像素矩形换算与越界钳制单元测试。
- Run: `cargo test -p lumapane-overlay && pnpm check`

**Step 2: 提交**
- Run: `git add . && git commit -m "feat(overlay): add magnetic block-snapping interactive CropSelectorOverlay for PiP"`

---

### Task 15: 实现 PiP Interact 穿透操控管线、光标跟随放大镜（`MagnifierOverlay`）与 Smart Drag 智能拖拽

**Files:**
- Create: `crates/lumapane-overlay/src/interact.rs`
- Modify: `crates/lumapane-overlay/src/pip.rs`, `crates/lumapane-overlay/src/lib.rs`

**Step 1: 实现逆矩阵坐标映射、输入投递、高清局部放大镜与文本/背景拖拽分流**
- 编写逆变换矩阵纯函数单测：验证任意缩放比与局部裁剪偏移下 PiP 客户区点 $(x, y)$ 精确逆映射回原窗口目标子控件客户区坐标；
- 实现输入转发（`ChildWindowFromPointEx` 定位深层子控件并投递点击、滚轮 `WM_MOUSEWHEEL` 与键盘字符消息）；
- 实现 `MagnifierOverlay`：开启放大镜后，交互态光标移动时在旁侧实时渲染 `2x~4x` 源窗口原始分辨率局部画面；
- 实现 `SmartDrag`：左键按下时探测目标点是否为文本光标（`IDC_IBEAM`）或文本编辑控件（`Edit / RichEdit` / UIA Text）——命中文本区时转发拖拽划词，命中空白背景区时平滑拖动整个 PiP 小窗！
- Run: `cargo test -p lumapane-overlay && pnpm check`

**Step 2: 提交**
- Run: `git add . && git commit -m "feat(overlay): implement PiP Interact input forwarding, cursor magnifier, and Smart Drag"`

---

## Stage 5：Direct3D 11 着色器滤镜（暗黑 / 毛玻璃）与屏幕内容自动避让

### Task 16: 搭建 WGC 单窗零拷贝 → Direct3D 11 + DirectComposition 穿透滤镜覆盖层管线

**Files:**
- Create: `crates/lumapane-overlay/src/d3d_pipeline.rs`
- Modify: `crates/lumapane-overlay/src/lib.rs`

**Step 1: 实现 D3D11 / DXGI / DirectComposition 设备管理与 WGC 帧池桥接**
- 初始化硬件 `ID3D11Device`（若无独显/核显支持则平滑回退 WARP 并上报 `GpuAdapterInfo` 供设置中心展示 GPU 型号与显存）；
- 封装 `IGraphicsCaptureItemInterop::CreateForWindow(target_hwnd)` + `Direct3D11CaptureFramePool::CreateFreeThreaded`，将捕获到的 `ID3D11Texture2D` 直接绑定为 Shader Resource View (`ID3D11ShaderResourceView`)，零 CPU 内存拷贝渲染至 `IDCompositionTarget` 绑定的独立穿透覆盖层 `FilterOverlay`（带 `WDA_EXCLUDEFROMCAPTURE` + `WS_EX_TRANSPARENT | WS_EX_NOACTIVATE`）。
- 编写 GPU 设备初始化、Adapter 信息读取与空纹理渲染生命周期测试（确认销毁后 COM 引用与帧池干净释放）。
- Run: `cargo test -p lumapane-overlay && pnpm check`

**Step 2: 提交**
- Run: `git add . && git commit -m "feat(overlay): build WGC zero-copy to D3D11 and DirectComposition filter overlay pipeline"`

---

### Task 17: 编写 HLSL 着色器实现智能暗黑模式（图片原色保护）与三层语义分割毛玻璃模式

**Files:**
- Create: `crates/lumapane-overlay/src/shaders/smart_dark.hlsl`
- Create: `crates/lumapane-overlay/src/shaders/semantic_glass.hlsl`
- Create: `crates/lumapane-overlay/src/filter_overlay.rs`
- Modify: `crates/lumapane-overlay/src/manager.rs`, `crates/lumapane-overlay/src/lib.rs`

**Step 1: 编译与验证两套 HLSL Pixel Shaders 并接入 `OverlayManager`**
- 使用 `D3DCompile` 编译 `smart_dark.hlsl` 与 `semantic_glass.hlsl`（并在单元测试中对已知合成测试纹理——包含 `#FFFFFF` 纯白背景区、`#111111` 锐利黑字边缘区、`#E11D48 / #10B981` 高饱和彩色图像块——运行离线 GPU RenderTarget 像素抽样断言！）：
  - **断言 1（智能暗黑）**：纯白背景输出亮度 `< 0.20`（深灰），黑字输出亮度 `> 0.80`（浅白），而高饱和彩色图像块在 `preserve_images = true` 时 RGB 主色相保持不变（不反成青蓝负片）！同时验证当输入整张深色背景纹理且开启自动豁免时保持原样不反成白底；
  - **断言 2（三层毛玻璃）**：纯色背景区输出 Alpha 等于 `glassBgOpacity`（如 `0.45`）并配合覆盖层 DWM 亚克力/高斯模糊呈现磨砂底板，而高梯度黑色文字像素输出 Alpha 保持 `glassTextOpacity`（`1.0`）刀锋锐利！
- 将 `BorderOverlayManager`、`HoverToolbarManager`、`AnchorOverlayManager`、`PipManager`、`FilterOverlayManager` 统一汇总进 `OverlayManager` 并完整实现 `lumapane_win32::OverlayController` Trait。
- Run: `cargo test -p lumapane-overlay && pnpm check`

**Step 2: 提交**
- Run: `git add . && git commit -m "feat(overlay): implement Smart Dark and 3-layer Semantic Glass HLSL shaders and unify OverlayManager"`

---

### Task 18: 实现基于 `WDA_EXCLUDEFROMCAPTURE` 底层采样的 PiP 与悬浮锚点自动避让（Auto-Move）

**Files:**
- Create: `crates/lumapane-win32/src/automove.rs`
- Modify: `crates/lumapane-win32/src/kernel.rs`, `crates/lumapane-overlay/src/manager.rs`

**Step 1: 编写边缘密度评分算法单测与无闪烁平滑避让实现**
- 编写纯算法单测：输入 `64×64` 纯色位图时 `compute_content_density()` 得分接近 `0.0`；输入含密集黑白交替文本笔画或高频图像边缘位图时得分显著越过阈值，并从 8 个周边候选区中准确选出距离最近且密度最低的空白区；
- 为 PiP 窗口与锚点窗口开启 `SetWindowDisplayAffinity(..., WDA_EXCLUDEFROMCAPTURE)`，在开启 `autoMoveAvoidContent` 时按 `350ms` 低频采样底层桌面画面并以 `Cubic Ease-Out` 插值驱动浮层平滑避让文字与图片。
- Run: `cargo test --workspace && pnpm check`

**Step 2: 提交**
- Run: `git add . && git commit -m "feat(win32): implement WDA_EXCLUDEFROMCAPTURE content density sampling and Auto-Move avoidance"`

---

## Stage 6：Tauri v2 宿主壳与 React 19 + `shadcn/ui` 八大设置中心模块联调

### Task 19: 完成 `src-tauri` 宿主组装 —— 零 WebView2 启动、系统托盘、全局热键/五大批量宏、按需建毁 Mica 设置窗与全量 IPC

**Files:**
- Create: `src-tauri/src/tray.rs`
- Create: `src-tauri/src/hotkeys.rs`
- Create: `src-tauri/src/settings_window.rs`
- Create: `src-tauri/src/commands.rs`
- Modify: `src-tauri/src/lib.rs`, `src-tauri/src/main.rs`

**Step 1: 串联 Tauri 主线程与 Win32 内核线程**
- 支持命令行参数：`--elevated-relaunch --wait-pid=<pid>`（提权平滑交接）、`--open-settings`（测试或二次启动唤醒设置窗）；环境变量 `LUMAPANE_DATA_DIR`（E2E 数据隔离）；
- `tray.rs`：构建原生托盘菜单（`打开设置中心`、`一键解除所有置顶`、`一键退出所有画中画`、`一键还原全部受管窗口`、`退出 LumaPane`），双击托盘图标直接打开设置中心；
- `hotkeys.rs`：基于 `global-hotkey` 动态注册 `HotkeysConfig` 中的全部 9 个单窗口快捷键与 5 个全桌面批量宏，记录每个热键的成功/系统占用冲突状态供前端实时读取；
- `settings_window.rs`：点击设置时按需 `WebviewWindowBuilder` 建窗并调用 `window_vibrancy::apply_mica`；监听窗口关闭事件执行 `destroy()`，在 `RunEvent::ExitRequested` 中非显式退出时一律 `api.prevent_exit()`；
- `commands.rs`：暴露完整强类型 IPC 命令：`get_config`, `patch_config`, `reset_config`, `export_config_json`, `import_config_json`, `get_runtime_status`（含权限状态、受管窗口统计、热键冲突表、DX11 GPU Adapter 信息）, `list_running_apps`, `save_app_profile`, `delete_app_profile`, `request_admin_restart`, `restore_all_windows`, `trigger_batch_macro`。
- Run: `cargo check --workspace && cargo clippy --workspace --all-targets -- -D warnings && pnpm check`

**Step 2: 提交**
- Run: `git add . && git commit -m "feat(tauri): wire zero-WebView2 tray daemon, global hotkeys/macros, on-demand Mica window destroy lifecycle, and IPC"`

---

### Task 20: 构建 React 19 + `shadcn/ui` 基础原语层、领域业务组件库与 50ms 防抖 Zustand Store

**Files:**
- Create: `src/components/ui/button.tsx`, `switch.tsx`, `slider.tsx`, `select.tsx`, `tabs.tsx`, `popover.tsx`, `dialog.tsx`, `badge.tsx`, `tooltip.tsx`, `input.tsx`
- Create: `src/components/business/SettingCard.tsx`, `SettingSection.tsx`, `HotkeyRecorder.tsx`, `ColorSwatchPicker.tsx`, `ToolbarPreviewMock.tsx`, `RunningAppPicker.tsx`, `AdminStatusBadge.tsx`, `ConfirmDialog.tsx`
- Create: `src/stores/useConfigStore.ts`
- Test: `src/stores/useConfigStore.test.ts`
- Modify: `src/styles/globals.css`, `.agent/frontend-rules.md`

**Step 1: 编写 Zustand Store 0ms 乐观更新 + 50ms 合并防抖测试（Vitest）**
- 在 `useConfigStore.test.ts` 使用假定时器验证：连续快速拖动滑块触发 10 次 `updateTopmost({ borderWidth: 1..8 })`，UI 状态 0ms 即刻变为 `8`，而底层 `ipc.patchConfig` 在 50ms 后**只合并发送 1 次**请求；当后端返回热键冲突或校验错误时，Store 更新 `hotkeyStatuses / lastError` 供界面展示可读中文提示。

**Step 2: 实现 Win11 云母语义样式、`components/ui/` 原语与 `components/business/` 领域组件**
- 严格遵守 `FE002`：仅 `src/components/ui/` 导入 `@radix-ui/*`，统一收口圆角、毛玻璃微边框、焦点环与平滑进出场过渡；
- `ToolbarPreviewMock.tsx`：内置模拟桌面小窗口顶部栏，实时演示“居中下拉箭头 vs 融合最小化按钮”、胶囊主题色，并用 `@dnd-kit/sortable` 实现拖拽卡片编排工具栏图标顺序与显隐开关；
- `HotkeyRecorder.tsx`：点击进入按键捕获态，支持修饰键组合、`Esc` 取消、一键清空，当检测到本软件内重复或后端返回系统热键占用时展示醒目红色冲突气泡；
- **同步更新 [.agent/frontend-rules.md](<../../../.agent/frontend-rules.md>)「共享组件登记表」**！

**Step 3: 运行单测与静态门禁验证**
- Run: `pnpm vitest run && pnpm check`
- Expected: PASS

**Step 4: 提交**
- Run: `git add . && git commit -m "feat(ui): build shadcn/ui primitives, LumaPane business components, and 50ms debounced Zustand config store"`

---

### Task 21: 完整实现设置中心左侧云母导航壳与全部八大功能设置页面

**Files:**
- Create: `src/components/business/SettingsSidebar.tsx`
- Create: `src/pages/GeneralPage.tsx`
- Create: `src/pages/HoverToolbarPage.tsx`
- Create: `src/pages/TopmostOpacityPage.tsx`
- Create: `src/pages/PipCropPage.tsx`
- Create: `src/pages/AnchorsPage.tsx`
- Create: `src/pages/DarkGlassPage.tsx`
- Create: `src/pages/HotkeysMacrosPage.tsx`
- Create: `src/pages/AppRulesPage.tsx`
- Modify: `src/App.tsx`, `.agent/code-map.md`, `.agent/frontend-rules.md`

**Step 1: 按 [docs/product-spec.md 第 3.2 节](<../../product-spec.md>) 逐页完整落地八大模块**
1. `GeneralPage`：开机自启、管理员权限常驻开关 + `AdminStatusBadge` + 一键提权按钮、全屏自动免打扰、便携模式徽标、语言切换、JSON 配置导入/导出、一键还原全部受管窗口、恢复默认配置（经 `ConfirmDialog` 二次确认）；
2. `HoverToolbarPage`：顶部 `ToolbarPreviewMock` 交互预览框、双触发模式卡片切换、`@dnd-kit` 拖拽排序与显隐列表、悬停延迟滑块、胶囊主题三选一；
3. `TopmostOpacityPage`：实时迷你置顶描边预览框、边框开关、色板与 `#RRGGBB` 拾色器、线宽（1~8px）与不透明度滑块、Win11 圆角适配、最大化暂停置顶；默认透明度滑块（10%~100%）、鼠标移入恢复不透明开关与渐变时长滑块；
4. `PipCropPage`：隐藏原窗开关、悬停临时放大倍率滑块、交互阅读放大镜开关/尺寸/倍率、智能拖拽（Smart Drag）开关、自动避让文字与图片开关；
5. `AnchorsPage`：全局自动锚点开关、停靠偏好可视化三选一卡片（左 / 右 / 最小移动距离）、Z-Order 三维分级开关组（尺寸缩放 / 高亮呼吸环 / 阶梯透明度）、多窗口标题策略、最大数量滑块、右键与中键动作下拉菜单、自动避让开关；
6. `DarkGlassPage`：原生深色豁免开关、智能图片原色保护开关、毛玻璃高斯模糊半径滑块、背景/文字/图片三层独立不透明度滑块、当前 DX11 GPU 硬件适配器型号与显存状态卡片；
7. `HotkeysMacrosPage`：“单窗口快捷动作（9 项）”与“全桌面批量整理宏（5 项）”双栏 `HotkeyRecorder` 列表，支持实时冲突红气泡预警与一键清空；
8. `AppRulesPage`：“已记忆应用规则”与“黑白名单过滤”双页签，集成 `RunningAppPicker` 一键拉取桌面正在运行的软件图标与 `.exe` 名点击加入黑/白名单。
- 为所有核心交互控件附上稳定清晰的 `data-testid` 属性，便于 Stage 7 Playwright 真实浏览器与 WebView2 CDP 连点测试精确驱动。

**Step 2: 构建前端生产包并跑全量检查**
- Run: `pnpm vite build && pnpm vitest run && pnpm check`
- Expected: 前端零警告打包成功，测试与门禁全绿。

**Step 3: 提交**
- Run: `git add . && git commit -m "feat(ui): implement all 8 Fluent Mica settings pages wired to live Tauri IPC"`

---

## Stage 7：全套真实端到端测试、系统应用点击验证与最终交付归档

### Task 22: 编写并实跑 `/tests/browser/` 设置中心八大页面真实浏览器与 Live IPC 连点测试套件

**Files:**
- Modify: `tests/browser/cases/mocked/interactive-flow.spec.ts`（或替换为 LumaPane 正式用例）
- Create: `tests/browser/cases/mocked/settings-all-pages.spec.ts`
- Create: `tests/browser/cases/mocked/hotkeys-and-app-rules.spec.ts`
- Create: `tests/browser/cases/live/settings-live-sync.spec.ts`

**Step 1: 遵守 `BROWSER001/002` 规范编写全量连点与截图取证用例**
- `settings-all-pages.spec.ts`（`suite: 'mocked'`）：在真实 Microsoft Edge 浏览器中依次点击左侧全部 8 个导航项，真实点击开关、拖拽滑块、切换触发模式卡片、拖拽工具栏按钮卡片排序、切换三层毛玻璃滑块，并在每个模块调用 `await evidence.screenshot('<module-name>')` 落盘高清检查点截图；断言全程零 `console.error` 与零 `pageerror`！
- `hotkeys-and-app-rules.spec.ts`（`suite: 'mocked'`）：真实点击 `HotkeyRecorder` 按下重复组合键 `Alt+Z` → 断言红色冲突预警气泡出现；切到应用规则页点击运行中窗口拾取器按钮将模拟运行进程一键加入黑名单 → 断言黑名单列表实时新增且可移除；点击“恢复出厂默认”断言弹出二次确认 `ConfirmDialog`。
- `settings-live-sync.spec.ts`（`suite: 'live'`）：连接真实前端服务与真实 `lumapane.exe`（通过 WebView2 CDP 或桥接测试服务），真实点击修改边框颜色与默认透明度 → 断言隔离测试目录中的 `config.json` 磁盘文件在 400ms 内真实更新为新值！

**Step 2: 实跑门禁与真实浏览器全量连点套件**
- Run:
  1. `node scripts/check-browser-rules.mjs`
  2. `pnpm test:browser -- --list`
  3. `pnpm test:browser -- --suite mocked --all --screenshots checkpoints --headless`
- Expected: 全部浏览器连点用例 PASS，`.tmp/browser/<run-id>/evidence/` 生成完整八大页面高清验证截图。

**Step 3: 提交**
- Run: `git add . && git commit -m "test(browser): add full 8-page real browser click tests and visual checkpoint assertions"`

---

### Task 23: 构建并实跑 `crates/lumapane-e2e` 原生桌面靶机 + Windows 系统应用（`notepad.exe`）真实点击 E2E 套件

**Files:**
- Create: `crates/lumapane-e2e/src/bin/lumapane_test_target.rs`（独立真实 Win32 GUI 靶机程序：含标准标题栏、可点击计数按钮、文本编辑框、纯白背景区与高饱和彩图区，并将被点击次数实时回写至状态管道/窗口属性供测试读取）
- Create: `crates/lumapane-e2e/tests/desktop_full_e2e.rs`
- Modify: `crates/lumapane-e2e/Cargo.toml`, `crates/lumapane-e2e/src/lib.rs`

**Step 1: 编写 10 大真机桌面与系统应用点击 E2E 场景（`--test-threads=1` 顺序独占执行）**
1. **场景 1（冷启动零 WebView2 与内存占用）**：以 `LUMAPANE_DATA_DIR=.tmp/e2e-desktop` 启动真实编译好的 `lumapane.exe` → 断言无 `msedgewebview2.exe` 子进程且 `lumapane.exe` 工作集内存达标；触发打开设置窗再关闭设置窗 → 断言设置窗关闭后 WebView2 子进程彻底退出且主进程继续存活。
2. **场景 2（真实 Windows 系统应用 `notepad.exe` 置顶与透明度联动）**：启动系统自带 `notepad.exe`（测试结束自动关闭其专属 PID，绝不误关用户原有记事本！）→ 对其执行置顶与 75% 透明度 → 断言 `notepad.exe` 主窗口 `WS_EX_TOPMOST` 与 `WS_EX_LAYERED` Alpha=`191` 真实生效，随后还原并干净关闭该测试记事本进程。
3. **场景 3（置顶 Direct2D 圆角外框 Z 序与最大化智能退让）**：对 `lumapane_test_target.exe` 窗口 A 开启置顶 → 断言外扩 `BorderOverlay` 创建且紧贴排在窗口 A 正后方；将窗口 A 最大化 `ShowWindow(SW_MAXIMIZE)` → 断言 `WS_EX_TOPMOST` 自动临时解除且边框隐藏；`SW_RESTORE` → 断言置顶与边框自动恢复。
4. **场景 4（点击穿透幽灵模式真实鼠标点击穿透验证）**：将窗口 A 精确叠放在窗口 B 的“计数按钮”正上方，对 A 开启半透明 + 点击穿透 → 向该重叠屏幕坐标发送真实鼠标左键点击 → **断言顶层窗口 A 被穿透，底层窗口 B 的按钮点击计数真实 `+1`**！
5. **场景 5（悬停 150ms 平滑恢复不透明）**：对窗口 A 开启 50% 透明与“鼠标移入恢复不透明” → 移动鼠标进入 A 中心 → 等待 220ms 断言 `GetLayeredWindowAttributes` Alpha 升至 `255`；移出 A 外 → 等待 220ms 断言 Alpha 回落至 `128`。
6. **场景 6（顶部悬浮工具栏唤出与零抢焦点真实点击）**：移动光标至窗口 A 顶边居中感应区停留 220ms → 断言 `HoverToolbarOverlay` 显现；真实点击工具栏“置顶”按钮坐标 → **断言点击前后 `GetForegroundWindow() == hwnd_A` 零焦点丢失** 且窗口 A 置顶切换成功！
7. **场景 7（桌面悬浮锚点遮挡生成、左键唤出与中键关闭后台窗口）**：拉大窗口 B 遮挡窗口 A → 断言生成窗口 A 的桌面悬浮锚点；真实左键点击锚点坐标 → 断言窗口 A 跃升为前台窗口且锚点消失；再次遮挡后对锚点发送中键点击 → 断言后台窗口 A 收到关闭指令退出。
8. **场景 8（PiP 画中画、原窗保活隐藏与 Interact 穿透点击）**：对新靶机窗口触发局部裁剪 PiP → 断言 `PipWindow` 可见且原窗口未因 `SW_HIDE` 停绘；开启 Interact 模式并在微缩 PiP 窗口内点击逆映射后的按钮位置 → **断言原靶机窗口按钮计数真实 `+1`**！
9. **场景 9（D3D11 智能暗黑与三层毛玻璃像素级屏幕采样）**：对靶机窗口开启智能暗黑滤镜 → 采样屏幕合成像素断言纯白背景区已反转为深灰底色，而靶机内高饱和彩图块仍保持原色相；切换至毛玻璃模式断言覆盖层正常合成输出，并在 `.tmp/e2e/screenshots/` 保存桌面实测截图证据。
10. **场景 10（单应用记忆自动套用、批量清场宏与 `TerminateProcess` 强杀崩溃恢复）**：配置靶机自动置顶规则并新开靶机 → 断言自动挂上置顶；触发 `UntopAllWindows` 宏 → 断言全部解除；再对靶机开启点击穿透后直接 `TerminateProcess` 强杀 `lumapane.exe` → 重新启动 `lumapane.exe` → **断言启动对账自动将靶机的 `WS_EX_TRANSPARENT` 清除还原**！

**Step 2: 编译靶机与主程序并实跑全量桌面 E2E 套件**
- Run: `cargo build --workspace --bins && cargo test -p lumapane-e2e -- --test-threads=1 --nocapture`
- Expected: 全部 10 大真机桌面与系统应用点击 E2E 场景 100% PASS，收尾无任何残留测试窗口或僵尸进程。

**Step 3: 提交**
- Run: `git add . && git commit -m "test(e2e): add real Windows desktop, Hover Toolbar, PiP, D3D11 shader, notepad, and crash-recovery click E2E suite"`

---

### Task 24: Release 优化构建、全量门禁总验收、规范文档同步与交付报告归档

**Files:**
- Modify: `Cargo.toml`（确认 `[profile.release]` 开启 `lto = "thin"`, `codegen-units = 1`, `strip = "symbols"`, `panic = "abort"` 控制体积与常驻内存）
- Modify: `.agent/code-map.md`, `.agent/frontend-rules.md`, `docs/runbooks/local-dev.md`
- Create: `docs/plans/reports/2026-12-23-lumapane-full-project-report.md`
- Move: `docs/plans/active/2026-12-23-lumapane-full-project-plan.md` → `docs/plans/completed/2026-12-23-lumapane-full-project-plan.md`
- Modify: `docs/plans/README.md`

**Step 1: 执行 Release 构建与全套自动化验收大满贯**
- Run:
  1. `pnpm check`（静态规范门禁 `check-rules.mjs` + `check-browser-rules.mjs` + `cargo check/clippy -D warnings` + `tsc --noEmit`）
  2. `cargo test -p lumapane-core && cargo test -p lumapane-win32 && cargo test -p lumapane-overlay`
  3. `pnpm vitest run`
  4. `cargo build --release -p lumapane`（构建优化后的 Release 单可执行程序并实测空载常驻内存 MB 数值）
  5. `pnpm test:browser -- --all --screenshots checkpoints --headless`（含 `mocked` 八大页面连点与 `live` 真机配置同步 + WebView2 销毁验证）
  6. `cargo test -p lumapane-e2e -- --test-threads=1`（全量 10 大真机桌面与 `notepad.exe` 点击穿透/浮层/着色器/强杀崩溃恢复验证）
  7. `git diff --check`

**Step 2: 核查规范文档实时同步（防文档滞后）**
- 逐项核对 [.agent/code-map.md](<../../../.agent/code-map.md>)、[.agent/frontend-rules.md](<../../../.agent/frontend-rules.md>)「共享组件登记表」与 [docs/runbooks/local-dev.md](<../../runbooks/local-dev.md>) 与最终源码 100% 一致。

**Step 3: 撰写详实证据验收报告并按五步归档法移入 `completed/`**
- 在 `docs/plans/reports/2026-12-23-lumapane-full-project-report.md` 如实记录：
  - 全部已实现模块清单与 Release 产物路径；
  - 实测空载内存数值（MB）、关闭设置窗前后 WebView2 进程对比数据；
  - 每一条实际执行过的测试命令、通过用例数与截图证据路径；
  - 客观边界说明（例如需用户在交互式桌面手动体验多物理显示器跨屏手感的说明、UAC 弹窗需人工点确认的边界）。
- 将本计划 `git mv` 至 `docs/plans/completed/` 并更新 [docs/plans/README.md](<../README.md>) 索引表后提交最终 Commit。
