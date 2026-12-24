# LumaPane 护眼滤镜与聚光灯专注模式实施计划

- **关联技术设计**：[2026-12-24 · 护眼滤镜与聚光灯专注模式技术设计方案](<../../design/2026-12-24-filters-and-focus-architecture-design.md>)
- **关联交付报告**：[2026-12-24 · 护眼滤镜与聚光灯专注模式交付验收报告](<../reports/2026-12-24-filters-and-focus-report.md>)
- **关联原型**：[design-demos/filter-alternatives/index.html](<../../../design-demos/filter-alternatives/index.html>)
- **启动日期**：2026-12-24
- **当前状态**：已完成并归档（2026-12-24）

---

## 阶段拆解与验收标准

- [x] **Phase A · 核心域模型与 Win32 状态底座重构（零 Glass 残留）**
  - `crates/lumapane-core`：落地 `WindowShaderEffects`、`WindowFilterToggleKind`、`FiltersConfig`、`SpotlightConfig`、`ToolbarButtonId::Spotlight`（带旧 `"glass"` 兼容迁移）、`HotkeyAction`、`WindowAction`、`OverlayConfigMutation` 与 `SavedAppProfile` 升级，删除全部 `glass_*` 模型与常量。
  - `crates/lumapane-win32`：`WindowStateRegistry` 落地 `shader_effects`、`acrylic_mode`、`acrylic_host_alpha_applied`、`spotlight_enabled` 及 WAL 账本恢复仲裁（严守 `SAFETY001`）；`kernel.rs` 落地新滤镜分发、按需 `16ms` 聚光灯光标轮询、`EVENT_SYSTEM_FOREGROUND` 前台联动、`AutoDimInactive` 与新 `OverlayConfigMutation` 回写。
- [x] **Phase B · Layer 1 复合着色器管线与双层真·亚克力背板**
  - 删除 `crates/lumapane-overlay/src/shaders/semantic_glass.hlsl` 与 `GLASS_HOST_BACKDROP_ALPHA` 10fps 降级分支。
  - 新增 `crates/lumapane-overlay/src/shaders/window_effects.hlsl`（单 Pass 60fps 串行叠加 `SmartDark → Monochrome → PaperTint → Dimmer`，保留 `16x16` 原生深色探针）。
  - 新增 `crates/lumapane-overlay/src/acrylic.rs`（`AcrylicBackdropManager`：宿主均匀半透 + 紧贴正后方 `LumaPane.AcrylicBackdrop` 4 基调亚克力背板，严守 `Target -> AcrylicBackdrop -> TopmostBorder` Z 序）。
- [x] **Phase C · Layer 2 聚光灯共享底层与双适配层**
  - 新增 `crates/lumapane-overlay/src/spotlight.rs`：`SpotlightMaskRenderer` + `SpotlightSurfacePool`（按显示器分片 `LumaPane.Spotlight` 分层窗，Direct2D `RadialGradientBrush`/`LinearGradientBrush`/`GeometryGroup(EXCLUDE)` + 激光圈 + 脉冲动画 + 缓存）。
  - 落地 `WindowSpotlightAdapter`（单窗裁剪/追踪）与 `DesktopSpotlightAdapter`（全桌面跨屏/`AutoDimInactive` 前台自动切换，严守零 `WH_MOUSE_LL`）。
  - 升级 `toolbar.rs`（`Glass` → `Spotlight`，滤镜多选子面板 + 真·亚克力互斥 + 聚光灯子面板调半径与浓度）与 `manager.rs`。
- [x] **Phase D · Tauri 宿主、前端设置中心重构、E2E 与全仓清零验收**
  - `src-tauri/`：更新热键映射、ConfigCoordinator 回写与 IPC 命令。
  - `src/`：升级 `DarkGlassPage.tsx` → `FiltersFocusPage.tsx`（含 1A 多选叠加、1B 真·亚克力 4 基调、Layer 2 聚光灯单窗/全桌面与圆形半径设置），同步 `App.tsx`、`SettingsSidebar.tsx`、`ToolbarPreviewMock.tsx`、`AppRulesPage.tsx`、`HotkeysMacrosPage.tsx`、`src/lib/ipc/*`、`src/stores/useConfigStore.ts` 及全量多语言词典（`zh-CN` / `en-US` / `zh-TW` / `ko-KR` / `de-DE`）。
  - 全仓验证与文档收口：`lumapane-e2e`、`tests/browser`、`vitest`、`pnpm check` 全绿，零 `Glass` 旧代码残留，更新 `.agent/code-map.md`、`docs/product-spec.md`、`docs/architecture.md`，输出交付报告并归档。
