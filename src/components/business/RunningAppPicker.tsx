import * as React from 'react';
import { AppWindow, Check, Plus, RefreshCw, Search } from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { Input } from '@/components/ui/input';
import { useI18n } from '@/lib/i18n';
import type { RuleFilterMode, RunningAppInfo } from '@/lib/ipc';
import { cn } from '@/lib/utils';

export interface RunningAppPickerProps {
  apps: RunningAppInfo[];
  existingExeNames: string[];
  filterMode?: RuleFilterMode;
  loading?: boolean;
  onRefresh: () => void;
  onPick: (app: RunningAppInfo) => void;
  className?: string;
  testId?: string;
}

export function RunningAppPicker({
  apps,
  existingExeNames,
  filterMode = 'blacklist',
  loading = false,
  onRefresh,
  onPick,
  className,
  testId = 'running-app-picker',
}: RunningAppPickerProps) {
  const { t } = useI18n();
  const [query, setQuery] = React.useState('');

  const existingSet = React.useMemo(
    () => new Set(existingExeNames.map((name) => name.trim().toLowerCase())),
    [existingExeNames],
  );

  const deduplicatedApps = React.useMemo(() => {
    const byExe = new Map<string, RunningAppInfo>();
    const order: string[] = [];
    for (const app of apps) {
      const key = app.exeName.trim().toLowerCase();
      if (!key) continue;
      const existing = byExe.get(key);
      if (!existing) {
        order.push(key);
        byExe.set(key, app);
      } else if (!existing.iconDataUrl && app.iconDataUrl) {
        byExe.set(key, app);
      }
    }
    return order.map((key) => byExe.get(key)!);
  }, [apps]);

  const filteredApps = React.useMemo(() => {
    const trimmed = query.trim().toLowerCase();
    if (trimmed.length === 0) {
      return deduplicatedApps;
    }
    return deduplicatedApps.filter(
      (app) =>
        app.title.toLowerCase().includes(trimmed) ||
        app.exeName.toLowerCase().includes(trimmed) ||
        app.className.toLowerCase().includes(trimmed) ||
        String(app.pid).includes(trimmed),
    );
  }, [deduplicatedApps, query]);

  const listLabel =
    filterMode === 'whitelist' ? t('runningPicker.whitelist') : t('runningPicker.blacklist');

  return (
    <div data-testid={testId} className={cn('space-y-3', className)}>
      <div className="flex items-center gap-2">
        <div className="relative flex-1">
          <Search
            className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-[var(--text-muted)]"
            aria-hidden="true"
          />
          <Input
            value={query}
            placeholder={t('runningPicker.searchPlaceholder')}
            aria-label={t('runningPicker.searchAria')}
            data-testid={`${testId}-search`}
            onChange={(event) => setQuery(event.target.value)}
            className="pl-8"
          />
        </div>
        <Button
          variant="secondary"
          size="sm"
          disabled={loading}
          data-testid={`${testId}-refresh`}
          onClick={onRefresh}
        >
          <RefreshCw
            className={cn('h-3.5 w-3.5', loading && 'animate-spin')}
            aria-hidden="true"
          />
          <span>{loading ? t('runningPicker.refreshing') : t('runningPicker.refresh')}</span>
        </Button>
      </div>

      {filteredApps.length === 0 ? (
        <div className="rounded-[var(--radius-control)] border border-dashed border-[var(--border-strong)] px-4 py-6 text-center text-xs text-[var(--text-muted)]">
          {apps.length === 0 ? t('runningPicker.emptyNone') : t('runningPicker.emptyFiltered')}
        </div>
      ) : (
        <div className="max-h-64 space-y-1.5 overflow-y-auto pr-1">
          {filteredApps.map((app) => {
            const normalizedExe = app.exeName.trim().toLowerCase();
            const alreadyAdded = existingSet.has(normalizedExe);
            return (
              <div
                key={normalizedExe}
                className="flex items-center justify-between gap-3 rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-card)] px-3 py-2 transition-colors hover:bg-[var(--surface-card-hover)]"
              >
                <div className="flex min-w-0 flex-1 items-center gap-2.5">
                  {app.iconDataUrl ? (
                    <img
                      src={app.iconDataUrl}
                      alt=""
                      width={28}
                      height={28}
                      className="h-7 w-7 shrink-0 rounded-[6px] object-contain"
                    />
                  ) : (
                    <span
                      className="flex h-7 w-7 shrink-0 items-center justify-center rounded-[6px] bg-[var(--surface-control)] text-[var(--text-secondary)]"
                      aria-hidden="true"
                    >
                      <AppWindow className="h-4 w-4" />
                    </span>
                  )}

                  <div className="min-w-0 flex-1">
                    <div className="truncate text-sm font-medium text-[var(--text-primary)]">
                      {app.title || app.exeName}
                    </div>
                    <div className="flex flex-wrap items-center gap-1.5 text-xs text-[var(--text-muted)]">
                      <span className="font-mono">{app.exeName}</span>
                      <span>·</span>
                      <span>PID {app.pid}</span>
                    </div>
                  </div>
                </div>

                <div className="flex shrink-0 items-center gap-2">
                  {alreadyAdded && (
                    <Badge variant="secondary" className="text-[11px]">
                      {t('runningPicker.inList', { list: listLabel })}
                    </Badge>
                  )}
                  <Button
                    size="sm"
                    variant={alreadyAdded ? 'secondary' : 'outline'}
                    disabled={alreadyAdded}
                    data-testid={`pick-app-${normalizedExe}`}
                    onClick={() => onPick(app)}
                  >
                    {alreadyAdded ? (
                      <>
                        <Check className="h-3.5 w-3.5" aria-hidden="true" />
                        <span>{t('runningPicker.added')}</span>
                      </>
                    ) : (
                      <>
                        <Plus className="h-3.5 w-3.5" aria-hidden="true" />
                        <span>{t('runningPicker.add')}</span>
                      </>
                    )}
                  </Button>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
}
