<p align="center">
  <img src="src/assets/lumapane-logo.png" alt="LumaPane Logo" width="84" height="84" />
</p>

<h1 align="center">LumaPane</h1>

**LumaPane** 是一款面向 Windows 10/11 的原生级轻量桌面窗口增强与多任务空间编排工具：底层采用 **纯 Rust + Win32 / DWM / Direct2D / Direct3D 11** 实现后台常驻内核与零焦点抢占原生浮层（无界面常驻内存目标 **8~15 MB**，静止 CPU **0.00%**），配置端采用 **Tauri v2 + React 19 + Tailwind CSS v4 + `shadcn/ui` + Zustand** 实现按需创建、即关即毁的现代云母（Mica）设置中心。

> 项目全量功能目标见：[docs/product-spec.md](docs/product-spec.md) · 总体架构蓝图见：[docs/architecture.md](docs/architecture.md) · Phase 1 技术设计见：[docs/design/2026-12-23-phase1-core-architecture-design.md](docs/design/2026-12-23-phase1-core-architecture-design.md) · Agent 协作约束总入口见：[AGENTS.md](AGENTS.md)

## 核心特性路线

- **Phase 1（架构底座与基础窗口控制）**：零 WebView2 后台启动、系统托盘与按需销毁设置中心、独立 Win32 消息泵与 `WindowStateRegistry` 崩溃恢复账本、窗口置顶（含 Direct2D 圆角高亮跟随边框与最大化智能退让）、无级透明度（含鼠标悬停渐显）与点击穿透、全局快捷键与一键清场宏。
- **Phase 2（原生悬浮交互与规则引擎）**：窗口顶部无抢焦点悬浮工具栏（居中箭头 / 最小化按钮融合双模式）、桌面 Z-Order 分级悬浮锚点（支持文件拖拽悬停唤起）、单应用配置持久化与黑白名单拾取器。
- **Phase 3（画中画、智能裁剪与穿透操控）**：DWM / WGC 高帧率 PiP 迷你悬浮窗、区块边缘智能吸附裁剪（Crop）、跨窗口逆变换穿透交互（Interact Mode）、阅读放大镜与智能拖拽（Smart Drag）。
- **Phase 4（GPU 着色器滤镜与屏幕避让）**：D3D11 Pixel Shader 智能暗黑模式（图片原色保护）、三层语义分割毛玻璃模式（背景磨砂 + 文字锐利保留）、PiP 与锚点自动避让屏幕文字与图片（Auto-Move）。

## 仓库目录结构

```text
LumaPane/
├── AGENTS.md               # Agent 总入口与全局硬约束（配套 .agent/ 分域规范）
├── .agent/                 # 代码与唯一入口地图、工程静态门禁、前端分层规范
├── .agent-memory/          # Win32 / DWM / Tauri 真实踩坑经验索引
├── crates/                 # [Phase 1 初始化] Rust 核心与原生系统模块 Workspace
│   ├── lumapane-core/      # 纯数据与配置模型、原子 JSON 持久化、热键与规则逻辑
│   ├── lumapane-win32/     # Win32 消息循环、WinEventHook、窗口控制与崩溃恢复账本
│   └── lumapane-overlay/   # Direct2D / D3D11 原生分层浮层渲染引擎
├── src-tauri/              # [Phase 1 初始化] Tauri v2 托盘宿主壳与按需设置窗生命周期
├── src/                    # [Phase 1 初始化] React 19 + shadcn/ui + Zustand 设置中心前端
├── design-demos/           # 界面视觉与交互原型沙箱（与正式源码物理隔离）
├── configs/                # 根目录唯一环境变量模板（configs/.env.example）
├── docs/                   # 总体架构、专题设计、暂缓需求池、实施计划/报告与开发手册
├── scripts/                # 项目静态规范门禁与统一检查脚本
└── .githooks/              # 本地 Git pre-commit 提交前静态检查钩子
```

## 快速开始

1. 复制根目录环境变量模板：
   ```bash
   cp configs/.env.example .env
   ```
2. 启用本地 Git 提交前静态门禁钩子：
   ```bash
   pnpm hooks:install
   ```
3. 运行项目规范与静态检查：
   ```bash
   pnpm check
   ```
4. 本地开发环境准备、依赖说明与常用命令详见：[docs/runbooks/local-dev.md](docs/runbooks/local-dev.md)。
