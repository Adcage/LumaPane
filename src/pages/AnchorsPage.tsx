import {
  AlignHorizontalJustifyEnd,
  AlignHorizontalJustifyStart,
  Anchor,
  Compass,
  Eye,
  Hash,
  Layers,
  MousePointer2,
  MousePointerClick,
  Sparkles,
  Tag,
} from 'lucide-react';

import { SettingCard } from '@/components/business/SettingCard';
import { SettingSection } from '@/components/business/SettingSection';
import { Badge } from '@/components/ui/badge';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { Slider } from '@/components/ui/slider';
import { Switch } from '@/components/ui/switch';
import type {
  AnchorDockPreference,
  AnchorMouseAction,
  AnchorTitleDisplayMode,
} from '@/lib/ipc';
import { cn } from '@/lib/utils';
import { useConfigStore } from '@/stores/useConfigStore';

const DOCK_OPTIONS: ReadonlyArray<{
  value: AnchorDockPreference;
  title: string;
  description: string;
  icon: typeof AlignHorizontalJustifyStart;
}> = [
  {
    value: 'left',
    title: '固定停靠左边缘',
    description: '所有悬浮锚点统一吸附在屏幕左侧边缘，便于固定肌肉记忆点击。',
    icon: AlignHorizontalJustifyStart,
  },
  {
    value: 'right',
    title: '固定停靠右边缘',
    description: '锚点集中停靠在屏幕右侧边缘，避开常见左侧导航栏。',
    icon: AlignHorizontalJustifyEnd,
  },
  {
    value: 'minMovement',
    title: '就近最小移动距离',
    description: '根据窗口所在屏幕半区自动选择距离最近的左或右边缘吸附。',
    icon: Compass,
  },
];

export function AnchorsPage() {
  const anchors = useConfigStore((s) => s.config.anchors);
  const updateAnchors = useConfigStore((s) => s.updateAnchors);

  return (
    <div data-testid="page-anchors" className="space-y-7">
      <header className="space-y-1">
        <h2 className="text-xl font-semibold tracking-tight text-[var(--text-primary)]">
          悬浮锚点
        </h2>
        <p className="text-sm text-[var(--text-secondary)]">
          当窗口被其他应用遮挡时在屏幕边缘生成智能悬浮图标，支持点击秒切、OLE 拖放文件唤起与 Z-Order 视觉分级。
        </p>
      </header>

      <SettingSection
        title="自动悬浮锚点与停靠策略"
        subtitle="控制锚点自动触发时机、停靠屏幕边缘及同时展示的最大数量"
        icon={<Anchor className="h-4 w-4" />}
      >
        <SettingCard
          title="窗口被遮挡时自动生成悬浮锚点"
          description="实时监测窗口矩形遮挡关系，自动为被覆盖的常用后台窗口生成边缘停靠气泡，移至前台后自动收起。"
          icon={<Anchor className="h-4 w-4" />}
          control={
            <Switch
              checked={anchors.autoEnabled}
              aria-label="窗口被遮挡时自动生成悬浮锚点"
              data-testid="anchors-auto-enabled"
              onCheckedChange={(autoEnabled) => updateAnchors({ autoEnabled })}
            />
          }
        />

        <SettingCard
          title="屏幕边缘停靠偏好"
          description="决定悬浮锚点吸附停靠的桌面侧边策略。"
        >
          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3" role="radiogroup" aria-label="屏幕边缘停靠偏好">
            {DOCK_OPTIONS.map((option) => {
              const Icon = option.icon;
              const selected = anchors.dockPreference === option.value;
              return (
                <button
                  key={option.value}
                  type="button"
                  role="radio"
                  aria-checked={selected}
                  data-testid={`anchors-dock-${option.value}`}
                  onClick={() => updateAnchors({ dockPreference: option.value })}
                  className={cn(
                    'flex cursor-pointer flex-col gap-2 rounded-[var(--radius-control)] border p-3 text-left transition-all duration-[var(--motion-fast)]',
                    'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-primary)]',
                    selected
                      ? 'border-[var(--accent-primary)] bg-[var(--accent-subtle)]'
                      : 'border-[var(--border-subtle)] bg-[var(--surface-control)] hover:border-[var(--border-strong)] hover:bg-[var(--surface-control-hover)]',
                  )}
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="inline-flex items-center gap-1.5 text-sm font-medium text-[var(--text-primary)]">
                      <Icon className="h-4 w-4 text-[var(--accent-primary)]" aria-hidden="true" />
                      <span>{option.title}</span>
                    </span>
                    {selected && <Badge variant="default">已选</Badge>}
                  </div>
                  <p className="text-xs leading-relaxed text-[var(--text-secondary)]">
                    {option.description}
                  </p>
                </button>
              );
            })}
          </div>
        </SettingCard>

        <SettingCard
          title="最大悬浮锚点数量上限"
          description="限制同一时间桌面最多显示的悬浮锚点数量（1–20 个），超出部分按最近活跃度自动淘汰。"
          icon={<Hash className="h-4 w-4" />}
          badge={<Badge variant="secondary">{anchors.maxCount} 个</Badge>}
          control={
            <div className="w-44">
              <Slider
                min={1}
                max={20}
                step={1}
                value={[anchors.maxCount]}
                aria-label="最大悬浮锚点数量上限"
                data-testid="anchors-max-count-slider"
                onValueChange={([maxCount]) => {
                  if (typeof maxCount === 'number') {
                    updateAnchors({ maxCount });
                  }
                }}
              />
            </div>
          }
        />
      </SettingSection>

      <SettingSection
        title="Z-Order 三维视觉分级与手势动作"
        subtitle="以尺寸、呼吸环与透明度直观映射窗口最近使用顺序，并定制中/右键快捷动作"
        icon={<Layers className="h-4 w-4" />}
      >
        <SettingCard
          title="按 Z-Order 深度自动缩放锚点尺寸"
          description="越接近最近活跃的窗口图标越大，深层后台窗口图标自动缩小，一眼辨识常用任务。"
          icon={<Layers className="h-4 w-4" />}
          control={
            <Switch
              checked={anchors.scaleByZOrder}
              aria-label="按 Z-Order 深度自动缩放锚点尺寸"
              data-testid="anchors-scale-zorder"
              onCheckedChange={(scaleByZOrder) => updateAnchors({ scaleByZOrder })}
            />
          }
        />

        <SettingCard
          title="最近活跃窗口高亮呼吸环"
          description="为上一个刚切换离焦的后台窗口锚点添加一圈柔和主题高亮环，方便双窗快速来回切屏。"
          icon={<Sparkles className="h-4 w-4" />}
          control={
            <Switch
              checked={anchors.highlightRingMru}
              aria-label="最近活跃窗口高亮呼吸环"
              data-testid="anchors-highlight-mru"
              onCheckedChange={(highlightRingMru) => updateAnchors({ highlightRingMru })}
            />
          }
        />

        <SettingCard
          title="按遮挡层级阶梯衰减不透明度"
          description="随窗口被遮挡层级递增逐步降低锚点不透明度，减少无关后台窗口的视觉干扰。"
          icon={<Eye className="h-4 w-4" />}
          control={
            <Switch
              checked={anchors.fadeByZOrder}
              aria-label="按遮挡层级阶梯衰减不透明度"
              data-testid="anchors-fade-zorder"
              onCheckedChange={(fadeByZOrder) => updateAnchors({ fadeByZOrder })}
            />
          }
        />

        <SettingCard
          title="同应用多窗口标题显示策略"
          description="控制何时在悬浮图标旁展开精简标题胶囊，便于区分同一浏览器的多个文档窗口。"
          icon={<Tag className="h-4 w-4" />}
          control={
            <Select
              value={anchors.titleDisplayMode}
              onValueChange={(value) =>
                updateAnchors({ titleDisplayMode: value as AnchorTitleDisplayMode })
              }
            >
              <SelectTrigger
                className="w-48"
                aria-label="同应用多窗口标题显示策略"
                data-testid="anchors-title-mode-select"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="multiWindowOnly">仅同名多窗口显示</SelectItem>
                <SelectItem value="always">始终显示标题胶囊</SelectItem>
                <SelectItem value="never">仅显示图标</SelectItem>
              </SelectContent>
            </Select>
          }
        />

        <SettingCard
          title="鼠标右键点击锚点动作"
          description="自定义鼠标右键点击悬浮锚点图标时执行的快捷操作。"
          icon={<MousePointerClick className="h-4 w-4" />}
          control={
            <Select
              value={anchors.rightClickAction}
              onValueChange={(value) =>
                updateAnchors({ rightClickAction: value as AnchorMouseAction })
              }
            >
              <SelectTrigger
                className="w-48"
                aria-label="鼠标右键点击锚点动作"
                data-testid="anchors-right-click-select"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="menu">弹出内联快捷菜单</SelectItem>
                <SelectItem value="minimize">最小化原窗口</SelectItem>
                <SelectItem value="close">关闭原窗口</SelectItem>
                <SelectItem value="none">无动作</SelectItem>
              </SelectContent>
            </Select>
          }
        />

        <SettingCard
          title="鼠标中键点击锚点动作"
          description="自定义鼠标滚轮中键点击悬浮锚点图标时执行的快捷清理操作。"
          icon={<MousePointer2 className="h-4 w-4" />}
          control={
            <Select
              value={anchors.middleClickAction}
              onValueChange={(value) =>
                updateAnchors({ middleClickAction: value as AnchorMouseAction })
              }
            >
              <SelectTrigger
                className="w-48"
                aria-label="鼠标中键点击锚点动作"
                data-testid="anchors-middle-click-select"
              >
                <SelectValue />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="close">关闭后台原窗口</SelectItem>
                <SelectItem value="minimize">最小化原窗口</SelectItem>
                <SelectItem value="menu">弹出快捷菜单</SelectItem>
                <SelectItem value="none">无动作</SelectItem>
              </SelectContent>
            </Select>
          }
        />

        <SettingCard
          title="自动避让屏幕正文与图片"
          description="自动感知桌面边缘文字排版与视觉主体区域，微调悬浮锚点垂直坐标防止遮挡内容。"
          icon={<Sparkles className="h-4 w-4" />}
          control={
            <Switch
              checked={anchors.autoMoveAvoidContent}
              aria-label="自动避让屏幕正文与图片"
              data-testid="anchors-auto-move"
              onCheckedChange={(autoMoveAvoidContent) =>
                updateAnchors({ autoMoveAvoidContent })
              }
            />
          }
        />
      </SettingSection>
    </div>
  );
}
