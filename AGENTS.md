# LumaPane — Agent 入口与全局硬约束

LumaPane 是基于 **Rust Win32 常驻内核 + Direct2D/D3D11 原生浮层 + Tauri v2 / React 19 按需设置中心** 构建的高性能 Windows 桌面窗口效率工具。

---

## 一、 工作方式（动手前必做）

1. **按任务按需阅读**：本文件只保留全局约束与阅读路由。动手前按下方路由表读取对应专题，**不要每次通读全部文档**。
2. **先查再建，严禁复写平行逻辑**：新增模块、组件、IPC 命令或 Win32 封装前，先查 [代码与唯一入口地图](<.agent/code-map.md>) 与 [共享组件登记表](<.agent/frontend-rules.md>)。已有统一通道或公共能力时，**必须复用或回公共层内聚扩展，严禁复制第二套平行实现**。
3. **保护工作区与最小必要改动**：动手前先检查 `git status`，不覆盖用户未提交的改动，不顺手做任务范围外的无关重构。
4. **区分“目标设计”与“当前实现”**：[项目全量功能目标](<docs/product-spec.md>)、[总体架构规划](<docs/architecture.md>) 与 `docs/design/` 描述目标方案，不代表功能已全部落地；当前实际已落地的模块入口以 [.agent/code-map.md](<.agent/code-map.md>) 为准。

---

## 二、 按任务强制阅读路由

| 你正在做的任务 | 必须先读的规范 |
| --- | --- |
| 定位目录、Crate 职责、唯一入口与写边界 | [代码与唯一入口地图](<.agent/code-map.md>) |
| 改环境配置、IPC 契约、日志底座、外部窗口安全/异常恢复（P0/P1/P2）或静态门禁 | [工程规范与静态门禁](<.agent/engineering.md>) |
| 写设置中心 React 页面、组件、样式、IPC 调用或交互原型 | [前端组件与交互防呆规范](<.agent/frontend-rules.md>)、[原型沙箱规范](<design-demos/README.md>) |
| 编写或运行设置中心真实浏览器/WebView2 连点与桌面 E2E 测试 | [真实浏览器连点测试框架](<tests/browser/README.md>) |
| 核对项目整体定位、十大核心功能域交互目标或四阶段里程碑 | [项目目标与全量功能规划](<docs/product-spec.md>)、[总体架构规划](<docs/architecture.md>) |
| 写阶段/任务技术设计、任务实施计划或交付验收报告 | [设计、计划与报告规范](<docs/plans/README.md>) |
| 查看或登记“已决定要做但暂缓实施”的需求 | [后续功能清单规范](<docs/features/README.md>) |
| 启动本地环境、配置依赖或排查工具链故障 | [本地开发手册](<docs/runbooks/local-dev.md>)；踩坑经验参考 [历史记忆](<.agent-memory/MEMORY.md>)（复用前须结合当前环境复核） |

---

## 三、 全局不可触碰红线

1. **安全与敏感信息底线**：严禁将密钥、Token、私钥或隐私路径硬编码入库或输出到日志/终端；不未经用户确认执行破坏性 Git 操作、系统注册表清理或远端发布。
2. **全项目日志输出编写规范（Rust 与前端通用，`LOG001` 门禁守护）**：
   * **唯一底座收口，禁散落裸打**：Rust 侧统一经 `tracing` 日志底座按级别输出并滚动落盘至根目录 `logs/`（严禁业务源码裸调 `println!` / `eprintln!` / `dbg!`）；前端统一走 `src/lib/logger`（严禁裸调 `console.log`）；
   * **关键节点必打、同错不重打、高频禁刷屏**：窗口状态变更、提权/自启切换、配置落盘与异常必打结构化上下文（含 `trace_id`/`request_id`、`module`、`action`）；同一异常只由处理边界记录一次 `error`；`WinEventProc` 等高频钩子回调内严禁打 `info` 刷屏；
   * **底座级强制脱敏与截断**：敏感词统一掩码 `[REDACTED]`，大载荷与长文本必须截断摘要。
3. **反屎山 · 全量收口与零双轨演进（`COMMENT001` / `RULES001~002` 守护）**：
   * **要改就全仓收口，先合并再修改**：替换公共组件、底座抽象或 IPC 调用前必须先全仓检索盘点并一次性收口，严禁“改一处留十处”或新建 `xxxV2` 平行实现（跨阶段大迁移须在 `docs/plans/active/` 建逐文件三态台账）；
   * **旧实现当场清零 & 注释纯净**：新实现实测通过后当场删除旧代码与僵尸导出；源码注释与 `README.md` 严禁写入 `Task 1.2` / `Step 3` 等过程流水账。
4. **根目录唯一配置、前端分层与原型隔离（`ENV001` / `FE001~003` / `DOC001~002` 守护）**：
   * 全仓仅允许根目录唯一 `.env`（模板 `configs/.env.example`），热重载与 Lint 必须显式排除 `.git`、`.worktrees`、`target`、`logs`、`.tmp`、`design-demos`；
   * 前端严格遵循 `@radix-ui/* → src/components/ui/ → src/components/business/ → src/pages/` 单向依赖，所有 Tauri `invoke/listen` 与网络调用统一收口于 `src/lib/ipc/`，报错须展示可读中文原因；
   * 所有界面视觉与 HTML 交互原型必须置于 `design-demos/<topic>/`，严禁混入 `docs/` 或正式 `src/`；所有真实浏览器/WebView2 页面连点回归统一收口在 `/tests/browser/`（唯一入口 `pnpm test:browser`，截图隔离于 `.tmp/browser/<run-id>/`，`BROWSER001~002` 守护）。
5. **LumaPane 核心包解耦与 Windows 系统安全三铁律（`ARCH001~002` / `SAFETY001~003` 门禁守护）**：
   * **核心 Crate 单向物理隔离**：`crates/lumapane-core` 严禁引入 `tauri`、`windows`、`wry`、`tao`（保持纯内存可测）；`crates/lumapane-win32` 与 `crates/lumapane-overlay` 严禁反向依赖 `tauri`；
   * **外部窗口修改 P0 安全红线（WAL + 失败留账 + 双路径等价）**：对外部 `HWND` 修改置顶、透明度、点击穿透、PiP 隐藏或任务栏槽位前，必须经 `lumapane-win32` 唯一 `WindowStateRegistry` 先落盘 `recovery_ledger.json`（含完整原始样式含 `had_toolwindow`/`had_appwindow`）再修改，活窗口恢复失败/权限不足严禁清账，严禁在白名单外裸调 `SetWindowLongPtrW` / `SetLayeredWindowAttributes` / `ITaskbarList`（严重度分级与六条硬不变量见 [.agent/engineering.md](<.agent/engineering.md>)）；
   * **零全局低级输入钩子、零焦点抢占、后台零 WebView2 常驻**：全仓严禁挂载 `WH_MOUSE_LL` / `WH_KEYBOARD_LL`；原生浮层必须挂载 `WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW` 并返回 `MA_NOACTIVATE`；默认启动严禁创建任何 `WebviewWindow`，关闭设置窗必须 `destroy()` 彻底销毁进程（严禁 `hide()` 驻留）。
6. **防绕过静态门禁**：严禁为让检查变绿而删除测试、擅自放宽 `scripts/rules.config.mjs`、盲目扩白名单或使用 `--no-verify` 跳过 Git Hook。

---

## 四、 文档边界、诚实验证与规范实时同步铁律

* **文档职责严格隔离**：
  * 项目全量功能目标与交互规范放 [docs/product-spec.md](<docs/product-spec.md>)；总体目标架构放 [docs/architecture.md](<docs/architecture.md>)；具体阶段与任务的技术设计放 `docs/design/`；
  * 已拍板暂缓的功能统一放 [docs/features/backlog.md](<docs/features/backlog.md>)；
  * 任务实施计划与验收报告严格按 [docs/plans/README.md](<docs/plans/README.md>) 在 `docs/plans/{active,completed,reports}/` 单向流转；
  * 所有 `README.md` 只维护长期有效的结构、安装与维护说明，绝不当作单次任务完成报告。
* **诚实验证**：
  * 代码变更必须执行 `pnpm check` 及受影响范围的单测/集成验证；仅文档变更检查 `pnpm check:rules`、链接准确性与 `git diff --check`；
  * 交付时必须如实列出**实际执行过的命令与结果**以及**未验证项 / 模拟替身边界**，绝不把“命令存在”或“写了代码”宣称为“验证通过”。
* **【必守】规范文档随代码实时同步与冲突止损纪律（防规范滞后导致项目屎山）**：
  * **开发期实时同步其他规范文档**：当代码变更引起目录/Crate 入口、共享组件、IPC 命令契约、配置 Schema、环境变量、运行命令或业务规则变化时，**必须在同一次交付中实时更新对应的 `.agent/*`（如 `code-map.md`、组件登记表、专题规则）与 `docs/*` 文档**；绝不允许“代码已改、规范文档仍停在旧版本”；
  * **发现规范与代码冲突立即核实止损**：阅读或编码时若发现现有规范文档与实际源码逻辑冲突，严禁盲目选一边硬写或静默掩盖——纯路径/命令漂移立即核实并修正文档；涉及全局架构红线或功能语义分歧时，先向用户说明冲突并确认取舍，对齐后将代码与规范同步收口；
  * **全局红线与门禁放宽须先报批**：同步客观入口索引与组件清单应主动实时完成；但若需**修改、放宽或删除 `AGENTS.md` 红线条款或静态门禁规则**，必须先向用户说明拟改文件、原因与具体内容，获得明确同意后再修改；
  * **保持本文件精炼（60~90 行）**：不在 `AGENTS.md` 追加具体配置字段表、全量 IPC 清单或排障经过，细则一律沉入 `.agent/` 或 `docs/` 对应专题。
