# 设计、任务计划与完成报告索引

本目录统一管理 LumaPane 各阶段的**专题技术设计、分步实施计划与交付验收报告**，确保“先设计后编码、有计划有证据闭环”，并防止任务过程流水账污染仓库 `README.md` 与源码注释。

---

## 目录职责与单向流转规则

```text
docs/
├── design/             # 专题与阶段设计方案（长期保留，不随任务完成搬移）
└── plans/
    ├── README.md       # 本总索引与归档规则
    ├── active/         # 未完成的任务计划（待实施 / 进行中 / 暂停）
    ├── completed/      # 已完成且通过必要验证的历史计划（只读归档）
    └── reports/        # 每次阶段或任务交付的真实证据报告
```

| 目录 | 存放内容 | 严禁存放 |
| --- | --- | --- |
| `docs/design/` | 解决什么问题、架构方案取舍、数据结构/IPC 契约设计与验收依据（命名：`YYYY-MM-DD-<topic>-design.md`） | `.html` 交互原型（一律放 `design-demos/`）；也不得以旧设计稿替代 `.agent/` 现行运行规范 |
| `docs/plans/active/` | 尚未收尾的分步实施计划、真实进展、阻塞与待验证项（命名：`YYYY-MM-DD-<topic>-plan.md`） | 复制多份互相矛盾的计划版本；未执行验证就标为完成的计划 |
| `docs/plans/completed/` | 必做范围全部落地、验证有实际结果且已生成关联 `reports/` 后的归档计划 | 尚有必做步骤未收口或被中途取消/废弃的计划（取消应标明原因，不冒充已完成） |
| `docs/plans/reports/` | 实际改动、实跑验证命令与结果、**未验证项/模拟替身边界**及**规范同步核查**（命名：`YYYY-MM-DD-<topic>-report.md`） | 只有预期命令、没有实际执行结果的虚假“完成证明” |

> **防路径冲突约束**：所有设计、计划与报告统一收口在本体系内，**严禁**另建 `docs/superpowers/` 等平行计划目录或往 `docs/` 塞可执行测试脚本（由 `DOC001/002` 门禁守护）。

### 任务完成归档五步动作

1. 核实任务必做范围与验收条件全部达成（若涉及大范围迁移台账，确认旧代码已清零）。
2. 在 `docs/plans/reports/` 保存交付报告（必须包含：**实际改动、实际执行的验证命令与结果、真实联调 vs 模拟替身边界/未验证项、以及 `.agent/*` 与 `docs/*` 规范文档同步情况**）。
3. 更新原计划状态与报告链接，将计划文件从 `active/` **移动（`mv`）** 到 `completed/`，不保留双份副本。
4. 若有关联 `docs/design/` 文档，更新其关联计划与报告链接（设计稿留在 `docs/design/`）；涉及现行模块入口、组件或规则变更的，**实时同步更新 `.agent/*` 对应专题**。
5. 修正文件移动后变化的相对路径链接，并更新下方总索引表。

---

## 当前索引

### 专题设计（`docs/design/`）

- [2026-12-23 · Phase 1 核心架构与基础窗口控制技术设计方案](<../design/2026-12-23-phase1-core-architecture-design.md>) — 锁定 Cargo Workspace 单向分层、双线程零锁通信、`WindowStateRegistry` 与崩溃恢复账本、Direct2D 圆角高亮边框防切菜单 Z 序、JSON 配置 50ms/300ms 双层防抖同步与计划任务静默提权自启方案。
- [2026-12-23 · Phase 2~4 高阶特性与全量真实 E2E 测试技术设计方案](<../design/2026-12-23-phase2-4-advanced-features-and-e2e-design.md>) — 锁定八大模块完整 JSON Schema、顶部无抢焦点悬浮工具栏、桌面 Z-Order 分级悬浮锚点与 COM 拖放唤起、DWM Thumbnail (`rcSource`) + WGC 画中画与非 `SW_HIDE` 原窗保活隐藏、磁吸裁剪与 Smart Drag、D3D11 智能暗黑/三层语义毛玻璃 HLSL 着色器、`WDA_EXCLUDEFROMCAPTURE` 自动避让，以及 `/tests/browser/` + `crates/lumapane-e2e` 双轨真机点击 E2E 测试架构。
- [2026-12-23 · LumaPane 操作体验加固与交互漏洞全量修复技术设计方案](<../design/2026-12-23-ux-hardening-and-interaction-fixes-design.md>) — 针对实机日志、Playwright 实操与全链路源码审计收敛的 17 项体验漏洞（P0×6、P1×6、P2×5），给出 `SetCapture` 指针捕获底座、PiP 交互按需键盘焦点与 IME 转发、工具栏子面板双向配置回写、智能热键靶向/录制期暂停/启动冲突提醒、非前台悬停与防遮挡布局、裁剪器 `Enter`/`Esc` 防透传及设置中心 Mica/双语/Toast/应用规则闭环方案。
- [2026-12-24 · LumaPane 护眼滤镜与聚光灯专注模式技术设计方案（淘汰三层毛玻璃）](<../design/2026-12-24-filters-and-focus-architecture-design.md>) — 全量废除旧版 `Glass`（`semantic_glass.hlsl` + 10fps `PrintWindow`），确立“Layer 1A 可多选叠加着色器（SmartDark + Monochrome + PaperTint + Dimmer 单 Pass 60fps 复合管线）/ Layer 1B 双层三明治真·亚克力（互斥）+ Layer 2 聚光灯专注遮罩（Direct2D 共享底层 + 单窗/全桌面双适配层，含圆形聚焦/阅读标尺/压暗周边/自动压暗非活动窗）”架构、P0 安全与多屏 DPI 边界及四阶段实施路线。

### 进行中计划（`docs/plans/active/`）

（暂无进行中计划）

### 已归档计划与报告（`docs/plans/completed/` & `docs/plans/reports/`）

| 日期 | 计划文档 | 验收报告 | 主题摘要 |
| --- | --- | --- | --- |
| 2026-12-25 | [CI 门禁与自动发版流水线实施计划](<completed/2026-12-25-ci-and-release-pipeline-plan.md>) | [CI 门禁与自动发版流水线交付验收报告](<reports/2026-12-25-ci-and-release-pipeline-report.md>) | 新增 `CHANGELOG.md`（`0.1.0`）、`check-version-sync.mjs` 多源版本与 Tag 同步门禁（已接入 `pnpm check`）、`extract-changelog.mjs` Release 说明与 `versions.json` 生成器、`.github/workflows/ci.yml` 与 `release.yml`（NSIS/MSI/便携版 ZIP/`SHA256SUMS.txt`/`versions.json`），同步 `README.md` 与 `.agent/code-map.md`；本地全量门禁与 138 项非真机自动化用例及 `--no-run` 编译护栏全绿 |
| 2026-12-25 | [多语言 JSON 化与第二梯队浮层模块化拆分计划](<completed/2026-12-25-i18n-json-and-tier2-modularization-plan.md>) | [多语言 JSON 化与第二梯队浮层模块化拆分交付报告](<reports/2026-12-25-i18n-json-and-tier2-modularization-report.md>) | 将 3 个跨语种 TS 词典无损合并收口为 `src/locales/{zh-CN,zh-TW,en-US,ko-KR,de-DE}.json`（各 785 Key）并删除冗余 `i18n-extra-locales.ts`/`i18n-ux-keys.ts`；将 `anchors.rs`（2,308）、`crop.rs`（2,286）、`spotlight.rs`（2,068）拆为子模块目录，同步更新 `.agent/` 索引；`pnpm check`、`lumapane`（31）、`lumapane-core`（38）、`lumapane-overlay`（88）、Vitest（52）与 `build:web` 全绿 |
| 2026-12-25 | [第一批核心 Rust 大文件模块化拆分计划](<completed/2026-12-25-core-rust-modularization-plan.md>) | [第一批核心 Rust 大文件模块化拆分交付报告](<reports/2026-12-25-core-rust-modularization-report.md>) | 纯内部结构拆分全仓最大的 4 个核心 Rust 单文件：`toolbar.rs`（5,973 → `toolbar/` 9 子模块）、`pip.rs`（3,850 → `pip.rs` + `pip/` 6 子模块）、`kernel.rs`（2,978 → `kernel/` 6 子模块）、`registry.rs`（2,377 → `registry.rs` + `registry/` 5 子模块），0 修改静态门禁与对外 API，同步更新 `.agent/code-map.md`，`pnpm check`、214 项非 E2E Rust 测试、52 项 Vitest 与 `build:web` 全绿 |
| 2026-12-24 | [LumaPane 护眼滤镜与聚光灯专注模式实施计划](<completed/2026-12-24-filters-and-focus-plan.md>) | [LumaPane 护眼滤镜与聚光灯专注模式交付验收报告](<reports/2026-12-24-filters-and-focus-report.md>) | 全量废除旧版 `Glass`（`semantic_glass.hlsl` + 10fps 降级），落地 Layer 1A 60fps 单 Pass 可多选复合着色器（`window_effects.hlsl`：`SmartDark` + `Monochrome` + `PaperTint` + `Dimmer`）、Layer 1B 双层三明治真·亚克力（`AcrylicBackdropManager`，互斥）与 Layer 2 Direct2D 聚光灯（`SpotlightMaskRenderer` + `WindowSpotlightAdapter` / `DesktopSpotlightAdapter`，含圆形聚焦 60–320 px / 阅读标尺 / 压暗周边 / `AutoDimInactive`），同步更新 `src-tauri`、设置中心 `FiltersFocusPage`、5 套语言词典与真机 E2E 场景 9；268 项测试与门禁全绿（含 Release 构建、`settings-live-sync` 真实 WebView2 CDP 与 10 大真机 E2E） |
| 2026-12-23 | [LumaPane 全量功能与真实 E2E 交付完整实施计划](<completed/2026-12-23-lumapane-full-project-plan.md>) | [LumaPane 全量项目交付与真实 E2E 验收报告](<reports/2026-12-23-lumapane-full-project-report.md>) | 7 大阶段 24 项原子任务全部落地（十大核心功能域、八大 Fluent Mica 设置模块、7.8 MB Release 优化构建与 15.82 MB 冷启动私有工作集、208 项自动化测试含真实浏览器/WebView2 CDP 与 10 大真机桌面/`notepad.exe` 点击 E2E 全绿） |
| 2026-12-23 | [LumaPane 操作体验加固与交互漏洞修复实施计划](<completed/2026-12-23-ux-hardening-and-interaction-fixes-plan.md>) | [LumaPane 操作体验加固与交互漏洞修复验收报告](<reports/2026-12-23-ux-hardening-and-interaction-fixes-report.md>) | 3 批次 12 项原子 TDD 任务全面根治 17 项实机操作体验漏洞（UX-01 ~ UX-17）：统一原生浮层 `SetCapture`、PiP 按需键盘焦点与 `WM_IME_CHAR`、子面板双向配置回写、智能热键靶向/录制期暂停/启动冲突一键换绑、悬停不透明三大豁免、非前台工具栏与原生 Direct2D 中文 Tooltip、裁剪器 `RegisterHotKey(Enter/Esc)`、设置中心 `NonBlockingPointerSensor`/悬浮自动消失 Toast/切页回顶/Win11 Mica 真透明/双语 i18n 与应用规则完整捕获闭环；242 项自动化与真机桌面 E2E 全绿 |
