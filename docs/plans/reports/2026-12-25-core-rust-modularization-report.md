# LumaPane 第一批核心 Rust 大文件模块化拆分交付报告

> **交付日期**：2026-12-25
> **关联归档计划**：[2026-12-25 · LumaPane 第一批核心 Rust 大文件模块化拆分实施计划](<../completed/2026-12-25-core-rust-modularization-plan.md>)
> **验收结论**：✅ 对全仓体积最大的 4 个核心 Rust 单文件（`toolbar.rs`、`pip.rs`、`kernel.rs`、`registry.rs`）完成纯内部结构模块化拆分，对外 `pub` API、行为语义与 `scripts/rules.config.mjs` 静态门禁规则 **0 修改、0 放宽**；`pnpm check`、非 E2E 全 Workspace Rust 测试（214 项）、Vitest（52 项）及前端生产构建全绿通过。

---

## 一、 实际拆分结果与文件尺寸对比

| 原文件（拆分前） | 拆分后结构（行数） | 安全门禁与对外契约边界 |
| --- | --- | --- |
| `crates/lumapane-overlay/src/toolbar.rs`（5,973 行） | 拆为目录模块 `crates/lumapane-overlay/src/toolbar/`：`mod.rs`（916）、`types.rs`（895）、`probe.rs`（513）、`layout.rs`（462）、`interaction.rs`（1,152）、`surface.rs`（646）、`render_capsule.rs`（529）、`render_subpanel.rs`（715）、`tests.rs`（307） | `crates/lumapane-overlay/src/lib.rs` 对外 `pub use` 导出保持完全一致 |
| `crates/lumapane-overlay/src/pip.rs`（3,850 行） | 保留 [pip.rs](<../../../crates/lumapane-overlay/src/pip.rs>)（1,124 行）+ 拆出 `crates/lumapane-overlay/src/pip/`：`types.rs`（468）、`geometry.rs`（388）、`render.rs`（370）、`manager.rs`（997）、`tick.rs`（583）、`tests.rs`（43） | `PipHostWindow` 自身窗口样式调用保留在 `pip.rs`，完全满足 `ARCH001` 精确路径白名单，零规则修改 |
| `crates/lumapane-win32/src/kernel.rs`（2,978 行） | 拆为目录模块 `crates/lumapane-win32/src/kernel/`：`mod.rs`（765）、`pump.rs`（438）、`runtime.rs`（592）、`actions.rs`（510）、`profile_sync.rs`（466）、`wheel_input.rs`（366） | `crates/lumapane-win32/src/lib.rs` 对外 `pub use` 导出保持完全一致 |
| `crates/lumapane-win32/src/registry.rs`（2,377 行） | 保留 [registry.rs](<../../../crates/lumapane-win32/src/registry.rs>)（1,823 行）+ 拆出 `crates/lumapane-win32/src/registry/`：`types.rs`（85）、`queries.rs`（127）、`reconcile.rs`（128）、`attach.rs`（95）、`tests.rs`（192） | `OriginalWindowStyle`、`SetWindowLongPtrW`/`SetLayeredWindowAttributes`/`ITaskbarList` 与 `recovery_ledger.json` WAL 写盘/清账保留在 `registry.rs`，完全满足 `SAFETY001`/`SAFETY002`/`ARCH001` 门禁 |

---

## 二、 实际执行的验证命令与结果

以下全部命令均在最终代码状态下实跑并取得退出码 `0`：

| 验证维度 | 实际执行命令 | 实测结果 |
| --- | --- | --- |
| 静态门禁 + Clippy + Core/Win32 安全单测 + TS 类型检查 | `pnpm check` | ✅ **PASSED**（17 条静态门禁全绿、`cargo check --workspace`、`cargo clippy --workspace --all-targets -- -D warnings` 0 警告、`lumapane-core` 38/38、`lumapane-win32 --lib` 15/15、`tsc --noEmit` 0 错误） |
| 非 E2E 全 Workspace Rust 单测与集成测试 | `cargo test --workspace --exclude lumapane-e2e -- --test-threads=1` | ✅ **214 passed; 0 failed**（`lumapane` 31、`lumapane-core` 38、`lumapane-overlay` 88、`lumapane-win32` 57，其中 `lumapane-win32` 全量计数由 `cargo test -p lumapane-win32 -- --test-threads=1` 复核输出） |
| 真机 E2E 套件编译兼容性 | `cargo test -p lumapane-e2e --no-run` | ✅ **PASSED**（`lumapane_e2e`、`lumapane_test_target`、`desktop_full_e2e` 编译通过） |
| 前端 Vitest 单元与集成测试 | `pnpm test` | ✅ **52 passed; 0 failed**（5 个测试文件） |
| 前端生产构建 | `pnpm build:web` | ✅ **PASSED**（`tsc --noEmit && vite build` 成功产出 `dist/`） |

---

## 三、 未验证项与后续衔接边界

1. **真机 10 场景 E2E 与 Release 打包未在本轮重跑**：本次重构属于纯内部 Rust 模块拆分，已验证 `lumapane-e2e` 编译及全量非 E2E 集成测试（含 Win32 `WindowStateRegistry`、Direct2D 分层浮层、`toolbar_overlay_test`、`pip_overlay_test`、`kernel_loop_test`、`registry_recovery_test`）；`desktop_full_e2e`（真机 `notepad.exe` + `SendInput`）与 `pnpm test:browser` 未在本轮执行，待进入 CI 或发版验证时可按需复跑。
2. **第二梯队文件留待按需跟进**：`anchors.rs`（2,308 行）、`crop.rs`（2,286 行）、`spotlight.rs`（2,068 行）、`hotkeys.rs`（1,908 行）、`interact.rs`（1,895 行）、`d3d_pipeline.rs`（1,870 行）、`commands.rs`（1,794 行）、`manager.rs`（1,690 行）以及前端 `HotkeysMacrosPage.tsx`（1,634 行）、`AppRulesPage.tsx`（1,453 行）本次保持不动。

---

## 四、 规范与文档同步核查

- 已同步更新 [code-map.md](<../../../.agent/code-map.md>) 第 2 节核心模块映射表（记录 `toolbar/`、`pip/`、`kernel/` 与 `registry/` 子模块结构）；
- 已将实施计划标记完成并从 `docs/plans/active/` 单向归档至 `docs/plans/completed/`，同步更新 [docs/plans/README.md](<../README.md>) 索引。
