# LumaPane 多语言 JSON 化与第二梯队浮层模块化拆分计划

- **启动日期**：2026-12-25
- **当前状态**：已完成并归档（2026-12-25）
- **关联交付报告**：[2026-12-25 · 多语言 JSON 化与第二梯队浮层模块化拆分交付报告](<../reports/2026-12-25-i18n-json-and-tier2-modularization-report.md>)
- **目标范围**：
  1. **前端多语言词典 JSON 化（零双轨清理）**：启用 `tsconfig.json` `resolveJsonModule`，将散落在 `src/lib/{i18n-dictionaries,i18n-extra-locales,i18n-ux-keys}.ts` 的五语种词典无损收口为 `src/locales/{zh-CN,zh-TW,en-US,ko-KR,de-DE}.json`；`src/lib/i18n-dictionaries.ts` 精简为纯类型+`resolveLocale`/`translate` 底座（保持无 Store 循环依赖与 `I18nKey` 编译期强校验），删除 `i18n-extra-locales.ts` 与 `i18n-ux-keys.ts`。
  2. **第二梯队 3 个 2,000+ 行浮层单文件拆分（对外 API 与行为零变化）**：
     - `crates/lumapane-overlay/src/anchors.rs`（2,308 行）→ `anchors/{mod,types,drop_target,layout,render,tests}.rs`
     - `crates/lumapane-overlay/src/crop.rs`（2,286 行）→ `crop/{mod,types,uia,geometry,session,render,tests}.rs`
     - `crates/lumapane-overlay/src/spotlight.rs`（2,068 行）→ `spotlight/{mod,spec,renderer,pool,manager,tests}.rs`

---

## 分步任务清单

- [x] **Step 1**：无损导出 `src/locales/{zh-CN,zh-TW,en-US,ko-KR,de-DE}.json`，更新 `tsconfig.json` 与 `src/lib/i18n-dictionaries.ts`，删除旧 `i18n-extra-locales.ts` 与 `i18n-ux-keys.ts`，运行 `pnpm test` 与 `pnpm build:web` 验证
- [x] **Step 2**：拆分 `crates/lumapane-overlay/src/anchors.rs` 为 `anchors/` 子模块，运行 `cargo clippy -p lumapane-overlay --all-targets -- -D warnings` 与 `anchor_overlay_test`
- [x] **Step 3**：拆分 `crates/lumapane-overlay/src/crop.rs` 为 `crop/` 子模块，运行 `cargo clippy -p lumapane-overlay --all-targets -- -D warnings` 与 `crop_overlay_test`
- [x] **Step 4**：拆分 `crates/lumapane-overlay/src/spotlight.rs` 为 `spotlight/` 子模块，运行 `cargo clippy -p lumapane-overlay --all-targets -- -D warnings` 与 `shader_and_manager_test`
- [x] **Step 5**：同步更新 `.agent/code-map.md` 与 `.agent/frontend-rules.md`，运行 `pnpm check`、全量非 E2E Rust 测试、Vitest、前端生产构建及 `pnpm check:rules`，输出交付报告并归档本计划至 `docs/plans/completed/`
