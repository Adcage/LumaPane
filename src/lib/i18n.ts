import * as React from 'react';

import { useConfigStore } from '@/stores/useConfigStore';

export type SupportedLocale = 'zh-CN' | 'en-US';

export function resolveLocale(language: string | null | undefined): SupportedLocale {
  if (typeof language === 'string' && language.trim().toLowerCase().startsWith('en')) {
    return 'en-US';
  }
  return 'zh-CN';
}

const ZH_CN_MESSAGES = {
  // App & Sidebar
  'app.errorTitle': '操作未完成',
  'app.toastDismiss': '关闭通知',
  'sidebar.navAria': '设置导航',
  'sidebar.subtitle': 'Windows 窗口效率中心',
  'sidebar.syncing': '同步中…',
  'sidebar.synced': '已实时同步',
  'sidebar.metricManaged': '受管窗口',
  'sidebar.metricPip': 'PiP',
  'sidebar.metricTopmost': '置顶',
  'sidebar.portableBadge': '绿色便携模式 (portable.flag)',
  'nav.general': '常规与系统',
  'nav.hoverToolbar': '顶部工具栏',
  'nav.topmostOpacity': '置顶与透明度',
  'nav.pipCrop': '画中画与裁剪',
  'nav.anchors': '悬浮锚点',
  'nav.darkGlass': '暗黑与毛玻璃',
  'nav.hotkeysMacros': '快捷键与批量宏',
  'nav.appRules': '应用规则与黑白名单',

  // AdminStatusBadge
  'admin.elevatedBadge': '管理员权限运行中（可操控全部高权限窗口）',
  'admin.standardBadge': '标准用户权限（高权限窗口受 UIPI 保护）',
  'admin.requesting': '正在请求提权...',
  'admin.restartAsAdmin': '立即以管理员重启',

  // GeneralPage
  'general.title': '常规与系统',
  'general.subtitle': '管理开机静默自启、管理员 UIPI 权限、全屏免打扰与窗口应急恢复。',
  'general.secStartupTitle': '系统启动与运行权限',
  'general.secStartupSub': '所有变更即时驱动后台常驻内核生效，无需额外点击保存',
  'general.launchAtStartupTitle': '开机自动启动',
  'general.launchAtStartupDesc':
    '随 Windows 登录在后台静默启动。开启管理员常驻时自动通过系统计划任务实现零 UAC 弹窗静默自启。',
  'general.runAsAdminTitle': '以管理员权限常驻',
  'general.runAsAdminDesc':
    '启用后可跨 UIPI 边界操控任务管理器、管理员终端与游戏启动器等高权限窗口。',
  'general.alreadyAdmin': '已是管理员权限',
  'general.requestAdminBtn': '立即提权重启',
  'general.adminPendingBoth':
    '已保存「管理员常驻」偏好，但当前进程仍为普通权限：开机自启已暂时降级为普通模式，点击上方「立即提权重启」后即可操控高权限窗口并自动升级为管理员计划任务。',
  'general.adminPendingOnly':
    '已保存「管理员常驻」偏好，但当前进程尚未提权：点击上方「立即提权重启」即可立即获得跨 UIPI 操控权限。',
  'general.pauseFullscreenTitle': '全屏游戏 / 视频自动免打扰',
  'general.pauseFullscreenDesc':
    '检测到独占全屏游戏或全屏播放器时，自动暂停顶部工具栏感应与悬浮锚点弹出。',
  'general.storageModeTitle': '配置存储运行模式',
  'general.storageModeDesc':
    '在程序根目录放置 portable.flag 文件即可切换为绿色便携模式，所有配置与账本随目录携带。',
  'general.standardModeBadge': '标准 AppData 模式',
  'general.languageTitle': '界面显示语言',
  'general.languageDesc': '切换设置中心与托盘菜单的界面显示语言。',
  'general.languagePlaceholder': '选择语言',
  'general.secRecoveryTitle': '窗口应急恢复与配置备份',
  'general.secRecoverySub': '实时查看当前内核托管窗口数量，支持一键清场与 JSON 配置迁移',
  'general.refreshStatusBtn': '刷新运行状态',
  'general.restoreAllTitle': '一键还原全部受管窗口',
  'general.restoreAllDesc':
    '安全撤销所有窗口的置顶、半透明、点击穿透、画中画与着色器滤镜，恢复窗口原始样式与位置。',
  'general.restoringBtn': '正在还原...',
  'general.restoreAllBtn': '立即还原全部窗口',
  'general.metricManaged': '受管窗口',
  'general.metricTopmost': '已置顶',
  'general.metricPip': '画中画 PiP',
  'general.metricAnchors': '悬浮锚点',
  'general.metricFilters': '滤镜叠层',
  'general.jsonCardTitle': 'JSON 配置文件导出与导入',
  'general.jsonCardDesc':
    '导出格式化配置用于多台设备迁移，或导入已有 JSON 配置（导入前自动进行字段边界与正则校验）。',
  'general.exportJsonBtn': '导出 JSON 配置',
  'general.importJsonBtn': '导入 JSON 配置',
  'general.resetCardTitle': '恢复出厂默认配置',
  'general.resetCardDesc':
    '将所有外观、热键、画中画、锚点与应用规则恢复至初始出厂设置。此操作不可撤销。',
  'general.resetBtn': '恢复默认设置',
  'general.exportDialogTitle': '导出 JSON 配置',
  'general.exportDialogDesc': '可一键复制当前配置文本或下载为本地 `.json` 文件用于备份迁移。',
  'general.copiedBtn': '已复制',
  'general.copyBtn': '复制 JSON',
  'general.downloadBtn': '下载 .json 文件',
  'general.importDialogTitle': '导入 JSON 配置',
  'general.importDialogDesc':
    '粘贴配置 JSON 或从本地选择 `.json` 文件，校验通过后将立即覆盖当前配置并同步内核。',
  'general.importUtf8Hint': '支持 UTF-8 编码 JSON 文件',
  'general.chooseFileBtn': '选择 .json 文件',
  'general.cancelBtn': '取消',
  'general.importingBtn': '正在校验导入...',
  'general.confirmImportBtn': '确认导入',
  'general.resetConfirmTitle': '确认恢复出厂默认配置？',
  'general.resetConfirmDesc':
    '所有常规选项、置顶边框、快捷键绑定、画中画参数以及已保存的单应用规则与黑白名单都将重置为初始值，且无法撤销。',
  'general.resetConfirmBtn': '确认恢复默认',

  // HoverToolbarPage
  'toolbar.title': '顶部工具栏',
  'toolbar.subtitle': '定制原生零焦点抢占悬浮工具栏的触发位置、按钮排序显隐与胶囊配色主题。',
  'toolbar.secPreviewTitle': '全局开关与实时交互预览',
  'toolbar.secPreviewSub': '所调即所得：拖拽下方排序手柄或开关按钮，预览窗口与桌面悬浮栏将同步更新',
  'toolbar.enableTitle': '启用窗口顶部悬浮工具栏',
  'toolbar.enableDesc':
    '鼠标悬停于窗口顶边触发区时浮出快捷胶囊栏，全程采用 WS_EX_NOACTIVATE 绝不抢占输入焦点。',
  'toolbar.secAppearanceTitle': '唤出形态与视觉主题',
  'toolbar.secAppearanceSub': '调整触发入口、胶囊主题外观及防误触悬停延迟',
  'toolbar.triggerModeTitle': '触发入口形态',
  'toolbar.triggerModeDesc': '选择悬浮工具栏在目标窗口标题栏上的感应触发方式。',
  'toolbar.modeTopEdgeClickTitle': '顶部任意位置点击下拉',
  'toolbar.modeTopEdgeClickDesc':
    '悬停窗口顶边任意位置（兼容缩放边缘）出现可点击下拉小块，点击后再弹出工作栏。',
  'toolbar.modeCenterTitle': '顶部居中点击下拉',
  'toolbar.modeCenterDesc':
    '在窗口顶边靠近中央的区域（随窗宽自适应）悬停即浮现丝滑跟随的下拉小块，点击后再展开工作栏。',
  'toolbar.modeMinimizeTitle': '融合最小化按钮悬停',
  'toolbar.modeMinimizeDesc':
    '将感应区自然融合至窗口右上角最小化按钮，不占用标题栏额外视觉空间。',
  'toolbar.currentBadge': '当前',
  'toolbar.selectedBadge': '已选',
  'toolbar.themeTitle': '胶囊外观主题',
  'toolbar.themeDesc': '选择悬浮操作条胶囊的背景与文字配色方案。',
  'toolbar.themeDarkTitle': '深邃暗黑',
  'toolbar.themeDarkDesc': '高对比磨砂黑胶囊，适配各类浅色与深色应用标题栏',
  'toolbar.themeLightTitle': '清透浅色',
  'toolbar.themeLightDesc': '明亮通透的浅色胶囊，自然融入浅色 Fluent 桌面',
  'toolbar.themeAccentTitle': '系统强调色',
  'toolbar.themeAccentDesc': '采用 Windows 主题强调色，醒目直观便于快速定位',
  'toolbar.delayTitle': '悬停唤出延迟',
  'toolbar.delayDesc':
    '鼠标停留在触发区超过该时长后才弹出悬浮条，避免光标快速划过窗口顶边时误触发。',

  // TopmostOpacityPage
  'topmost.title': '置顶与透明度',
  'topmost.subtitle': '配置窗口置顶的 Direct2D 抗锯齿外扩描边样式，以及无级半透明与鼠标悬停渐显参数。',
  'topmost.secBorderTitle': '置顶高亮外框实时预览与参数',
  'topmost.secBorderSub': '调整颜色、线宽与圆角适配时，上方迷你窗口与桌面已置顶窗口将同步响应',
  'topmost.previewTitle': '已置顶窗口预览',
  'topmost.borderDisabled': '描边已关闭',
  'topmost.enableBorderTitle': '显示置顶高亮外框',
  'topmost.enableBorderDesc': '在被置顶窗口外部绘制硬件抗锯齿发光边框，一眼区分置顶窗口。',
  'topmost.borderColorTitle': '高亮边框颜色',
  'topmost.borderColorDesc': '选择预设 Windows 11 主题色或输入自定义 #RRGGBB 十六进制色值。',
  'topmost.borderWidthTitle': '描边线宽',
  'topmost.borderWidthDesc': '控制外扩高亮描边的逻辑像素宽度（1–8 px）。',
  'topmost.borderOpacityTitle': '描边不透明度',
  'topmost.borderOpacityDesc': '调节高亮描边的视觉通透度（10%–100%）。',
  'topmost.adaptCornersTitle': '适配 Windows 11 窗口圆角',
  'topmost.adaptCornersDesc': '读取目标窗口 DWM 圆角属性并精确贴合曲线轮廓，关闭则采用直角外框。',
  'topmost.pauseMaximizedTitle': '窗口最大化时自动暂停置顶',
  'topmost.pauseMaximizedDesc':
    '避免最大化全屏阅读或剪辑时置顶窗口遮挡其他弹窗，还原窗口尺寸后自动恢复置顶。',
  'topmost.secOpacityTitle': '无级透明度与悬停渐显',
  'topmost.secOpacitySub': '支持一键切换半透明参考对照，以及鼠标移入自动恢复清晰可见',
  'topmost.defaultOpacityTitle': '快捷键默认透明度',
  'topmost.defaultOpacityDesc': '通过快捷键一键启用半透明时套用的目标不透明度（10%–100%）。',
  'topmost.restoreHoverTitle': '鼠标移入平滑恢复 100% 不透明',
  'topmost.restoreHoverDesc':
    '当光标停留在半透明窗口上方时平滑恢复完全清晰，移开后恢复原半透明比例。',
  'topmost.fadeDurationTitle': '悬停渐显过渡时长',
  'topmost.fadeDurationDesc': '控制移入/移出半透明窗口时的平滑插值时长（0–500 ms）。',

  // PipCropPage
  'pip.title': '画中画与裁剪',
  'pip.subtitle': '管理 DWM 零拷贝画中画（PiP）保活策略、悬停放大倍率、穿透交互放大镜及智能避让行为。',
  'pip.secCoreTitle': '画中画保活与悬停缩放',
  'pip.secCoreSub': '基于原生 DwmRegisterThumbnail 零拷贝实时合成，兼顾流畅帧率与桌面整洁',
  'pip.hideOriginalTitle': '进入画中画时隐藏原窗口',
  'pip.hideOriginalDesc':
    '采用非 SW_HIDE 保活隐身机制维持后台硬件渲染活跃，同时消除原窗口在桌面与 Alt+Tab 中的视觉干扰。',
  'pip.hoverZoomTitle': '非交互态悬停临时放大倍率',
  'pip.hoverZoomDesc':
    '在只读观察态下将鼠标悬停于画中画小窗时临时放大查看细节，移开即恢复原尺寸（1.00×–2.50×）。',
  'pip.secInteractTitle': '穿透交互（Interact）、局部放大镜与避让',
  'pip.secInteractSub': '在画中画内直接点击、滚轮、划词与阅读小字，无需来回切回原窗口',
  'pip.magnifierEnableTitle': '启用光标跟随高清放大镜',
  'pip.magnifierEnableDesc':
    '穿透交互阅读密集文档或代码时，在光标旁悬浮实时局部放大视窗以清晰定位细小控件。',
  'pip.magnifierSizeTitle': '放大镜视窗尺寸',
  'pip.magnifierSizeDesc': '设置光标跟随放大镜浮层的直径大小（120–360 px）。',
  'pip.magnifierZoomTitle': '放大镜倍率',
  'pip.magnifierZoomDesc': '控制高清局部放大镜的画面缩放倍率（1.50×–4.00×）。',
  'pip.smartDragTitle': '智能拖拽区分划词与移窗',
  'pip.smartDragDesc':
    '在穿透交互态下自动识别文本编辑区与普通背景：文本处拖拽执行划词选择，非文本处拖拽平稳移动小窗。',
  'pip.autoMoveTitle': '自动避让屏幕文字与图片',
  'pip.autoMoveDesc':
    '检测到当前工作区焦点输入或正文阅读区域被小窗遮挡时，自动平滑滑移至空白边缘角落。',

  // AnchorsPage
  'anchors.title': '悬浮锚点',
  'anchors.subtitle':
    '当窗口被其他应用遮挡时在屏幕边缘生成智能悬浮图标，支持点击秒切、OLE 拖放文件唤起与 Z-Order 视觉分级。',
  'anchors.secAutoTitle': '自动悬浮锚点与停靠策略',
  'anchors.secAutoSub': '控制锚点自动触发时机、停靠屏幕边缘及同时展示的最大数量',
  'anchors.autoEnableTitle': '窗口被遮挡时自动生成悬浮锚点',
  'anchors.autoEnableDesc':
    '实时监测窗口矩形遮挡关系，自动为被覆盖的常用后台窗口生成边缘停靠气泡，移至前台后自动收起。',
  'anchors.dockTitle': '屏幕边缘停靠偏好',
  'anchors.dockDesc': '决定悬浮锚点吸附停靠的桌面侧边策略。',
  'anchors.dockLeftTitle': '固定停靠左边缘',
  'anchors.dockLeftDesc': '所有悬浮锚点统一吸附在屏幕左侧边缘，便于固定肌肉记忆点击。',
  'anchors.dockRightTitle': '固定停靠右边缘',
  'anchors.dockRightDesc': '锚点集中停靠在屏幕右侧边缘，避开常见左侧导航栏。',
  'anchors.dockMinTitle': '就近最小移动距离',
  'anchors.dockMinDesc': '根据窗口所在屏幕半区自动选择距离最近的左或右边缘吸附。',
  'anchors.maxCountTitle': '同时显示的悬浮锚点上限',
  'anchors.maxCountDesc': '限制屏幕边缘最多展示的后台窗口锚点数量（1–16 个）。',
  'anchors.secVisualTitle': 'Z-Order 三维视觉分级与手势动作',
  'anchors.secVisualSub': '以尺寸、呼吸环与透明度直观映射窗口最近使用顺序，并定制中/右键快捷动作',
  'anchors.scaleZTitle': '按 Z-Order 深度自动缩放锚点尺寸',
  'anchors.scaleZDesc': '越接近最近活跃的窗口图标越大，深层后台窗口图标自动缩小，一眼辨识常用任务。',
  'anchors.mruRingTitle': '最近活跃窗口高亮呼吸环',
  'anchors.mruRingDesc':
    '为上一个刚切换离焦的后台窗口锚点添加一圈柔和主题高亮环，方便双窗快速来回切屏。',
  'anchors.fadeZTitle': '按遮挡层级阶梯衰减不透明度',
  'anchors.fadeZDesc': '随窗口被遮挡层级递增逐步降低锚点不透明度，减少无关后台窗口的视觉干扰。',
  'anchors.titleModeTitle': '同应用多窗口标题显示策略',
  'anchors.titleModeDesc':
    '控制何时在悬浮图标旁展开精简标题胶囊，便于区分同一浏览器的多个文档窗口。',
  'anchors.titleModeMulti': '仅同名多窗口显示',
  'anchors.titleModeAlways': '始终显示标题胶囊',
  'anchors.titleModeNever': '仅显示图标',
  'anchors.rightClickTitle': '鼠标右键点击锚点动作',
  'anchors.rightClickDesc': '自定义鼠标右键点击悬浮锚点图标时执行的快捷操作。',
  'anchors.middleClickTitle': '鼠标中键点击锚点动作',
  'anchors.middleClickDesc': '自定义鼠标中键点击悬浮锚点图标时执行的快捷操作。',
  'anchors.actionMenu': '弹出内联快捷菜单',
  'anchors.actionMinimize': '最小化原窗口',
  'anchors.actionClose': '关闭原窗口',
  'anchors.actionNone': '无动作',
  'anchors.autoMoveTitle': '悬浮锚点自动避让正文内容',
  'anchors.autoMoveDesc': '检测到停靠侧边遮挡文字或图片时自动向空白区域避让。',

  // DarkGlassPage
  'filters.title': '暗黑与毛玻璃',
  'filters.subtitle': '管理 Direct3D 11 + HLSL 智能暗黑护眼反转与三层语义分割毛玻璃透视参数。',
  'filters.secGpuTitle': 'Direct3D 11 硬件加速诊断',
  'filters.secGpuSub': '基于 Windows.Graphics.Capture + DirectComposition 实现零拷贝低功耗滤镜合成',
  'filters.d3dReady': 'Direct3D 11 就绪',
  'filters.d3dUnavailable': 'Direct3D 11 不可用',
  'filters.wgcReady': 'Windows.Graphics.Capture 零拷贝',
  'filters.wgcUnavailable': 'Windows.Graphics.Capture 不可用',
  'filters.secDarkTitle': '智能暗黑模式',
  'filters.secDarkSub': '实时亮度检测与语义保护，让旧版浅色软件夜间阅读柔和护眼',
  'filters.darkAutoExemptTitle': '原生深色窗口自动豁免',
  'filters.darkAutoExemptDesc': '实时采样窗口亮度，若原应用本身已是深色主题则自动跳过反色。',
  'filters.darkPreserveTitle': '智能保护图片与彩色内容',
  'filters.darkPreserveDesc': '采用 HLS 亮度反转与饱和度保护算法，避免照片、视频和图表色彩畸变。',
  'filters.secGlassTitle': '三层语义分割毛玻璃',
  'filters.secGlassSub': '利用梯度掩码区分纯色背景、锐利文字与图片多媒体层，独立调节各层透光度',
  'filters.blurRadiusTitle': '毛玻璃高斯模糊半径',
  'filters.blurRadiusDesc': '控制毛玻璃背景双通可分离高斯模糊半径（2–48 px），数值越大磨砂质感越柔和。',
  'filters.bgOpacityTitle': '纯色背景层透光不透明度',
  'filters.bgOpacityDesc': '决定窗口大面积纯色空白区域的透光强度（5%–95%），数值越低背景越通透。',
  'filters.textOpacityTitle': '文字与锐利线条层保留度',
  'filters.textOpacityDesc': '保持正文、代码字符与表格细线高对比清晰可读（40%–100%）。',
  'filters.imageOpacityTitle': '图片与多媒体层不透明度',
  'filters.imageOpacityDesc': '调节窗口内嵌照片、视频与高色度卡片的保留不透明度（20%–100%）。',

  // HotkeysMacrosPage
  'hotkeys.title': '快捷键与批量宏',
  'hotkeys.subtitle':
    '点击任意捕获框直接按下目标组合键即可录制，按 Esc 取消录制，支持一键清空解绑与冲突实时预警。',
  'hotkeys.conflictTitle': '检测到 {count} 项快捷键异常或冲突，请重新录制或清空冲突项',
  'hotkeys.applyRecommended': '一键应用无冲突推荐方案',
  'hotkeys.applyingRecommended': '正在应用...',
  'hotkeys.recheckBindings': '重新检测绑定',
  'hotkeys.recheckingBindings': '检测中...',
  'hotkeys.internalConflictTitle': '快捷键 {combo} 已被占用，是否强制覆盖？',
  'hotkeys.internalConflictDesc':
    '快捷键 {combo} 当前已绑定到「{target}」。强制覆盖将清空「{target}」的快捷键并分配给「{current}」；你也可以直接互换两者的快捷键。',
  'hotkeys.internalConflictCancel': '取消',
  'hotkeys.internalConflictSwap': '互换快捷键',
  'hotkeys.internalConflictOverwrite': '强制覆盖',
  'hotkeys.externalConflictTitle': '快捷键 {combo} 已被其他程序或系统占用',
  'hotkeys.externalConflictDesc':
    'Windows 检测到 {combo} 已被其他后台软件或系统占用。在不挂载低级键盘钩子的前提下，LumaPane 无法强制抢占对方已注册的全局热键（当前按下仍会触发原软件）。',
  'hotkeys.externalConflictHint': '常见占用程序参考：{hint}',
  'hotkeys.externalLikelyOwnersTitle': '检测到当前运行中可能占用该热键的程序',
  'hotkeys.externalLikelyOwnersEmpty':
    '未在当前运行进程中自动匹配到常见占用程序（Windows 未公开按热键反查未知进程的接口）。',
  'hotkeys.externalSystemReservedBadge': 'Windows 系统保留',
  'hotkeys.externalRunningBadge': '运行中',
  'hotkeys.externalLocateTitle': '不确定是谁占用了？按一次键帮我定位',
  'hotkeys.externalLocateDesc':
    '点击下方按钮后，在 5 秒内再按一次 {combo}，我将观察弹出的浮层或获得前台焦点的程序。',
  'hotkeys.externalLocateButton': '帮我定位占用软件',
  'hotkeys.externalLocateListening': '正在等待你按下 {combo}（剩余 {seconds}s）...',
  'hotkeys.externalLocateDetectedTitle': '已定位到响应此快捷键的程序',
  'hotkeys.externalLocateSignalPopup': '弹出浮层/窗口',
  'hotkeys.externalLocateSignalForeground': '切换前台焦点',
  'hotkeys.externalLocateRetry': '重新定位',
  'hotkeys.externalConflictCancel': '取消',
  'hotkeys.externalConflictKeep': '仍然保留此绑定',
  'hotkeys.externalConflictUseSuggested': '改用空闲推荐键 ({combo})',
  'hotkeys.secSingleTitle': '当前焦点窗口快捷动作（9 项）',
  'hotkeys.secSingleSub': '无需移动鼠标触碰顶部悬浮条，全局热键直接驱动当前活动窗口',
  'hotkeys.secBatchTitle': '全桌面多窗口批量整理宏（5 项）',
  'hotkeys.secBatchSub': '支持一键清场或还原整屏受管窗口，亦可直接点击右侧按钮立即触发测试',
  'hotkeys.runNow': '立即执行',
  'hotkeys.running': '执行中...',
  'hotkeys.badgeBound': '已生效',
  'hotkeys.badgeUnbound': '未绑定',
  'hotkeys.pressCombo': '请按下组合键... (Esc 取消)',
  'hotkeys.clickToRecord': '点击录制快捷键',
  'hotkeys.clear': '清空',

  // AppRulesPage
  'rules.title': '应用规则与黑白名单',
  'rules.subtitle':
    '为特定软件记住专属置顶、透明与滤镜状态，或通过运行中窗口一键拾取器快速维护进程黑白名单。',
  'rules.tabProfiles': '已记忆应用规则 ({count})',
  'rules.tabExclusions': '黑白名单过滤 ({count})',
  'rules.secProfilesTitle': '单应用自动套用预设',
  'rules.secProfilesSub':
    '当匹配进程与窗口类/标题正则再次启动时，后台自动还原已保存的置顶、透明或滤镜状态',
  'rules.clearAllBtn': '清空全部规则',
  'rules.addProfileBtn': '新增应用规则',
  'rules.editBtn': '编辑',
  'rules.deleteBtn': '删除',
  'rules.secFilterModeTitle': '过滤引擎模式',
  'rules.secFilterModeSub': '在全局排除黑名单与专注白名单之间切换进程作用域',
  'rules.blacklistTitle': '黑名单排除模式',
  'rules.blacklistDesc':
    '默认对全部桌面应用生效，仅列表内应用静音隔离（推荐用于反作弊游戏与远程桌面）。',
  'rules.whitelistTitle': '白名单专注模式',
  'rules.whitelistDesc': '仅对列表内指定进程启用顶部工具栏、悬浮锚点与快捷键增强。',
  'rules.clearCropBtn': '清除裁剪框',
  'rules.capturableBadge': '可捕获状态',

  // ToolbarPreviewMock & HoverToolbar preview pills
  'toolbar.previewTopmost': '置顶',
  'toolbar.previewDark': '暗黑',
  'toolbarMock.previewWindowTitle': 'LumaPane 预览窗口',
  'toolbarMock.allHidden': '已隐藏全部按钮',
  'toolbarMock.triggerPrefix': '触发模式：',
  'toolbarMock.triggerTopEdgeClick': '顶边任意位置悬停出块 · 点击展开',
  'toolbarMock.triggerCenter': '顶边居中区域悬停出块 · 点击展开',
  'toolbarMock.triggerMinimize': '最小化按钮融合触发',
  'toolbarMock.visibleCount': '已显示 {visible} / {total}',
  'toolbarMock.reorderHint': '拖拽手柄或点击上下箭头调整悬浮栏按钮顺序与显隐',
  'toolbarMock.dragAria': '拖拽排序 {label}',
  'toolbarMock.moveUpAria': '上移{label}',
  'toolbarMock.moveDownAria': '下移{label}',
  'toolbarMock.showSwitchAria': '显示{label}按钮',
  'toolbarMock.btn.pip.label': '画中画 (PiP)',
  'toolbarMock.btn.pip.short': '画中画',
  'toolbarMock.btn.pip.desc': '将窗口缩略图浮置于顶层或执行区域裁剪',
  'toolbarMock.btn.dark.label': '智能暗黑',
  'toolbarMock.btn.dark.short': '暗黑',
  'toolbarMock.btn.dark.desc': '为浅色旧版应用实时叠加智能反转护眼滤镜',
  'toolbarMock.btn.topmost.label': '窗口置顶',
  'toolbarMock.btn.topmost.short': '置顶',
  'toolbarMock.btn.topmost.desc': '固定当前窗口在最前端并绘制外扩描边',
  'toolbarMock.btn.anchor.label': '悬浮锚点',
  'toolbarMock.btn.anchor.short': '锚点',
  'toolbarMock.btn.anchor.desc': '在桌面侧边生成窗口快速切换与拖放唤醒气泡',
  'toolbarMock.btn.glass.label': '毛玻璃滤镜',
  'toolbarMock.btn.glass.short': '毛玻璃',
  'toolbarMock.btn.glass.desc': '对窗口启用实时 D3D11 高斯模糊透视效果',
  'toolbarMock.btn.opacity.label': '透明度与穿透',
  'toolbarMock.btn.opacity.short': '透明度',
  'toolbarMock.btn.opacity.desc': '无级调节窗口不透明度与鼠标点击穿透状态',

  // RunningAppPicker, ConfirmDialog, ColorSwatchPicker, DarkGlass GPU summary
  'runningPicker.blacklist': '黑名单',
  'runningPicker.whitelist': '白名单',
  'runningPicker.searchPlaceholder': '搜索窗口标题、进程名（如 Code.exe）或 PID...',
  'runningPicker.searchAria': '筛选运行中的应用',
  'runningPicker.refreshing': '刷新中...',
  'runningPicker.refresh': '刷新列表',
  'runningPicker.emptyNone': '当前未检测到可管理的桌面窗口，请点击“刷新列表”重试',
  'runningPicker.emptyFiltered': '未匹配到符合条件的应用窗口',
  'runningPicker.inList': '已在{list}',
  'runningPicker.added': '已加入',
  'runningPicker.add': '加入名录',
  'confirm.defaultConfirm': '确认',
  'confirm.defaultCancel': '取消',
  'confirm.processing': '处理中...',
  'colorPicker.invalidHex': '颜色格式无效，请输入 #RRGGBB 六位十六进制值',
  'colorPicker.presetsAria': '预设边框颜色',
  'colorPicker.hexInputAria': '自定义十六进制颜色',
  'colorPicker.openPaletteAria': '打开色板详情',
  'colorPicker.paletteTitle': 'Win11 主题色板',
  'filters.gpuVramSummary': '专用显存 {mb} MB · 活跃着色器滤镜叠层 {count} 个',
  'filters.gpuNoAdapter':
    '当前未探测到可用 Direct3D 11 硬件适配器（或内核仍在初始化中），活跃滤镜叠层：{count} 个。',
} as const;

export type I18nKey = keyof typeof ZH_CN_MESSAGES;

const EN_US_MESSAGES: Record<I18nKey, string> = {
  // App & Sidebar
  'app.errorTitle': 'Action Failed',
  'app.toastDismiss': 'Dismiss notification',
  'sidebar.navAria': 'Settings navigation',
  'sidebar.subtitle': 'Windows Window Productivity',
  'sidebar.syncing': 'Syncing…',
  'sidebar.synced': 'Live Synced',
  'sidebar.metricManaged': 'Managed',
  'sidebar.metricPip': 'PiP',
  'sidebar.metricTopmost': 'Pinned',
  'sidebar.portableBadge': 'Portable Mode (portable.flag)',
  'nav.general': 'General & System',
  'nav.hoverToolbar': 'Hover Toolbar',
  'nav.topmostOpacity': 'TopMost & Opacity',
  'nav.pipCrop': 'PiP & Region Crop',
  'nav.anchors': 'Floating Anchors',
  'nav.darkGlass': 'Dark & Frosted Glass',
  'nav.hotkeysMacros': 'Hotkeys & Macros',
  'nav.appRules': 'App Rules & Filters',

  // AdminStatusBadge
  'admin.elevatedBadge': 'Running as Administrator (full UIPI access)',
  'admin.standardBadge': 'Standard Privileges (elevated windows protected by UIPI)',
  'admin.requesting': 'Requesting elevation...',
  'admin.restartAsAdmin': 'Restart as Admin',

  // GeneralPage
  'general.title': 'General & System',
  'general.subtitle':
    'Manage silent startup, administrator UIPI privileges, fullscreen pause, and emergency window recovery.',
  'general.secStartupTitle': 'Startup & Privileges',
  'general.secStartupSub': 'Every change syncs immediately to the resident kernel—no Save button needed',
  'general.launchAtStartupTitle': 'Launch at Windows Startup',
  'general.launchAtStartupDesc':
    'Starts silently in the tray on Windows sign-in. When Admin mode is enabled, registers a zero-UAC scheduled task.',
  'general.runAsAdminTitle': 'Run as Administrator',
  'general.runAsAdminDesc':
    'Allows controlling elevated windows such as Task Manager, Admin Terminal, and game launchers across UIPI.',
  'general.alreadyAdmin': 'Already Elevated',
  'general.requestAdminBtn': 'Restart as Admin',
  'general.adminPendingBoth':
    'Admin mode is saved, but this instance is still running with standard privileges: startup temporarily fell back to standard mode. Click "Restart as Admin" above to elevate and register the admin task.',
  'general.adminPendingOnly':
    'Admin mode is saved, but this instance is not yet elevated. Click "Restart as Admin" above to gain cross-UIPI access now.',
  'general.pauseFullscreenTitle': 'Pause in Fullscreen Games / Video',
  'general.pauseFullscreenDesc':
    'Automatically suspends hover toolbar detection and floating anchors while an exclusive fullscreen app is active.',
  'general.storageModeTitle': 'Configuration Storage Mode',
  'general.storageModeDesc':
    'Place a portable.flag file beside lumapane.exe to store configs and recovery ledgers portably.',
  'general.standardModeBadge': 'Standard AppData Mode',
  'general.languageTitle': 'Display Language',
  'general.languageDesc': 'Switch display language for Settings Center and the system tray menu.',
  'general.languagePlaceholder': 'Select language',
  'general.secRecoveryTitle': 'Window Recovery & Config Backup',
  'general.secRecoverySub':
    'Monitor managed desktop windows in real time, restore all windows, or import/export JSON configs',
  'general.refreshStatusBtn': 'Refresh Status',
  'general.restoreAllTitle': 'Restore All Managed Windows',
  'general.restoreAllDesc':
    'Safely clears topmost, opacity, click-through, PiP, and shader overlays to restore every managed window.',
  'general.restoringBtn': 'Restoring...',
  'general.restoreAllBtn': 'Restore All Now',
  'general.metricManaged': 'Managed',
  'general.metricTopmost': 'Pinned',
  'general.metricPip': 'PiP',
  'general.metricAnchors': 'Anchors',
  'general.metricFilters': 'Filters',
  'general.jsonCardTitle': 'Export & Import JSON Config',
  'general.jsonCardDesc':
    'Export formatted JSON for migration across PCs, or import validated settings with instant hot-reload.',
  'general.exportJsonBtn': 'Export JSON',
  'general.importJsonBtn': 'Import JSON',
  'general.resetCardTitle': 'Reset to Factory Defaults',
  'general.resetCardDesc':
    'Resets all appearance, hotkey, PiP, anchor, and application rule settings to defaults. Cannot be undone.',
  'general.resetBtn': 'Reset Defaults',
  'general.exportDialogTitle': 'Export JSON Configuration',
  'general.exportDialogDesc':
    'Copy the formatted JSON snapshot or download it as a local `.json` backup file.',
  'general.copiedBtn': 'Copied',
  'general.copyBtn': 'Copy JSON',
  'general.downloadBtn': 'Download .json',
  'general.importDialogTitle': 'Import JSON Configuration',
  'general.importDialogDesc':
    'Paste JSON or choose a local `.json` file. Validated settings apply immediately to the kernel.',
  'general.importUtf8Hint': 'Supports UTF-8 JSON files',
  'general.chooseFileBtn': 'Choose .json File',
  'general.cancelBtn': 'Cancel',
  'general.importingBtn': 'Validating...',
  'general.confirmImportBtn': 'Confirm Import',
  'general.resetConfirmTitle': 'Reset all settings to defaults?',
  'general.resetConfirmDesc':
    'All general preferences, topmost border styles, hotkeys, PiP settings, and app rules will be reset permanently.',
  'general.resetConfirmBtn': 'Confirm Reset',

  // HoverToolbarPage
  'toolbar.title': 'Hover Toolbar',
  'toolbar.subtitle':
    'Customize trigger zone, button visibility/order, and frosted capsule theme for the zero-focus-theft toolbar.',
  'toolbar.secPreviewTitle': 'Master Switch & Interactive Preview',
  'toolbar.secPreviewSub':
    'WYSIWYG: drag handles or toggle switches below to update both the preview and live desktop bar',
  'toolbar.enableTitle': 'Enable Top Hover Toolbar',
  'toolbar.enableDesc':
    'Reveals a quick-action capsule when hovering the window top edge without ever stealing keyboard focus.',
  'toolbar.secAppearanceTitle': 'Trigger Mode & Visual Theme',
  'toolbar.secAppearanceSub': 'Configure trigger entry point, capsule palette, and hover dwell delay',
  'toolbar.triggerModeTitle': 'Trigger Entry Mode',
  'toolbar.triggerModeDesc': 'Choose how the hover toolbar senses the pointer on target title bars.',
  'toolbar.modeTopEdgeClickTitle': 'Top-Edge Click Pull-Down',
  'toolbar.modeTopEdgeClickDesc':
    'Hover anywhere along the top edge (including resize borders) to show a clickable pull-down tab; click to expand.',
  'toolbar.modeCenterTitle': 'Top-Center Click Pull-Down',
  'toolbar.modeCenterDesc':
    'Hover an adaptive central band along the top edge to reveal a smooth-gliding pull-down tab; click to expand.',
  'toolbar.modeMinimizeTitle': 'Hover Over Minimize Button',
  'toolbar.modeMinimizeDesc':
    'Triggers over the window Minimize button and expands neatly below the caption buttons.',
  'toolbar.currentBadge': 'Active',
  'toolbar.selectedBadge': 'Selected',
  'toolbar.themeTitle': 'Capsule Theme',
  'toolbar.themeDesc': 'Select background and foreground contrast style for the floating capsule.',
  'toolbar.themeDarkTitle': 'Deep Dark',
  'toolbar.themeDarkDesc': 'High-contrast dark frosted capsule suitable for light and dark apps',
  'toolbar.themeLightTitle': 'Crisp Light',
  'toolbar.themeLightDesc': 'Bright frosted light capsule blending naturally with light Fluent UI',
  'toolbar.themeAccentTitle': 'System Accent',
  'toolbar.themeAccentDesc': 'Uses Windows accent color for maximum visibility and quick targeting',
  'toolbar.delayTitle': 'Hover Activation Delay',
  'toolbar.delayDesc':
    'Pointer must dwell inside the trigger zone for this duration before expanding to avoid accidental triggers.',

  // TopmostOpacityPage
  'topmost.title': 'TopMost & Opacity',
  'topmost.subtitle':
    'Configure Direct2D anti-aliased pinned window borders, continuous transparency, and hover-to-opaque fade.',
  'topmost.secBorderTitle': 'TopMost Highlight Border Preview & Options',
  'topmost.secBorderSub':
    'Changes to color, stroke width, and corner rounding apply live to pinned desktop windows',
  'topmost.previewTitle': 'Pinned Window Preview',
  'topmost.borderDisabled': 'Border Off',
  'topmost.enableBorderTitle': 'Show TopMost Highlight Border',
  'topmost.enableBorderDesc':
    'Draws a hardware anti-aliased outer highlight frame around pinned windows.',
  'topmost.borderColorTitle': 'Border Highlight Color',
  'topmost.borderColorDesc': 'Choose a Win11 palette swatch or enter any 6-digit HEX color.',
  'topmost.borderWidthTitle': 'Border Width',
  'topmost.borderWidthDesc': 'Logical stroke thickness of the outer highlight frame (1–8 px).',
  'topmost.borderOpacityTitle': 'Border Opacity',
  'topmost.borderOpacityDesc': 'Visual opacity of the highlight border (10%–100%).',
  'topmost.adaptCornersTitle': 'Adapt Windows 11 Rounded Corners',
  'topmost.adaptCornersDesc':
    'Matches each window DWM corner preference; disable for crisp square borders.',
  'topmost.pauseMaximizedTitle': 'Pause TopMost When Maximized',
  'topmost.pauseMaximizedDesc':
    'Temporarily suspends topmost when a pinned window is maximized and restores it when unmaximized.',
  'topmost.secOpacityTitle': 'Opacity & Hover Restore',
  'topmost.secOpacitySub':
    'One-key semi-transparent reference mode with smooth hover-to-opaque restoration',
  'topmost.defaultOpacityTitle': 'Default Hotkey Opacity',
  'topmost.defaultOpacityDesc':
    'Target opacity applied when toggling semi-transparency via hotkey (10%–100%).',
  'topmost.restoreHoverTitle': 'Restore 100% Opacity on Hover',
  'topmost.restoreHoverDesc':
    'Smoothly fades semi-transparent windows back to opaque while directly hovered (exempts click-through windows).',
  'topmost.fadeDurationTitle': 'Hover Fade Duration',
  'topmost.fadeDurationDesc': 'Cubic ease-out transition duration for hover opacity restore (0–500 ms).',

  // PipCropPage
  'pip.title': 'PiP & Region Crop',
  'pip.subtitle':
    'Manage DWM zero-copy Picture-in-Picture keep-alive hiding, hover zoom, interact magnifier, and content avoidance.',
  'pip.secCoreTitle': 'PiP Keep-Alive & Hover Zoom',
  'pip.secCoreSub':
    'Hardware zero-copy DwmRegisterThumbnail composition for smooth FPS and a clean desktop',
  'pip.hideOriginalTitle': 'Hide Original Window in PiP',
  'pip.hideOriginalDesc':
    'Uses non-SW_HIDE keep-alive hiding so background rendering stays live while removing desktop & Alt+Tab clutter.',
  'pip.hoverZoomTitle': 'Read-Only Hover Zoom Scale',
  'pip.hoverZoomDesc':
    'Temporarily enlarges non-interactive PiP thumbnails on mouse hover (1.00×–2.50×).',
  'pip.secInteractTitle': 'Interact Mode, Magnifier & Auto-Avoid',
  'pip.secInteractSub':
    'Click, scroll, select text, and type directly inside PiP without switching back',
  'pip.magnifierEnableTitle': 'Enable Cursor-Following Magnifier',
  'pip.magnifierEnableDesc':
    'Displays a crisp magnified loupe beside the cursor in Interact mode for tiny UI controls.',
  'pip.magnifierSizeTitle': 'Magnifier Diameter',
  'pip.magnifierSizeDesc': 'Size of the floating magnifier overlay in pixels (120–360 px).',
  'pip.magnifierZoomTitle': 'Magnifier Zoom Factor',
  'pip.magnifierZoomDesc': 'Magnification level of the live loupe (1.50×–4.00×).',
  'pip.smartDragTitle': 'Smart Drag (Text Selection vs Move)',
  'pip.smartDragDesc':
    'Detects text inputs automatically in Interact mode: drags select text inside editors and move PiP elsewhere.',
  'pip.autoMoveTitle': 'Auto-Avoid Text & Media Content',
  'pip.autoMoveDesc':
    'Smoothly slides the PiP window toward an empty screen corner when it covers active reading/typing regions.',

  // AnchorsPage
  'anchors.title': 'Floating Anchors',
  'anchors.subtitle':
    'Creates smart edge-docked window icons when windows are occluded, supporting instant switch and drag-to-wake.',
  'anchors.secAutoTitle': 'Auto Anchors & Edge Docking',
  'anchors.secAutoSub': 'Control automatic occlusion triggers, screen edge preference, and maximum count',
  'anchors.autoEnableTitle': 'Auto-Create Anchors for Occluded Windows',
  'anchors.autoEnableDesc':
    'Monitors window occlusion and docks floating icons for covered background windows automatically.',
  'anchors.dockTitle': 'Screen Edge Dock Preference',
  'anchors.dockDesc': 'Choose which screen edge floating anchors snap to.',
  'anchors.dockLeftTitle': 'Dock to Left Edge',
  'anchors.dockLeftDesc': 'Aligns all floating anchors along the left edge for consistent muscle memory.',
  'anchors.dockRightTitle': 'Dock to Right Edge',
  'anchors.dockRightDesc': 'Aligns anchors along the right edge, away from left-side navigation bars.',
  'anchors.dockMinTitle': 'Nearest Edge (Min Movement)',
  'anchors.dockMinDesc': 'Automatically docks each anchor to whichever screen edge is closest.',
  'anchors.maxCountTitle': 'Maximum Visible Anchors',
  'anchors.maxCountDesc': 'Caps the number of simultaneously visible edge anchors (1–16).',
  'anchors.secVisualTitle': 'Z-Order Visual Hierarchy & Click Actions',
  'anchors.secVisualSub':
    'Maps recency to size, glow ring, and opacity, and customizes middle/right-click gestures',
  'anchors.scaleZTitle': 'Scale Anchor Size by Z-Order',
  'anchors.scaleZDesc': 'Renders recently used windows larger and deeper background windows smaller.',
  'anchors.mruRingTitle': 'Highlight Ring on Most Recent Window',
  'anchors.mruRingDesc': 'Adds a subtle accent ring to the previously active window for rapid toggling.',
  'anchors.fadeZTitle': 'Fade Opacity by Occlusion Depth',
  'anchors.fadeZDesc': 'Gradually lowers opacity for deeper background windows to reduce visual noise.',
  'anchors.titleModeTitle': 'Multi-Window Title Pill Mode',
  'anchors.titleModeDesc':
    'Controls when compact title labels appear beside icons to distinguish same-app windows.',
  'anchors.titleModeMulti': 'Multi-Window Only',
  'anchors.titleModeAlways': 'Always Show Title',
  'anchors.titleModeNever': 'Icon Only',
  'anchors.rightClickTitle': 'Right-Click Anchor Action',
  'anchors.rightClickDesc': 'Action triggered when right-clicking a floating anchor.',
  'anchors.middleClickTitle': 'Middle-Click Anchor Action',
  'anchors.middleClickDesc': 'Action triggered when middle-clicking a floating anchor.',
  'anchors.actionMenu': 'Open Inline Quick Menu',
  'anchors.actionMinimize': 'Minimize Source Window',
  'anchors.actionClose': 'Close Source Window',
  'anchors.actionNone': 'No Action',
  'anchors.autoMoveTitle': 'Auto-Avoid Text & Content',
  'anchors.autoMoveDesc': 'Slides docked anchors away when overlapping active text or media.',

  // DarkGlassPage
  'filters.title': 'Dark & Frosted Glass',
  'filters.subtitle':
    'Manage Direct3D 11 + HLSL smart dark inversion and 3-layer semantic frosted glass overlays.',
  'filters.secGpuTitle': 'Direct3D 11 Hardware Acceleration Diagnostics',
  'filters.secGpuSub':
    'Zero-copy low-overhead shader composition via Windows.Graphics.Capture + DirectComposition',
  'filters.d3dReady': 'Direct3D 11 Ready',
  'filters.d3dUnavailable': 'Direct3D 11 Unavailable',
  'filters.wgcReady': 'Windows.Graphics.Capture Zero-Copy',
  'filters.wgcUnavailable': 'Windows.Graphics.Capture Unavailable',
  'filters.secDarkTitle': 'Smart Dark Mode',
  'filters.secDarkSub':
    'Real-time luminance probing and color protection for comfortable late-night reading',
  'filters.darkAutoExemptTitle': 'Auto-Exempt Native Dark Windows',
  'filters.darkAutoExemptDesc':
    'Samples window luminance automatically and skips inversion on already dark apps.',
  'filters.darkPreserveTitle': 'Preserve Images & Vivid Colors',
  'filters.darkPreserveDesc':
    'Uses HLS luminance inversion with chroma protection so photos and charts stay natural.',
  'filters.secGlassTitle': '3-Layer Semantic Frosted Glass',
  'filters.secGlassSub':
    'Separates solid backgrounds, crisp text, and images with independent opacity controls',
  'filters.blurRadiusTitle': 'Gaussian Blur Radius',
  'filters.blurRadiusDesc':
    'Controls two-pass separable Gaussian blur radius (2–48 px) for the frosted backdrop.',
  'filters.bgOpacityTitle': 'Background Layer Opacity',
  'filters.bgOpacityDesc':
    'Controls translucency of large flat background regions (5%–95%; lower is more translucent).',
  'filters.textOpacityTitle': 'Text & Crisp Line Retention',
  'filters.textOpacityDesc': 'Keeps body copy, code, and thin borders sharp and readable (40%–100%).',
  'filters.imageOpacityTitle': 'Image & Media Layer Opacity',
  'filters.imageOpacityDesc':
    'Controls retention opacity for embedded photos, videos, and vivid cards (20%–100%).',

  // HotkeysMacrosPage
  'hotkeys.title': 'Hotkeys & Batch Macros',
  'hotkeys.subtitle':
    'Click any recorder box and press your desired shortcut. Press Esc to cancel; conflicts highlight in real time.',
  'hotkeys.conflictTitle': '{count} hotkey conflict(s) or invalid bindings detected',
  'hotkeys.applyRecommended': 'Apply Conflict-Free Preset',
  'hotkeys.applyingRecommended': 'Applying...',
  'hotkeys.recheckBindings': 'Recheck Bindings',
  'hotkeys.recheckingBindings': 'Checking...',
  'hotkeys.internalConflictTitle': 'Hotkey {combo} is already assigned — overwrite?',
  'hotkeys.internalConflictDesc':
    '{combo} is currently assigned to "{target}". Overwriting will clear "{target}" and assign {combo} to "{current}", or you can swap both shortcuts.',
  'hotkeys.internalConflictCancel': 'Cancel',
  'hotkeys.internalConflictSwap': 'Swap Hotkeys',
  'hotkeys.internalConflictOverwrite': 'Force Overwrite',
  'hotkeys.externalConflictTitle': 'Hotkey {combo} is already used by another app',
  'hotkeys.externalConflictDesc':
    'Windows reported that {combo} is already registered by another application or the OS. Without installing a low-level keyboard hook, LumaPane cannot hijack another app’s global hotkey while it stays registered.',
  'hotkeys.externalConflictHint': 'Common conflicting apps: {hint}',
  'hotkeys.externalLikelyOwnersTitle': 'Running apps likely using this shortcut',
  'hotkeys.externalLikelyOwnersEmpty':
    'No known conflicting app was matched among currently running processes (Windows does not expose an API to query arbitrary hotkey owners).',
  'hotkeys.externalSystemReservedBadge': 'Windows Reserved',
  'hotkeys.externalRunningBadge': 'Running',
  'hotkeys.externalLocateTitle': 'Not sure which app owns it? Press once to identify',
  'hotkeys.externalLocateDesc':
    'Click below and press {combo} once within 5 seconds; LumaPane will detect any overlay or window that activates.',
  'hotkeys.externalLocateButton': 'Locate Conflicting App',
  'hotkeys.externalLocateListening': 'Waiting for {combo} ({seconds}s left)...',
  'hotkeys.externalLocateDetectedTitle': 'Detected the app that reacted to this shortcut',
  'hotkeys.externalLocateSignalPopup': 'Popup / Overlay',
  'hotkeys.externalLocateSignalForeground': 'Foreground Focus',
  'hotkeys.externalLocateRetry': 'Detect Again',
  'hotkeys.externalConflictCancel': 'Cancel',
  'hotkeys.externalConflictKeep': 'Keep Anyway',
  'hotkeys.externalConflictUseSuggested': 'Use Free Suggestion ({combo})',
  'hotkeys.secSingleTitle': 'Active Window Shortcuts (9)',
  'hotkeys.secSingleSub':
    'Trigger window enhancements directly via global shortcuts without reaching for the hover toolbar',
  'hotkeys.secBatchTitle': 'Desktop Batch Macros (5)',
  'hotkeys.secBatchSub':
    'Organize or restore all managed desktop windows at once, or click Run Now to test immediately',
  'hotkeys.runNow': 'Run Now',
  'hotkeys.running': 'Running...',
  'hotkeys.badgeBound': 'Active',
  'hotkeys.badgeUnbound': 'Unbound',
  'hotkeys.pressCombo': 'Press keys... (Esc to cancel)',
  'hotkeys.clickToRecord': 'Click to record',
  'hotkeys.clear': 'Clear',

  // AppRulesPage
  'rules.title': 'App Rules & Filter Lists',
  'rules.subtitle':
    'Remember per-app topmost, opacity, filter, and PiP crop states, or manage blacklist/whitelist exclusions.',
  'rules.tabProfiles': 'Saved App Rules ({count})',
  'rules.tabExclusions': 'Blacklist / Whitelist ({count})',
  'rules.secProfilesTitle': 'Per-Application Auto-Apply Presets',
  'rules.secProfilesSub':
    'Automatically restores saved window enhancements whenever a matching process & window launches',
  'rules.clearAllBtn': 'Clear All Rules',
  'rules.addProfileBtn': 'Add App Rule',
  'rules.editBtn': 'Edit',
  'rules.deleteBtn': 'Delete',
  'rules.secFilterModeTitle': 'Filter Engine Mode',
  'rules.secFilterModeSub': 'Switch scope between global blacklist exclusion and focused whitelist mode',
  'rules.blacklistTitle': 'Blacklist Exclusion Mode',
  'rules.blacklistDesc':
    'Enabled for all desktop apps by default; listed apps are silenced (recommended for anti-cheat games & RDP).',
  'rules.whitelistTitle': 'Whitelist Focus Mode',
  'rules.whitelistDesc':
    'Only listed executables receive hover toolbar, floating anchors, and hotkey enhancements.',
  'rules.clearCropBtn': 'Clear Crop',
  'rules.capturableBadge': 'Live State',

  // ToolbarPreviewMock & HoverToolbar preview pills
  'toolbar.previewTopmost': 'Pin',
  'toolbar.previewDark': 'Dark',
  'toolbarMock.previewWindowTitle': 'LumaPane Preview Window',
  'toolbarMock.allHidden': 'All buttons hidden',
  'toolbarMock.triggerPrefix': 'Trigger: ',
  'toolbarMock.triggerTopEdgeClick': 'Top-Edge Pull-Down Tab (Click to Expand)',
  'toolbarMock.triggerCenter': 'Top-Center Adaptive Band (Click to Expand)',
  'toolbarMock.triggerMinimize': 'Minimize Button Fusion',
  'toolbarMock.visibleCount': 'Visible {visible} / {total}',
  'toolbarMock.reorderHint': 'Drag handles or use up/down arrows to reorder and toggle buttons',
  'toolbarMock.dragAria': 'Drag to reorder {label}',
  'toolbarMock.moveUpAria': 'Move {label} up',
  'toolbarMock.moveDownAria': 'Move {label} down',
  'toolbarMock.showSwitchAria': 'Show {label} button',
  'toolbarMock.btn.pip.label': 'Picture-in-Picture (PiP)',
  'toolbarMock.btn.pip.short': 'PiP',
  'toolbarMock.btn.pip.desc': 'Float live window thumbnail on top or crop a region',
  'toolbarMock.btn.dark.label': 'Smart Dark',
  'toolbarMock.btn.dark.short': 'Dark',
  'toolbarMock.btn.dark.desc': 'Apply real-time perceptual dark inversion to light apps',
  'toolbarMock.btn.topmost.label': 'Always on Top',
  'toolbarMock.btn.topmost.short': 'Pin',
  'toolbarMock.btn.topmost.desc': 'Pin the target window above others with an outer border',
  'toolbarMock.btn.anchor.label': 'Floating Anchor',
  'toolbarMock.btn.anchor.short': 'Anchor',
  'toolbarMock.btn.anchor.desc': 'Keep a desktop edge bubble for fast switching and drag wake',
  'toolbarMock.btn.glass.label': 'Frosted Glass',
  'toolbarMock.btn.glass.short': 'Glass',
  'toolbarMock.btn.glass.desc': 'Apply real-time D3D11 Gaussian blur frosted glass filter',
  'toolbarMock.btn.opacity.label': 'Opacity & Click-Through',
  'toolbarMock.btn.opacity.short': 'Opacity',
  'toolbarMock.btn.opacity.desc': 'Adjust window opacity smoothly and toggle click-through',

  // RunningAppPicker, ConfirmDialog, ColorSwatchPicker, DarkGlass GPU summary
  'runningPicker.blacklist': 'Blacklist',
  'runningPicker.whitelist': 'Whitelist',
  'runningPicker.searchPlaceholder': 'Search window title, process (e.g. Code.exe), or PID...',
  'runningPicker.searchAria': 'Filter running apps',
  'runningPicker.refreshing': 'Refreshing...',
  'runningPicker.refresh': 'Refresh',
  'runningPicker.emptyNone': 'No manageable desktop windows detected. Click Refresh to retry.',
  'runningPicker.emptyFiltered': 'No matching application windows found',
  'runningPicker.inList': 'In {list}',
  'runningPicker.added': 'Added',
  'runningPicker.add': 'Add',
  'confirm.defaultConfirm': 'Confirm',
  'confirm.defaultCancel': 'Cancel',
  'confirm.processing': 'Processing...',
  'colorPicker.invalidHex': 'Invalid color format. Please enter a 6-digit hex value like #RRGGBB',
  'colorPicker.presetsAria': 'Preset border colors',
  'colorPicker.hexInputAria': 'Custom hexadecimal color',
  'colorPicker.openPaletteAria': 'Open color palette',
  'colorPicker.paletteTitle': 'Win11 Accent Palette',
  'filters.gpuVramSummary': 'Dedicated VRAM {mb} MB · Active shader filter overlays: {count}',
  'filters.gpuNoAdapter':
    'No Direct3D 11 hardware adapter detected (or kernel still initializing). Active filter overlays: {count}.',
};

export const I18N_DICTIONARIES: Record<SupportedLocale, Record<I18nKey, string>> = {
  'zh-CN': ZH_CN_MESSAGES,
  'en-US': EN_US_MESSAGES,
};

export function translate(
  locale: SupportedLocale,
  key: I18nKey,
  params?: Record<string, string | number>,
): string {
  const dict = I18N_DICTIONARIES[locale] ?? ZH_CN_MESSAGES;
  let template = dict[key] ?? ZH_CN_MESSAGES[key];
  if (params) {
    for (const [paramKey, paramVal] of Object.entries(params)) {
      template = template.replace(new RegExp(`\\{${paramKey}\\}`, 'g'), String(paramVal));
    }
  }
  return template;
}

export function getActiveLocale(): SupportedLocale {
  return resolveLocale(useConfigStore.getState().config.general.language);
}

export function useI18n() {
  const language = useConfigStore((s) => s.config.general.language);
  const locale = resolveLocale(language);

  const t = React.useCallback(
    (key: I18nKey, params?: Record<string, string | number>) => translate(locale, key, params),
    [locale],
  );

  return {
    locale,
    isEn: locale === 'en-US',
    t,
  };
}
