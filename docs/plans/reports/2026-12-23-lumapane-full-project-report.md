# LumaPane 全量项目交付与真实 E2E 验收报告

- **交付日期**：2026-12-23
- **关联已归档主计划**：[2026-12-23-lumapane-full-project-plan.md](<../completed/2026-12-23-lumapane-full-project-plan.md>)（24 / 24 原子任务全部达成并勾选 `[x]`）
- **关联产品与技术基线**：[docs/product-spec.md](<../../product-spec.md>) · [docs/architecture.md](<../../architecture.md>) · [Phase 1 技术设计](<../../design/2026-12-23-phase1-core-architecture-design.md>) · [Phase 2~4 与 E2E 技术设计](<../../design/2026-12-23-phase2-4-advanced-features-and-e2e-design.md>)
- **延迟功能池检查**：[docs/features/backlog.md](<../../features/backlog.md>) 保持为空（零缩水、零降级、零 `todo!()` 占位）。

---

## 一、 核心交付清单与 Release 产物

### 1.1 Release 优化构建产物与 Windows 安装包
- **构建命令**：`pnpm build:app`（`tauri build --ignore-version-mismatches`，启用 `tauri/custom-protocol` 内嵌 `dist/` 前端静态资源走 `http://tauri.localhost/`，彻底独立运行、绝不访问本地开发端口 `5173`）
- **优化配置**（根 `Cargo.toml` `[profile.release]`）：`lto = "thin"`、`codegen-units = 1`、`strip = "symbols"`、`panic = "abort"`
- **产物路径与体积**：
  - **Windows NSIS 安装包（推荐双击安装）**：`target/release/bundle/nsis/LumaPane_0.1.0_x64-setup.exe`（**`2.44 MiB`**）
  - **Windows MSI 安装包**：`target/release/bundle/msi/LumaPane_0.1.0_x64_en-US.msi`（**`3.55 MiB`**）
  - **便携/免安装独立主程序**：`target/release/lumapane.exe`（**`7.9 MB`**，已离线实测 WebView2 加载 `http://tauri.localhost/`，内嵌生产前端与 `PerMonitorV2` 应用清单）

### 1.2 全量模块与十大核心功能域落地清单
| 模块 / 层次 | 关键路径 | 已交付核心能力 |
| --- | --- | --- |
| **纯业务核心层** | `crates/lumapane-core/src/{config,store,error,hotkey,rules,ledger,protocol}.rs` | 全量 `AppConfig` v1 Schema（八大模块、边界钳位与 `ConfigPatch` 深合并）、`portable.flag` / `%APPDATA%` 路径解析与 `.tmp -> rename` 原子写盘/损坏备份恢复、14 槽位快捷键规范化与冲突分析、单应用记忆/黑白名单规则编译匹配器、幂等 `RecoveryLedgerStore`；零 `windows/tauri` 耦合（`ARCH002`） |
| **Win32 常驻内核层** | `crates/lumapane-win32/src/{error,dpi,window,apps,registry,hover_timer,privilege,hook,kernel,automove}.rs` | PerMonitorV2 DPI 与 DWM 可见外框/Win11 圆角/Cloak/全屏检测、共享 32×32 DIB 图标提取（PNG Data URL + Direct2D 预乘 BGRA）、全仓唯一 `WindowStateRegistry`（置顶 + `ThreadInputAttachGuard` 跨线程重试、最大化暂停置顶、原生 `WS_EX_LAYERED` 保护、点击穿透、非 `SW_HIDE` PiP 保活隐藏 + `ITaskbarList`、崩溃账本三元组启动对账）、零全局钩子 40ms/16ms 悬停透明度渐显、UAC 提权无缝交接与 HKCU Run / COM 计划任务零 UAC 自启、4 窄范围 `SetWinEventHook` + STA `HWND_MESSAGE` 内核消息泵、`WDA_EXCLUDEFROMCAPTURE` 64×64 桌面内容密度采样与 180ms 缓动 `Auto-Move` 避让 |
| **原生图形与浮层引擎** | `crates/lumapane-overlay/src/{d2d,layered_hwnd,border,toolbar,anchors,pip,crop,interact,d3d_pipeline,filter_overlay,manager}.rs` + `shaders/{smart_dark,semantic_glass}.hlsl` | Direct2D + 32 位预乘 DIB + `UpdateLayeredWindow` 无抢焦点通用分层窗（`WS_EX_NOACTIVATE \| WS_EX_TOOLWINDOW`、`MA_NOACTIVATE`）、置顶圆角外框（0 像素重绘平移缓存 + `GW_HWNDNEXT` 防切菜单后置 Z 序）、双触发形态/三主题顶部悬浮工具栏与二级滑块子面板、16×16 遮挡判定桌面悬浮锚点（Z-Order 三维分级、多键手势菜单、OLE `IDropTarget` 300ms 拖放唤起）、DWM Thumbnail (`rcSource`) + `PrintWindow` 冻结帧高帧率 PiP + 顶部微控栏、磁吸视觉区块 8 控制点裁剪器（`EnumChildWindows` + 浅层 UIA）、PiP Interact 逆矩阵穿透操控/光标放大镜/`SmartDrag`、WGC 显存零拷贝 → 按需懒加载 D3D11/DirectComposition `smart_dark.hlsl`（原生深色 `<0.28` 豁免 + 彩色图像原色保护）与 `semantic_glass.hlsl`（背景/文字/图片三层语义毛玻璃）、统一 `OverlayManager` 闲置 `0.00%` 定时门控 |
| **Tauri v2 宿主壳** | `src-tauri/src/{main,lib,logging,tray,hotkeys,settings_window,commands}.rs` | 双路脱敏按日滚动日志、`"windows": []` 零 WebView2 冷启动、单实例锁与 `--elevated-relaunch --wait-pid` / `--open-settings` / `--quit` CLI 握手、原生系统托盘菜单与双击唤醒、主线程 `GlobalHotKeyManager` 14 组快捷键/5 组批量宏桥接与系统冲突探测、按需创建 Win11 Mica 设置窗与 `CloseRequested -> destroy()` + `RunEvent::ExitRequested` `prevent_exit()` 常驻保活、300ms 合并防抖原子写盘及 12 个强类型 IPC 命令 |
| **React 19 设置中心** | `src/lib/{logger,utils}.ts`、`src/lib/ipc/*`、`src/styles/globals.css`、`src/stores/useConfigStore.ts`、`src/components/{ui,business}/*`、`src/pages/*.tsx`、`src/App.tsx` | 唯一 `src/lib/ipc/` 通信网关（含状态化浏览器 Mock 回退）、0ms 乐观更新 + 50ms 跨分区合并防抖 Zustand Store、Win11 Fluent Mica 语义 Token、10 个 `ui/` 原语、9 个 `business/` 领域组件（含 `@dnd-kit` 工具栏模拟器、`HotkeyRecorder` 冲突气泡、`RunningAppPicker`、`ConfirmDialog`、`SettingsSidebar`）与全部 8 大设置中心模块页面 |
| **双轨真实 E2E 套件** | `tests/browser/*`、`crates/lumapane-e2e/*` | `/tests/browser/` 真实 Microsoft Edge 八大页面连点与真实 `lumapane.exe` WebView2 CDP Live 配置同步/关窗进程回收测试；`crates/lumapane-e2e` 独立 Win32 GUI 靶机 `lumapane_test_target.exe` + 系统 `notepad.exe` + 10 大真机桌面点击/像素/自动避让/`TerminateProcess` 崩溃恢复 E2E 套件 |

---

## 二、 Release 空载常驻内存与 WebView2 生命周期实测数据

通过 `crates/lumapane-e2e` Scenario 1 实测最终优化产物 `target/release/lumapane.exe`（数据落盘于 `.tmp/e2e/scenario01-memory-metrics.json`，隔离目录 `LUMAPANE_DATA_DIR` / `WEBVIEW2_USER_DATA_FOLDER`）：

| 观测阶段 | `PrivateWorkingSet`（`K32QueryWorkingSet`，任务管理器口径） | `TotalWorkingSet`（`K32GetProcessMemoryInfo`，含系统共享 DLL） | 会话 `msedgewebview2.exe` 进程数 | 备注 |
| --- | --- | --- | --- | --- |
| **冷启动空载（懒加载 D3D11 优化前）** | `21.46 MB` | `57.40 MB` | `0` | 启动期预创建 D3D11 设备与编译 HLSL 额外占用约 `5.6 MB` 私有页 |
| **冷启动空载（最终 Release，懒加载 D3D11 优化后）** | **`15.82 MB`**（`16,584,704 B`） | **`49.59 MB`**（`52,002,816 B`） | **`0`** | 较优化前下降 `-5.64 MB`（`-26.3%`），符合 `<= 20.0 MB` 硬验收门禁（贴近 `8~15 MB` 理想区间），且**零 WebView2 后台驻留** |
| **按需唤醒设置中心（`--open-settings`）** | — | — | **`7`** | 动态构建 Win11 Mica WebView2 窗口并加载内嵌生产前端 |
| **关闭设置窗（`WM_CLOSE -> destroy()`）后** | **`17.15 MB`** | **`59.25 MB`** | **`0`** | WebView2 子进程 100% 彻底退出销毁，`lumapane.exe` 托盘守护进程保持存活；`--quit` 退出后残留进程为 `0` |

> **关键优化沉淀**：已将该冷启动按需懒加载 D3D11/HLSL（并由轻量 DXGI `CreateDXGIFactory1` 提供硬件诊断信息）的实测优化记入 [.agent-memory/MEMORY.md](<../../../.agent-memory/MEMORY.md>)。

---

## 三、 全量自动化验证命令与实跑结果总表（208 / 208 全部通过）

| 验收维度 | 实际执行命令 | 实跑结果 | 关键取证与产物路径 |
| --- | --- | --- | --- |
| **静态治理 + 编译 + Clippy + TS** | `pnpm check` | **PASS**（0 错误、0 警告） | `ENV001`, `DOC001/002`, `COMMENT001`, `LOG001`, `RULES001/002`, `FE001~003`, `ARCH001/002`, `BROWSER001/002`, `cargo check --workspace`, `cargo clippy --workspace --all-targets -- -D warnings`, `tsc --noEmit` 全部通过 |
| **前端生产打包** | `pnpm build:web` | **PASS**（0 错误、0 警告） | `dist/` 产物主包 `173.55 kB`（gzip `50.05 kB`），所有分包 `< 250 kB` |
| **Release 单文件构建** | `cargo build --release -p lumapane` | **PASS**（0 错误、0 警告） | `target/release/lumapane.exe`（`7.8 MB`） |
| **纯核心层单测** | `cargo test -p lumapane-core -q` | **32 passed; 0 failed** | `lib` (1) + `config_and_store` (15) + `hotkey_rules_ledger` (16) |
| **Win32 内核集成测试** | `cargo test -p lumapane-win32 -q` | **41 passed; 0 failed** | `lib` (10) + `automove` (4) + `hover_and_privilege` (7) + `kernel_loop` (6) + `registry_recovery` (9) + `window_and_apps` (5) |
| **原生浮层与着色器测试** | `cargo test -p lumapane-overlay -q` | **60 passed; 0 failed** | `lib` (19) + `anchor` (5) + `border` (4) + `crop` (5) + `d2d_layered` (5) + `d3d_pipeline` (4) + `interact` (3) + `pip` (5) + `shader_and_manager` (4) + `toolbar` (6) |
| **Tauri 宿主单测** | `cargo test -p lumapane --lib -q` | **21 passed; 0 failed** | 双路脱敏日志、单实例 CLI、热键映射与冲突、300ms 合并防抖持久化与并发代际锁 |
| **前端 Vitest 单测** | `pnpm vitest run` | **38 passed; 0 failed** | 4 个测试文件：`client.test.ts` (13), `useConfigStore.test.ts` (10), `business-components.test.tsx` (8), `App.test.tsx` (7) |
| **真实浏览器 + Release WebView2 CDP 连点测试** | `pnpm test:browser -- --all --screenshots checkpoints --headless` | **3 passed; 0 failed**（`38.0s`） | Run ID `20261223034315-6227d0`；`.tmp/browser/20261223034315-6227d0/evidence/` 生成 **12 张高清 `.png` 截图**（八大设置页 8 张 + 冲突/拾取器/二次确认 3 张 + 真实 Release WebView2 CDP 改色与改透明度 1 张）及 `evidence-summary.json`；验证磁盘 `config.json` 原子同步与关窗后 `msedgewebview2.exe` 归 `0` |
| **原生桌面靶机 + 系统 `notepad.exe` 真实点击 E2E** | `cargo test -p lumapane-e2e -- --test-threads=1 --nocapture` | **13 passed; 0 failed**（3 项单测 + 10/10 真机场景，`20.76s`） | 覆盖全部 10 大真机场景与 `Auto-Move`（见下方明细），`.tmp/e2e/screenshots/` 生成 **11 张真实桌面合成 `.png` 截图**，测试收尾 0 残留进程、光标自动复位 |

### 3.1 `crates/lumapane-e2e` 十大真机桌面场景实跑摘要
1. **Scenario 1（Release 冷启动内存 & 按需设置窗销毁）**：冷启动 `PrivateWorkingSet = 15.82 MB`、`0` WebView2 → `--open-settings` 拉起 `7` 个 WebView2 → `WM_CLOSE` 后归 `0` 且主进程存活 → `--quit` 退出（截图：`.tmp/e2e/screenshots/01-settings-on-demand-webview2.png`）。
2. **Scenario 2（系统 `notepad.exe` 置顶与 75% 透明）**：快照保护宿主机既有记事本，仅操作新拉起记事本验证 `WS_EX_TOPMOST` + `alpha = 191` → `RestoreAllWindows` 还原并干净关闭（截图：`.tmp/e2e/screenshots/02-notepad-topmost-opacity.png`）。
3. **Scenario 3（Direct2D 圆角外框后置 Z 序与最大化退让）**：验证 `LumaPane.TopmostBorder` 外扩几何与 `GW_HWNDNEXT` 后置 Z 序、`SW_MAXIMIZE` 暂停置顶并隐藏边框、`SW_RESTORE` 自动恢复（截图：`.tmp/e2e/screenshots/03-topmost-border-overlay.png`）。
4. **Scenario 4（点击穿透幽灵模式物理点击穿透）**：真实虚拟桌面 `SendInput` 左键点击穿透顶层幽灵窗 A（`clicks = 0`）命中底层窗 B 按钮（`clicks = 1`）（截图：`.tmp/e2e/screenshots/04-click-through-ghost-pierce.png`）。
5. **Scenario 5（悬停 150ms 平滑恢复透明度）**：实测鼠标移入平滑升至 `255`、移出回落至 `128`。
6. **Scenario 6（顶部悬浮工具栏零焦点抢占点击）**：悬停唤出 `LumaPane.HoverToolbar`，真实点击“置顶”按钮全程 `GetForegroundWindow() == hwnd_A` 且切换置顶成功（截图：`.tmp/e2e/screenshots/06-hover-toolbar-expanded.png`）。
7. **Scenario 7（桌面悬浮锚点遮挡生成、左键唤出与中键关闭）**：窗口遮挡生成 `LumaPane.FloatingAnchor` → 左键唤出至前台 → 再次遮挡后中键关闭后台窗口（截图：`.tmp/e2e/screenshots/07-floating-anchor-occluded.png`）。
8. **Scenario 8（裁剪 PiP、非 `SW_HIDE` 原窗保活、Interact 穿透点击 & Auto-Move 避让）**：裁剪 PiP 期间 `IsWindowVisible(target) == true`、Interact 逆映射点击原靶机按钮 `clicks = 1`、`Auto-Move` 将 PiP 从右侧高密度条纹区（`x = 2261`）平滑滑移至左侧纯净留白区（`x = 20`）（截图：`.tmp/e2e/screenshots/08-pip-cropped-window.png`、`.tmp/e2e/screenshots/08b-pip-automove-whitespace.png`）。
9. **Scenario 9（D3D11 智能暗黑原色保护 & 三层语义毛玻璃像素实采）**：Smart Dark 下纯白底区屏幕合成亮度从 `255.0` 反转为 `30.3`（`< 90`），绯红块（`R=228.5/G=29.8/B=73.2`）与翠绿块（`R=16.7/G=186.6/B=126.3`）完整保持原色相；切换 Semantic Glass 后宿主 `hostAlpha = 26`、白底区 `231.0`（`> 115`）、彩图色度完整保留（截图：`.tmp/e2e/screenshots/09a-smart-dark-shader.png`、`.tmp/e2e/screenshots/09b-semantic-glass-shader.png`）。
10. **Scenario 10（单应用记忆、批量宏 & `TerminateProcess` 强杀崩溃恢复）**：双靶机自动套用置顶 + 80% 透明、`UntopAll` 一键清除；外部 `lumapane.exe` 挂上 `WS_EX_TRANSPARENT` 并落盘 `recovery_ledger.json` 后被 Win32 `TerminateProcess` 强杀，重启 `lumapane.exe` 自动对账清除 `WS_EX_TRANSPARENT` 且物理点击恢复 `clicks = 1`（截图：`.tmp/e2e/screenshots/10-crash-recovery-restored.png`）。

---

## 四、 真实联调边界与客观说明（诚实标注）

1. **UAC 管理员授权弹窗边界**：`request_uac_elevation_relaunch` 与 COM Task Scheduler 计划任务 XML/注册逻辑均已完整实现并通过单元测试与 CLI 交接测试，但 Windows Secure Desktop 上的 UAC“是/否”系统确认弹窗受操作系统安全机制保护，无法由非提权自动化测试脚本自动点击，需用户在交互式桌面手动点击确认体验一键提权与计划任务零 UAC 自启。
2. **多物理显示器异构 DPI 手感**：`PerMonitorV2` 清单、虚拟桌面负坐标归一化（`SM_XVIRTUALSCREEN`）与按窗口实时 `GetDpiForWindow` 缩放均已代码实现并通过多 DPI 单元测试及单机实测；建议在双屏异构缩放（如 100% + 150%/200%）环境下再人工拖拽窗口跨屏抽检视觉手感。
3. **Mocked vs Live 浏览器测试边界**：`settings-all-pages.spec.ts` 与 `hotkeys-and-app-rules.spec.ts` 在真实 Microsoft Edge 浏览器中运行并由 `BrowserMockIpcBackend` 响应状态变更；真实 Tauri IPC、磁盘 `config.json` 原子写盘及 `msedgewebview2.exe` 关窗进程销毁由 `settings-live-sync.spec.ts` 连接真实 `target/release/lumapane.exe` WebView2 CDP 完成端到端实测。
4. **冷启动私有工作集与理想区间说明**：本机（Windows 11 + Tauri v2 + Direct2D/DirectWrite + 系统托盘）Release 冷启动 `PrivateWorkingSet` 实测为 `15.82 MB`（`0` WebView2 进程，远低于 `<= 20.0 MB` 硬门禁，仅略高于早期文档理想目标 `8~15 MB` 上沿 `0.82 MB`；如需进一步下探至 `<= 12 MB`，后续可将 `D2dContext` 亦改造为首次显示外框/工具栏/锚点时按需初始化）。

---

## 五、 规范与文档同步核查记录

- [x] [.agent/code-map.md](<../../../.agent/code-map.md>)：已同步全部 5 个 Crate、Tauri 宿主、前端组件/八大设置页及按需懒加载 D3D11 边界说明。
- [x] [.agent/frontend-rules.md](<../../../.agent/frontend-rules.md>)：「共享组件登记表」已完整登记全部 10 个 `src/components/ui/` 原语与全部 9 个 `src/components/business/` 领域组件。
- [x] [.agent-memory/MEMORY.md](<../../../.agent-memory/MEMORY.md>)：已记录 Tauri MSRV、后台 `SetWindowPos(HWND_TOPMOST)` `AttachThreadInput`、`SetWinEventHook` 同步重入、OLE `RegisterDragDrop`、D3D11 `Flush()` 前置 `ResizeBuffers`、`global-hotkey`/单实例退出线程归属及按需懒加载 D3D11 降内存等 7 条已验证工程经验。
- [x] [docs/runbooks/local-dev.md](<../../runbooks/local-dev.md>)：已同步最新构建、测试、Release 打包及双轨 E2E 运行命令。
- [x] [docs/design/2026-12-23-phase1-core-architecture-design.md](<../../design/2026-12-23-phase1-core-architecture-design.md>) 与 [docs/design/2026-12-23-phase2-4-advanced-features-and-e2e-design.md](<../../design/2026-12-23-phase2-4-advanced-features-and-e2e-design.md>)：已更新指向归档计划与本验收报告的链接。
- [x] [docs/plans/completed/2026-12-23-lumapane-full-project-plan.md](<../completed/2026-12-23-lumapane-full-project-plan.md>) 与 [docs/plans/README.md](<../README.md>)：主计划全部 24 项已勾选 `[x]` 并按五步法 `git mv` 归档至 `completed/`，总索引已同步更新。
