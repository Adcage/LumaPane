# LumaPane 第一批核心 Rust 大文件模块化拆分计划

- **启动日期**：2026-12-25
- **当前状态**：已完成并归档（2026-12-25）
- **关联交付报告**：[2026-12-25 · 第一批核心 Rust 大文件模块化拆分交付报告](<../reports/2026-12-25-core-rust-modularization-report.md>)
- **目标范围**：对全仓最膨胀的 4 个核心 Rust 单文件进行**纯内部结构拆分**（保持对外 `pub` API 与行为 100% 不变，不修改或放宽任何 `scripts/rules.config.mjs` 静态门禁）：
  1. `crates/lumapane-overlay/src/toolbar.rs`（5,973 行）→ `crates/lumapane-overlay/src/toolbar/{mod,types,probe,layout,render_capsule,render_subpanel,tests}.rs`
  2. `crates/lumapane-overlay/src/pip.rs`（3,850 行）→ 保留 `pip.rs`（`PipHostWindow` 自身窗口样式修改边界，满足 `ARCH001`）+ 拆出 `crates/lumapane-overlay/src/pip/{types,geometry,manager,render,tests}.rs`
  3. `crates/lumapane-win32/src/kernel.rs`（2,978 行）→ `crates/lumapane-win32/src/kernel/{mod,pump,runtime,actions,profile_sync,wheel_input}.rs`
  4. `crates/lumapane-win32/src/registry.rs`（2,377 行）→ 保留 `registry.rs`（`OriginalWindowStyle`、`SetWindowLongPtrW`/`SetLayeredWindowAttributes`/`ITaskbarList` 与 `recovery_ledger.json` 唯一操作边界，满足 `SAFETY001`/`SAFETY002`/`ARCH001`）+ 拆出 `crates/lumapane-win32/src/registry/{attach,reconcile,tests}.rs`

---

## 分步任务清单

- [x] **Step 1**：拆分 `crates/lumapane-overlay/src/toolbar.rs` 为 `toolbar/` 子模块，并运行 `cargo check -p lumapane-overlay` 与 `cargo test -p lumapane-overlay --test toolbar_overlay_test`
- [x] **Step 2**：拆分 `crates/lumapane-overlay/src/pip.rs` 为 `pip.rs` + `pip/` 子模块（不改动 `ARCH001` 门禁白名单），并运行 `cargo test -p lumapane-overlay --test pip_overlay_test`
- [x] **Step 3**：拆分 `crates/lumapane-win32/src/kernel.rs` 为 `kernel/` 子模块，并运行 `cargo test -p lumapane-win32 --test kernel_loop_test`
- [x] **Step 4**：拆分 `crates/lumapane-win32/src/registry.rs` 周边职责为 `registry/` 子模块（不改动 `SAFETY001`/`SAFETY002`/`ARCH001` 门禁），并运行 `cargo test -p lumapane-win32 --test registry_recovery_test`
- [x] **Step 5**：同步更新 `.agent/code-map.md`，执行 `pnpm check`、全量受影响 Rust 单测/集成测试与前端构建/单测验证，完成后在 `docs/plans/reports/` 输出交付报告并将本计划归档至 `docs/plans/completed/`
