# LumaPane 代码与唯一入口地图

用于快速定位各端目录、唯一真相入口与唯一写边界。**新增模块、Crate 或公共能力前必须先查本表，严禁另建平行目录或平行实现；目录与核心入口随代码落地或变更时，必须在同次交付内实时同步更新本文件。**

> **当前状态说明（基础脚手架与规范基线已就绪）**：
> - **已落地**：AI 协作工程规范体系（`AGENTS.md`、`.agent/`、`scripts/`、`.githooks/`）、原型沙箱（`design-demos/`）、总体与阶段技术设计文档（`docs/`）、5-Crate Rust Cargo Workspace 骨架（`Cargo.toml`、`crates/*`、`src-tauri/`）以及 React 19 + TypeScript + Vite + Tailwind CSS v4 设置中心前端骨架（`src/`）。
> - **后续按计划填充业务实现**：各 Crate 与设置中心页面的核心业务逻辑将按实施计划逐阶段落地，下方列出已锁定的目录与唯一职责边界。

---

## 一、 顶层目录与多端边界

| 路径 | 职责 | 边界约束 |
| --- | --- | --- |
| `crates/lumapane-core/` *(骨架已建)* | 纯业务核心模型：JSON 配置 Schema、原子读写、命令/事件枚举、热键解析与应用规则匹配 | **零宿主/零平台耦合（`ARCH002`）**：严禁依赖 `tauri`、`windows`、`wry`、`tao`，支持纯内存秒级单测 |
| `crates/lumapane-win32/` *(骨架已建)* | Win32 系统内核：独立消息泵、`SetWinEventHook`、DWM 窗口探测、`WindowStateRegistry`、恢复账本与 UAC/自启管理 | **严禁反向依赖 `tauri`（`ARCH002`）**；全仓操作外部 `HWND` 样式的唯一权威模块 |
| `crates/lumapane-overlay/` *(骨架已建)* | 原生高频浮层：Direct2D + `UpdateLayeredWindow`（置顶边框、工具栏、锚点）及 D3D11 + DirectComposition 滤镜层 | **严禁反向依赖 `tauri`（`ARCH002`）**；所有浮层强制 `WS_EX_NOACTIVATE \| WS_EX_TOOLWINDOW` |
| `crates/lumapane-e2e/` *(骨架已建)* | 真实 Windows 桌面与系统应用点击 E2E 测试套件（含受控 Win32 测试靶机进程与真实窗口/点击/像素/崩溃恢复验证） | 隔离使用临时数据目录 `.tmp/e2e/`，测试收尾必须 100% 清理靶机窗口与进程 |
| `src-tauri/` *(骨架已建)* | Tauri v2 宿主壳：单实例锁、系统托盘、`global-hotkey` 桥接、按需创建与 `destroy()` 设置窗、IPC 命令路由 | 默认启动 `windows: []` 零 WebView2 常驻；关闭设置窗拦截进程退出并彻底销毁 WebView2 |
| `src/` *(骨架已建)* | React 19 + TypeScript + Tailwind CSS v4 + `shadcn/ui` + Zustand 设置中心前端 | 严格执行 `ui -> business -> pages` 单向依赖与 `src/lib/ipc/` 唯一通信出口 |
| `tests/browser/` | 设置中心真实浏览器 / WebView2 CDP 连点测试框架（唯一入口 `node tests/browser/cli.mjs`） | 严禁在目录外引入 Playwright 或硬编码截图路径（`BROWSER001/002`），产物隔离在 `.tmp/browser/` |
| `design-demos/` | 界面视觉方向探索、排版对比与静态/独立 HTML 交互原型沙箱 | 严禁被 `src/` 导入（`FE003`）；严禁将 `.html` 原型放进 `docs/`（`DOC001`） |
| `configs/` | 根目录环境变量模板（`configs/.env.example`） | 真实 `.env` 仅置于仓库根目录且不入 Git（`ENV001`） |
| `scripts/` | 项目静态规范门禁（`check-rules.mjs` / `rules.config.mjs`）、统一检查调度与 Vite 原型预览插件 | 统一经根目录 `pnpm check` / `pnpm check:rules` 调度 |
| `docs/` | 全量功能目标（`product-spec.md`）、架构总蓝图（`architecture.md`）、任务技术设计（`design/`）、暂缓需求池（`features/`）、实施计划与报告（`plans/`）、开发手册（`runbooks/`） | 严禁放置 `.html` 原型或可执行测试脚本（`DOC001/002`） |
| `logs/` *(运行时创建)* | Rust 常驻内核滚动运行日志目录（开发/便携调试态） | 已在 `.gitignore` 忽略，严禁各子目录散落 `.log` |

---

## 二、 核心模块与公共底座唯一归属

| 领域 / 横切能力 | 唯一权威路径 | 职责与禁止的平行写法 |
| --- | --- | --- |
| 配置模型、热键、规则、账本与协议底座 | `crates/lumapane-core/src/{config,store,error,hotkey,rules,ledger,protocol}.rs` | 唯一 `AppConfig` 定义、校验钳位、JSON Patch 与原子写盘；快捷键归一化与内部冲突分析；进程黑白名单与窗口规则匹配；`RectI32` / `RecoveryLedger` 幂等崩溃账本；跨层纯协议类型（`HwndId`、`KernelCommand`、`RuntimeStatus`、`IpcError`）；禁止各模块私自读写 `config.json` 或复制平行解析逻辑 |
| 外部窗口状态托管与崩溃恢复 | `crates/lumapane-win32/src/registry.rs` | 唯一 `WindowStateRegistry`（`OriginalWindowStyle` / `ManagedWindowEntry` 首次接管幂等快照、置顶与最大化自动暂停、原生 `WS_EX_LAYERED` 保护与悬停无盘插值、点击穿透 `WS_EX_LAYERED \| WS_EX_TRANSPARENT`、PiP 非 `SW_HIDE` 虚拟桌面边缘保活隐藏与 `ITaskbarList` 任务栏槽位摘除还原）及 `reconcile_crash_ledger_on_startup` `(hwnd, pid, exe_name)` 三元组崩溃对账恢复；**严禁**在其他模块裸调 `SetWindowLongPtrW` / `SetLayeredWindowAttributes` 修改外部窗口（`ARCH001`） |
| Win32 钩子与内核消息泵 | `crates/lumapane-win32/src/{hook,kernel}.rs` | 独立线程 STA COM + `GetMessageW` 消息泵（`KernelHandle` / `KernelSpawnOptions`）、`HWND_MESSAGE`（`WM_APP_WAKE`）指令唤醒窗、四段窄范围 `SetWinEventHook`（`WinEventHookGuard`）、无锁 `Arc<AppConfig>` 快照热替换、按需启停三路定时器（`40ms`/`16ms`/`50ms` 空闲全停）、进程黑白名单与 `SavedAppProfile` 窗口显现自动套用及 `OverlayController` 同线程浮层解耦端口；**严禁**全仓任何位置挂载 `WH_MOUSE_LL` / `WH_KEYBOARD_LL`（`ARCH001`） |
| Win32 错误、DPI、DWM 窗口探测与应用枚举 | `crates/lumapane-win32/src/{error,dpi,window,apps}.rs` | 统一封装 `Win32Error`（含 `UacCancelled` 与 `to_ipc_error` 中文错误包络映射）、DPI V2/显示器几何、`DWMWA_EXTENDED_FRAME_BOUNDS`、`DWMWA_CLOAKED`、`DWMWA_WINDOW_CORNER_PREFERENCE`、`DWMWA_CAPTION_BUTTON_BOUNDS`、目标窗资格过滤、全屏判定及带 RAII GDI 回收的运行中应用与 32×32 图标提取（`extract_window_or_exe_icon_data_url` PNG Base64 与 `extract_window_or_exe_icon_premultiplied_bgra32` Direct2D 预乘 BGRA 共享出口）；禁止裸用带阴影偏移的 `GetWindowRect` 画贴合浮层或在浮层模块重复编写 `SHGetFileInfoW` / `DrawIconEx` |
| 按需悬停透明度插值引擎 | `crates/lumapane-win32/src/hover_timer.rs` | 唯一 `HoverOpacityAnimator`（仅当开启 `restoreOnMouseHover` 且存在 `target_alpha < 255` 受管窗时运行 `40ms` 轻量坐标轮询，仅在过渡期运行 `16ms` 三次缓出插值，经 `WindowStateRegistry::apply_hover_interpolated_alpha` 零磁盘写更新）；**严禁**挂载全局低级键鼠输入钩子（`ARCH001`） |
| UIPI 提权交接与双策略开机自启 | `crates/lumapane-win32/src/privilege.rs` | 唯一管理员令牌探测（`is_current_process_elevated`）、单实例 UAC 提权重启握手（`StartupCliFlags` / `--elevated-relaunch --wait-pid=<pid>`、`request_uac_elevation_relaunch`、`wait_for_process_exit`）及双策略自启编排（`sync_system_autostart`：普通权限读写 `HKCU\...\Run`，管理员权限经 COM `ITaskService` 管理 `\LumaPane\Autostart` `HighestAvailable` 计划任务，零 `schtasks.exe` 弹窗）；禁止业务层散落操作自启注册表或计划任务 |
| 原生浮层生命周期与渲染 | `crates/lumapane-overlay/src/{d2d,d3d_pipeline,filter_overlay,manager,layered_hwnd,border,toolbar,anchors,pip,crop,interact}.rs`、`crates/lumapane-overlay/src/shaders/{smart_dark,semantic_glass}.hlsl` | 唯一单线程 Direct2D + DirectWrite 1:1 物理像素渲染底座（`D2dContext`、32 位顶向下预乘 BGRA `PremultipliedDibSurface` 与 `D2DERR_RECREATE_TARGET` 自愈重建）、零抢焦分层浮层窗口底座（`LayeredSurfaceWindow`：强制 `LumaPane.*` 类名前缀、`WS_EX_LAYERED \| WS_EX_TOOLWINDOW \| WS_EX_NOACTIVATE`、`WM_MOUSEACTIVATE -> MA_NOACTIVATE`、`UpdateLayeredWindow` 提交、重入安全有界输入队列及移动窗口仅 `SetWindowPos` 零像素重绘）、置顶圆角高亮边框管理器（`BorderOverlayManager`：`DWMWA_EXTENDED_FRAME_BOUNDS` 外扩零遮挡描边、Win11 圆角自适应、`BorderRenderCacheKey` 平移零重绘缓存与紧贴目标后置 Z-Order）、顶部无抢焦悬浮工具栏与二级交互子面板（`HoverToolbarOverlay`：`LumaPane.HoverToolbar` / `LumaPane.HoverToolbarSubPanel` 双模式顶边感应热区、点击穿透幽灵窗救援唤醒、`Dark/Light/Accent` 三主题矢量胶囊、无级透明度/穿透复选/PiP 快捷控制/毛玻璃模糊滑块及 `ToolbarCommand` 动作回传）、桌面悬浮窗口锚点管理器（`AnchorOverlayManager`：`LumaPane.FloatingAnchor` + `WDA_EXCLUDEFROMCAPTURE`、`16×16` Z-Order 遮挡覆盖率判定、尺寸/透明度/MRU 高亮环三维视觉分级、应用真实图标位图缓存与多窗省略号标题胶囊、左/右/最小移动距离停靠与零像素重绘拖拽、左/右/中键快捷手势与内联菜单及 OLE `IDropTarget` `300ms` 拖放悬停唤醒）、高帧率硬件画中画管理器（`PipManager` / `PipHostWindow`：`LumaPane.PipHost` + `WDA_EXCLUDEFROMCAPTURE` + Win11 `DWMWCP_ROUND`、`DwmRegisterThumbnail` 零拷贝实时合成与 `rcSource` 归一化局部裁剪、`PrintWindow` 静态冻结帧切换、委托 `WindowStateRegistry` 的非 `SW_HIDE` 原窗保活隐藏与原位恢复、四角等比例拖拽缩放、非交互悬停临时放大、`LumaPane.PipMiniBar` 六键微控栏/独立半透明/穿透顶边救援及 `ShrinkAll`/`MinimizeAllPip`/`ExitAllPip` 批量宏）、区块边缘智能吸附交互裁剪器（`CropSelectorOverlay`：`LumaPane.CropSelector` + `WDA_EXCLUDEFROMCAPTURE`、`EnumChildWindows` + 浅层 `IUIAutomation` 语义区块枚举去重排序、`HoverSnap`/`FreehandDrag`/`FineTune` 三阶段 8 控制点磁吸微调、防出界自适应翻转操作栏、委托 `WindowStateRegistry` 的二次裁剪原窗临时显影还原与 `PipManager` 归一化 `rcSource` 无缝同步）、PiP 穿透交互逆矩阵映射与智能拖拽/高倍放大镜控制器（`PipInteractController` / `MagnifierOverlay`：`inverse_map_pip_to_source` 局部裁剪与虚拟桌面边缘保活逆变换、`ChildWindowFromPointEx` 深层子控件递归解析与 `BM_CLICK`/`EM_CHARFROMPOS`+`EM_SETSEL`/`WM_MOUSEWHEEL`/键入焦点跟踪无感投递、`SmartDrag` 文本选区/I-Beam/UIA 与背景拖窗 `5dp` 阈值分类及 `LumaPane.PipMagnifier` `33ms` 节流 1:1 `PrintWindow` 边缘翻转跟随高清圆角放大镜）、WGC 显存零拷贝捕获与 D3D11 + DirectComposition 穿透滤镜管线底座（`D3d11Context` 硬件/WARP 自动回退与 `GpuAdapterInfo` 诊断、`GpuTextureSurface` 离屏纹理/CPU 上传/测试与低频亮度采样回读、`WgcWindowCaptureSession` 单窗口 `CreateFreeThreaded` 零 CPU 拷贝显存驻留帧缓存与 `IClosable::Close` 严密回收、`FilterOverlaySurface` `LumaPane.FilterOverlay` + `WS_EX_NOREDIRECTIONBITMAP` + `WDA_EXCLUDEFROMCAPTURE` + `HTTRANSPARENT` 预乘翻转交换链覆盖层）、D3D11 HLSL 实时滤镜着色器与管理器（`shaders/smart_dark.hlsl` 智能护眼暗黑反转+高饱和图像原色保留、`shaders/semantic_glass.hlsl` 三层语义分割预乘毛玻璃+防晕染双边高斯模糊、`D3dShaderProgram` `D3DCompile` `vs_5_0`/`ps_5_0` 编译诊断、`FilterOverlayManager` `16×16` 原生深色自动豁免采样、Win11 DWM Acrylic/Blur 背景协调、WGC/`PrintWindow` 无缝回退及委托 `WindowStateRegistry` 的毛玻璃宿主透明度托管）以及统一 STA 浮层总控（`OverlayManager: OverlayController`，单线程串联全部七大原生浮层子系统与 `AutoMoveCallback` 扩展钩子）；严禁直接操作外部用户窗口 `GWL_EXSTYLE` |
| Rust 结构化脱敏日志底座 | `src-tauri/src/logging.rs`（及各 Crate `tracing` 宏） | 唯一 `tracing-subscriber` + `tracing-appender` 双路初始化入口（按日滚动 `lumapane.log` + 开发态 stdout）、`LogGuard`、`redact_sensitive_text` 与 `sanitize_json_value` 敏感词掩码/长文本截断；业务源码严禁裸调 `println!` / `eprintln!` / `dbg!`（`LOG001`） |
| 前端唯一 Tauri IPC 通信层 | `src/lib/ipc/{types,mock,client,index}.ts` | 唯一允许导入 `@tauri-apps/api/*`（`invoke` / `listen`）及封装错误归一化（`LumaPaneIpcError`）的目录；`types.ts` 1:1 镜像 `lumapane-core` 契约，`mock.ts` 提供纯浏览器状态化回退与 `window.__LUMAPANE_MOCK_STATE__` 观测，`client.ts`/`index.ts` 统一收口 `ipcClient`；`pages/`、`components/`、`hooks/`、`stores/` 严禁直引 `@tauri-apps/api` 或裸调 `fetch`（`FE001` / `ARCH001`） |
| 前端结构化日志诊断入口 | `src/lib/logger.ts` | 前端唯一受控结构化日志（`createLogger`）、深层敏感字段 `[REDACTED]` 脱敏与长字符串截断（`sanitizeForLog`）及幂等全局异常捕获（`installGlobalErrorHandlers`）；业务组件严禁裸调 `console.log`（`LOG001`） |
| 前端基础无头 UI 封装层 | `src/components/ui/` | 唯一允许直接导入 `@radix-ui/*` 原语的目录（`FE002`），统一收口 `shadcn/ui` 变体、焦点态与过渡动效 |
