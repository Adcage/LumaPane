# LumaPane 官网首屏 · 三种交互方向

用日常操作展示窗口工具的价值，对比三套构图、文案与动效。这里是独立的首屏选型样稿，不替换已有的 [官网原型](../website-showcase/index.html)。

## 预览和体验

直接打开 [入口](index.html)，或在项目 Vite 开发服访问 `/demo/website-directions/`。顶部 A / B / C 切换方案，所有图片、图标和脚本均可离线使用。

- [A · 原生通透](index.html)：对照旅行攻略勾选笔记、切换湖景照片，体验置顶和聚光灯。
- [B · 沉浸工作台](studio.html)：将参考画面拖到时间线上松手，查看避让；可以暂停画面的推拉动效。窄屏工具栏独立放在下方。
- [C · 极简阅读](paper.html)：调整随手记的不透明度，切换摄影集并对照文字。

三版都可以拖动前窗标题栏、调节滑块、运行演示或复位。取消置顶后，按住后窗可临时前置它。浏览器回归：`pnpm test:browser --case website-directions --suite live --device desktop --device mobile --screenshots checkpoints --headless --channel chrome`。

## 范围与定稿结论

当前为三方向待选。窗口、视频时间线和变焦画面均为 HTML/CSS 模拟，不操作系统窗口、不读写桌面或调用 Tauri。下载按钮只展示平台与原型说明，不发起下载，不连接版本服务。未迁移旧版多语言、更新日志或下载中心。

## 素材与维护

共用行为放在 [site.js](site.js)，布局基线在 [site.css](site.css)。每个页面各有独立样式。图片来源见 [素材说明](brand-spec.md)。
