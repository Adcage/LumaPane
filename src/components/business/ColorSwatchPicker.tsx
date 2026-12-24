import * as React from 'react';
import { Check, Palette } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { Popover, PopoverContent, PopoverTrigger } from '@/components/ui/popover';
import { useI18n, type I18nKey } from '@/lib/i18n';
import { cn } from '@/lib/utils';

export interface ColorSwatchPreset {
  label?: string;
  labelKey?: I18nKey;
  hex: string;
}

export const WIN11_PRESET_COLOR_SWATCHES: readonly ColorSwatchPreset[] = [
  { labelKey: 'colorPicker.preset.micaBlue', hex: '#3B82F6' },
  { labelKey: 'colorPicker.preset.skyCyan', hex: '#0EA5E9' },
  { labelKey: 'colorPicker.preset.emeraldGreen', hex: '#10B981' },
  { labelKey: 'colorPicker.preset.amberGold', hex: '#F59E0B' },
  { labelKey: 'colorPicker.preset.coralRed', hex: '#EF4444' },
  { labelKey: 'colorPicker.preset.rosePink', hex: '#EC4899' },
  { labelKey: 'colorPicker.preset.violet', hex: '#8B5CF6' },
  { labelKey: 'colorPicker.preset.indigo', hex: '#6366F1' },
] as const;

const HEX_COLOR_PATTERN = /^#[0-9a-fA-F]{6}$/;

export interface ColorSwatchPickerProps {
  value: string;
  onChange: (hex: string) => void;
  disabled?: boolean;
  presets?: readonly ColorSwatchPreset[];
  className?: string;
  testId?: string;
}

export function ColorSwatchPicker({
  value,
  onChange,
  disabled = false,
  presets = WIN11_PRESET_COLOR_SWATCHES,
  className,
  testId = 'color-swatch-picker',
}: ColorSwatchPickerProps) {
  const { t } = useI18n();
  const normalizedValue = value.toUpperCase();
  const [draftHex, setDraftHex] = React.useState(normalizedValue);
  const [hexError, setHexError] = React.useState<string | null>(null);

  React.useEffect(() => {
    setDraftHex(value.toUpperCase());
    setHexError(null);
  }, [value]);

  const handleSelectSwatch = (hex: string) => {
    if (disabled) return;
    const upper = hex.toUpperCase();
    setDraftHex(upper);
    setHexError(null);
    onChange(upper);
  };

  const handleHexInputChange = (raw: string) => {
    const trimmed = raw.trim();
    const withPrefix =
      trimmed.length > 0 && !trimmed.startsWith('#') ? `#${trimmed}` : trimmed;
    setDraftHex(withPrefix);

    if (HEX_COLOR_PATTERN.test(withPrefix)) {
      const upper = withPrefix.toUpperCase();
      setHexError(null);
      onChange(upper);
    } else {
      setHexError(t('colorPicker.invalidHex'));
    }
  };

  const previewColor = HEX_COLOR_PATTERN.test(draftHex) ? draftHex : normalizedValue;

  return (
    <div data-testid={testId} className={cn('space-y-2', className)}>
      <div className="flex flex-wrap items-center gap-2">
        <div className="flex flex-wrap items-center gap-1.5" role="radiogroup" aria-label={t('colorPicker.presetsAria')}>
          {presets.map((swatch) => {
            const swatchUpper = swatch.hex.toUpperCase();
            const isSelected = normalizedValue === swatchUpper;
            const swatchLabel = swatch.labelKey
              ? t(swatch.labelKey)
              : (swatch.label ?? swatchUpper);
            return (
              <button
                key={swatchUpper}
                type="button"
                role="radio"
                aria-checked={isSelected}
                aria-label={`${swatchLabel} ${swatchUpper}`}
                disabled={disabled}
                data-testid={`color-swatch-${swatchUpper.slice(1).toLowerCase()}`}
                onClick={() => handleSelectSwatch(swatchUpper)}
                className={cn(
                  'relative flex h-6 w-6 cursor-pointer items-center justify-center rounded-full border transition-transform duration-[var(--motion-fast)]',
                  'border-[var(--border-strong)] hover:scale-110',
                  'focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-primary)] focus-visible:ring-offset-1',
                  'disabled:cursor-not-allowed disabled:opacity-50',
                  isSelected && 'ring-2 ring-[var(--accent-primary)] ring-offset-2 ring-offset-[var(--surface-card)]',
                )}
                style={{ backgroundColor: swatchUpper }}
              >
                {isSelected && (
                  <Check
                    className="h-3.5 w-3.5 text-[var(--text-on-accent)] drop-shadow-xs"
                    aria-hidden="true"
                  />
                )}
              </button>
            );
          })}
        </div>

        <div className="flex items-center gap-1.5">
          <span
            aria-hidden="true"
            data-testid={`${testId}-preview-dot`}
            className="h-5 w-5 shrink-0 rounded-full border border-[var(--border-strong)] shadow-xs"
            style={{ backgroundColor: previewColor }}
          />
          <Input
            value={draftHex}
            disabled={disabled}
            invalid={hexError !== null}
            maxLength={7}
            spellCheck={false}
            aria-label={t('colorPicker.hexInputAria')}
            data-testid={`${testId}-hex-input`}
            onChange={(event) => handleHexInputChange(event.target.value)}
            className="h-8 w-24 font-mono text-xs uppercase"
          />
          <Popover>
            <PopoverTrigger asChild>
              <Button
                variant="secondary"
                size="icon"
                disabled={disabled}
                aria-label={t('colorPicker.openPaletteAria')}
                data-testid={`${testId}-popover-trigger`}
              >
                <Palette className="h-3.5 w-3.5" aria-hidden="true" />
              </Button>
            </PopoverTrigger>
            <PopoverContent align="end" className="w-64 space-y-3">
              <div className="flex items-center justify-between">
                <span className="text-xs font-semibold text-[var(--text-primary)]">
                  {t('colorPicker.paletteTitle')}
                </span>
                <span className="font-mono text-xs text-[var(--text-muted)]">
                  {previewColor}
                </span>
              </div>
              <div className="grid grid-cols-2 gap-1.5">
                {presets.map((swatch) => {
                  const swatchUpper = swatch.hex.toUpperCase();
                  const isSelected = normalizedValue === swatchUpper;
                  const swatchLabel = swatch.labelKey
                    ? t(swatch.labelKey)
                    : (swatch.label ?? swatchUpper);
                  return (
                    <button
                      key={`pop-${swatchUpper}`}
                      type="button"
                      onClick={() => handleSelectSwatch(swatchUpper)}
                      className={cn(
                        'flex cursor-pointer items-center gap-2 rounded-[var(--radius-control)] border px-2 py-1.5 text-left text-xs transition-colors',
                        isSelected
                          ? 'border-[var(--accent-primary)] bg-[var(--accent-subtle)] text-[var(--text-primary)]'
                          : 'border-[var(--border-subtle)] bg-[var(--surface-control)] text-[var(--text-secondary)] hover:bg-[var(--surface-control-hover)]',
                      )}
                    >
                      <span
                        className="h-3.5 w-3.5 shrink-0 rounded-full border border-[var(--border-strong)]"
                        style={{ backgroundColor: swatchUpper }}
                        aria-hidden="true"
                      />
                      <span className="truncate">{swatchLabel}</span>
                    </button>
                  );
                })}
              </div>
            </PopoverContent>
          </Popover>
        </div>
      </div>

      {hexError && (
        <p role="alert" className="text-xs text-[var(--status-danger)]">
          {hexError}
        </p>
      )}
    </div>
  );
}
