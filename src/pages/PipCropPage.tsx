import {
  EyeOff,
  Hand,
  Maximize,
  PictureInPicture2,
  ScanEye,
  Search,
  Sparkles,
  ZoomIn,
} from 'lucide-react';

import { SettingCard } from '@/components/business/SettingCard';
import { SettingSection } from '@/components/business/SettingSection';
import { Badge } from '@/components/ui/badge';
import { Slider } from '@/components/ui/slider';
import { Switch } from '@/components/ui/switch';
import { useI18n } from '@/lib/i18n';
import { useConfigStore } from '@/stores/useConfigStore';

export function PipCropPage() {
  const { t } = useI18n();
  const pip = useConfigStore((s) => s.config.pip);
  const updatePip = useConfigStore((s) => s.updatePip);

  return (
    <div data-testid="page-pip-crop" className="space-y-7">
      <header className="space-y-1">
        <h2 className="text-xl font-semibold tracking-tight text-[var(--text-primary)]">
          {t('pip.title')}
        </h2>
        <p className="text-sm text-[var(--text-secondary)]">{t('pip.subtitle')}</p>
      </header>

      <SettingSection
        title={t('pip.secCoreTitle')}
        subtitle={t('pip.secCoreSub')}
        icon={<PictureInPicture2 className="h-4 w-4" />}
      >
        <SettingCard
          title={t('pip.hideOriginalTitle')}
          description={t('pip.hideOriginalDesc')}
          icon={<EyeOff className="h-4 w-4" />}
          control={
            <Switch
              checked={pip.hideOriginalWindow}
              aria-label={t('pip.hideOriginalTitle')}
              data-testid="pip-hide-original"
              onCheckedChange={(hideOriginalWindow) => updatePip({ hideOriginalWindow })}
            />
          }
        />

        <SettingCard
          title={t('pip.hoverZoomTitle')}
          description={t('pip.hoverZoomDesc')}
          icon={<ZoomIn className="h-4 w-4" />}
          badge={<Badge variant="secondary">{pip.hoverZoomScale.toFixed(2)}×</Badge>}
          control={
            <div className="w-44">
              <Slider
                min={1.0}
                max={2.5}
                step={0.05}
                value={[pip.hoverZoomScale]}
                aria-label={t('pip.hoverZoomTitle')}
                data-testid="pip-hover-zoom-slider"
                onValueChange={([hoverZoomScale]) => {
                  if (typeof hoverZoomScale === 'number') {
                    updatePip({ hoverZoomScale: Math.round(hoverZoomScale * 100) / 100 });
                  }
                }}
              />
            </div>
          }
        />
      </SettingSection>

      <SettingSection
        title={t('pip.secInteractTitle')}
        subtitle={t('pip.secInteractSub')}
        icon={<ScanEye className="h-4 w-4" />}
      >
        <SettingCard
          title={t('pip.magnifierEnableTitle')}
          description={t('pip.magnifierEnableDesc')}
          icon={<Search className="h-4 w-4" />}
          control={
            <Switch
              checked={pip.magnifierEnabled}
              aria-label={t('pip.magnifierEnableTitle')}
              data-testid="pip-magnifier-enabled"
              onCheckedChange={(magnifierEnabled) => updatePip({ magnifierEnabled })}
            />
          }
        />

        <SettingCard
          title={t('pip.magnifierSizeTitle')}
          description={t('pip.magnifierSizeDesc')}
          icon={<Maximize className="h-4 w-4" />}
          badge={<Badge variant="secondary">{pip.magnifierSizePx} px</Badge>}
          disabled={!pip.magnifierEnabled}
          control={
            <div className="w-44">
              <Slider
                min={120}
                max={360}
                step={10}
                disabled={!pip.magnifierEnabled}
                value={[pip.magnifierSizePx]}
                aria-label={t('pip.magnifierSizeTitle')}
                data-testid="pip-magnifier-size-slider"
                onValueChange={([magnifierSizePx]) => {
                  if (typeof magnifierSizePx === 'number') {
                    updatePip({ magnifierSizePx });
                  }
                }}
              />
            </div>
          }
        />

        <SettingCard
          title={t('pip.magnifierZoomTitle')}
          description={t('pip.magnifierZoomDesc')}
          icon={<ZoomIn className="h-4 w-4" />}
          badge={<Badge variant="secondary">{pip.magnifierZoom.toFixed(2)}×</Badge>}
          disabled={!pip.magnifierEnabled}
          control={
            <div className="w-44">
              <Slider
                min={1.5}
                max={4.0}
                step={0.25}
                disabled={!pip.magnifierEnabled}
                value={[pip.magnifierZoom]}
                aria-label={t('pip.magnifierZoomTitle')}
                data-testid="pip-magnifier-zoom-slider"
                onValueChange={([magnifierZoom]) => {
                  if (typeof magnifierZoom === 'number') {
                    updatePip({ magnifierZoom: Math.round(magnifierZoom * 100) / 100 });
                  }
                }}
              />
            </div>
          }
        />

        <SettingCard
          title={t('pip.smartDragTitle')}
          description={t('pip.smartDragDesc')}
          icon={<Hand className="h-4 w-4" />}
          control={
            <Switch
              checked={pip.smartDragEnabled}
              aria-label={t('pip.smartDragTitle')}
              data-testid="pip-smart-drag"
              onCheckedChange={(smartDragEnabled) => updatePip({ smartDragEnabled })}
            />
          }
        />

        <SettingCard
          title={t('pip.autoMoveTitle')}
          description={t('pip.autoMoveDesc')}
          icon={<Sparkles className="h-4 w-4" />}
          control={
            <Switch
              checked={pip.autoMoveAvoidContent}
              aria-label={t('pip.autoMoveTitle')}
              data-testid="pip-auto-move"
              onCheckedChange={(autoMoveAvoidContent) => updatePip({ autoMoveAvoidContent })}
            />
          }
        />
      </SettingSection>
    </div>
  );
}
