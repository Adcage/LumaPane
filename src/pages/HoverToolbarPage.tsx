import { ChevronDown, Minus, Palette, PanelTop, Timer } from 'lucide-react';

import { SettingCard } from '@/components/business/SettingCard';
import { SettingSection } from '@/components/business/SettingSection';
import { ToolbarPreviewMock } from '@/components/business/ToolbarPreviewMock';
import { Badge } from '@/components/ui/badge';
import { Slider } from '@/components/ui/slider';
import { Switch } from '@/components/ui/switch';
import type { ToolbarTheme, ToolbarTriggerMode } from '@/lib/ipc';
import { cn } from '@/lib/utils';
import { useConfigStore } from '@/stores/useConfigStore';

const TRIGGER_MODE_OPTIONS: ReadonlyArray<{
  value: ToolbarTriggerMode;
  title: string;
  description: string;
}> = [
  {
    value: 'centerArrow',
    title: '顶部居中下拉箭头',
    description: '在窗口标题栏顶边居中显示轻盈下拉感应翼，悬停即展开胶囊操作条。',
  },
  {
    value: 'minimizeButton',
    title: '融合最小化按钮悬停',
    description: '将感应区自然融合至窗口右上角最小化按钮，不占用标题栏额外视觉空间。',
  },
];

const THEME_OPTIONS: ReadonlyArray<{
  value: ToolbarTheme;
  title: string;
  description: string;
  previewClass: string;
}> = [
  {
    value: 'dark',
    title: '深邃暗黑',
    description: '高对比磨砂黑胶囊，适配各类浅色与深色应用标题栏',
    previewClass:
      'bg-[var(--surface-toolbar-dark)] text-[var(--text-toolbar-dark)] border-[var(--border-strong)]',
  },
  {
    value: 'light',
    title: '清透浅色',
    description: '明亮通透的浅色胶囊，自然融入浅色 Fluent 桌面',
    previewClass:
      'bg-[var(--surface-toolbar-light)] text-[var(--text-toolbar-light)] border-[var(--border-strong)]',
  },
  {
    value: 'accent',
    title: '系统强调色',
    description: '采用 Windows 主题强调色，醒目直观便于快速定位',
    previewClass:
      'bg-[var(--accent-primary)] text-[var(--text-on-accent)] border-transparent',
  },
];

export function HoverToolbarPage() {
  const hoverToolbar = useConfigStore((s) => s.config.hoverToolbar);
  const updateHoverToolbar = useConfigStore((s) => s.updateHoverToolbar);

  return (
    <div data-testid="page-hover-toolbar" className="space-y-7">
      <header className="space-y-1">
        <h2 className="text-xl font-semibold tracking-tight text-[var(--text-primary)]">
          顶部工具栏
        </h2>
        <p className="text-sm text-[var(--text-secondary)]">
          定制原生零焦点抢占悬浮工具栏的触发位置、按钮排序显隐与胶囊配色主题。
        </p>
      </header>

      <SettingSection
        title="全局开关与实时交互预览"
        subtitle="所调即所得：拖拽下方排序手柄或开关按钮，预览窗口与桌面悬浮栏将同步更新"
        icon={<PanelTop className="h-4 w-4" />}
      >
        <SettingCard
          title="启用窗口顶部悬浮工具栏"
          description="鼠标悬停于窗口顶边触发区时浮出快捷胶囊栏，全程采用 WS_EX_NOACTIVATE 绝不抢占输入焦点。"
          icon={<PanelTop className="h-4 w-4" />}
          control={
            <Switch
              checked={hoverToolbar.enabled}
              aria-label="启用窗口顶部悬浮工具栏"
              data-testid="toolbar-enabled-switch"
              onCheckedChange={(enabled) => updateHoverToolbar({ enabled })}
            />
          }
        />

        <div className="rounded-[var(--radius-card)] border border-[var(--border-subtle)] bg-[var(--surface-card)] p-4 shadow-[var(--shadow-card)]">
          <ToolbarPreviewMock
            triggerMode={hoverToolbar.triggerMode}
            theme={hoverToolbar.theme}
            buttons={hoverToolbar.buttons}
            disabled={!hoverToolbar.enabled}
            onButtonsChange={(buttons) => updateHoverToolbar({ buttons })}
          />
        </div>
      </SettingSection>

      <SettingSection
        title="唤出形态与视觉主题"
        subtitle="调整触发入口、胶囊主题外观及防误触悬停延迟"
        icon={<Palette className="h-4 w-4" />}
      >
        <SettingCard
          title="触发入口形态"
          description="选择悬浮工具栏在目标窗口标题栏上的感应触发方式。"
          disabled={!hoverToolbar.enabled}
        >
          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2" role="radiogroup" aria-label="触发入口形态">
            {TRIGGER_MODE_OPTIONS.map((option) => {
              const selected = hoverToolbar.triggerMode === option.value;
              return (
                <button
                  key={option.value}
                  type="button"
                  role="radio"
                  aria-checked={selected}
                  disabled={!hoverToolbar.enabled}
                  data-testid={`toolbar-trigger-${option.value}`}
                  onClick={() => updateHoverToolbar({ triggerMode: option.value })}
                  className={cn(
                    'flex cursor-pointer flex-col gap-2 rounded-[var(--radius-control)] border p-3.5 text-left transition-all duration-[var(--motion-fast)]',
                    'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-primary)]',
                    'disabled:cursor-not-allowed disabled:opacity-50',
                    selected
                      ? 'border-[var(--accent-primary)] bg-[var(--accent-subtle)]'
                      : 'border-[var(--border-subtle)] bg-[var(--surface-control)] hover:border-[var(--border-strong)] hover:bg-[var(--surface-control-hover)]',
                  )}
                >
                  <div className="flex items-center justify-between gap-2">
                    <span className="inline-flex items-center gap-2 text-sm font-medium text-[var(--text-primary)]">
                      {option.value === 'centerArrow' ? (
                        <ChevronDown className="h-4 w-4 text-[var(--accent-primary)]" aria-hidden="true" />
                      ) : (
                        <Minus className="h-4 w-4 text-[var(--accent-primary)]" aria-hidden="true" />
                      )}
                      <span>{option.title}</span>
                    </span>
                    {selected && <Badge variant="default">当前</Badge>}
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
          title="胶囊外观主题"
          description="选择悬浮操作条胶囊的背景与文字配色方案。"
          disabled={!hoverToolbar.enabled}
        >
          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3" role="radiogroup" aria-label="胶囊外观主题">
            {THEME_OPTIONS.map((option) => {
              const selected = hoverToolbar.theme === option.value;
              return (
                <button
                  key={option.value}
                  type="button"
                  role="radio"
                  aria-checked={selected}
                  disabled={!hoverToolbar.enabled}
                  data-testid={`toolbar-theme-${option.value}`}
                  onClick={() => updateHoverToolbar({ theme: option.value })}
                  className={cn(
                    'flex cursor-pointer flex-col gap-2.5 rounded-[var(--radius-control)] border p-3 text-left transition-all duration-[var(--motion-fast)]',
                    'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-primary)]',
                    'disabled:cursor-not-allowed disabled:opacity-50',
                    selected
                      ? 'border-[var(--accent-primary)] bg-[var(--accent-subtle)]'
                      : 'border-[var(--border-subtle)] bg-[var(--surface-control)] hover:border-[var(--border-strong)] hover:bg-[var(--surface-control-hover)]',
                  )}
                >
                  <div
                    className={cn(
                      'inline-flex w-fit items-center gap-1 rounded-[var(--radius-pill)] border px-2.5 py-1 text-[11px] font-medium',
                      option.previewClass,
                    )}
                  >
                    <span>置顶</span>
                    <span>·</span>
                    <span>PiP</span>
                    <span>·</span>
                    <span>暗黑</span>
                  </div>
                  <div className="space-y-0.5">
                    <div className="flex items-center justify-between gap-1">
                      <span className="text-sm font-medium text-[var(--text-primary)]">
                        {option.title}
                      </span>
                      {selected && <Badge variant="default">已选</Badge>}
                    </div>
                    <p className="text-[11px] leading-relaxed text-[var(--text-secondary)]">
                      {option.description}
                    </p>
                  </div>
                </button>
              );
            })}
          </div>
        </SettingCard>

        <SettingCard
          title="悬停唤出延迟"
          description="鼠标停留在触发区超过该时长后才弹出悬浮条，避免光标快速划过窗口顶边时误触发。"
          icon={<Timer className="h-4 w-4" />}
          badge={<Badge variant="secondary">{hoverToolbar.hoverDelayMs} ms</Badge>}
          disabled={!hoverToolbar.enabled}
          control={
            <div className="w-44">
              <Slider
                min={50}
                max={1000}
                step={10}
                disabled={!hoverToolbar.enabled}
                value={[hoverToolbar.hoverDelayMs]}
                aria-label="悬停唤出延迟"
                data-testid="toolbar-hover-delay-slider"
                onValueChange={([hoverDelayMs]) => {
                  if (typeof hoverDelayMs === 'number') {
                    updateHoverToolbar({ hoverDelayMs });
                  }
                }}
              />
            </div>
          }
        />
      </SettingSection>
    </div>
  );
}
