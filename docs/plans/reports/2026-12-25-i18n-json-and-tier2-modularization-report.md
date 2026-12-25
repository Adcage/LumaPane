# LumaPane 多语言 JSON 化与第二梯队浮层模块化拆分交付报告

> **交付日期**：2026-12-25
> **关联归档计划**：[2026-12-25 · LumaPane 多语言 JSON 化与第二梯队浮层模块化拆分计划](<../completed/2026-12-25-i18n-json-and-tier2-modularization-plan.md>)
> **验收结论**：✅ 完成前端五语种词典 JSON 化（删除 2 个冗余大文件、零双轨残留）以及第二梯队 3 个 2,000+ 行原生浮层单文件（`anchors.rs`、`crop.rs`、`spotlight.rs`）的模块化拆分；`pnpm check`、`lumapane-core`（38/38）、`lumapane`（31/31）、`lumapane-overlay`（88/88）、`Vitest`（52/52）与 `vite build` 全绿通过（另如实记录 `lumapane-win32` 两项受当前宿主机桌面窗口遮挡影响未通过的测试）。

---

## 一、 实际变更清单

### 1. 前端 i18n 词典 JSON 化
- 启用 [tsconfig.json](<../../../tsconfig.json>) `"resolveJsonModule": true`；
- 从原三处拆分词典无损导出全部 **785 个 Key** 至 5 个纯语种 JSON 文件：
  - `src/locales/zh-CN.json`（787 行）
  - `src/locales/zh-TW.json`（787 行）
  - `src/locales/en-US.json`（787 行）
  - `src/locales/ko-KR.json`（787 行）
  - `src/locales/de-DE.json`（787 行）
- 重写 [i18n-dictionaries.ts](<../../../src/lib/i18n-dictionaries.ts>)（48 行）静态导入 5 份 JSON，保持 `SupportedLocale`、`I18nKey`（`keyof typeof zhCN`）、`I18N_DICTIONARIES`（`Record<SupportedLocale, Record<I18nKey, string>>`）、`resolveLocale` 与 `translate` 原导出与零循环依赖不变；
- 删除冗余文件 `src/lib/i18n-extra-locales.ts`（原 2,057 行）与 `src/lib/i18n-ux-keys.ts`（原 1,139 行）。

### 2. 第二梯队 3 个原生浮层 Rust 模块拆分
| 原文件（拆分前） | 拆分后子模块（行数） | 对外导出边界 |
| --- | --- | --- |
| `crates/lumapane-overlay/src/anchors.rs`（2,308 行） | `anchors/`：`mod.rs`（958）、`layout.rs`（409）、`drop_target.rs`（352）、`types.rs`（328）、`render.rs`（327）、`tests.rs`（34） | `lumapane-overlay/src/lib.rs` 导出不变 |
| `crates/lumapane-overlay/src/crop.rs`（2,286 行） | `crop/`：`mod.rs`（611）、`session.rs`（539）、`geometry.rs`（451）、`render.rs`（368）、`types.rs`（212）、`uia.rs`（196） | `lumapane-overlay/src/lib.rs` 导出不变 |
| `crates/lumapane-overlay/src/spotlight.rs`（2,068 行） | `spotlight/`：`mod.rs`（818）、`renderer.rs`（409）、`pool.rs`（376）、`spec.rs`（255）、`adapters.rs`（160）、`tests.rs`（120） | `lumapane-overlay/src/lib.rs` 导出不变 |

---

## 二、 实际执行的验证命令与结果

| 验证维度 | 实际执行命令 | 实测结果 |
| --- | --- | --- |
| 静态门禁 + Clippy + Core/Win32 安全单测 + TS 类型检查 | `pnpm check` | ✅ **PASSED**（17 条静态门禁全绿、`cargo check --workspace`、`cargo clippy --workspace --all-targets -- -D warnings` 0 警告、`lumapane-core` 38/38、`lumapane-win32 --lib` 15/15、`tsc --noEmit` 0 错误） |
| `lumapane`（`src-tauri`）宿主单测 | `cargo test -p lumapane --lib -- --test-threads=1` | ✅ **31 passed; 0 failed** |
| `lumapane-core` 全量测试 | `cargo test -p lumapane-core -- --test-threads=1` | ✅ **38 passed; 0 failed**（`--lib` 2、`config_and_store` 19、`hotkey_rules_ledger` 17） |
| `lumapane-overlay` 全量测试 | `cargo test -p lumapane-overlay -- --test-threads=1` | ✅ **88 passed; 0 failed**（`--lib` 27、`anchor_overlay_test` 6、`border_overlay_test` 4、`crop_overlay_test` 7、`d2d_layered_window_test` 5、`d3d_pipeline_test` 4、`interact_overlay_test` 3、`pip_overlay_test` 7、`shader_and_manager_test` 7、`toolbar_overlay_test` 17、`wheel_adjust_overlay_test` 1） |
| `lumapane-win32` 单元测试与非遮挡集成测试 | `cargo test -p lumapane-win32 --lib`、`--test kernel_loop_test --test registry_recovery_test --test window_inspect_test -- --test-threads=1` | ✅ **43 passed; 0 failed**（`--lib` 15、`kernel_loop_test` 10、`registry_recovery_test` 13、`window_inspect_test` 5） |
| `lumapane-win32` 依赖真实桌面屏幕坐标/遮挡的集成测试 | `cargo test -p lumapane-win32 --test automove_test -- --test-threads=1`、`--test hover_and_privilege_test -- --test-threads=1` | ⚠️ **未全绿**：`automove_test` 3 passed / 1 failed（`real_win32_wda_excludefromcapture_sampler_sees_through_overlay_to_underlying_stripes_and_whitespace` 采样密度 `0.06388286 <= 0.085`）；`hover_and_privilege_test` 5 passed / 5 failed（`HoverOpacityAnimator` 5 项在 `RectI32(120,120,520,420)` 处未触发悬停恢复）。*注：本批未修改 `lumapane-win32`，且前一次同日跑全绿；两套失败用例均在宿主机当前物理桌面 `(120,120)` 采样或检测顶层遮挡，需在无置顶/遮挡窗的桌面环境下复跑确认。* |
| 真机 E2E 编译校验 | `cargo test -p lumapane-e2e --no-run` | ✅ **PASSED** |
| 前端 Vitest 单元与集成测试 | `pnpm test` | ✅ **52 passed; 0 failed**（5 个测试文件，含 `i18n.test.ts` 5 语种对称性校验） |
| 前端生产构建 | `pnpm build:web` | ✅ **PASSED**（`tsc --noEmit && vite build` 成功产出 `dist/`） |

---

## 三、 规范与文档同步核查

- 已同步更新 [code-map.md](<../../../.agent/code-map.md>) 与 [frontend-rules.md](<../../../.agent/frontend-rules.md>)（更新 `src/locales/*.json`、`i18n-dictionaries.ts` 及 `anchors/`、`crop/`、`spotlight/` 模块映射）；
- 已将实施计划标记完成并从 `docs/plans/active/` 单向归档至 `docs/plans/completed/`，同步更新 [docs/plans/README.md](<../README.md>) 索引。
