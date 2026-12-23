import {
  Droplets,
  Eye,
  Frame,
  Maximize2,
  MousePointerClick,
  Pin,
  SquareRoundCorner,
  Timer,
} from 'lucide-react';

import { ColorSwatchPicker } from '@/components/business/ColorSwatchPicker';
import { SettingCard } from '@/components/business/SettingCard';
import { SettingSection } from '@/components/business/SettingSection';
import { Badge } from '@/components/ui/badge';
import { Slider } from '@/components/ui/slider';
import { Switch } from '@/components/ui/switch';
import { cn } from '@/lib/utils';
import { useConfigStore } from '@/stores/useConfigStore';

function hexToRgba(hex: string, alpha: number): string {
  const clean = hex.replace('#', '');
  if (!/^[0-9a-fA-F]{6}$/.test(clean)) {
    return 'var(--accent-primary)';
  }
  const r = parseInt(clean.slice(0, 2), 16);
  const g = parseInt(clean.slice(2, 4), 16);
  const b = parseInt(clean.slice(4, 6), 16);
  return `rgba(${r}, ${g}, ${b}, ${alpha})`;
}

export function TopmostOpacityPage() {
  const topmost = useConfigStore((s) => s.config.topmost);
  const opacity = useConfigStore((s) => s.config.opacity);
  const updateTopmost = useConfigStore((s) => s.updateTopmost);
  const updateOpacity = useConfigStore((s) => s.updateOpacity);

  const borderOpacityPercent = Math.round(topmost.borderOpacity * 100);
  const previewBorderColor = topmost.borderEnabled
    ? hexToRgba(topmost.borderColor, topmost.borderOpacity)
    : 'transparent';

  return (
    <div data-testid="page-topmost-opacity" className="space-y-7">
      <header className="space-y-1">
        <h2 className="text-xl font-semibold tracking-tight text-[var(--text-primary)]">
          置顶与透明度
        </h2>
        <p className="text-sm text-[var(--text-secondary)]">
          配置窗口置顶的 Direct2D 抗锯齿外扩描边样式，以及无级半透明与鼠标悬停渐显参数。
        </p>
      </header>

      <SettingSection
        title="置顶高亮外框实时预览与参数"
        subtitle="调整颜色、线宽与圆角适配时，上方迷你窗口与桌面已置顶窗口将同步响应"
        icon={<Pin className="h-4 w-4" />}
      >
        {/* Live Topmost Border Preview Card */}
        <div className="rounded-[var(--radius-card)] border border-[var(--border-subtle)] bg-[var(--surface-card)] p-4 shadow-[var(--shadow-card)]">
          <div className="flex flex-col items-center justify-center rounded-[var(--radius-control)] bg-[var(--surface-canvas)] p-6">
            <div
              data-testid="topmost-border-preview"
              data-border-enabled={topmost.borderEnabled ? 'true' : 'false'}
              data-rounded={topmost.adaptRoundedCorners ? 'true' : 'false'}
              className={cn(
                'w-full max-w-sm overflow-hidden bg-[var(--surface-elevated)] shadow-[var(--shadow-popover)] transition-all duration-[var(--motion-fast)]',
                topmost.adaptRoundedCorners ? 'rounded-xl' : 'rounded-none',
              )}
              style={{
                borderStyle: 'solid',
                borderWidth: topmost.borderEnabled ? `${topmost.borderWidth}px` : '1px',
                borderColor: topmost.borderEnabled
                  ? previewBorderColor
                  : 'var(--border-subtle)',
                boxShadow: topmost.borderEnabled
                  ? `0 0 0 1px ${previewBorderColor}`
                  : undefined,
              }}
            >
              <div className="flex items-center justify-between border-b border-[var(--border-subtle)] bg-[var(--surface-mica)] px-3 py-2">
                <div className="flex items-center gap-2">
                  <Pin className="h-3.5 w-3.5 text-[var(--accent-primary)]" aria-hidden="true" />
                  <span className="text-xs font-medium text-[var(--text-primary)]">
                    已置顶窗口预览
                  </span>
                </div>
                <Badge variant={topmost.borderEnabled ? 'default' : 'secondary'}>
                  {topmost.borderEnabled
                    ? `${topmost.borderWidth}px · ${borderOpacityPercent}%`
                    : '描边已关闭'}
                </Badge>
              </div>
              <div className="space-y-1.5 px-4 py-4 text-xs text-[var(--text-secondary)]">
                <div className="h-2.5 w-3/4 rounded-full bg-[var(--surface-control)]" />
                <div className="h-2.5 w-1/2 rounded-full bg-[var(--surface-control)]" />
              </div>
            </div>
          </div>
        </div>

        <SettingCard
          title="启用置顶高亮描边"
          description="为置顶中的窗口绘制紧贴外框的 Direct2D 抗锯齿指示边框，不裁切窗口内容且不遮挡右键菜单。"
          icon={<Frame className="h-4 w-4" />}
          control={
            <Switch
              checked={topmost.borderEnabled}
              aria-label="启用置顶高亮描边"
              data-testid="topmost-border-enabled"
              onCheckedChange={(borderEnabled) => updateTopmost({ borderEnabled })}
            />
          }
        />

        <SettingCard
          title="高亮边框颜色"
          description="选择预设 Windows 11 主题色或输入自定义 #RRGGBB 十六进制色值。"
          disabled={!topmost.borderEnabled}
        >
          <ColorSwatchPicker
            value={topmost.borderColor}
            disabled={!topmost.borderEnabled}
            onChange={(borderColor) => updateTopmost({ borderColor })}
            testId="topmost-border-color"
          />
        </SettingCard>

        <SettingCard
          title="描边线宽"
          description="调节置顶外扩高亮边框的像素粗细（1–8 px）。"
          badge={<Badge variant="secondary">{topmost.borderWidth} px</Badge>}
          disabled={!topmost.borderEnabled}
          control={
            <div className="w-44">
              <Slider
                min={1}
                max={8}
                step={1}
                disabled={!topmost.borderEnabled}
                value={[topmost.borderWidth]}
                aria-label="描边线宽"
                data-testid="topmost-border-width-slider"
                onValueChange={([borderWidth]) => {
                  if (typeof borderWidth === 'number') {
                    updateTopmost({ borderWidth });
                  }
                }}
              />
            </div>
          }
        />

        <SettingCard
          title="描边不透明度"
          description="调节高亮描边的视觉通透度（10%–100%）。"
          badge={<Badge variant="secondary">{borderOpacityPercent}%</Badge>}
          disabled={!topmost.borderEnabled}
          control={
            <div className="w-44">
              <Slider
                min={0.1}
                max={1.0}
                step={0.05}
                disabled={!topmost.borderEnabled}
                value={[topmost.borderOpacity]}
                aria-label="描边不透明度"
                data-testid="topmost-border-opacity-slider"
                onValueChange={([borderOpacity]) => {
                  if (typeof borderOpacity === 'number') {
                    updateTopmost({
                      borderOpacity: Math.round(borderOpacity * 100) / 100,
                    });
                  }
                }}
              />
            </div>
          }
        />

        <SettingCard
          title="适配 Windows 11 窗口圆角"
          description="读取目标窗口 DWM 圆角属性并精确贴合曲线轮廓，关闭则采用直角外框。"
          icon={<SquareRoundCorner className="h-4 w-4" />}
          disabled={!topmost.borderEnabled}
          control={
            <Switch
              checked={topmost.adaptRoundedCorners}
              disabled={!topmost.borderEnabled}
              aria-label="适配 Windows 11 窗口圆角"
              data-testid="topmost-adapt-corners"
              onCheckedChange={(adaptRoundedCorners) =>
                updateTopmost({ adaptRoundedCorners })
              }
            />
          }
        />

        <SettingCard
          title="窗口最大化时自动暂停置顶"
          description="避免最大化全屏阅读或剪辑时置顶窗口遮挡其他弹窗，还原窗口尺寸后自动恢复置顶。"
          icon={<Maximize2 className="h-4 w-4" />}
          control={
            <Switch
              checked={topmost.pauseWhenMaximized}
              aria-label="窗口最大化时自动暂停置顶"
              data-testid="topmost-pause-maximized"
              onCheckedChange={(pauseWhenMaximized) =>
                updateTopmost({ pauseWhenMaximized })
              }
            />
          }
        />
      </SettingSection>

      <SettingSection
        title="无级透明度与悬停渐显"
        subtitle="支持一键切换半透明参考对照，以及鼠标移入自动恢复清晰可见"
        icon={<Droplets className="h-4 w-4" />}
      >
        <SettingCard
          title="快捷键默认透明度"
          description="通过快捷键一键启用半透明时套用的目标不透明度（10%–100%）。"
          icon={<Eye className="h-4 w-4" />}
          badge={<Badge variant="secondary">{opacity.defaultOpacityPercent}%</Badge>}
          control={
            <div className="w-44">
              <Slider
                min={10}
                max={100}
                step={1}
                value={[opacity.defaultOpacityPercent]}
                aria-label="快捷键默认透明度"
                data-testid="opacity-default-slider"
                onValueChange={([defaultOpacityPercent]) => {
                  if (typeof defaultOpacityPercent === 'number') {
                    updateOpacity({ defaultOpacityPercent });
                  }
                }}
              />
            </div>
          }
        />

        <SettingCard
          title="鼠标移入平滑恢复 100% 不透明"
          description="当光标停留在半透明窗口上方时平滑恢复完全清晰，移开后恢复原半透明比例。"
          icon={<MousePointerClick className="h-4 w-4" />}
          control={
            <Switch
              checked={opacity.restoreOnMouseHover}
              aria-label="鼠标移入平滑恢复 100% 不透明"
              data-testid="opacity-restore-on-hover"
              onCheckedChange={(restoreOnMouseHover) =>
                updateOpacity({ restoreOnMouseHover })
              }
            />
          }
        />

        <SettingCard
          title="悬停渐显过渡时长"
          description="控制鼠标移入/移出半透明窗口时的缓动动画时长（50–600 ms）。"
          icon={<Timer className="h-4 w-4" />}
          badge={<Badge variant="secondary">{opacity.hoverFadeDurationMs} ms</Badge>}
          disabled={!opacity.restoreOnMouseHover}
          control={
            <div className="w-44">
              <Slider
                min={50}
                max={600}
                step={10}
                disabled={!opacity.restoreOnMouseHover}
                value={[opacity.hoverFadeDurationMs]}
                aria-label="悬停渐显过渡时长"
                data-testid="opacity-fade-duration-slider"
                onValueChange={([hoverFadeDurationMs]) => {
                  if (typeof hoverFadeDurationMs === 'number') {
                    updateOpacity({ hoverFadeDurationMs });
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
