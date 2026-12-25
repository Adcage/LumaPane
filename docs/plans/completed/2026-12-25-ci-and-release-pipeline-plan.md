# CI 门禁与自动发版流水线实施计划

> 状态：`completed` | 日期：`2026-12-25` | 验收报告：[2026-12-25-ci-and-release-pipeline-report.md](<../reports/2026-12-25-ci-and-release-pipeline-report.md>)

## 1. 背景与目标

LumaPane 已完成前端多语言 JSON 化与核心 Rust 模块拆分，当前仓库尚未配置 GitHub Actions 流水线与标准化 `CHANGELOG.md`。
为支撑后续长期迭代以及配套宣传下载站（通过 GitHub Release + 第三方 GitHub 加速/中转站分发，不消耗自身流量），本次交付实现：

1. **根目录 `CHANGELOG.md`**：遵循 Keep a Changelog 语义，记录 `0.1.0` 完整基线版本说明；
2. **版本同步检查脚本 `scripts/check-version-sync.mjs`**：强制校验 `package.json`、`Cargo.toml`（`[workspace.package].version`）、`src-tauri/tauri.conf.json`、`CHANGELOG.md` 最新版本标题以及可选 `--tag vX.Y.Z` 参数完全一致，并接入 `package.json` (`check:version`) 与 `scripts/run-checks.mjs`；
3. **版本说明与元信息提取脚本 `scripts/extract-changelog.mjs`**：从 `CHANGELOG.md` 提取指定版本正文（生成 GitHub Release Body），并结合构建目录扫描产物文件名、字节数与 SHA-256 生成 `versions.json`（供未来官网读取并拼接中转下载链接）；
4. **PR / Push CI 门禁（`.github/workflows/ci.yml`）**：在 `windows-latest` 上运行版本一致性校验、`pnpm check`（17 条静态门禁 + Workspace 编译 + Clippy `-D warnings` + `lumapane-core` + `lumapane-win32 --lib` + `tsc --noEmit`）、`pnpm test`、`pnpm build:web`、`lumapane --lib` 单测、Playwright `mocked` 无头浏览器全量测试（带 Chromium 浏览器安装与失败产物上传）及 `lumapane-overlay`/`lumapane-e2e` `--no-run` 编译护栏；
5. **Tag 自动发版流水线（`.github/workflows/release.yml`）**：监听 `v*.*.*` Tag（及手动 `workflow_dispatch`）完成全量门禁 -> Tauri Release 安装包构建（NSIS `-setup.exe` + MSI `.msi`） -> 便携版压缩包打包（`lumapane.exe` + `portable.flag`） -> `SHA256SUMS.txt` + `versions.json` -> 自动创建并上传 GitHub Release；
6. **文档与入口索引同步**：同步更新 `README.md` 与 `.agent/code-map.md`。

## 2. 执行步骤

- [x] 核对浏览器测试 CLI 通道参数与便携版标记约定（`portable.flag`）。
- [x] 创建 `CHANGELOG.md` 与 `scripts/check-version-sync.mjs`，接入 `package.json` 及 `scripts/run-checks.mjs`。
- [x] 创建 `scripts/extract-changelog.mjs` 并对 `0.1.0` 基线和临时工件目录进行实测。
- [x] 编写 `.github/workflows/ci.yml` 与 `.github/workflows/release.yml`。
- [x] 同步更新 `README.md` 与 `.agent/code-map.md`。
- [x] 本地全量运行门禁、测试、构建、YAML 语法校验及脚本测试，归档计划并输出验收报告。

## 3. 云端 CI 与真实桌面 E2E 边界说明

- 云端 `windows-latest` Runner 处于无物理交互桌面的 CI 环境，`SendInput`、实时 `GetDC(NULL)` 采样、D3D11 全屏滤镜截屏及真窗口 Z-Order E2E 无法在云端稳定运行，因此 CI 中对 `lumapane-overlay` 与 `lumapane-e2e` 执行 `cargo test --no-run` 编译护栏；完整物理桌面 E2E 仍按 `docs/runbooks/local-dev.md` 在本地开发机手动验证。
