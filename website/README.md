# LumaPane 官网（`website/`）

基于融合原型搭建的 **LumaPane 多页静态官网**，采用 **Vite 零框架静态多页构建**（保留原生 HTML / CSS / ES Module，无 Vue/React 运行时开销），输出纯静态目录至 `website/dist/`。

---

## 一、目录与路由结构

构建产物包含 6 个独立目录型静态页面（兼顾 GitHub Pages 零改写直出与中英文 SEO 收录）及自动生成的站点索引：

| 页面 | 中文路径（默认） | 英文路径 | 说明 |
| --- | --- | --- | --- |
| 产品首页 | `/` | `/en/` | 分栏双主题、剪辑台 PiP 自动避让、滚动画卷滤镜对比、鼠标穿透实验室与 FAQ |
| 下载中心 | `/download/` | `/en/download/` | 多版本选择、NSIS / 便携 ZIP / MSI 切换、GitHub 加速中转线路、SHA-256 校验 |
| 更新日志 | `/changelog/` | `/en/changelog/` | 由 `versions.json` 驱动的多版本发布说明与对应版本下载入口 |

* **样式与交互脚本**：`src/styles/`、`src/scripts/`（按 `shared` / `desktop-sim` / `filter-stage` / `releases` 拆分）
* **中英文案与版本配置**：`src/locales/{zh-CN,en-US}.json`、`src/data/mirrors.json`、`src/data/release-notes.zh.json`
* **静态数据与 SEO 清单**：`public/data/versions.json`、`public/data/mirrors.json`、`public/sitemap.xml`、`public/robots.txt`

---

## 二、本地开发与构建命令

在仓库根目录执行：

```powershell
pnpm dev:website      # 启动官网开发预览服（修改 locales/data/CHANGELOG 自动热更）
pnpm build:website    # 提取/同步清单并构建压缩、带哈希指纹的静态产物到 website/dist/
pnpm preview:website  # 本地预览 website/dist/ 生产产物
```

### 常用环境变量

* `WEBSITE_BASE_PATH`：静态资源与规范路由前缀，默认 `/`；GitHub Pages 子路径部署时由 CI 自动传入 `/LumaPane/`。
* `WEBSITE_SITE_URL`：写入 `<link rel="canonical">`、`hreflang` 与 `sitemap.xml` 的主站域名（如 `https://lumapane.adcage.top`）。
* `WEBSITE_MANIFEST_PATH`：可选覆盖 `versions.json` 来源路径；未设置时自动从仓库根目录 `CHANGELOG.md` 提取结构。
* `WEBSITE_UMAMI_SCRIPT_URL` / `WEBSITE_UMAMI_WEBSITE_ID` / `WEBSITE_UMAMI_DOMAINS`：可选 Umami 统计注入参数；配置后构建期自动在全部 6 个静态页注入统计脚本，未配置时不发送任何统计请求。

---

## 四、访问量来源与下载量后台统计（Umami）

官网已内置零耦合事件打点（无第三方 Cookie、未配置统计地址时不产生任何网络请求）：

* **自动统计指标**：页面 PV/UV、来源域名（Referer）、搜索引擎关键词/入口页、地区与系统、中英文页面访问占比。
* **自定义事件**：
  * `download-click`：附带 `{ source: "home-hero" | "home-endcap" | "download-page", version, package: "nsis" | "portable" | "msi", channel, lang }`，即使走第三方 GitHub 中转缓存也能精准统计每次下载点击。
  * `github-click`：附带 `{ source: "header" | "hero" | "mobile-menu" | "footer", lang }`。

### 启用步骤（自建国内服务器或 Umami Cloud 二选一）

1. **方式 A（推荐，国内直连不丢数）**：在自有服务器使用 [`deploy/umami-docker-compose.yml`](deploy/umami-docker-compose.yml) 启动 Umami，并通过 OpenResty/Nginx 反代至独立子域名（如 `https://stats.adcage.top`），在后台新增站点 `lumapane.adcage.top` 获取 `Website ID`。
2. **方式 B（零部署）**：在 [Umami Cloud](https://cloud.umami.is/) 免费创建站点获取脚本地址和 `Website ID`。
3. 在 GitHub 仓库 **Settings → Secrets and variables → Actions → Variables** 新增：
   * `WEBSITE_UMAMI_SCRIPT_URL`（例如 `https://stats.adcage.top/collect.js` 或 `https://cloud.umami.is/script.js`）
   * `WEBSITE_UMAMI_WEBSITE_ID`（后台生成的 UUID）
   * （可选）`WEBSITE_UMAMI_DOMAINS`（例如 `lumapane.adcage.top`，避免预览/测试域名污染正式数据）
4. 手动触发一次 **Actions → Deploy Website (GitHub Pages)**，全站统计即刻生效。

---

## 三、发版同步、GitHub Pages 与国内浅层反代

1. **自动同步版本记录与资产哈希**：
   * 仓库发版流水线 [`.github/workflows/release.yml`](../.github/workflows/release.yml) 每次打包完安装包后会生成含文件大小与真实 `SHA-256` 的 `versions.json` 并上传至 GitHub Release；
   * 随后自动调用 [`.github/workflows/pages.yml`](../.github/workflows/pages.yml)，拉取已发布 `versions.json` 编入 `website/dist/` 并推送到 **GitHub Pages**；
   * 若仅改动 `website/**` 或 `CHANGELOG.md` 推至 `main`，也会自动同步线上最新版本清单重新部署。
2. **中文更新说明策略**：
   * 新增版本号时，可在 `src/data/release-notes.zh.json` 添加对应版本号的中文用户向摘要；未填写的新版本会在中文页面自动回退渲染 `CHANGELOG.md` / `versions.json` 原文，不阻断发版流水线。
3. **国内服务器浅层网页反代 + Cloudflare 限流**：
   * 国内服务器可使用 [`deploy/nginx-pages-proxy.conf`](deploy/nginx-pages-proxy.conf) 对 GitHub Pages 网页资源和 `versions.json` 做 `proxy_cache` + `limit_req` 浅层反代；
   * 所有 `.exe` / `.msi` / `.zip` 安装包由用户在下载页选择第三方 GitHub 中转线路或官方直连下载，**不消耗自建服务器大文件带宽**。
   * 如需调整第三方中转站列表，直接维护 `src/data/mirrors.json` 后提交即可。
