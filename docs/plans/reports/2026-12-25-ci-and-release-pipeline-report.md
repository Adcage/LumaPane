# CI 门禁与自动发版流水线交付验收报告

> 对应计划：[2026-12-25-ci-and-release-pipeline-plan.md](<../completed/2026-12-25-ci-and-release-pipeline-plan.md>) | 日期：`2026-12-25` | 结论：**本地全量门禁与脚本实测通过；GitHub 云端 Runner 执行待 Push/Tag 后触发验证**

## 1. 交付变更清单

| 文件 / 目录 | 变更类型 | 关键内容 |
| --- | --- | --- |
| `CHANGELOG.md` | 新增 | Keep a Changelog 格式发版日志，补全 `[Unreleased]` 与 `[0.1.0] - 2026-12-25` 基线功能与分发说明 |
| `scripts/check-version-sync.mjs` | 新增 | 同步校验 `package.json`、`Cargo.toml`（`[workspace.package].version`）、`src-tauri/tauri.conf.json`、`CHANGELOG.md` 最新版本及可选 `--tag vX.Y.Z`，支持 `--from-env` |
| `scripts/extract-changelog.mjs` | 新增 | 从 `CHANGELOG.md` 提取指定版本 Release Notes，并扫描构建工件生成含文件名、类型（`nsis`/`msi`/`portable`）、字节数、SHA-256 及多版本历史的 `versions.json` |
| `package.json` | 修改 | 新增 `"check:version": "node scripts/check-version-sync.mjs"` 脚本入口 |
| `scripts/run-checks.mjs` | 修改 | 将 `check-version-sync.mjs` 接入 `pnpm check` / 本地 Git `pre-commit` 默认门禁链 |
| `.github/workflows/ci.yml` | 新增 | `windows-latest` PR/Push CI：版本校验、`pnpm check`、Vitest、`build:web`、`lumapane --lib`、`lumapane-overlay`/`lumapane-e2e` `--no-run` 编译护栏、Playwright Chromium 无头 `mocked` 全量测试与失败证据上传 |
| `.github/workflows/release.yml` | 新增 | `v*.*.*` Tag 与 `workflow_dispatch` 自动发版：Tag/多源版本核对、全量门禁与单测、`pnpm build:app`、构建 NSIS + MSI + `LumaPane_<version>_x64-portable.zip`（含 `lumapane.exe` + `portable.flag`）、`SHA256SUMS.txt`、`versions.json` 并发布 GitHub Release |
| `README.md` | 修改 | 修正 Phase 4 描述为复合 GPU 护眼滤镜/真亚克力/聚光灯/自动避让，同步目录树及 CI/发版命令说明 |
| `.agent/code-map.md` | 修改 | 登记 `.github/workflows/`、`CHANGELOG.md` 及 `check-version-sync.mjs` / `extract-changelog.mjs` 脚本入口 |

## 2. 实际执行验证结果

所有测试均在完成全部代码与配置文件改动后执行（仅文档归档前）：

| 检查项 | 执行命令 | 实测结果 |
| --- | --- | --- |
| 工作流 YAML 语法解析 | `python -c "import yaml, glob; [yaml.safe_load(open(f, encoding='utf-8')) for f in glob.glob('.github/workflows/*.yml')]; print('YAML_OK')"` | **PASS**（`YAML_OK`） |
| 版本同步校验（正向 & Tag 拦截） | `node scripts/check-version-sync.mjs`、`--tag v0.1.0`、`--tag v9.9.9` | **PASS**（`0.1.0` 4/5 源一致通过；`v9.9.9` 返回非零退出码精准拦截） |
| 真实发版打包与 `versions.json` 生成 | `pnpm build:app` + 实跑 `release.yml` PowerShell 打包脚本与 `scripts/extract-changelog.mjs` | **PASS**（实际产出 `LumaPane_0.1.0_x64_en-US.msi`、`LumaPane_0.1.0_x64-setup.exe`、`LumaPane_0.1.0_x64-portable.zip` 含 `lumapane.exe` + `portable.flag`、`SHA256SUMS.txt` 与 `versions.json`；并在实测中发现并修复了 `release.yml` 中 `Get-ChildItem` 单文件返回标量 `FileInfo` 无法相加的 `@(...)` 数组包装隐患） |
| 项目总门禁 | `pnpm check` | **PASS**（15 项通用静态门禁 + 2 项浏览器门禁 + 版本同步校验 + `cargo check --workspace` + `cargo clippy --workspace --all-targets -- -D warnings` + `lumapane-core` 38 项 + `lumapane-win32 --lib` 15 项 + `tsc --noEmit`） |
| 前端单测 | `pnpm test` | **PASS**（5 个测试文件，52 项 Vitest 全绿） |
| 前端生产构建 | `pnpm build:web` | **PASS**（`tsc --noEmit && vite build`，3.08s 构建至 `dist/`） |
| 宿主库单测 | `cargo test -p lumapane --lib` | **PASS**（31 项全绿） |
| 浮层与真机 E2E 编译护栏 | `cargo test -p lumapane-overlay --no-run && cargo test -p lumapane-e2e --no-run` | **PASS**（11 个 `lumapane-overlay` 测试二进制与 3 个 `lumapane-e2e` 二进制零警告编过） |
| 无头浏览器 Chromium Mocked 回归 | `pnpm exec playwright install chromium && node tests/browser/cli.mjs --suite mocked --all --mode isolated --headless --channel chromium` | **PASS**（完全对齐 `ci.yml` 参数，下载 Chromium v1260 后 `hotkeys-and-app-rules-mocked`、`settings-all-pages-mocked` 2/2 通过，耗时 36.2s） |

## 3. 未验证项与云端边界说明

1. **GitHub Actions 云端实际跑通状态（未本地执行）**：`.github/workflows/ci.yml` 与 `.github/workflows/release.yml` 已在本地完成 YAML 解析及全部底层命令/PowerShell 脚本实测，但云端 `windows-latest` Runner、缓存命中及 `softprops/action-gh-release@v2` 发版动作需将代码推送到 GitHub（或打上首个测试 Tag）后在 GitHub Actions 控制台实测确认。
2. **物理桌面 E2E**：云端 CI 不包含无界面阻塞的真实桌面 `SendInput`/DWM 像素采样 E2E，该部分保持在本地物理桌面会话手动触发。
