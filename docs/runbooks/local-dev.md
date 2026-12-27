# LumaPane 本地开发与环境手册

本手册记录 LumaPane 在 Windows 10/11 本地开发环境的首次初始化、日常静态检查命令、构建运行方式与常见排错指引。环境依赖、命令或端口变更时须随代码实时同步更新本手册。

---

## 一、 环境前置依赖

- **操作系统**：Windows 10（1903+）或 Windows 11（推荐，支持原生圆角与 Mica 云母材质）
- **Rust 工具链**：`rustc` & `cargo` >= 1.85（MSVC ABI `x86_64-pc-windows-msvc`，需安装 Visual Studio C++ Build Tools 与 Windows 10/11 SDK）
- **WebView2 运行时**：Windows 11 系统自带 Microsoft Edge WebView2 Runtime
- **前端工具链**：Node.js >= 22，`pnpm` >= 9

---

## 二、 首次本地初始化

1. **复制根目录唯一环境变量文件**（真实 `.env` 已加入 `.gitignore`，严禁在任何子目录新建 `.env*`）：
   ```bash
   cp configs/.env.example .env
   ```
   > 约定：通过 `.env` 内的 `APP_ENV=development | staging | production` 控制运行环境；宿主机显式注入的真实环境变量优先级始终高于 `.env`。

2. **启用本地 Git 提交前静态门禁钩子**：
   ```bash
   pnpm hooks:install
   git config --get core.hooksPath
   # 预期输出：.githooks
   ```

---

## 三、 日常高频命令

| 用途 | 命令 | 说明 |
| --- | --- | --- |
| 运行全套静态与编译检查 | `pnpm check` | 串联项目规范静态门禁（`check-rules.mjs` + `check-browser-rules.mjs`）、`cargo check --workspace`、`cargo clippy --workspace --all-targets -- -D warnings` 与前端 `tsc --noEmit` |
| 仅运行项目规范静态门禁 | `pnpm check:rules` | 秒级扫描 `ENV001`、`DOC001/002`、`COMMENT001`、`LOG001`、`FE001~003`、`ARCH001/002` 等物理红线 |
| 安装 Git Pre-commit 钩子 | `pnpm hooks:install` | 将 `core.hooksPath` 指向仓库内 `.githooks` |
| 运行前端单测与生产打包 | `pnpm vitest run && pnpm build:web` | 验证 Zustand 0ms/50ms 防抖配置同步、全部业务组件、八大设置页交互并生成 `dist/` |
| 构建正式安装包与内嵌前端 Release 程序 | `pnpm build:app` | 经 `tauri build` 启用 `custom-protocol` 内嵌 `dist/`（走 `http://tauri.localhost/`，不依赖 5173 端口），产出 `target/release/lumapane.exe` 及 Windows NSIS/MSI 安装包（`target/release/bundle/`） |
| 运行纯核心层单元测试 | `cargo test -p lumapane-core` | 零 Win32/WebView2 依赖秒级测试 JSON 配置、原子读写、热键冲突与应用规则引擎 |
| 运行 Win32 内核集成测试 | `cargo test -p lumapane-win32` | 创建真实测试窗口自动验证置顶、最大化退让、透明度渐显、Auto-Move 与崩溃恢复账本 |
| 运行原生浮层与着色器测试 | `cargo test -p lumapane-overlay` | 验证 Direct2D 外框/工具栏/锚点、DWM PiP/磁吸裁剪/穿透交互及 D3D11 智能暗黑/语义毛玻璃 HLSL 着色器 |
| 运行 Tauri 宿主单测 | `cargo test -p lumapane --lib` | 验证双路脱敏滚动日志、单实例 CLI 路由、主线程热键桥接与 300ms 合并防抖持久化 |
| 运行真实桌面与系统应用点击 E2E 测试 | `cargo test -p lumapane-e2e -- --test-threads=1` | 拉起真实靶机窗口、系统 `notepad.exe` 与 `lumapane.exe`，执行 10 大真机点击/像素/自动避让/强杀崩溃恢复验收 |
| 枚举/运行设置中心真实浏览器连点测试 | `pnpm test:browser -- --list` / `pnpm test:browser -- --all --screenshots checkpoints --headless` | 复用本机 Edge / WebView2 执行八大设置页真实点击拖拽与 Live `lumapane.exe` 磁盘落盘/关窗回收回归，截图输出至 `.tmp/browser/<run-id>/`（每次运行自动保留最近 5 次） |
| 清理过期构建缓存与历史测试产物 | `pnpm clean:cache` / `pnpm clean:cache:full` | 轻量清理旧增量缓存、冗余 `deps/` 哈希副本及超期 `.tmp/browser/`（`pnpm check` 与 `pnpm build:app` 每 24 小时自动节流触发一次）；加 `:full` 则执行 `cargo clean` 并清空 `.tmp/browser` 与 `.tmp/e2e` |

---

## 四、 本地默认端点与运行目录

- **Vite 设置前端开发地址**：`http://127.0.0.1:5173`（仅绑定本地回环 `127.0.0.1`，端口由根 `.env` 的 `WEB_PORT` 控制）
- **视觉与交互原型直览地址**：`http://127.0.0.1:5173/demo`（由 `scripts/vite-design-demos-plugin.mjs` 驱动，读取 `design-demos/<topic>/`，仅开发态 `serve` 生效）
- **配置文件与崩溃恢复账本位置**：
  - 标准模式：`%APPDATA%\LumaPane\config.json` 与 `%APPDATA%\LumaPane\recovery_ledger.json`
  - 便携模式（可执行文件旁存在 `portable.flag` 时）：程序同级目录
- **运行日志位置**：开发态默认写入仓库根目录 `logs/`（已在 `.gitignore` 忽略）。
