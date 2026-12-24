# 前端组件复用、样式统一与交互防呆规范

编写或修改设置中心前端目录（`src/`）下的任何页面、组件、Store、样式或 Tauri IPC 调用前必须阅读本规范。核心目标是**保持按需设置窗极速冷启动、视觉高度统一为现代 Win11 云母桌面质感，并杜绝平行组件与脆弱交互**。

---

## 一、 UI 技术选型与单一方案纪律

* **敲定前端技术栈**：`React 19 + TypeScript + Vite + Tailwind CSS v4 + CSS Variables 语义 Token + shadcn/ui (@radix-ui/* 收口于 src/components/ui/) + Zustand + @dnd-kit + lucide-react`。
* **单一方案与轻量冷启动纪律**：
  * 设置中心采用**“点击托盘即建、关窗即 `destroy()`”**的动态生命周期，打包产物必须保持极简轻量以保障冷启动秒开；
  * **严禁**混入第二套重型 UI 组件库（如 Ant Design / MUI / Fluent UI v9）或额外 CSS-in-JS 运行时；新增前端依赖前须先经用户确认。
* **根目录环境变量读取边界**：`vite.config.ts` 的 `envDir` 统一指向仓库根目录唯一 `.env`，且仅暴露 `VITE_` 前缀公开变量。

---

## 二、 分层封装、全局 Token 与共享组件登记表（写页面必读）

1. **设计 Token 与 Win11 云母主题单一来源（`src/styles/`）**：
   * 背景透明度（适配 Tauri `window-vibrancy` Mica 云母侧边栏：Tauri 运行时由 `src/main.tsx` 写入 `data-tauri-mica="true"` 放通 `html/body/#root` 透明底色，纯浏览器模式保持实体底色）、卡片表面色、文字层级、主题强调色、细滚动条样式与圆角阴影统一在 `src/styles/globals.css` 语义变量中定义，自动响应系统浅色/深色主题切换；
   * **严禁**在业务页面或业务组件中硬编码十六进制色值（用户自定义拾色器预设数据除外）或私造零散动画。
   * **零依赖中英双语（`src/lib/i18n.ts`）**：设置中心全部页面、侧边栏与业务组件的用户可见文案统一接入 `useI18n()` / `translate(...)`（保持 `zh-CN` 与 `en-US` 词典键 100% 对称、非空，由 `src/lib/i18n.test.ts` 守卫）。
2. **覆盖层与微交互动效统一收口**：
   * 弹窗（`Dialog`）、弹出面板（`Popover`，如取色器）、下拉菜单（`Select`）、气泡提示（`Tooltip`，如热键冲突红色预警）统一在 `src/components/ui/` 收口平滑进出场过渡动效，并尊重系统 `prefers-reduced-motion`。
3. **三层组件严格分工与单向依赖（`@radix-ui/* → components/ui/ → components/business/ → pages/`）**：
   * **`src/components/ui/`（纯通用基础层，零业务逻辑）**：唯一允许直接导入 `@radix-ui/*` 无头原语的目录（由 `FE002` 门禁守护）；封装 `Button`、`Switch`、`Slider`、`Select`、`Tabs`、`Popover`、`Badge`、`Dialog` 等通用原语控件，严禁掺入 Tauri IPC 调用或窗口配置业务概念。
   * **`src/components/business/`（LumaPane 领域复用层）**：基于 `ui/` 组合封装设置中心跨页复用的领域控件（如：`SettingCard` 标准设置行卡片、`HotkeyRecorder` 快捷键捕获与冲突气泡框、`ColorSwatchPicker` 边框颜色拾取器、`ToolbarPreviewMock` 顶部悬浮条交互模拟框、`AdminStatusBadge` UIPI 权限状态徽标）；遵循最小样式原则，严禁私自覆写 `ui/` 骨架样式。
   * **`src/pages/`（八大导航模块页面编排层）**：仅负责对应导航页（常规与系统、顶部工具栏、置顶与透明度、画中画与裁剪、悬浮锚点、暗黑与毛玻璃、快捷键与批量宏、应用规则与黑白名单）的布局编排与 Zustand Store 绑定，严禁手搓重复表单骨架。
4. **“先查后建、二次即抽离、实时登记”铁律**：
   * 写页面前必查下方「共享组件登记表」；任何设置项行布局或领域交互块只要出现第二次，必须立即抽离至 `components/business/` 并在同次交付内登记到下表。

### 共享组件登记表（随代码实时同步维护）

| 类别 | 组件名 | 导入路径 | 职责说明 | 禁止的替代/旧写法 |
| --- | --- | --- | --- | --- |
| 基础层 | `Button` | `src/components/ui/button.tsx` | `cva` 统一按钮变体（`default`/`secondary`/`outline`/`ghost`/`destructive`）与尺寸（`default`/`sm`/`lg`/`icon`） | 禁止在页面或业务组件手写裸 `<button>` 主/次操作按钮样式 |
| 基础层 | `Switch` | `src/components/ui/switch.tsx` | 基于 `@radix-ui/react-switch` 的无障碍开关控件 | 禁止页面裸引 `@radix-ui/react-switch` 或用 `<input type="checkbox">` 充当开关 |
| 基础层 | `Slider` | `src/components/ui/slider.tsx` | 基于 `@radix-ui/react-slider` 的无障碍键盘与指针拖动滑块 | 禁止页面裸引 `@radix-ui/react-slider` 或手写原生 `<input type="range">` 裸样式 |
| 基础层 | `Select` | `src/components/ui/select.tsx` | 基于 `@radix-ui/react-select` 的下拉选择器（含 Trigger/Value/Content/Item）与 Fluent 弹层动效 | 禁止页面裸引 `@radix-ui/react-select` 或手写原生 `<select>` 裸样式 |
| 基础层 | `Tabs` | `src/components/ui/tabs.tsx` | 基于 `@radix-ui/react-tabs` 的标签页切换容器（Tabs/TabsList/TabsTrigger/TabsContent） | 禁止页面裸引 `@radix-ui/react-tabs` 或各页自造 tab 状态切换条 |
| 基础层 | `Popover` | `src/components/ui/popover.tsx` | 基于 `@radix-ui/react-popover` 的浮层面板（含统一 `lp-popover-motion` 过渡与降动效适配） | 禁止页面裸引 `@radix-ui/react-popover` 或手写绝对定位浮层 |
| 基础层 | `Dialog` | `src/components/ui/dialog.tsx` | 基于 `@radix-ui/react-dialog` 的模态对话框（含 Overlay/Content/Header/Footer/Title/Description/Close） | 禁止页面裸引 `@radix-ui/react-dialog` 或使用浏览器原生 `window.confirm` |
| 基础层 | `Badge` | `src/components/ui/badge.tsx` | `cva` 语义状态徽标（`default`/`secondary`/`outline`/`success`/`warning`/`danger`） | 禁止在业务页硬编码彩色 `<span>` 状态标签 |
| 基础层 | `Tooltip` | `src/components/ui/tooltip.tsx` | 基于 `@radix-ui/react-tooltip` 的气泡提示（TooltipProvider/Tooltip/TooltipTrigger/TooltipContent） | 禁止页面裸引 `@radix-ui/react-tooltip` |
| 基础层 | `Input` | `src/components/ui/input.tsx` | 统一文本/十六进制/正则输入框（支持 `invalid` 错误红框与焦点环） | 禁止业务组件直接写裸 `<input>` 无统一边框与焦点样式 |
| 业务层 | `SettingSection` | `src/components/business/SettingSection.tsx` | 带标题、可选图标/副标题/右侧操作的设置项卡片分组容器 | 禁止各设置页各自手写分组标题与卡片间距结构 |
| 业务层 | `SettingCard` | `src/components/business/SettingCard.tsx` | Win11 Fluent 标准横向设置行卡片（左图标+标题+徽标+描述、右交互控件、可选底部扩展槽） | 禁止各设置页各自手写标题+描述+右侧控件的三栏卡片 DOM |
| 业务层 | `HotkeyRecorder` | `src/components/business/HotkeyRecorder.tsx` | 点击即录制全局快捷键（规范化 `Ctrl+Alt+Shift+Win+<Key>`、`Esc` 取消、一键清空）与红框冲突气泡展示 | 禁止使用普通文本输入框手填快捷键或忽略冲突状态提示 |
| 业务层 | `ColorSwatchPicker` | `src/components/business/ColorSwatchPicker.tsx` | Win11 8 色预设色块、`#RRGGBB` 实时校验输入框、颜色预览点与色板 Popover | 禁止各页手写零散颜色按钮或 `<input type="color">` 裸控件 |
| 业务层 | `ToolbarPreviewMock` | `src/components/business/ToolbarPreviewMock.tsx` | 顶边悬浮工具栏实时窗口模拟器（双触发模式+三主题预览）与 `@dnd-kit/sortable` + `NonBlockingPointerSensor`（消除拖拽松手后 50ms `document` 捕获吞击）拖拽/上下移/显隐编辑器 | 禁止在页面中复制工具栏排序逻辑或脱离 `@dnd-kit` 手写拖拽 |
| 业务层 | `RunningAppPicker` | `src/components/business/RunningAppPicker.tsx` | 运行中桌面应用搜索、真实 32×32 图标展示、列表刷新与一键加入黑白名单选择器 | 禁止业务页手动拼接 `RunningAppInfo` 列表与重复去重判断 |
| 业务层 | `AdminStatusBadge` | `src/components/business/AdminStatusBadge.tsx` | 实时 UIPI 提权状态徽标（管理员/标准用户双态）与可选「立即以管理员重启」操作按钮 | 禁止各页散落手写权限状态文案与提权按钮 |
| 业务层 | `ConfirmDialog` | `src/components/business/ConfirmDialog.tsx` | 基于 `ui/dialog` + `ui/button` 的高风险/破坏性操作统一二次确认弹窗 | 禁止使用 `window.confirm` 或各页重复拼装确认弹窗 DOM |
| 业务层 | `SettingsSidebar` | `src/components/business/SettingsSidebar.tsx` | Win11 Fluent 云母左侧八大导航壳（实时同步状态、热键冲突角标、受管窗口/PiP/置顶指标摘要、UIPI 权限与便携模式徽标） | 禁止在 `App.tsx` 或页面内手写重复侧边栏导航 DOM |

---

## 三、 唯一 Tauri IPC 通信与“所调即所得”防抖契约（`FE001` & `ARCH001` 守护）

1. **唯一 IPC 传输入口（`src/lib/ipc/`）**：
   * 全前端仅允许 `src/lib/ipc/` 导入 `@tauri-apps/api/*`（`invoke`、`listen`）与相关窗口插件；
   * **严禁**在 `src/pages/`、`src/components/`、`src/hooks/`、`src/stores/` 中直接导入 `@tauri-apps/api` 或裸调 `fetch` / `WebSocket`（由 `ARCH001` 与 `FE001` 双重静态拦截）；
   * `src/lib/ipc/` 负责强类型命令封装（如 `getConfig()`、`patchConfig(patch)`、`getRuntimeStatus()`、`requestAdminRestart()`、`resetAllWindows()`）并将后端错误统一解包为含可读中文 `message` 与 `traceId` 的 `IpcError`。
2. **零保存按钮 · 50ms 实时联动纪律**：
   * 设置中心不设传统的“保存/应用”阻塞按钮；
   * 滑块、取色器与开关变更时：Zustand Store **0ms 乐观更新本地 UI 状态**（确保拖动绝对丝滑不跳帧），底层经 **50ms 防抖** 调用 `patchConfig` 实时驱动桌面窗口边框/透明度变化（Rust 端另行负责 300ms 合并原子落盘）。

---

## 四、 交互防呆与异常处理底线

1. **可读报错、悬浮自动消失 Toast 与日志收口（`LOG001` 守护）**：
   * 当热键注册冲突（已被系统或其他软件占用）、管理员提权被用户在 UAC 弹窗取消、自启降级/失败或配置文件导入校验失败时，必须以清晰气泡/Toast 告知具体原因与处理建议；Toast 统一位于右上角 `fixed` 悬浮不占位层（`success`/`info` `3200ms` 自动关闭、`warning` `5500ms` 自动关闭、`error` 保留手动关闭），切页时 `<main>` 滚动条必须归零；
   * 前端诊断日志统一走 `src/lib/logger.ts`，**严禁**在业务组件与 Store 中遗留 `console.log`。
2. **高风险操作二次确认**：
   * “一键重置全部配置为默认值”、“清空已保存的单应用规则”等破坏性操作，必须经统一的 `ConfirmDialog` 说明影响范围并二次确认；“点击即录制快捷键”须支持按 `Esc` 取消录制、一键清空绑定，并实时标红冲突热键。

---

## 五、 界面视觉与交互原型隔离（`design-demos/`，`DOC001` & `FE003` 守护）

* 设置中心多风格对比、复杂模拟预览框（如顶部悬浮条交互模拟器）的静态 HTML/CSS 探索稿，必须放在仓库根目录 [design-demos](<../design-demos/README.md>) 下（如 `design-demos/settings-fluent-mica/`）；
* Vite 开发态已挂载 `scripts/vite-design-demos-plugin.mjs`，可通过 `http://127.0.0.1:5173/demo` 直接预览；严禁将 `.html` 原型放进 `docs/`，正式源码 `src/` 严禁 `import` `design-demos/`。
