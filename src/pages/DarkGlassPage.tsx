import {
  CheckCircle2,
  Cpu,
  Image as ImageIcon,
  Layers,
  Moon,
  Sparkles,
  Type,
  XCircle,
} from 'lucide-react';

import { SettingCard } from '@/components/business/SettingCard';
import { SettingSection } from '@/components/business/SettingSection';
import { Badge } from '@/components/ui/badge';
import { Slider } from '@/components/ui/slider';
import { Switch } from '@/components/ui/switch';
import { useConfigStore } from '@/stores/useConfigStore';

export function DarkGlassPage() {
  const filters = useConfigStore((s) => s.config.filters);
  const runtimeStatus = useConfigStore((s) => s.runtimeStatus);
  const updateFilters = useConfigStore((s) => s.updateFilters);

  const gpu = runtimeStatus?.gpu ?? null;
  const activeOverlays = runtimeStatus?.filterOverlayCount ?? 0;

  return (
    <div data-testid="page-dark-glass" className="space-y-7">
      <header className="space-y-1">
        <h2 className="text-xl font-semibold tracking-tight text-[var(--text-primary)]">
          暗黑与毛玻璃
        </h2>
        <p className="text-sm text-[var(--text-secondary)]">
          管理 Direct3D 11 + HLSL 智能暗黑护眼反转与三层语义分割毛玻璃透视参数。
        </p>
      </header>

      <SettingSection
        title="Direct3D 11 硬件加速诊断"
        subtitle="基于 Windows.Graphics.Capture + DirectComposition 实现零拷贝低功耗滤镜合成"
        icon={<Cpu className="h-4 w-4" />}
      >
        <div
          data-testid="gpu-diagnostic-card"
          className="rounded-[var(--radius-card)] border border-[var(--border-subtle)] bg-[var(--surface-card)] p-4 shadow-[var(--shadow-card)]"
        >
          {gpu ? (
            <div className="space-y-3">
              <div className="flex flex-wrap items-start justify-between gap-3">
                <div className="flex items-start gap-3">
                  <span
                    className="flex h-9 w-9 shrink-0 items-center justify-center rounded-[var(--radius-control)] bg-[var(--accent-subtle)] text-[var(--accent-primary)]"
                    aria-hidden="true"
                  >
                    <Cpu className="h-4.5 w-4.5" />
                  </span>
                  <div className="space-y-0.5">
                    <div className="text-sm font-semibold text-[var(--text-primary)]">
                      {gpu.name}
                    </div>
                    <div className="text-xs text-[var(--text-muted)]">
                      专用显存 {gpu.dedicatedVideoMemoryMb} MB · 活跃着色器滤镜叠层{' '}
                      <span className="font-medium text-[var(--text-primary)]">
                        {activeOverlays}
                      </span>{' '}
                      个
                    </div>
                  </div>
                </div>

                <div className="flex flex-wrap items-center gap-1.5">
                  <Badge variant={gpu.d3d11Supported ? 'success' : 'danger'}>
                    {gpu.d3d11Supported ? (
                      <CheckCircle2 className="h-3 w-3" aria-hidden="true" />
                    ) : (
                      <XCircle className="h-3 w-3" aria-hidden="true" />
                    )}
                    <span>{gpu.d3d11Supported ? 'Direct3D 11 就绪' : 'Direct3D 11 不可用'}</span>
                  </Badge>
                  <Badge variant={gpu.wgcSupported ? 'success' : 'warning'}>
                    {gpu.wgcSupported ? (
                      <CheckCircle2 className="h-3 w-3" aria-hidden="true" />
                    ) : (
                      <XCircle className="h-3 w-3" aria-hidden="true" />
                    )}
                    <span>
                      {gpu.wgcSupported
                        ? 'Windows.Graphics.Capture 零拷贝'
                        : 'Windows.Graphics.Capture 不可用'}
                    </span>
                  </Badge>
                </div>
              </div>
            </div>
          ) : (
            <div className="flex items-center gap-3 text-xs text-[var(--text-secondary)]">
              <Cpu className="h-4 w-4 shrink-0 text-[var(--text-muted)]" aria-hidden="true" />
              <span>
                当前未探测到可用 Direct3D 11 硬件适配器（或内核仍在初始化中），活跃滤镜叠层：
                {activeOverlays} 个。
              </span>
            </div>
          )}
        </div>
      </SettingSection>

      <SettingSection
        title="智能暗黑模式"
        subtitle="为不支持深色主题的传统桌面软件提供低眩光 CIELAB 亮度反转与原色保护"
        icon={<Moon className="h-4 w-4" />}
      >
        <SettingCard
          title="原生深色界面自动豁免"
          description="开启前自动采样窗口亮度直方图，若目标窗口本身已为原生深色主题则跳过反转避免发白。"
          icon={<Moon className="h-4 w-4" />}
          control={
            <Switch
              checked={filters.darkAutoExemptNativeDark}
              aria-label="原生深色界面自动豁免"
              data-testid="filters-dark-auto-exempt"
              onCheckedChange={(darkAutoExemptNativeDark) =>
                updateFilters({ darkAutoExemptNativeDark })
              }
            />
          }
        />

        <SettingCard
          title="智能图片与高饱和色块原色保护"
          description="通过色相保真与高饱和度识别算法，保持文档配图、头像与图表色彩自然不反相。"
          icon={<ImageIcon className="h-4 w-4" />}
          control={
            <Switch
              checked={filters.darkSmartPreserveImages}
              aria-label="智能图片与高饱和色块原色保护"
              data-testid="filters-dark-preserve-images"
              onCheckedChange={(darkSmartPreserveImages) =>
                updateFilters({ darkSmartPreserveImages })
              }
            />
          }
        />
      </SettingSection>

      <SettingSection
        title="三层语义分割毛玻璃"
        subtitle="利用梯度掩码区分纯色背景、锐利文字与图片多媒体层，独立调节各层透光度"
        icon={<Sparkles className="h-4 w-4" />}
      >
        <SettingCard
          title="毛玻璃高斯模糊半径"
          description="控制毛玻璃背景双通可分离高斯模糊半径（2–48 px），数值越大磨砂质感越柔和。"
          icon={<Sparkles className="h-4 w-4" />}
          badge={<Badge variant="secondary">{Math.round(filters.glassBlurRadius)} px</Badge>}
          control={
            <div className="w-44">
              <Slider
                min={2}
                max={48}
                step={1}
                value={[filters.glassBlurRadius]}
                aria-label="毛玻璃高斯模糊半径"
                data-testid="filters-glass-blur-slider"
                onValueChange={([glassBlurRadius]) => {
                  if (typeof glassBlurRadius === 'number') {
                    updateFilters({ glassBlurRadius });
                  }
                }}
              />
            </div>
          }
        />

        <SettingCard
          title="纯色背景层透光不透明度"
          description="决定窗口大面积纯色空白区域的透光强度（5%–95%），数值越低背景越通透。"
          icon={<Layers className="h-4 w-4" />}
          badge={<Badge variant="secondary">{Math.round(filters.glassBgOpacity * 100)}%</Badge>}
          control={
            <div className="w-44">
              <Slider
                min={0.05}
                max={0.95}
                step={0.05}
                value={[filters.glassBgOpacity]}
                aria-label="纯色背景层透光不透明度"
                data-testid="filters-glass-bg-slider"
                onValueChange={([glassBgOpacity]) => {
                  if (typeof glassBgOpacity === 'number') {
                    updateFilters({
                      glassBgOpacity: Math.round(glassBgOpacity * 100) / 100,
                    });
                  }
                }}
              />
            </div>
          }
        />

        <SettingCard
          title="文字与锐利线条层保留度"
          description="保持正文、代码字符与表格细线高对比清晰可读（40%–100%）。"
          icon={<Type className="h-4 w-4" />}
          badge={<Badge variant="secondary">{Math.round(filters.glassTextOpacity * 100)}%</Badge>}
          control={
            <div className="w-44">
              <Slider
                min={0.4}
                max={1.0}
                step={0.05}
                value={[filters.glassTextOpacity]}
                aria-label="文字与锐利线条层保留度"
                data-testid="filters-glass-text-slider"
                onValueChange={([glassTextOpacity]) => {
                  if (typeof glassTextOpacity === 'number') {
                    updateFilters({
                      glassTextOpacity: Math.round(glassTextOpacity * 100) / 100,
                    });
                  }
                }}
              />
            </div>
          }
        />

        <SettingCard
          title="图片与多媒体层不透明度"
          description="调节窗口内嵌照片、视频与高色度卡片的保留不透明度（20%–100%）。"
          icon={<ImageIcon className="h-4 w-4" />}
          badge={
            <Badge variant="secondary">{Math.round(filters.glassImageOpacity * 100)}%</Badge>
          }
          control={
            <div className="w-44">
              <Slider
                min={0.2}
                max={1.0}
                step={0.05}
                value={[filters.glassImageOpacity]}
                aria-label="图片与多媒体层不透明度"
                data-testid="filters-glass-image-slider"
                onValueChange={([glassImageOpacity]) => {
                  if (typeof glassImageOpacity === 'number') {
                    updateFilters({
                      glassImageOpacity: Math.round(glassImageOpacity * 100) / 100,
                    });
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
