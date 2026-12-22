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
| 运行全套静态与编译检查 | `pnpm check` | 串联项目规范静态门禁；Phase 1 脚手架落盘后自动串联 `cargo check/clippy` 与前端 `tsc --noEmit` |
| 仅运行项目规范静态门禁 | `pnpm check:rules` | 秒级扫描 `ENV001`、`DOC001/002`、`COMMENT001`、`LOG001`、`FE001~003`、`ARCH001/002` 等物理红线 |
| 安装 Git Pre-commit 钩子 | `pnpm hooks:install` | 将 `core.hooksPath` 指向仓库内 `.githooks` |
| 运行纯核心层单元测试 | `cargo test -p lumapane-core` | 零 Win32/WebView2 依赖秒级测试 JSON 配置、原子读写、热键冲突与应用规则引擎 |
| 运行 Win32 窗口集成测试 | `cargo test -p lumapane-win32` | 创建真实测试窗口自动验证置顶、最大化退让、透明度还原与崩溃恢复账本 |
| 运行真实桌面与系统应用点击 E2E 测试 | `cargo test -p lumapane-e2e -- --test-threads=1` | 拉起真实靶机窗口与 `lumapane.exe`，执行悬浮条/穿透点击/锚点/PiP/着色器/崩溃恢复真机验收 |
| 枚举/运行设置中心真实浏览器连点测试 | `pnpm test:browser -- --list` / `pnpm test:browser -- --all --screenshots checkpoints --headless` | 复用本机 Edge / WebView2 执行八大设置页真实点击拖拽与配置联动回归，截图输出至 `.tmp/browser/<run-id>/` |

---

## 四、 本地默认端点与运行目录

- **Vite 设置前端开发地址** *(Phase 1 接入后)*：`http://127.0.0.1:5173`（仅绑定本地回环 `127.0.0.1`，端口由根 `.env` 的 `WEB_PORT` 控制）
- **视觉与交互原型直览地址**：`http://127.0.0.1:5173/demo`（由 `scripts/vite-design-demos-plugin.mjs` 驱动，读取 `design-demos/<topic>/`，仅开发态 `serve` 生效）
- **配置文件与崩溃恢复账本位置**：
  - 标准模式：`%APPDATA%\LumaPane\config.json` 与 `%APPDATA%\LumaPane\recovery_ledger.json`
  - 便携模式（可执行文件旁存在 `portable.flag` 时）：程序同级目录
- **运行日志位置**：开发态默认写入仓库根目录 `logs/`（已在 `.gitignore` 忽略）。
