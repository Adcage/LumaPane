# LumaPane · 融合版官网原型

沿用 B 版左文右窗的构图，浅色使用 A 版青蓝壁纸和浅色窗口，深色使用 B 版夜景。主题与窗口内的阅读滤镜互不影响。此目录是独立静态站，素材在本目录内，不加载或修改其他原型。原方向对比仍在[原来的入口](../website-directions/index.html)。

## 打开方式

直接打开 [index.html](index.html)，或在项目 Vite 开发服访问 `/demo/website-fusion/`。无需安装单独依赖。浏览器需支持现代 CSS 嵌套、容器单位与原生对话框。顶部按钮切换明暗主题，浏览器允许时记住偏好。

- 首页：左侧下载或直达滤镜，右侧可拖动参考画面到时间线上，松手触发自动避让；也可试用聚光灯、暂停画面或调透明度。下方按钮提供快捷演示。
- [窗口滤镜](index.html#features)：沿页面滚动，剪辑台让位给阅读器。纸感、智能暗色和墨水支持拖动分界线对照原色，聚光灯支持指针、轻触和方向键。可直接选择底部模式。低高度或系统减少动态效果时取消滚动锁定，改用按钮。
- [鼠标穿透](index.html#lab)：开启穿透后可隔着笔记点击照片。再次点鼠标图标或复位即可退出。支持拖动标题栏、勾选清单、置顶和透明度调节。
- [下载中心](index.html#download)与[更新日志](index.html#changes)：支持浏览器前进后退。版本信息源自仓库[变更记录](../../CHANGELOG.md)，打包格式参考[发布工作流](../../.github/workflows/release.yml)。

## 模拟边界与定稿结论

待用户评审。页面为中文展示稿；所有窗口、滤镜、剪辑时间线及画中画都在浏览器内模拟，不调用原生系统能力，不代表桌面端实时性能。安装包文件名和中转线路只用于演示选择流程，未接入版本服务，不自动发起下载，也不提供虚构的校验值。可复制示例命令，或主动打开外部 GitHub 发布页。

[基础样式](base.css)、[桌面场景](desktops.css)、[站点布局](fusion.css)和[交互](fusion.js)均为本页专用。素材许可见[来源说明](brand-spec.md)。浏览器检查通过项目统一入口执行：`pnpm test:browser --case website-fusion --suite live --device desktop --device mobile --screenshots checkpoints --headless --channel chrome`。
