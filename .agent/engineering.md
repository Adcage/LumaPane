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
   * 所有对外部进程窗口（`HWND`）的属性修改必须具备幂等还原能力，统一由 `lumapane-win32` 的 `WindowStateRegistry` 遵守 **WAL（先写恢复账本，再改外部窗口）** 落盘 `recovery_ledger.json`；
   * 进程正常退出、托盘点击“退出”或“一键还原所有窗口”时，按逆序销毁所有原生浮层并还原受管外部窗口及历史残留孤儿账本；**恢复失败的活窗口严禁清账，必须保留待后续重试**。

---

## 一点五、 外部窗口安全与异常退出恢复严重度规范（P0 / P1 / P2）

LumaPane 会修改其他软件进程的系统窗口属性（点击穿透、透明度、置顶、PiP 隐藏与任务栏摘槽），**一旦异常退出（强杀、崩溃、Release `panic = "abort"` 或断电）且恢复逻辑存在缺口，可能导致目标软件无法点击或看似“消失”**。后续所有涉及外部窗口或长时常驻资源的开发与评审必须按以下严重度分级执行：

### 1. 严重度分级标准

| 严重度 | 处置要求 | 典型违规 / 缺陷定义 |
| --- | --- | --- |
| **P0（阻断级）** | **严禁合入、零容忍；发现即最高优先级止损修复** | ① 绕过 `WindowStateRegistry` 裸调 `SetWindowLongPtrW` / `SetLayeredWindowAttributes` / `ITaskbarList` 修改外部窗口（`ARCH001` 物理拦截）；<br>② **违反 WAL（先写后改）**：先修改外部窗口或任务栏槽位，后持久化 `recovery_ledger.json`；<br>③ **快照字段缺失 / 双路径不对称**：`OriginalWindowSnapshot` 未记录被改样式（如 `had_toolwindow`、`had_appwindow`），导致崩溃恢复与正常恢复行为不一致；<br>④ **失败清账**：启动对账或 `restore_all_windows` 在活窗口恢复失败、或因权限不足（UIPI）无法查询/操作同 PID 窗口时，仍清空 `recovery_ledger.json` 导致恢复记录永久丢失；<br>⑤ **跳过身份校验**：未核验 `(hwnd, pid, exe_name)` 即修改历史句柄，误伤系统复用的其他软件窗口。 |
| **P1（高危级）** | **发布前必须清零，不得带病上线** | ① 常驻路径存在无上限增长的资源（未设上限的图标/对象缓存、无保留天数上限的滚动日志、退出/重置时未释放的 D3D11/WGC/GDI/USER 句柄）；<br>② 误把 `catch_unwind` 当作 Release 构建的异常恢复保障（`Cargo.toml` Release 配置 `panic = "abort"`，`catch_unwind` 不会生效，任何未捕获 panic 均直接终止进程，恢复只能依赖 `recovery_ledger.json`）；<br>③ 新增外部窗口修改或原生浮层能力但未补齐多轮循环句柄零增长测试。 |
| **P2（常规级）** | **必须如实写入文档边界，禁止夸大承诺** | ① 架构固有边界未在规范文档中如实说明：例如无独立 watchdog 进程且默认 `launch_at_startup = false` 时，若 LumaPane 被强杀且用户不再启动它，受影响的外部窗口在重开 LumaPane 或重开目标软件前仍保持修改态；<br>② 文档宣称“0 窗口永久锁死”或“100% 恢复”但未注明重启触发条件与权限前提。 |

### 2. 外部窗口修改六条硬不变量（PR / Code Review 必检）

凡新增或修改任何会影响外部进程窗口的功能，**必须同时满足以下六条**：

1. **唯一写入口**：所有外部窗口样式、坐标保活迁移与任务栏槽位修改只能落在 [registry.rs](<../crates/lumapane-win32/src/registry.rs>) 的 `WindowStateRegistry` 内。
2. **写前落盘（WAL）与失败回滚**：修改任何外部属性或调用 `ITaskbarList::DeleteTab` **之前**，必须先把基线快照与意图字段原子落盘至 `recovery_ledger.json`；若磁盘写入失败则中止修改，若 Win32 修改失败则回滚窗口与账本。
3. **快照完整与双路径等价**：新增任何受改 Win32 样式位或位置属性时，必须同步扩充 `OriginalWindowStyle`、`OriginalWindowSnapshot`（带 `#[serde(default)]` 兼容旧版账本），并保证 `restore_live_window_from_snapshot` 与 `restore_live_window_from_entry` 还原逻辑严格对称。
4. **只清终态、活失败必留账**：对账与批量还原只能移除“恢复成功 / 窗口已销毁 / HWND 已被其他 PID 或进程复用”三类记录；凡窗口仍存活且恢复失败（或同 PID 进程元数据受 UIPI 限制无法读取），**必须保留在 `recovery_ledger.json` 中**待下次启动或提权后继续重试。
5. **保留记录不二次污染**：若 `ensure_managed_entry` 再次接管已在账本中留存的同 `(pid, exe_name)` 窗口，必须继承账本内的崩溃前基线，严禁把崩溃后的脏样式当作“原始基线”覆盖写入。
6. **四类测试缺一不可**：任何外部窗口修改能力必须附带自动化测试覆盖——① 正常还原、② 模拟强杀/Drop 后重启对账还原、③ 恢复失败/权限受限时留账与孤儿账本重试、④ 多轮循环操作 GDI/USER 句柄零增长回归。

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
| `ARCH001` | **已启用** | ① 前端非 `src/lib/ipc/` 目录直引 `@tauri-apps/api`；② 全仓使用 `WH_MOUSE_LL`/`WH_KEYBOARD_LL` 低级全局钩子；③ 非 `registry.rs`（及浮层自绘窗 `layered_hwnd.rs`/`pip.rs`）裸调 `SetWindowLongPtrW`/`SetWindowLongW`/`SetLayeredWindowAttributes` 或操作 `ITaskbarList`（P0 外部窗口恢复红线） |
| `ARCH002` | **已启用** | ① `lumapane-core` 越界依赖 `tauri`/`windows`/`wry`/`tao`；② `lumapane-win32` 或 `lumapane-overlay` 反向依赖 `tauri` |
| `SAFETY001` | **已启用** | `registry.rs` 的 `OriginalWindowStyle` 存在未同步到 `ledger.rs` `OriginalWindowSnapshot` 的基线字段（P0 快照字段对称红线） |
| `SAFETY002` | **已启用** | 在 `registry.rs` / `ledger.rs` 之外调用 `clear_on_disk()`，或在白名单外业务源码硬编码操作 `recovery_ledger.json`（P0 恢复账本保护红线） |
| `SAFETY003` | **已启用** | `src-tauri/src/logging.rs` 中 `RollingFileAppender::builder()` 未显式配置 `.max_log_files(...)` 上限（P1 长时资源红线） |

---

## 五、 验证分层与规范同步纪律

1. **验证节奏**：
   * 每次代码修改后必跑 `pnpm check`（串联静态规范门禁含 `SAFETY001~003`、Rust Workspace 编译/Clippy 检查、毫秒级零桌面账本/留账安全单测与前端 TypeScript 类型检查）及受影响 Crate/前端单测；
   * 涉及 Win32 窗口样式、DWM 边框或 WebView2 生命周期改动时，必须执行对应集成测试或桌面实测，并在报告中如实区分“自动化测试已覆盖项”与“需人工桌面视觉确认项”。
2. **Git Hook 激活核查**：
   * 首次初始化或克隆仓库后执行 `pnpm hooks:install`，确认 `git config --get core.hooksPath` 输出 `.githooks`。
3. **规范实时同频**：
   * 新增 Crate、公共模块、IPC 命令、前端共享组件或运行脚本时，必须在同次交付内同步更新 `.agent/*` 与 `docs/*`。
