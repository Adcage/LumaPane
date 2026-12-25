# 界面视觉与交互原型沙箱（`design-demos/`）

本目录是项目**所有样式方向探索、多方案视觉对比、复杂布局实验与可点交互原型的唯一合法存放位置**。

---

## 一、 核心隔离规则（防 AI 污染正式源码与文档）

1. **物理边界（静态门禁 `DOC001` & `FE003` 自动守护）**：
   * 一个主题一个子目录，例如 `design-demos/workbench-v2/`、`design-demos/theme-comparison/`；
   * **严禁**把 `.html` 原型写进 `docs/`（`docs/` 只放架构、业务、设计方案、计划报告与运行手册）；
   * **严禁**把试验性页面或临时路由混进正式前端源码目录；正式前端源码**严禁** `import` 本目录下的任何文件。
2. **标准主题目录结构与两种预览形态**：
   * 每个主题子目录至少包含：`index.html` + `README.md`（写明：**解决什么问题、当前可体验哪些交互、明确不在范围内的后端能力、定稿结论**）+ 可选 `screenshots/`；
   * **形态 A — 轻量零依赖原型（推荐首选）**：单文件/静态 `index.html` + CSS/轻量脚本，离线双击或通过 Vite 开发服 `/demo/<topic>/` 秒开预览；
   * **形态 B — 独立交互沙箱**：确需验证真实组件库焦点、无障碍或复杂动效时，可在主题子目录内建独立 Vite 沙箱（必须自带独立 `package.json` 且其 `node_modules/` 与 `dist/` 已被根 `.gitignore` 屏蔽）。
3. **开发态一键直览（`/demo`）**：
   * 前端 Vite 开发服务接入 `scripts/vite-design-demos-plugin.mjs` 后，启动开发服即可在浏览器访问 `/demo` 查看按修改时间排序的全部原型卡片索引，点击直达 `/demo/<topic>/`（`serve-only`，不进入生产构建产物）。
4. **定稿沉淀流程**：
   * 原型经确认定稿后，按 [.agent/frontend-rules.md](<../.agent/frontend-rules.md>) 先抽离设计 Token 到 `styles/`，再将通用控件沉淀至 `components/ui/`、业务组件沉淀至 `components/business/` 并同步更新「共享组件登记表」。

---

## 二、 原型主题索引

| 主题目录 | 探索目标 | 状态 |
| --- | --- | --- |
| [example-preview](<example-preview/README.md>) | `/demo` 预览挂载连通性示例原型 | 示例（可随时替换或删除） |
| [filter-alternatives](<filter-alternatives/README.md>) | 护眼与专注（Filters & Focus）双层交互原型：Paper 纸感 / E-Ink 墨水屏 / 真·亚克力 / 聚光灯（圆形聚焦+单窗与全桌面适配+自动压暗非活动窗） | 探索待定稿 |
| [settings-ux-redesign](<settings-ux-redesign/README.md>) | 设置中心全量交互体验重塑原型：吸顶实时预览、分页标签、全站去黑话与交互演示、3%透明度与粗/细双步长、快捷键分区、统一数据模型应用自动记忆 | 探索待评审 |
| [website-fusion](<website-fusion/README.md>) | 融合官网：明暗双主题分栏首屏、画中画、滚动滤镜对照、鼠标穿透与下载中心 | 独立原型，待评审 |
| [website-directions](<website-directions/README.md>) | 官网首屏三方向交互对比：原生通透、沉浸工作台、极简阅读 | 待用户评审 |
| [website-showcase](<website-showcase/README.md>) | 宣传与下载官网高保真多视图动画原型（真实四路由切换、3D 滚动展平 + 自动编排产品秀场、交互实验室、版本历程与 GitHub 多线路中转下载中心） | 待用户评审 |
