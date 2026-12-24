import * as React from 'react';
import { AlertCircle, CheckCircle2, Info, X } from 'lucide-react';

import {
  SettingsSidebar,
  type SettingsNavKey,
} from '@/components/business/SettingsSidebar';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { TooltipProvider } from '@/components/ui/tooltip';
import { useI18n } from '@/lib/i18n';
import { ipcClient } from '@/lib/ipc';
import { cn } from '@/lib/utils';
import { AnchorsPage } from '@/pages/AnchorsPage';
import { AppRulesPage } from '@/pages/AppRulesPage';
import { FiltersFocusPage } from '@/pages/FiltersFocusPage';
import { GeneralPage } from '@/pages/GeneralPage';
import { HotkeysMacrosPage } from '@/pages/HotkeysMacrosPage';
import { HoverToolbarPage } from '@/pages/HoverToolbarPage';
import { PipCropPage } from '@/pages/PipCropPage';
import { TopmostOpacityPage } from '@/pages/TopmostOpacityPage';
import { useConfigStore } from '@/stores/useConfigStore';

interface PageNavProps {
  requestedTab?: string;
  onNavigateSection: (key: SettingsNavKey, tab?: string) => void;
}

function renderActivePage(activeKey: SettingsNavKey, props: PageNavProps): React.ReactNode {
  switch (activeKey) {
    case 'general':
      return <GeneralPage requestedTab={props.requestedTab} />;
    case 'hover-toolbar':
      return <HoverToolbarPage requestedTab={props.requestedTab} />;
    case 'topmost-opacity':
      return (
        <TopmostOpacityPage
          requestedTab={props.requestedTab}
          onNavigateSection={props.onNavigateSection}
        />
      );
    case 'pip-crop':
      return (
        <PipCropPage
          requestedTab={props.requestedTab}
          onNavigateSection={props.onNavigateSection}
        />
      );
    case 'anchors':
      return <AnchorsPage requestedTab={props.requestedTab} />;
    case 'filters-focus':
      return <FiltersFocusPage requestedTab={props.requestedTab} />;
    case 'hotkeys-macros':
      return (
        <HotkeysMacrosPage
          requestedTab={props.requestedTab}
          onNavigateSection={props.onNavigateSection}
        />
      );
    case 'app-rules':
      return <AppRulesPage requestedTab={props.requestedTab} />;
  }
}

const VALID_NAV_KEYS: readonly SettingsNavKey[] = [
  'general',
  'hover-toolbar',
  'topmost-opacity',
  'pip-crop',
  'anchors',
  'filters-focus',
  'hotkeys-macros',
  'app-rules',
];

function parseNavKey(raw: string | null | undefined): SettingsNavKey | null {
  if (!raw) return null;
  return VALID_NAV_KEYS.includes(raw as SettingsNavKey) ? (raw as SettingsNavKey) : null;
}

function readInitialNavKey(): SettingsNavKey {
  if (typeof window === 'undefined') {
    return 'general';
  }
  const section = new URLSearchParams(window.location.search).get('section');
  return parseNavKey(section) ?? 'general';
}

const RUNTIME_STATUS_POLL_INTERVAL_MS = 2000;

export function App() {
  const { locale, t } = useI18n();
  const [activeKey, setActiveKey] = React.useState<SettingsNavKey>(readInitialNavKey);
  const [requestedTabs, setRequestedTabs] = React.useState<Partial<Record<SettingsNavKey, string>>>(
    {},
  );
  const mainScrollRef = React.useRef<HTMLElement>(null);

  const handleNavigateSection = React.useCallback((key: SettingsNavKey, tab?: string) => {
    setActiveKey(key);
    if (tab) {
      setRequestedTabs((prev) => ({ ...prev, [key]: tab }));
    }
  }, []);

  const initialize = useConfigStore((s) => s.initialize);
  const initialized = useConfigStore((s) => s.initialized);
  const refreshRuntimeStatus = useConfigStore((s) => s.refreshRuntimeStatus);
  const saving = useConfigStore((s) => s.saving);
  const runtimeStatus = useConfigStore((s) => s.runtimeStatus);
  const hotkeyStatuses = useConfigStore((s) => s.hotkeyStatuses);
  const settingsTheme = useConfigStore((s) => s.config.general.settingsTheme);
  const settingsAccent = useConfigStore((s) => s.config.general.settingsAccent);
  const rememberedAppCount = useConfigStore((s) => s.config.appRules.rememberedApps.length);
  const toast = useConfigStore((s) => s.toast);
  const lastError = useConfigStore((s) => s.lastError);
  const dismissToast = useConfigStore((s) => s.dismissToast);
  const clearError = useConfigStore((s) => s.clearError);

  React.useEffect(() => {
    if (typeof document !== 'undefined') {
      document.documentElement.lang = locale;
    }
  }, [locale]);

  React.useEffect(() => {
    if (typeof document !== 'undefined') {
      document.documentElement.setAttribute('data-theme', settingsTheme);
      document.documentElement.setAttribute('data-accent', settingsAccent);
    }
  }, [settingsTheme, settingsAccent]);

  React.useEffect(() => {
    void initialize();
  }, [initialize]);

  React.useEffect(() => {
    let active = true;
    let unlisten: (() => void) | null = null;
    void ipcClient
      .onNavigateSection((section) => {
        const parsed = parseNavKey(section);
        if (active && parsed) {
          setActiveKey(parsed);
        }
      })
      .then((cleanup) => {
        if (!active) {
          cleanup();
        } else {
          unlisten = cleanup;
        }
      })
      .catch(() => {});

    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

  React.useEffect(() => {
    if (!initialized) return undefined;

    let timer: ReturnType<typeof setInterval> | null = null;

    const startPolling = () => {
      if (timer !== null) return;
      timer = setInterval(() => {
        if (typeof document !== 'undefined' && document.visibilityState === 'hidden') {
          return;
        }
        void refreshRuntimeStatus({ silent: true });
      }, RUNTIME_STATUS_POLL_INTERVAL_MS);
    };

    const stopPolling = () => {
      if (timer !== null) {
        clearInterval(timer);
        timer = null;
      }
    };

    const handleVisibilityChange = () => {
      if (typeof document === 'undefined') return;
      if (document.visibilityState === 'hidden') {
        stopPolling();
      } else {
        void refreshRuntimeStatus({ silent: true });
        startPolling();
      }
    };

    if (typeof document === 'undefined' || document.visibilityState !== 'hidden') {
      startPolling();
    }
    document.addEventListener('visibilitychange', handleVisibilityChange);

    return () => {
      stopPolling();
      document.removeEventListener('visibilitychange', handleVisibilityChange);
    };
  }, [initialized, refreshRuntimeStatus]);

  React.useEffect(() => {
    const el = mainScrollRef.current;
    if (!el) return;
    if (typeof el.scrollTo === 'function') {
      el.scrollTo({ top: 0 });
    }
    el.scrollTop = 0;
  }, [activeKey]);

  const banner = toast
    ? {
        variant: toast.variant,
        title: toast.title,
        message: toast.message,
        traceId: toast.traceId,
        onDismiss: () => {
          dismissToast();
          if (toast.variant === 'error') {
            clearError();
          }
        },
      }
    : lastError
      ? {
          variant: 'error' as const,
          title: t('app.errorTitle'),
          message: lastError.message,
          traceId: lastError.traceId,
          onDismiss: clearError,
        }
      : null;

  return (
    <TooltipProvider delayDuration={200}>
      <div className="flex h-screen w-screen overflow-hidden bg-transparent text-[var(--text-primary)]">
        <SettingsSidebar
          activeKey={activeKey}
          onSelect={handleNavigateSection}
          saving={saving}
          runtimeStatus={runtimeStatus}
          hotkeyStatuses={hotkeyStatuses}
          rememberedAppCount={rememberedAppCount}
        />

        <main
          ref={mainScrollRef}
          data-testid="settings-content-scroll"
          className="relative flex-1 overflow-y-auto bg-[var(--surface-main-canvas)]"
        >
          {banner && (
            <div
              data-testid="app-toast-container"
              className="pointer-events-none fixed right-6 top-4 z-40 w-[calc(100%-3rem)] max-w-md"
            >
              <div
                role={banner.variant === 'error' ? 'alert' : 'status'}
                data-testid="app-toast"
                className={cn(
                  'pointer-events-auto flex items-start justify-between gap-3 rounded-[var(--radius-card)] border px-4 py-3 shadow-[var(--shadow-popover)] backdrop-blur-md',
                  banner.variant === 'error' &&
                    'border-[var(--status-danger)] bg-[var(--surface-elevated)] text-[var(--status-danger)]',
                  banner.variant === 'success' &&
                    'border-[var(--status-success)] bg-[var(--surface-elevated)] text-[var(--status-success)]',
                  banner.variant === 'warning' &&
                    'border-[var(--status-warning)] bg-[var(--surface-elevated)] text-[var(--status-warning)]',
                  banner.variant === 'info' &&
                    'border-[var(--accent-primary)] bg-[var(--surface-elevated)] text-[var(--text-primary)]',
                )}
              >
                <div className="flex min-w-0 flex-1 items-start gap-2.5">
                  {banner.variant === 'error' ? (
                    <AlertCircle className="mt-0.5 h-4 w-4 shrink-0" aria-hidden="true" />
                  ) : banner.variant === 'success' ? (
                    <CheckCircle2 className="mt-0.5 h-4 w-4 shrink-0" aria-hidden="true" />
                  ) : (
                    <Info className="mt-0.5 h-4 w-4 shrink-0 text-[var(--accent-primary)]" aria-hidden="true" />
                  )}
                  <div className="min-w-0 flex-1 space-y-0.5">
                    <div className="flex flex-wrap items-center gap-2">
                      <span className="text-xs font-semibold text-[var(--text-primary)]">
                        {banner.title}
                      </span>
                      {banner.traceId && (
                        <Badge variant="secondary" className="font-mono text-[10px]">
                          {banner.traceId}
                        </Badge>
                      )}
                    </div>
                    <p className="text-xs leading-relaxed text-[var(--text-secondary)]">
                      {banner.message}
                    </p>
                  </div>
                </div>
                <Button
                  size="icon"
                  variant="ghost"
                  aria-label={t('app.toastDismiss')}
                  data-testid="toast-dismiss"
                  onClick={banner.onDismiss}
                  className="h-7 w-7 shrink-0"
                >
                  <X className="h-3.5 w-3.5" aria-hidden="true" />
                </Button>
              </div>
            </div>
          )}

          <div className="mx-auto max-w-4xl px-8 py-7">
            {renderActivePage(activeKey, {
              requestedTab: requestedTabs[activeKey],
              onNavigateSection: handleNavigateSection,
            })}
          </div>
        </main>
      </div>
    </TooltipProvider>
  );
}

export default App;
