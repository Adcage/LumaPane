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
import { useI18n } from '@/lib/i18n';
import { useConfigStore } from '@/stores/useConfigStore';

export function DarkGlassPage() {
  const { t } = useI18n();
  const filters = useConfigStore((s) => s.config.filters);
  const runtimeStatus = useConfigStore((s) => s.runtimeStatus);
  const updateFilters = useConfigStore((s) => s.updateFilters);

  const gpu = runtimeStatus?.gpu ?? null;
  const activeOverlays = runtimeStatus?.filterOverlayCount ?? 0;

  return (
    <div data-testid="page-dark-glass" className="space-y-7">
      <header className="space-y-1">
        <h2 className="text-xl font-semibold tracking-tight text-[var(--text-primary)]">
          {t('filters.title')}
        </h2>
        <p className="text-sm text-[var(--text-secondary)]">{t('filters.subtitle')}</p>
      </header>

      <SettingSection
        title={t('filters.secGpuTitle')}
        subtitle={t('filters.secGpuSub')}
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
                      {t('filters.gpuVramSummary', {
                        mb: gpu.dedicatedVideoMemoryMb,
                        count: activeOverlays,
                      })}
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
                    <span>
                      {gpu.d3d11Supported ? t('filters.d3dReady') : t('filters.d3dUnavailable')}
                    </span>
                  </Badge>
                  <Badge variant={gpu.wgcSupported ? 'success' : 'warning'}>
                    {gpu.wgcSupported ? (
                      <CheckCircle2 className="h-3 w-3" aria-hidden="true" />
                    ) : (
                      <XCircle className="h-3 w-3" aria-hidden="true" />
                    )}
                    <span>
                      {gpu.wgcSupported ? t('filters.wgcReady') : t('filters.wgcUnavailable')}
                    </span>
                  </Badge>
                </div>
              </div>
            </div>
          ) : (
            <div className="flex items-center gap-3 text-xs text-[var(--text-secondary)]">
              <Cpu className="h-4 w-4 shrink-0 text-[var(--text-muted)]" aria-hidden="true" />
              <span>{t('filters.gpuNoAdapter', { count: activeOverlays })}</span>
            </div>
          )}
        </div>
      </SettingSection>

      <SettingSection
        title={t('filters.secDarkTitle')}
        subtitle={t('filters.secDarkSub')}
        icon={<Moon className="h-4 w-4" />}
      >
        <SettingCard
          title={t('filters.darkAutoExemptTitle')}
          description={t('filters.darkAutoExemptDesc')}
          icon={<Moon className="h-4 w-4" />}
          control={
            <Switch
              checked={filters.darkAutoExemptNativeDark}
              aria-label={t('filters.darkAutoExemptTitle')}
              data-testid="filters-dark-auto-exempt"
              onCheckedChange={(darkAutoExemptNativeDark) =>
                updateFilters({ darkAutoExemptNativeDark })
              }
            />
          }
        />

        <SettingCard
          title={t('filters.darkPreserveTitle')}
          description={t('filters.darkPreserveDesc')}
          icon={<ImageIcon className="h-4 w-4" />}
          control={
            <Switch
              checked={filters.darkSmartPreserveImages}
              aria-label={t('filters.darkPreserveTitle')}
              data-testid="filters-dark-preserve-images"
              onCheckedChange={(darkSmartPreserveImages) =>
                updateFilters({ darkSmartPreserveImages })
              }
            />
          }
        />
      </SettingSection>

      <SettingSection
        title={t('filters.secGlassTitle')}
        subtitle={t('filters.secGlassSub')}
        icon={<Sparkles className="h-4 w-4" />}
      >
        <SettingCard
          title={t('filters.blurRadiusTitle')}
          description={t('filters.blurRadiusDesc')}
          icon={<Sparkles className="h-4 w-4" />}
          badge={<Badge variant="secondary">{Math.round(filters.glassBlurRadius)} px</Badge>}
          control={
            <div className="w-44">
              <Slider
                min={2}
                max={48}
                step={1}
                value={[filters.glassBlurRadius]}
                aria-label={t('filters.blurRadiusTitle')}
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
          title={t('filters.bgOpacityTitle')}
          description={t('filters.bgOpacityDesc')}
          icon={<Layers className="h-4 w-4" />}
          badge={<Badge variant="secondary">{Math.round(filters.glassBgOpacity * 100)}%</Badge>}
          control={
            <div className="w-44">
              <Slider
                min={0.05}
                max={0.95}
                step={0.05}
                value={[filters.glassBgOpacity]}
                aria-label={t('filters.bgOpacityTitle')}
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
          title={t('filters.textOpacityTitle')}
          description={t('filters.textOpacityDesc')}
          icon={<Type className="h-4 w-4" />}
          badge={<Badge variant="secondary">{Math.round(filters.glassTextOpacity * 100)}%</Badge>}
          control={
            <div className="w-44">
              <Slider
                min={0.4}
                max={1.0}
                step={0.05}
                value={[filters.glassTextOpacity]}
                aria-label={t('filters.textOpacityTitle')}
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
          title={t('filters.imageOpacityTitle')}
          description={t('filters.imageOpacityDesc')}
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
                aria-label={t('filters.imageOpacityTitle')}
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
