# LumaPane 护眼滤镜与聚光灯专注模式交付验收报告

> **交付日期**：2026-12-24
> **关联设计方案**：[2026-12-24 · 护眼滤镜与聚光灯专注模式技术设计方案](<../../design/2026-12-24-filters-and-focus-architecture-design.md>)
> **关联归档计划**：[2026-12-24 · LumaPane 护眼滤镜与聚光灯专注模式实施计划](<../completed/2026-12-24-filters-and-focus-plan.md>)
> **关联交互原型**：[design-demos/filter-alternatives/index.html](<../../../design-demos/filter-alternatives/index.html>)
> **验收结论**：✅ 计划内 Phase A ~ Phase D 全部改造已落地并完成全仓零 `Glass` 残留审计；静态治理门禁（`pnpm check`）、Release 优化版 `lumapane.exe` 构建与真机桌面 10 大 E2E 场景、真实 Tauri + WebView2 CDP 实机设置同步（含 `FiltersFocusPage`）+ Playwright 无头浏览器回归共 **268 项测试**及前端生产构建全绿通过。

---

## 一、 本次改造目标与架构收口

针对旧版 `FilterKind::Glass`（三层语义分割毛玻璃：`semantic_glass.hlsl` + `GLASS_HOST_BACKDROP_ALPHA = 26` 引发 10fps `PrintWindow` 降级与重影、字边碎框、滑块失效）进行**全量废除、零双轨替换**，并落地正交双层 Filters & Focus 架构：

1. **Layer 1A · 可多选叠加 60fps 复合着色器组（`WindowShaderEffects`）**：
   - 同窗支持自由勾选叠加 `SmartDark`（智能暗黑反色 + `16x16` 原生深色自动豁免探针 + 高彩图片保护）、`Monochrome`（高对比墨水屏灰度）、`PaperTint`（Kindle / 护眼浅绿 / 琥珀暖纸 3 预设 + 暖度/压白/柔对比滑块）、`Dimmer`（软件降亮），经由单一 D3D11 像素着色器 [window_effects.hlsl](<../../../crates/lumapane-overlay/src/shaders/window_effects.hlsl>) 单 Pass 串联执行并输出不透明 `float4(rgb, 1.0)`，彻底消除宿主降透与 10fps 降级。
2. **Layer 1B · 双层三明治真·亚克力半透（`AcrylicBackdropManager`）**：
   - 在 [acrylic.rs](<../../../crates/lumapane-overlay/src/acrylic.rs>) 实现紧贴目标窗口正后方的 `LumaPane.AcrylicBackdrop` 分层窗，结合 `DWMSBT_TRANSIENTWINDOW`（Win10 回退 `DwmEnableBlurBehindWindow`）与 4 种色调（`FrostedLight` / `AuroraBlue` / `FrostedDark` / `WarmAmber`），并通过 `WindowStateRegistry` 将宿主透明度统一下调至 `acrylic_opacity_percent`（`35%..=95%`）。
   - 与 Layer 1A 严格互斥（开启 `Acrylic` 自动清空 `shader_effects`；开启任一着色器自动关闭 `Acrylic` 并复原宿主透明状态），严守 `Target -> AcrylicBackdrop -> TopmostBorder` Z 序。
3. **Layer 2 · 聚光灯专注遮罩（共享底层 + 双适配层）**：
   - 在 [spotlight.rs](<../../../crates/lumapane-overlay/src/spotlight.rs>) 落地共享 Direct2D 渲染层 `SpotlightMaskRenderer` 与按显示器分片的 `SpotlightSurfacePool`（支持 `Circle` 半径 `60..=320 px`、羽化 `8..=140 px`、青色激光圈及 `750ms` 脉冲动画、`ReadingRuler`、`WindowCutout`、`AutoDimInactive`）。
   - 经 `WindowSpotlightAdapter`（单窗裁剪追踪）与 `DesktopSpotlightAdapter`（跨屏桌面、忽略 `LumaPane.*` 自有窗、全屏避让与 `EVENT_SYSTEM_FOREGROUND` 前台联动）统一调度；仅在动态跟随模式下按需开启 `16ms` `GetCursorPos` 轮询，严守零 `WH_MOUSE_LL`。

---

## 二、 分阶段交付清单与核心文件核对

| 阶段 | 作用域 | 核心修改文件与符号 | 核对结果 |
| --- | --- | --- | --- |
| **Phase A1** | `crates/lumapane-core` | [config.rs](<../../../crates/lumapane-core/src/config.rs>)、[hotkey.rs](<../../../crates/lumapane-core/src/hotkey.rs>)、[protocol.rs](<../../../crates/lumapane-core/src/protocol.rs>)、[lib.rs](<../../../crates/lumapane-core/src/lib.rs>)、集成测试 | 移除 `GLASS_BLUR_*` 与旧 `glass_*` 模型；新增 `WindowShaderEffects`、`WindowFilterToggleKind`、`PaperPreset`、`AcrylicTone`、`SpotlightConfig`、`SpotlightScope`、`SpotlightShape`、`ToolbarButtonId::Spotlight`（含 `alias = "glass"`）、17 项 `HotkeyAction`、新 `WindowAction`/`ForegroundAction`/`BatchMacroAction`/`OverlayConfigMutation` 与 `KernelStats`；保留旧配置反序列化兼容 | ✅ 已核对 |
| **Phase A2** | `crates/lumapane-win32` | [registry.rs](<../../../crates/lumapane-win32/src/registry.rs>)、[kernel.rs](<../../../crates/lumapane-win32/src/kernel.rs>)、[lib.rs](<../../../crates/lumapane-win32/src/lib.rs>)、集成测试 | 保持 `OriginalWindowStyle` 与 `OriginalWindowSnapshot` 100% 字段对称；`WindowStateRegistry` 落地 `shader_effects` / `acrylic_mode` / `acrylic_host_alpha_applied` / `spotlight_enabled` 及崩溃账本恢复；`OverlayController` 与 `kernel.rs` 落地新滤镜互斥/组合、按需 `16ms` 光标 tick 及 `OverlayConfigMutation` 回写 | ✅ 已核对 |
| **Phase B** | `crates/lumapane-overlay` | 删除 `semantic_glass.hlsl` 与 `smart_dark.hlsl`；新增 [window_effects.hlsl](<../../../crates/lumapane-overlay/src/shaders/window_effects.hlsl>) 与 [acrylic.rs](<../../../crates/lumapane-overlay/src/acrylic.rs>)；重构 [filter_overlay.rs](<../../../crates/lumapane-overlay/src/filter_overlay.rs>) | 完成 4 阶段单 Pass Opaque HLSL 管线（`16x16` 原生深色探针仅在 `smart_dark && dark_auto_exempt_native_dark` 启用）；`AcrylicBackdropManager` 通过 `WindowStateRegistry` 统一调节宿主透明度并维护三明治背板 Z 序 | ✅ 已核对 |
| **Phase C** | `crates/lumapane-overlay` | 新增 [spotlight.rs](<../../../crates/lumapane-overlay/src/spotlight.rs>)；更新 [toolbar.rs](<../../../crates/lumapane-overlay/src/toolbar.rs>)、[manager.rs](<../../../crates/lumapane-overlay/src/manager.rs>)、[lib.rs](<../../../crates/lumapane-overlay/src/lib.rs>) | 落地 `SpotlightMaskRenderer` / `SpotlightSurfacePool` / 双适配层；顶部悬浮工具栏升级为 `视觉滤镜`（多选叠加 + 互斥真·亚克力 + 纸感暖度/亚克力浓度滑块）与 `聚光灯专注`（单窗/桌面作用域、3 种形状、半径 60–320 px 与压暗浓度滑块）子面板；统一接入 `OverlayManager` | ✅ 已核对 |
| **Phase D1** | `src-tauri/` & `src/` | [hotkeys.rs](<../../../src-tauri/src/hotkeys.rs>)、[lib.rs](<../../../src-tauri/src/lib.rs>)、[commands.rs](<../../../src-tauri/src/commands.rs>)；删除 `DarkGlassPage.tsx`，新增 [FiltersFocusPage.tsx](<../../../src/pages/FiltersFocusPage.tsx>)，更新 `src/lib/ipc/*`、`useConfigStore.ts`、`SettingsSidebar.tsx`、`ToolbarPreviewMock.tsx`、`HotkeysMacrosPage.tsx`、`AppRulesPage.tsx`、5 语言词典与 Playwright Mocked 测试 | 更新 17 项热键注册与 `OverlayConfigMutation` JSON Patch 落盘；设置中心导航切换为 `filters-focus`（“视觉滤镜与聚光灯”），支持 Layer 1A/1B/2 交互、热键/批处理宏、`SavedAppProfile` 互斥/多选同步，以及 `zh-CN` / `zh-TW` / `en-US` / `ko-KR` / `de-DE` 5 套词典键名 100% 对称；保留现有主题/图标不透明度/系统主题预览等未提交改动 | ✅ 已核对 |
| **Phase D2** | `crates/lumapane-e2e` & 规范文档 | [desktop_full_e2e.rs](<../../../crates/lumapane-e2e/tests/desktop_full_e2e.rs>)、[lumapane_test_target.rs](<../../../crates/lumapane-e2e/src/bin/lumapane_test_target.rs>)、[.agent/code-map.md](<../../../.agent/code-map.md>)、[.agent/frontend-rules.md](<../../../.agent/frontend-rules.md>)、[docs/product-spec.md](<../../product-spec.md>)、[docs/architecture.md](<../../architecture.md>) | 更新 Scenario 9 为 `scenario_09_d3d11_composable_filters_acrylic_backdrop_and_spotlight_e2e`（真机像素验证 `SmartDark`、`PaperTint + Monochrome` 复合着色器、`AcrylicBackdrop` 后置 Z 序与 `Spotlight` 可见表面，并自动避让宿主机既有置顶贴图窗）；同步更新代码地图、前端组件登记表、产品规格与架构规划文档 | ✅ 已核对 |

---

## 三、 实际执行的验证命令与结果

以下全部命令均在最终代码与文档修改后实跑并获得退出码 `0`：

| 验证维度 | 实际执行命令 | 实测结果 |
| --- | --- | --- |
| 静态治理门禁 + Workspace Clippy + Core/Win32 基础单测 + TypeScript | `pnpm check` | ✅ **PASSED**（15 条项目静态门禁 `ENV001~SAFETY003` + 2 条浏览器门禁 `BROWSER001~002` 全绿、`cargo check --workspace`、`cargo clippy --workspace --all-targets -- -D warnings` 0 警告、`lumapane-core` 35/35、`lumapane-win32 --lib` 15/15、`tsc --noEmit` 0 错误） |
| Rust `lumapane-win32` 全量测试（单线程避免并行测试窗遮挡 `WindowFromPoint`） | `cargo test -p lumapane-win32 -- --test-threads=1` | ✅ **56 passed; 0 failed**（`--lib` 15、`automove_test` 4、`hover_and_privilege_test` 10、`kernel_loop_test` 9、`registry_recovery_test` 13、`window_inspect_test` 5） |
| Rust `lumapane-overlay` 全量测试（Direct2D / D3D11 HLSL / Acrylic / Spotlight / Toolbar） | `cargo test --workspace --exclude lumapane-e2e -- --test-threads=1` | ✅ **83 passed; 0 failed**（`lumapane-overlay --lib` 25、`anchor_overlay_test` 6、`border_overlay_test` 4、`crop_overlay_test` 7、`d2d_layered_window_test` 5、`d3d_pipeline_test` 4、`interact_overlay_test` 3、`pip_overlay_test` 7、`shader_and_manager_test` 5、`toolbar_overlay_test` 17） |
| Rust `src-tauri` 宿主测试 | `cargo test --workspace --exclude lumapane-e2e -- --test-threads=1` | ✅ **29 passed; 0 failed** |
| **Windows 真机桌面 E2E 套件（Release `lumapane.exe`、`notepad.exe`、`SendInput`、HLSL 像素采样、Acrylic Z 序与 Spotlight）** | `pnpm build:web && cargo build -p lumapane --release && cargo test -p lumapane-e2e -- --test-threads=1` | ✅ **13 passed; 0 failed**（Release `lumapane.exe` 产物 `8,779,264` 字节；3 单元测试 + **10/10 真机桌面场景全绿**；Scenario 1 Release 冷启动 `PrivateWorkingSet = 16.21 MB <= 20.0 MB`、`TotalWorkingSet = 50.98 MB`、`WebView2 count = 0`；Scenario 9 `SmartDark` 白块亮度 `255.0 -> 30.3`、`Paper+EInk` 白块 `R=231.0 / B=195.0`、红块色度 `10.4`、`Acrylic` 背板与 `Spotlight` 浮层均通过验证） |
| **Tauri Release 安装包全量打包（MSI + NSIS）** | `pnpm build:app` | ✅ **PASSED**（耗时 `2m 43s` 产出 [LumaPane_0.1.0_x64_en-US.msi](<../../../target/release/bundle/msi/LumaPane_0.1.0_x64_en-US.msi>) `4.07 MiB` / `4,268,032` 字节 与 [LumaPane_0.1.0_x64-setup.exe](<../../../target/release/bundle/nsis/LumaPane_0.1.0_x64-setup.exe>) `2.84 MiB` / `2,974,397` 字节） |
| 前端 Vitest 单元与集成测试 | `pnpm test` | ✅ **49 passed; 0 failed**（5 个测试文件：`client.test.ts`、`i18n.test.ts`、`useConfigStore.test.ts`、`business-components.test.tsx`、`App.test.tsx`） |
| 前端生产构建 | `pnpm build:web` | ✅ **PASSED**（`tsc --noEmit && vite build` 成功产出 `dist/`，耗时 `3.18s`） |
| **真实 Tauri Release + WebView2 CDP 实机联动测试** | `node tests/browser/cli.mjs --case settings-live-sync --suite live --screenshots checkpoints` | ✅ **1 passed; 0 failed**（直连 `target/release/lumapane.exe` 与真实 `msedgewebview2.exe` 设置窗，实测 `__TAURI_INTERNALS__`、繁體中文/深色/紫罗兰主题切换、`topmost-opacity`、以及 `FiltersFocusPage` 多选滤镜 + `AuroraBlue` 亚克力基调 + 桌面作用域 + 聚光灯半径滑块 1500ms 内原子落盘 `config.json`，关窗后 WebView2 子进程归零且证据目录 `.tmp/browser/20261224053912-9b4d3d/` 0 console/pageerror） |
| Playwright 无头真实浏览器回归（Mocked） | `node tests/browser/cli.mjs --suite mocked --all --mode isolated --headless` | ✅ **2 passed; 0 failed**（`hotkeys-and-app-rules-mocked`、`settings-all-pages-mocked`，耗时 `27.3s`） |
| 旧版 `Glass` 零残留检索 | `rg -n "semantic_glass\|GLASS_HOST_BACKDROP_ALPHA\|FilterKind\|glass_mode\|glassMode\|ToggleGlass\|toggleGlass\|DarkGlass\|dark-glass\|darkGlass" crates/ src-tauri/ src/ tests/` | ✅ 仅余意料内的旧配置迁移别名（`#[serde(alias = "toggleGlass")]`、`mock.ts` 兼容归一化及其迁移单测），业务实现零残留 |

**本次实测通过测试总计**：`35 + 56 + 83 + 29 + 13 + 49 + 1 + 2 = 268` 项（0 失败）。

---

## 四、 实测边界与未验证项

为确保验收边界诚实透明，以下事项未在本次验证中执行，供后续需要时补充：

1. **Mocked 浏览器覆盖边界**：`hotkeys-and-app-rules-mocked` 与 `settings-all-pages-mocked` 运行于真实无头 Chromium + `BrowserMockIpcBackend` 模拟后端（完整实机联动由 `settings-live-sync` 在真实 Release `lumapane.exe` + `msedgewebview2.exe` 上覆盖）。
2. **安装器交互安装步骤**：已执行 `pnpm build:app` 生成最新 MSI 与 NSIS 安装包，未在测试机上跑 UI 安装向导覆盖安装流程。
3. **物理多屏异构 DPI 与 UAC 提权交互**：真机 E2E 运行于单机当前显示器会话；跨物理显示器异构 DPI 拖动 `Spotlight` 跨屏边界及真实 UAC 弹窗交互依赖既有多屏/权限单元测试逻辑覆盖，未做多物理显示器现场实操验证。
