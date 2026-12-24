import * as React from 'react';
import { ChevronDown, ChevronUp } from 'lucide-react';

import { Button } from '@/components/ui/button';
import { useI18n } from '@/lib/i18n';
import { cn } from '@/lib/utils';

export interface StickyPreviewStageProps {
  title: string;
  badge?: React.ReactNode;
  sticky?: boolean;
  collapsible?: boolean;
  defaultCollapsed?: boolean;
  disabled?: boolean;
  testId?: string;
  className?: string;
  children: React.ReactNode;
}

/**
 * Shared live-preview container for Settings pages.
 * Pins smoothly to the top of `<main>` while scrolling settings below so every control change
 * remains immediately visible ("what you tune is what you see").
 */
export function StickyPreviewStage({
  title,
  badge,
  sticky = true,
  collapsible = true,
  defaultCollapsed = false,
  disabled = false,
  testId,
  className,
  children,
}: StickyPreviewStageProps) {
  const { t } = useI18n();
  const [collapsed, setCollapsed] = React.useState(defaultCollapsed);

  return (
    <div
      data-testid={testId}
      className={cn(
        sticky &&
          'sticky -top-6 z-20 -mx-2 rounded-b-[var(--radius-card)] bg-[var(--surface-main-canvas)]/90 px-2 pt-2 pb-3 backdrop-blur-md',
        className,
      )}
    >
      <div
        className={cn(
          'rounded-[var(--radius-card)] border border-[var(--border-strong)] bg-[var(--surface-card)] p-3.5 shadow-[var(--shadow-card)] transition-opacity',
          disabled && 'opacity-55',
        )}
      >
        <div className="flex flex-wrap items-center justify-between gap-2">
          <div className="flex min-w-0 items-center gap-2">
            <span
              aria-hidden="true"
              className="h-2 w-2 shrink-0 rounded-full bg-[var(--accent-primary)] shadow-[0_0_8px_var(--accent-primary)]"
            />
            <span className="truncate text-xs font-semibold text-[var(--text-primary)]">
              {title}
            </span>
          </div>
          <div className="flex shrink-0 items-center gap-2">
            {badge}
            {collapsible && (
              <Button
                type="button"
                size="sm"
                variant="ghost"
                data-testid={testId ? `${testId}-toggle` : undefined}
                onClick={() => setCollapsed((prev) => !prev)}
                className="h-6 px-2 text-[11px] text-[var(--text-secondary)]"
              >
                <span>{collapsed ? t('preview.expand') : t('preview.collapse')}</span>
                {collapsed ? (
                  <ChevronDown className="h-3.5 w-3.5" aria-hidden="true" />
                ) : (
                  <ChevronUp className="h-3.5 w-3.5" aria-hidden="true" />
                )}
              </Button>
            )}
          </div>
        </div>
        {!collapsed && <div className="mt-3">{children}</div>}
      </div>
    </div>
  );
}
