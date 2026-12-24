# LumaPane 护眼滤镜与聚光灯专注模式技术设计方案（淘汰三层毛玻璃）

- **日期**：2026-12-24
- **状态**：已完成实现并归档（参见 [实施计划](<../plans/completed/2026-12-24-filters-and-focus-plan.md>) · [交付验收报告](<../plans/reports/2026-12-24-filters-and-focus-report.md>)）
- **关联原型**：[design-demos/filter-alternatives/index.html](<../../design-demos/filter-alternatives/index.html>) · [原型说明](<../../design-demos/filter-alternatives/README.md>)
- **关联规范**：[项目目标与全量功能规划](<../product-spec.md>) · [总体架构规划](<../architecture.md>) · [工程规范与静态门禁](<../../.agent/engineering.md>) · [代码与唯一入口地图](<../../.agent/code-map.md>)

---

## 一、 背景与核心决策

### 1.1 废除旧版“三层语义分割毛玻璃”的根因
原 `FilterKind::Glass`（原 `crates/lumapane-overlay/src/shaders/semantic_glass.hlsl`，现已全量删除 + [filter_overlay.rs](<../../crates/lumapane-overlay/src/filter_overlay.rs>)）存在四项结构性缺陷，决定**全量删除、零残留替换**：
1. **10fps 降级与重影**：为隐藏原窗白底而将宿主不透明度强压至 `GLASS_HOST_BACKDROP_ALPHA = 26`（约 10%），导致 WGC 无法直采原画面而被迫退化为 `100ms` 节流的 GDI `PrintWindow` 截屏回传，滚动与动画明显掉帧且产生重影。
2. **模糊失真与滑块失效**：着色器仅能采样目标窗自身纹理，模糊半径滑块只涂抹了自身纯色块；真正的窗后模糊依赖 `DWMSBT_TRANSIENTWINDOW` 系统开关，滑块无法调节真实模糊强度。
3. **语义分割破碎**：饱和度（`sat`）将彩色按钮/语法高亮误判为图片，将灰度图误判为背景；$3\times 3$ Sobel 梯度将抗锯齿字边、阴影和细边框抽成破碎线框。
4. **实用价值低**：在现代多彩 UI 下既不好看又干扰阅读，远不如“均匀半透 + 悬停恢复不透明”实用。

### 1.2 新架构核心原则：正交双层 + 色彩管线可多选叠加（Filters + Focus）
基于交互原型与体验对齐结论，将原“暗黑与毛玻璃”升级为**正交双层架构**，其中 **Shader 色彩/亮度组支持同窗任意多选叠加**（例如“智能暗黑 + 纸感暖色”变成黑底暖字夜读、“纸感 + 墨水屏灰度”变成暖黄电子纸、“暗黑 + 降亮”进一步抑制刺眼度），同时全都可以与聚光灯专注遮罩任意叠加：

| 层级 / 组别 | 职责 | 叠加与互斥规则 | 核心渲染管线 |
| --- | --- | --- | --- |
| **Layer 1A · Shader 色彩滤镜组**<br>（`SmartDark` / `Monochrome` / `PaperTint` / `Dimmer`） | 改变目标窗口的明暗反色、去色灰度、暖纸色调与白点亮度 | **组内 4 项可任意多选同时开启**；仅与 Layer 1B `Acrylic` 互斥 | WGC 60fps 零拷贝 → D3D11 单 Pass 复合 HLSL 着色器（`window_effects.hlsl`） |
| **Layer 1B · 真·亚克力半透**<br>（`Acrylic`） | 整窗均匀半透 + 模糊窗后桌面内容 | 内置 `霜白 / 极光微蓝 / 深空烟灰 / 暖纸琥珀` 4 种基调；**与 Layer 1A 互斥**（保 60fps 零降级） | 宿主均匀半透 + 紧贴正后方 `LumaPane.AcrylicBackdrop` 系统背板 |
| **Layer 2 · 聚光灯专注遮罩**<br>（`Focus Spotlight`） | 压暗非关注区域、引导视觉焦点 | **可与 Layer 1A 或 Layer 1B 任意叠加**；支持 **单窗 / 全桌面** 双范围 | Direct2D + `UpdateLayeredWindow` 共享遮罩底层（零 WGC 截屏、零修改外部 `HWND`） |

---

## 二、 Layer 1：可叠加窗口色彩管线与双层真·亚克力设计

### 2.1 滤镜状态模型（`WindowShaderEffects` & `WindowFilterMode`）
在 `lumapane-core` / `lumapane-win32` 中废除 `FilterKind::{Dark, Glass}` 二元枚举，统一升级为支持多选叠加的 `WindowShaderEffects` 与互斥的 `Acrylic`：

```rust
/// 可在同一窗口上任意同时开启的 4 个 60fps GPU 着色器效果开关。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct WindowShaderEffects {
    /// 智能暗黑（保留图片原色 + 16x16 原生深色自动豁免）
    pub smart_dark: bool,
    /// 墨水屏灰度专注（去色降干扰 + 锐利对比度微调）
    pub monochrome: bool,
    /// 护眼纸感阅读（Kindle 暖纸 / 豆沙微柔 / 深夜琥珀）
    pub paper_tint: bool,
    /// 单窗降亮度（抑制高白与整体眩光）
    pub dimmer: bool,
}

/// 单窗口实际生效的 Layer 1 视觉滤镜模式（Shader 复合组与 Acrylic 互斥）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WindowFilterState {
    Shader(WindowShaderEffects),
    Acrylic,
}

/// 工具栏/热键触发单个开关时的动作目标。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum WindowFilterToggleKind {
    SmartDark,
    Monochrome,
    PaperTint,
    Dimmer,
    Acrylic,
}
```

> **仲裁规则**：开启任意 `Shader` 开关时自动关闭该窗的 `Acrylic`；开启 `Acrylic` 时自动清空该窗的 4 个 `Shader` 开关，保证任何时刻绝不出现“半透明宿主再走 WGC 截屏 Shader”的 10fps 退化路径。

### 2.2 渲染双路径：单次 Draw Call 多效叠加 + 双层三明治亚克力

#### 路径 A：可叠加 GPU 着色器管线（`WindowShaderEffects`）
- **零宿主样式修改**：无论同时开启 1 项还是 4 项效果，**绝不修改目标窗口的 `WS_EX_LAYERED` 或 `Alpha`**，始终走 WGC 60fps 显存零拷贝管线（仅 WGC 不可用时才按原设计降级 `PrintWindow`）。
- **单 Pass 复合着色器（`crates/lumapane-overlay/src/shaders/`）**：
  - 删除 `semantic_glass.hlsl`；
  - 将原 `smart_dark.hlsl` 与新效果统一收口为单 Pass 复合着色器 **`window_effects.hlsl`**（亦保留 `16x16` 原生深色探针采样入口，当 `smart_dark == true` 且开启自动豁免时每 1s 检测一次底层原图平均亮度）：
  - 在像素着色器中按**固定视觉最自然顺序**串行执行启用阶段，**4 项全开仍只有 1 次 Draw Call**：
    1. **`SmartDark`（阶段 1，若启用且未豁免）**：识别并保护高饱和彩色照片/图表原色，对低饱和亮底 UI 与文字执行舒适深灰阶反转；
    2. **`Monochrome`（阶段 2，若启用）**：按感知亮度 `luma = dot(rgb, float3(0.2126, 0.7152, 0.0722))` 去色，并做 S 型对比度微调（若前序已开 `SmartDark`，则自然得到**深黑底灰阶电子纸**效果）；
    3. **`PaperTint`（阶段 3，若启用）**：
       - 若未开 `SmartDark`：将刺眼纯白柔和映射为暖纸基色 `(R, G, B)` 并按 `paper_soft_contrast` 收敛过强反差（若已开 `Monochrome`，即形成 **Kindle 暖黄电子纸**）；
       - 若已开 `SmartDark`：对亮字与中灰阶施加温和暖琥珀色调而**不压黑背景**，形成低蓝光**黑底暖黄字夜读模式**；
    4. **`Dimmer`（阶段 4，若启用）**：按 `1.0 - dimmer_level * 0.68` 对最终输出做柔和降亮（对暗部做 gamma 保护防止文字糊死），对以上任何单效或组合都生效。
- **不透明输出**：`window_effects.hlsl` 输出 `A = 1.0`（或与源纹理一致的不透明帧），完全覆盖目标窗客户区且携带 `WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WDA_EXCLUDEFROMCAPTURE`，零重影、零卡顿。

#### 路径 B：真·亚克力半透（`Acrylic` —— 双层三明治架构）
为避免在 Windows 上重蹈“截屏抓半透宿主死循环”的覆辙，**`Acrylic` 不走 WGC/Shader 截屏管线**，而采用原生 **双层三明治**：
1. **宿主层（目标窗口本身）**：经 `WindowStateRegistry` 将目标窗口统一设置为平滑半透明（默认 `78%`，可调区间 `35%..=95%`）。原窗口 100% 保持原生 60fps 交互、文字渲染与输入响应。
2. **背板层（`LumaPane.AcrylicBackdrop`）**：
   - 在 `crates/lumapane-overlay/` 新增轻量原生窗管理器 `AcrylicBackdropManager`；
   - 为每个启用 `Acrylic` 的目标窗创建一个自有 `LumaPane.AcrylicBackdrop` 分层窗（`WS_POPUP | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE`），覆盖目标窗 `DWMWA_EXTENDED_FRAME_BOUNDS`（适配 Win11 圆角 `DWMWCP_ROUND`）；
   - 通过 `DwmSetWindowAttribute(DWMWA_SYSTEMBACKDROP_TYPE = DWMSBT_TRANSIENTWINDOW)`（Win11）或 `DwmEnableBlurBehindWindow`（兼容回退）由系统 DWM 实时模糊**目标窗背后的桌面与底层窗口**，并支持 4 种内置基调（**霜白 / 极光微蓝 / 深空烟灰 / 暖纸琥珀**）绘制低饱和度底色 Tint（补偿无法与 Shader 叠加时的暗色/暖色磨砂需求）；
   - **Z 序精密排列（复用 `border.rs` 紧贴后方模式）**：严格保持在目标窗**正后方**；若目标窗同时开启了置顶高亮外框（`TopmostBorder`），强制维持 `Target -> AcrylicBackdrop -> TopmostBorder`（`Border` 在更外圈不遮挡内容，且均不拦截目标窗右键菜单）。
   - **透明与边界说明（P2 诚实披露）**：当目标窗失焦且 Windows DWM 系统策略主动淡化非活动窗亚克力纹理时，目标窗自身仍保持干净均匀的半透明，不会退化为旧版破碎线框。

### 2.3 `Acrylic` 与原有 `Opacity` 的 P0 安全协同（`SAFETY001~002`）
- `WindowStateRegistry` 必须保持 `OriginalWindowStyle` 与 `OriginalWindowSnapshot`（`lumapane-core/src/ledger.rs`）100% 字段对称，**绝不引入破坏 `SAFETY001` 的未同步样式字段**。
- **透明度仲裁原则**：
  - 在 `ManagedWindowEntry` 新增 `shader_effects: WindowShaderEffects` 与 `acrylic_mode: bool`（替代原 `dark_mode` / `glass_mode`）；
  - 当开启 `Acrylic` 时，仅当用户尚未显式启用自定义 `Opacity`（`!entry.opacity_enabled`）或需要临时覆盖时，通过 `WindowStateRegistry` 统一记录并设置目标窗 Alpha，并标记 `acrylic_host_alpha_applied: bool`（与原 `applied_glass_host_hide` 同理，但**全部状态收口在 `WindowStateRegistry` 单一真相源内**）；
  - 当关闭 `Acrylic`、切换启用任一 `WindowShaderEffects`、执行 `restore_all_windows` 或崩溃重启对账 `recovery_ledger.json` 时，若 `opacity_enabled == false`，立即恢复至 `original.initial_alpha` 与 `original.had_layered`。

---

## 三、 Layer 2：聚光灯专注遮罩架构（共享底层 + 双适配层）

按“底层抽象封装 + 桌面/窗口分别适配”原则，在 `crates/lumapane-overlay/src/spotlight/` 下拆分为三层，**零 WGC 截屏依赖、零修改外部窗口样式**：

```text
                ┌────────────────────────────────────────────┐
                │            OverlayManager (STA)            │
                └──────────┬──────────────────────┬──────────┘
                           │                      │
          ┌────────────────▼────────┐   ┌─────────▼──────────────────┐
          │ WindowSpotlightAdapter  │   │  DesktopSpotlightAdapter   │
          │ 绑定目标 HWND / 追随移动  │   │ 绑定屏幕边界 / 前台事件 / 全局 │
          └────────────────┬────────┘   └─────────┬──────────────────┘
                           └──────────┬───────────┘
                                      ▼
                ┌────────────────────────────────────────────┐
                │   SpotlightMaskRenderer (共享渲染与几何底层)  │
                │  · SpotlightSurfacePool (按物理显示器分片)   │
                │  · Direct2D 径向/线性/几何排他挖空 + 激光圈   │
                │  · LayeredSurfaceWindow (完全穿透/零焦点)   │
                └────────────────────────────────────────────┘
```

### 3.1 共享底层：`SpotlightMaskRenderer` & `SpotlightSurfacePool`

1. **按显示器分片池（`SpotlightSurfacePool`）而非跨屏单张巨型 DIB**：
   - 在多屏异构 DPI 环境下（如 4K 150% + 1080p 100%），为每个需要覆盖的物理显示器 (`HMONITOR`) 按需分配一个 `LumaPane.Spotlight` 分层窗（`LayeredWindowOptions { class_suffix: "Spotlight", click_through: true, topmost: true, exclude_from_capture: false }`）；
   - 每个分层窗仅占用对应显示器的物理像素大小，避免超大跨屏 DIB 引发内存暴涨与 DPI 拉伸锯齿。
2. **统一遮罩几何原语（`SpotlightRenderSpec`）**：
   - `canvas_rect: RectI32`（需覆盖的屏幕绝对区域，单窗模式下即目标窗口区域，全桌面模式下为显示器工作区/全屏边界）；
   - `dim_opacity: f32`（压暗浓度 `0.20..=0.88`）；
   - `shape: SpotlightMaskGeometry`：
     - **`Circle { center_screen: PointI32, radius_px: u32, feather_px: u32, laser_ring: bool, pulse_progress: Option<f32> }`**
       - 使用 Direct2D `ID2D1RadialGradientBrush`（中心透明 `alpha = 0` → `radius - feather` 保持 `0` → `radius` 平滑过渡至 `dim_opacity`，外部用 `FillRectangle` 填充并剔除或径向遮罩合成，确保圆内 100% 透明透出）；
       - 可选绘制 2px 演示激光描边圈（`laser_ring`）及快捷键触发的 `750ms` 脉冲扩张涟漪动画（`pulse_progress`）。
     - **`ReadingRuler { center_y_screen: i32, band_height_px: u32, feather_px: u32 }`**
       - 使用 Direct2D `ID2D1LinearGradientBrush` 绘制垂直渐变（上暗 → 羽化 → 透光阅读带 → 羽化 → 下暗），并在上下边界绘制 1px 微弱提示引导线。
     - **`RectCutout { cutout_rects_screen: Vec<RectI32>, corner_radius_px: f32 }`**
       - 使用 Direct2D `ID2D1PathGeometry` + `CombineWithGeometry(..., D2D1_COMBINE_MODE_EXCLUDE)` 将整块画布挖空一个或多个窗口矩形（支持 Win11 圆角匹配），仅绘制遮罩外部压暗区。
3. **脏区域与零重绘缓存**：
   - 静帧模式（如仅 `RectCutout` 且窗口未移动、或非光标所在屏幕的全黑压暗层）通过 `RenderCacheKey` 缓存 DIB，纯窗口平移仅调用 `SetWindowPos`，不触发 Direct2D 重绘；
   - `Circle` / `ReadingRuler` 仅在光标坐标变化（`cursor != prev_cursor`）或脉冲动画播放期间重绘**光标所在的那一块 Surface**。

### 3.2 上层双适配层（Adapters）

| 维度 | `WindowSpotlightAdapter`（单窗口适配） | `DesktopSpotlightAdapter`（全桌面适配） |
| --- | --- | --- |
| **绑定目标** | 特定 `target_hwnd`（可跟随窗口移动、缩放、最小化、关闭自动清理） | 全局桌面（单实例开关，覆盖所有可见显示器，支持全屏/多屏） |
| **`Circle` / `ReadingRuler` 行为** | `canvas_rect = target visible_bounds`；Z 序紧贴目标窗**正上方**；鼠标移出目标窗时可配置为保持最后停留位置或暂停遮罩 | `canvas_rect = monitor_rect`（逐屏）；Z 序置于所有普通窗与置顶应用窗上方（**严格低于** `LumaPane.HoverToolbar` 与设置窗） |
| **`WindowCutout`（压暗周边）** | 挖空 `target_hwnd` 的 `visible_bounds`；`canvas = 所在显示器（或全桌面）`；**Z 序放在 `target_hwnd` 正下方**，使目标窗本身 100% 原生清晰 | 挖空当前用户锁定或前台活动窗；同样置于亮区窗口正下方 |
| **`AutoDimInactive`（自动压暗非活动窗）** | —（本质属于桌面级行为，在设置中自动归入全桌面适配） | 监听 `WinEventHook` 的 `EVENT_SYSTEM_FOREGROUND` 与窗口移动事件：始终挖空**当前合法前台窗口**（同时跳过并放亮 LumaPane 自有浮层/PiP 小窗），Z 序紧贴前台窗正下方；焦点切换时立即平滑切换亮区 |
| **光标采样策略（严守 `ARCH001`）** | **零 `WH_MOUSE_LL`**：仅当存在活跃的 `Circle` 或 `ReadingRuler` 时，由内核 STA 消息泵启用 `16ms` 轻量 `GetCursorPos` 轮询；关闭或纯 `RectCutout` 时降为 0 轮询 | 同左；全屏游戏/视频免打扰（`pause_in_fullscreen`）触发时自动临时隐去桌面聚光灯，防干扰全屏体验 |

---

## 四、 配置 Schema、IPC 契约与热键体系变更

### 4.1 `AppConfig`（`crates/lumapane-core/src/config.rs`）

1. **工具栏按钮 `ToolbarButtonId`**：
   - 将原 `Glass` 替换为 **`Spotlight`**（聚光灯专注），并保留 `Dark` 作为**视觉滤镜入口**（或点击 `Dark` 展开快捷子面板切换 `智能暗黑 / 护眼纸感 / 墨水屏 / 降亮 / 真·亚克力`）：
     `ToolbarButtonId = { Pip, Dark, Topmost, Anchor, Spotlight, Opacity }`。
   - **向后兼容反序列化**：为旧版 `config.json` 提供 `#[serde(alias = "glass")]` 或在反序列化后规范化：若读取到旧 `"glass"` 按钮项，自动转为 `Spotlight`（避免已有用户配置文件解析失败或按钮顺序丢失）。

2. **滤镜配置 `FiltersConfig`（全量替换旧 `glass_*` 字段）**：
   ```rust
   pub enum PaperPreset { Kindle, Sage, Amber }
   pub enum AcrylicTone { FrostedLight, AuroraBlue, FrostedDark, WarmAmber }

   pub struct FiltersConfig {
       /// 工具栏快捷“滤镜”开关默认组合（支持多选叠加，默认仅开启 SmartDark）
       pub quick_shader_preset: WindowShaderEffects,
       pub dark_auto_exempt_native_dark: bool,
       pub dark_smart_preserve_images: bool,
       // PaperTint
       pub paper_preset: PaperPreset,
       pub paper_warmth: u8,         // 0..=100 (default 40)
       pub paper_dim_white: u8,      // 0..=50  (default 16)
       pub paper_soft_contrast: u8,  // 0..=40  (default 10)
       // Monochrome (E-Ink)
       pub eink_contrast: u8,        // 90..=140 (default 112)
       // Dimmer
       pub dimmer_level: u8,         // 5..=65  (default 32)
       // True Acrylic
       pub acrylic_tone: AcrylicTone,
       pub acrylic_opacity_percent: u8, // 35..=95 (default 78)
   }
   ```

3. **新增聚光灯配置 `SpotlightConfig`（纳入 `AppConfig` 顶层字段 `spotlight`）**：
   ```rust
   pub enum SpotlightScope { Window, Desktop }
   pub enum SpotlightShape { Circle, ReadingRuler, WindowCutout, AutoDimInactive }

   pub struct SpotlightConfig {
       pub default_scope: SpotlightScope,    // 默认 Window
       pub default_shape: SpotlightShape,    // 默认 Circle
       pub dim_opacity_percent: u8,          // 20..=88 (default 60)
       pub circle_radius_px: u32,            // 60..=320 (default 150)
       pub feather_px: u32,                  // 8..=140 (default 48)
       pub band_height_px: u32,              // 50..=240 (default 110)
       pub laser_ring_enabled: bool,         // default true
       pub auto_dim_inactive_enabled: bool,  // 全局开关：后台是否常驻自动压暗非活动窗口
   }
   ```

4. **应用记忆规则 `SavedAppProfile`**：
   - 将原 `dark_mode: Option<bool>` + `glass_mode: Option<bool>` 升级为：`shader_effects: WindowShaderEffects` + `acrylic_mode: Option<bool>` + `spotlight_enabled: Option<bool>`（同时允许规则中保留单窗独立多选，仅 `acrylic_mode` 与 `shader_effects` 互斥）；
   - `AppRulesPage` 的“一键捕获当前窗口状态”同步捕获当前窗口的多选 `shader_effects`、`acrylic_mode` 与 `spotlight_enabled`。

### 4.2 动作协议与热键映射（`protocol.rs` & `hotkey.rs`）
- **`WindowAction` / `ForegroundAction`**：
  - 移除 `ToggleGlass` / `SetGlass(bool)`；
  - 扩展为：`ToggleWindowFilter(WindowFilterToggleKind)`、`SetWindowFilter(WindowFilterToggleKind, bool)`、`SetWindowShaderEffects(WindowShaderEffects)`、`ToggleSpotlight`、`SetSpotlight(bool)`；
  - 同步新增桌面级动作（可通过 `BatchMacroAction` 或独立 `DesktopAction` 下发）：`ToggleDesktopSpotlight`、`TriggerSpotlightPulse`、`ToggleAutoDimInactive`。
- **`HotkeyAction`（全量替换 `ToggleGlass`）**：
  - 原 `toggleGlass`（`Alt+G`）替换为 **`togglePaper`**（切换护眼纸感阅读，`Alt+G`），同时保留 `toggleDark`（`Alt+W`），两者可按键各自独立叠加开关；并增补 **`toggleSpotlight`**（单窗聚光灯，默认可设或由用户绑定）、**`toggleDesktopSpotlight`**（全局桌面聚光灯，如 `Alt+Shift+G`）与 **`triggerSpotlightPulse`**（演示脉冲定位，默认空/可自由录制）。
- **`OverlayConfigMutation`**：
  - 移除 `SetGlassBlurRadius(f32)`；
  - 新增工具栏子面板反向回写通道：`SetSpotlightCircleRadius(u32)`、`SetPaperWarmth(u8)`、`SetAcrylicOpacity(u8)`，彻底复用已有无弹回 Override 同步机制。

### 4.3 顶部悬浮工具栏与设置中心 UI 重构
1. **顶部悬浮工具栏（`crates/lumapane-overlay/src/toolbar.rs`）**：
   - 保留 6 键紧凑布局，把原 `Glass` 图标换为 **`聚光灯（Spotlight）`**；
   - 点击 **`滤镜（原 Dark）`** 按钮子面板：采用**多选开关组**展示 `智能暗黑 / 墨水屏灰度 / 护眼纸感 / 单窗降亮`（支持同时点亮任意多个组合！），下方单独一栏 **`真·亚克力半透`** 切换开关（开启时自动置灰/互斥上面 4 个 Shader 开关）；
   - 点击 **`聚光灯（Spotlight）`** 子面板：直接支持切换 `单窗 / 全桌面`、`圆形 / 阅读尺 / 压暗周边`，并带滑块实时调**圆形半径（60–320 px）**与**压暗浓度**（实时回写 `AppConfig`）。
2. **设置中心（`src/pages/DarkGlassPage.tsx` → 升级为 `FiltersFocusPage.tsx`）**：
   - 侧边栏导航项同步更名为「护眼与专注 / Filters & Focus」（`nav-filters-focus`）；
   - 页面分为四大分组：
     1. **Direct3D 11 硬件加速诊断卡**（保留，反映 60fps WGC + 复合着色器状态）；
     2. **Shader 复合色彩滤镜（Layer 1A · 支持多选叠加）**：Smart Dark、Monochrome、Paper（预设与三滑块）、Dimmer 参数及默认快捷组合；
     3. **真·亚克力半透（Layer 1B · 独立双层背板）**：4 种基调（含暖纸琥珀）与透光度滑块（显式说明与着色器组互斥）；
     4. **聚光灯专注模式（Layer 2 · 可与上面任意叠加）**：单窗/全桌面默认适配范围、形状选择（圆形 / 阅读标尺 / 压暗周边 / 自动压暗非活动窗）、圆形半径/羽化/阅读带高度滑块、演示激光描边圈开关。
   - **双语（`zh-CN` / `en-US`）**：同步在 `src/lib/i18n-dictionaries.ts` 全量替换旧 `glass` 文案，无遗留硬编码。

---

## 五、 全仓清零与安全门禁核查表

实施完成后，仓库内**必须满足以下清零与不变量**：

1. **旧版毛玻璃代码 0 残留**：
   - 删除 `crates/lumapane-overlay/src/shaders/semantic_glass.hlsl`；
   - 全仓搜索 `semantic_glass`、`GLASS_HOST_BACKDROP_ALPHA`、`FilterKind::Glass`、`glass_mode`、`ToggleGlass`、`DarkGlassPage` 命中数均为 `0`；
   - 同步更新 `.agent/code-map.md`、`docs/product-spec.md`、`docs/architecture.md`。
2. **静态门禁全绿（`pnpm check`）**：
   - `ARCH001`：`LumaPane.AcrylicBackdrop`、`LumaPane.Spotlight` 严格仅操作自身自有 `HWND`，外部窗透明度仅经 `WindowStateRegistry`；
   - `ARCH002`：`lumapane-core` 保持零 Win32/Tauri 依赖，`lumapane-win32` / `lumapane-overlay` 零依赖 `tauri`；
   - `SAFETY001` / `SAFETY002`：`OriginalWindowStyle` 与 `OriginalWindowSnapshot` 保持 100% 字段对称，`recovery_ledger.json` 先写后改；
   - `LOG001` / `COMMENT001` / `FE001~003` 全过；禁止在 `16ms` 聚光灯光标轮询或 `D2D` 绘制热路径打 `info` 日志。
3. **跨轨自动化与真机验证范围**：
   - **Rust 单元/离屏渲染测试**：`lumapane-core` 配置兼容与夹紧测试；`lumapane-win32` `Acrylic` + `Opacity` 恢复账本对账测试；`lumapane-overlay` `window_tint.hlsl` 离屏像素断言、`AcrylicBackdrop` Z 序断言、`Spotlight` 圆形/标尺/矩形挖空像素与 `100` 轮创建销毁零 USER/GDI 句柄增长测试；
   - **原生真机桌面 E2E（`crates/lumapane-e2e`）**：在 `lumapane_test_target.exe` 实测 `PaperTint` 暖纸像素变化、`Acrylic` 半透均匀且下方按钮交互无阻、单窗/全桌面 `Spotlight` 点击穿透与零前景焦点窃取；
   - **前端与浏览器测试**：`vitest`、`tsc --noEmit`、`tests/browser` 全页交互及双语切换回归。

---

## 六、 建议分期实施节奏（供后续拆分 Active Plan）

| 阶段 | 核心交付内容 | 独立可验收出口 |
| --- | --- | --- |
| **Phase A：清零底座与核心契约升级** | 全量删除 `Glass` 相关枚举/配置/Shader；落地 `WindowFilterKind`、`SpotlightConfig`、`HotkeyAction` 更新及旧 `config.json` 兼容迁移动作 | `cargo test -p lumapane-core -p lumapane-win32` 与 `pnpm check` 全绿 |
| **Phase B：Layer 1 复合着色器与双层亚克力** | 实现 `window_effects.hlsl`（`SmartDark + Monochrome + PaperTint + Dimmer` 单 Pass 自由叠加）60fps GPU 通道 + `AcrylicBackdropManager` 双层三明治亚克力 | `cargo test -p lumapane-overlay` 组合像素断言与 Z 序/句柄零泄漏全绿 |
| **Phase C：Layer 2 聚光灯底层与双适配** | 实现 `SpotlightMaskRenderer` + `SpotlightSurfacePool` + `WindowSpotlightAdapter` + `DesktopSpotlightAdapter`（含圆形/标尺/挖空/自动压暗非活动窗/激光圈脉冲） | 原生桌面 E2E 多轮点击穿透、焦点切换与跨屏适配实测通过 |
| **Phase D：工具栏子面板、设置中心与全量文档同步** | 更新 `toolbar.rs`、`FiltersFocusPage.tsx`、`AppRulesPage.tsx`、`HotkeysMacrosPage.tsx`、`i18n-dictionaries.ts` 及 `.agent/*` / `docs/*` | `pnpm check` + `vitest` + `pnpm test:browser` + `lumapane-e2e` 全绿 |
