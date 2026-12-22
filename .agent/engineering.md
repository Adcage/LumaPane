# 工程规范、公共底座习惯与静态门禁

修改环境配置、Crate 依赖边界、Tauri IPC 契约、日志基础设施、构建脚本、文档结构或执行跨模块改造前必读本规范。

---

## 一、 全系统统一抽象与公共底座习惯

编码前优先识别**全系统多处复用的横切能力**并在底座层一次性收口，严禁在各模块散落复写：

1. **跨端 IPC 与线程通信唯一底座**：
   * **React ↔ Tauri 主线程**：前端所有 Tauri 命令调用（`invoke`）与事件订阅（`listen`）统一收口在 `src/lib/ipc/`，集中处理强类型参数、50ms 防抖同步、`trace_id` 注入以及将后端错误包络转换为可读中文提示；
   * **Tauri 主线程 ↔ Win32 内核线程**：统一通过 `mpsc::Sender<KernelCommand>` 配合 `HWND_MESSAGE` 隐藏消息窗 `PostMessageW` 唤醒；配置读取采用不可变 `Arc<AppConfig>` 快照替换，确保高频 `WinEventProc` 回调内零锁竞争。
2. **统一错误包络底座**：
   * Rust 后端向 Tauri IPC 返回统一的序列化错误结构 `{ code, message, trace_id, details }`，`message` 必须为面向用户的清晰中文原因与可执行引导（如权限不足受 UIPI 拦截时提示开启管理员模式），严禁向前端抛裸 `HRESULT` 数字或空字符串，前端严禁空 `catch` 静默吞错。
3. **外部系统状态安全与优雅停机底座**：
   * 所有对外部进程窗口（`HWND`）的属性修改必须具备幂等还原能力，统一由 `lumapane-win32` 的 `WindowStateRegistry` 登记初始 `GWL_EXSTYLE` 并落盘 `recovery_ledger.json`；
   * 进程正常退出、托盘点击“退出”或“一键还原所有窗口”时，按逆序销毁所有原生浮层并 100% 恢复受管外部窗口原始状态。

---

## 二、 反屎山 · 全量收口与零双轨演进纪律

为防止多轮迭代后同一能力分裂出多套写法，涉及公共组件、IPC 契约或 Win32 底座改造时严格执行五步闭环：

1. **先盘点、要改就全仓收口**：抽取公共组件、替换 Win32 封装或修改 IPC 参数前，先用 `git grep` 全仓盘点所有同类调用点，在同一任务内全量替换到位，**严禁“改一处、留十处”制造新旧双轨并存**。
2. **跨阶段大迁移必须建三态台账**：若涉及多文件分步迁移，必须在 `docs/plans/active/` 建立逐文件迁移台账（追踪 `迁移 / 实测 / 旧代码删除` 三态），未清零前计划不得移入 `completed/`。
3. **先合并平行入口，再改功能逻辑**：发现两处相似逻辑或组件时，先合并收口到唯一入口再改需求，严禁另建 `xxxV2` / `new_xxx`；公共层缺能力时回公共层内聚扩展并补单测。
4. **旧代码当场退役，不留僵尸副本**：新实现验证通过后当场删除旧文件、旧导出与注释代码块；确需临时兼容的存量代码只能在 [scripts/rules.config.mjs](<../scripts/rules.config.mjs>) 按 **`{ rule, file, code, count, reason }`** 精确锁定，迁完即删（`RULES002` 自动强制清理）。
5. **收尾 `git grep` 零残留自查**：收尾前执行 `git grep` 确认旧写法零残留，并在 [.agent/code-map.md](<code-map.md>) 或共享组件登记表注明禁止恢复的旧写法。

---

## 三、 根目录唯一 `.env`、统一日志与热重载白名单

1. **根目录唯一 `.env`（`ENV001` 门禁守护）**：
   * 开发与构建期环境变量统一读取仓库根目录 `.env`（模板为 [configs/.env.example](<../configs/.env.example>)，不入 Git），**严禁**在 `src/`、`src-tauri/` 或 `crates/*` 下放置任何 `.env*`；
   * 宿主机显式注入的真实环境变量优先级永远高于 `.env`；Vite 开发服务器默认绑定 `127.0.0.1` 且端口由 `WEB_PORT` 控制。
2. **全项目日志编写规范（`LOG001` 门禁守护）**：
   * **唯一出口**：Rust 侧统一使用 `tracing::{debug, info, warn, error}`，由宿主初始化双路输出（开发态控制台 + 滚动切割落盘日志），**严禁**在非测试业务源码中裸写 `println!`、`eprintln!`、`dbg!`；前端统一走 `src/lib/logger.ts`，**严禁**在业务源码中裸写 `console.log` / `console.debug` / `console.info`；
   * **高频路径禁刷屏**：`WinEventProc`（如 `EVENT_OBJECT_LOCATIONCHANGE`）、定时器轮询与 Direct2D 帧绘制路径内严禁输出 `info` 级日志（仅允许按需 `trace` 或节流后的异常 `warn/error`）；
   * **脱敏与截断**：底座统一对敏感键名掩码 `[REDACTED]`，长路径或大配置快照按摘要输出。
3. **跨平台 LF 换行符与文件监听隔离**：
   * 仓库由 [.gitattributes](<../.gitattributes>) 与 [.editorconfig](<../.editorconfig>) 统一锁定 UTF-8 + `LF`；
   * Vite 与 Tauri `dev` 文件监听必须显式忽略 `.git`、`.worktrees`、`worktrees`、`target`、`logs`、`.tmp`、`design-demos`，避免并行 Worktree 或日志落盘触发热重载风暴。

---

## 四、 自动化静态门禁（`scripts/check-rules.mjs`）

静态门禁只拦截能 **100% 静态准确识别的物理红线**，单独执行命令为 `pnpm check:rules`，并已串联进 `pnpm check` 与 [.githooks/pre-commit](<../.githooks/pre-commit>)。

当前启用规则清单（详见 [scripts/rules.config.mjs](<../scripts/rules.config.mjs>)）：

| 规则编号 | 当前状态 | 物理拦截范围与违规行为 |
| --- | --- | --- |
| `ENV001` | **已启用** | 子目录出现 `.env*` 文件（强制根目录唯一 `.env`） |
| `DOC001` / `DOC002` | **已启用** | `docs/` 下放置 `.html` 原型（应放 `design-demos/`）；或出现 `docs/superpowers/` 平行目录及可执行测试脚本 |
| `COMMENT001` | **已启用** | 源码注释混入 `Task 1.2` / `Step 3` 等开发过程流水账编号 |
| `LOG001` | **已启用** | Rust 业务源码裸调 `println!`/`eprintln!`/`dbg!`，或前端业务源码绕过 `src/lib/logger` 裸调 `console.log`/`info`/`debug` |
| `RULES001` / `RULES002` | **已启用** | 例外配置缺原因/非法次数；或存量违规已清除但未同步删除陈旧例外 |
| `FE001` | **已启用** | 前端 `src/` 业务代码绕过 `src/lib/ipc/` 裸调 `fetch` / `axios` / `EventSource` / `WebSocket` |
| `FE002` | **已启用** | `src/pages/` 与 `src/components/business/` 跨层直引 `@radix-ui/*` 原语（必须经 `src/components/ui/` 封装） |
| `FE003` | **已启用** | 前端正式源码 `import` `design-demos/` 下的任何原型文件 |
| `BROWSER001` / `002` | **已启用** | `/tests/browser/` 外引入 Playwright、自建 `playwright.config.*`、裸调 `page.route` 或硬编码截图/端口（由 `scripts/check-browser-rules.mjs` 守护） |
| `ARCH001` | **已启用** | ① 前端非 `src/lib/ipc/` 目录直引 `@tauri-apps/api`；② 全仓使用 `WH_MOUSE_LL`/`WH_KEYBOARD_LL` 低级全局钩子；③ 非 `lumapane-win32` 模块裸调 `SetWindowLongPtrW`/`SetLayeredWindowAttributes` |
| `ARCH002` | **已启用** | ① `lumapane-core` 越界依赖 `tauri`/`windows`/`wry`/`tao`；② `lumapane-win32` 或 `lumapane-overlay` 反向依赖 `tauri` |

---

## 五、 验证分层与规范同步纪律

1. **验证节奏**：
   * 每次代码修改后必跑 `pnpm check`（串联静态规范门禁、Rust Workspace 编译/Clippy 检查与前端 TypeScript 类型检查）及受影响 Crate/前端单测；
   * 涉及 Win32 窗口样式、DWM 边框或 WebView2 生命周期改动时，必须执行对应集成测试或桌面实测，并在报告中如实区分“自动化测试已覆盖项”与“需人工桌面视觉确认项”。
2. **Git Hook 激活核查**：
   * 首次初始化或克隆仓库后执行 `pnpm hooks:install`，确认 `git config --get core.hooksPath` 输出 `.githooks`。
3. **规范实时同频**：
   * 新增 Crate、公共模块、IPC 命令、前端共享组件或运行脚本时，必须在同次交付内同步更新 `.agent/*` 与 `docs/*`。
