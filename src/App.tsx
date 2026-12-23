import * as React from 'react';
import { AlertCircle, CheckCircle2, Info, X } from 'lucide-react';

import {
  SettingsSidebar,
  type SettingsNavKey,
} from '@/components/business/SettingsSidebar';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { TooltipProvider } from '@/components/ui/tooltip';
import { cn } from '@/lib/utils';
import { AnchorsPage } from '@/pages/AnchorsPage';
import { AppRulesPage } from '@/pages/AppRulesPage';
import { DarkGlassPage } from '@/pages/DarkGlassPage';
import { GeneralPage } from '@/pages/GeneralPage';
import { HotkeysMacrosPage } from '@/pages/HotkeysMacrosPage';
import { HoverToolbarPage } from '@/pages/HoverToolbarPage';
import { PipCropPage } from '@/pages/PipCropPage';
import { TopmostOpacityPage } from '@/pages/TopmostOpacityPage';
import { useConfigStore } from '@/stores/useConfigStore';

function renderActivePage(activeKey: SettingsNavKey): React.ReactNode {
  switch (activeKey) {
    case 'general':
      return <GeneralPage />;
    case 'hover-toolbar':
      return <HoverToolbarPage />;
    case 'topmost-opacity':
      return <TopmostOpacityPage />;
    case 'pip-crop':
      return <PipCropPage />;
    case 'anchors':
      return <AnchorsPage />;
    case 'dark-glass':
      return <DarkGlassPage />;
    case 'hotkeys-macros':
      return <HotkeysMacrosPage />;
    case 'app-rules':
      return <AppRulesPage />;
  }
}

export function App() {
  const [activeKey, setActiveKey] = React.useState<SettingsNavKey>('general');

  const initialize = useConfigStore((s) => s.initialize);
  const saving = useConfigStore((s) => s.saving);
  const runtimeStatus = useConfigStore((s) => s.runtimeStatus);
  const hotkeyStatuses = useConfigStore((s) => s.hotkeyStatuses);
  const toast = useConfigStore((s) => s.toast);
  const lastError = useConfigStore((s) => s.lastError);
  const dismissToast = useConfigStore((s) => s.dismissToast);
  const clearError = useConfigStore((s) => s.clearError);

  React.useEffect(() => {
    void initialize();
  }, [initialize]);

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
          title: '操作未完成',
          message: lastError.message,
          traceId: lastError.traceId,
          onDismiss: clearError,
        }
      : null;

  return (
    <TooltipProvider delayDuration={200}>
      <div className="flex h-screen w-screen overflow-hidden bg-[var(--surface-canvas)] text-[var(--text-primary)]">
        <SettingsSidebar
          activeKey={activeKey}
          onSelect={setActiveKey}
          saving={saving}
          runtimeStatus={runtimeStatus}
          hotkeyStatuses={hotkeyStatuses}
        />

        <main
          data-testid="settings-content-scroll"
          className="relative flex-1 overflow-y-auto bg-[var(--surface-canvas)]"
        >
          {banner && (
            <div className="sticky top-0 z-30 px-8 pt-4">
              <div
                role={banner.variant === 'error' ? 'alert' : 'status'}
                data-testid="app-toast"
                className={cn(
                  'mx-auto flex max-w-4xl items-start justify-between gap-3 rounded-[var(--radius-card)] border px-4 py-3 shadow-[var(--shadow-popover)] backdrop-blur-md',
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
                  aria-label="关闭通知"
                  data-testid="toast-dismiss"
                  onClick={banner.onDismiss}
                  className="h-7 w-7 shrink-0"
                >
                  <X className="h-3.5 w-3.5" aria-hidden="true" />
                </Button>
              </div>
            </div>
          )}

          <div className="mx-auto max-w-4xl px-8 py-7">{renderActivePage(activeKey)}</div>
        </main>
      </div>
    </TooltipProvider>
  );
}

export default App;
