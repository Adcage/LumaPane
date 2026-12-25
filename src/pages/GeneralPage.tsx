import * as React from 'react';
import {
  Camera,
  Check,
  Copy,
  Download,
  FileJson,
  FolderArchive,
  Gamepad2,
  Globe,
  Palette,
  Power,
  RefreshCw,
  RotateCcw,
  Shield,
  SunMoon,
  Trash2,
  Upload,
} from 'lucide-react';

import { AdminStatusBadge } from '@/components/business/AdminStatusBadge';
import { ConfirmDialog } from '@/components/business/ConfirmDialog';
import { SettingCard } from '@/components/business/SettingCard';
import { SettingSection } from '@/components/business/SettingSection';
import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from '@/components/ui/dialog';
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from '@/components/ui/select';
import { Switch } from '@/components/ui/switch';
import { Tabs, TabsContent, TabsList, TabsTrigger } from '@/components/ui/tabs';
import { useI18n } from '@/lib/i18n';
import type { SettingsAccentColor, SettingsThemeMode } from '@/lib/ipc';
import { useConfigStore } from '@/stores/useConfigStore';

export interface GeneralPageProps {
  requestedTab?: string;
}

export function GeneralPage({ requestedTab }: GeneralPageProps) {
  const { t } = useI18n();
  const [activeTab, setActiveTab] = React.useState<'startup' | 'appearance'>(() =>
    requestedTab === 'appearance' ? 'appearance' : 'startup',
  );

  React.useEffect(() => {
    if (requestedTab === 'startup' || requestedTab === 'appearance') {
      setActiveTab(requestedTab);
    }
  }, [requestedTab]);
  const general = useConfigStore((s) => s.config.general);
  const runtimeStatus = useConfigStore((s) => s.runtimeStatus);
  const updateGeneral = useConfigStore((s) => s.updateGeneral);
  const requestAdminRestart = useConfigStore((s) => s.requestAdminRestart);
  const refreshRuntimeStatus = useConfigStore((s) => s.refreshRuntimeStatus);
  const restoreAllWindows = useConfigStore((s) => s.restoreAllWindows);
  const exportConfigJson = useConfigStore((s) => s.exportConfigJson);
  const importConfigJson = useConfigStore((s) => s.importConfigJson);
  const resetConfig = useConfigStore((s) => s.resetConfig);

  const [requestingAdmin, setRequestingAdmin] = React.useState(false);
  const [refreshingStatus, setRefreshingStatus] = React.useState(false);
  const [restoringWindows, setRestoringWindows] = React.useState(false);

  const [exportOpen, setExportOpen] = React.useState(false);
  const [exportedJson, setExportedJson] = React.useState('');
  const [copied, setCopied] = React.useState(false);

  const [importOpen, setImportOpen] = React.useState(false);
  const [importDraft, setImportDraft] = React.useState('');
  const [importError, setImportError] = React.useState<string | null>(null);
  const [importing, setImporting] = React.useState(false);

  const [resetConfirmOpen, setResetConfirmOpen] = React.useState(false);
  const [resetting, setResetting] = React.useState(false);

  const fileInputRef = React.useRef<HTMLInputElement>(null);
  const activeReaderRef = React.useRef<FileReader | null>(null);

  const abortActiveReader = React.useCallback(() => {
    if (activeReaderRef.current) {
      try {
        activeReaderRef.current.abort();
      } catch {
        // Ignore abort errors if FileReader already completed
      }
      activeReaderRef.current = null;
    }
  }, []);

  React.useEffect(() => abortActiveReader, [abortActiveReader]);

  const handleImportDialogOpenChange = React.useCallback(
    (open: boolean) => {
      if (!open && importing) {
        return;
      }
      abortActiveReader();
      setImportDraft('');
      setImportError(null);
      setImportOpen(open);
    },
    [abortActiveReader, importing],
  );

  const isElevated = runtimeStatus?.isElevated ?? false;
  const isPortable = runtimeStatus?.isPortable ?? false;

  const handleRequestAdminRestart = async () => {
    setRequestingAdmin(true);
    try {
      await requestAdminRestart();
    } finally {
      setRequestingAdmin(false);
    }
  };

  const handleRefreshStatus = async () => {
    setRefreshingStatus(true);
    try {
      await refreshRuntimeStatus();
    } finally {
      setRefreshingStatus(false);
    }
  };

  const handleRestoreAll = async () => {
    setRestoringWindows(true);
    try {
      await restoreAllWindows();
    } finally {
      setRestoringWindows(false);
    }
  };

  const handleOpenExport = async () => {
    const json = await exportConfigJson();
    if (json !== null) {
      setExportedJson(json);
      setCopied(false);
      setExportOpen(true);
    }
  };

  const handleCopyExported = async () => {
    try {
      if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
        await navigator.clipboard.writeText(exportedJson);
        setCopied(true);
        return;
      }
    } catch {
      // Fallback handled below when clipboard API is unavailable
    }

    const helper = document.createElement('textarea');
    helper.value = exportedJson;
    helper.setAttribute('readonly', 'true');
    helper.style.position = 'fixed';
    helper.style.opacity = '0';
    document.body.appendChild(helper);
    try {
      helper.select();
      const ok =
        typeof document.execCommand === 'function' && document.execCommand('copy');
      if (ok) {
        setCopied(true);
      }
    } catch {
      // Ignore legacy clipboard fallback errors when execCommand is unavailable
    } finally {
      if (helper.parentNode) {
        helper.parentNode.removeChild(helper);
      }
    }
  };

  const handleDownloadJson = () => {
    const blob = new Blob([exportedJson], { type: 'application/json;charset=utf-8' });
    const url = URL.createObjectURL(blob);
    const link = document.createElement('a');
    link.href = url;
    link.download = 'lumapane-config.json';
    try {
      document.body.appendChild(link);
      link.click();
    } finally {
      if (link.parentNode) {
        link.parentNode.removeChild(link);
      }
      URL.revokeObjectURL(url);
    }
  };

  const handleImportFileChange = (event: React.ChangeEvent<HTMLInputElement>) => {
    const file = event.target.files?.[0];
    if (!file) return;
    abortActiveReader();
    setImportError(null);

    const reader = new FileReader();
    activeReaderRef.current = reader;
    reader.onload = () => {
      if (activeReaderRef.current !== reader) return;
      activeReaderRef.current = null;
      if (typeof reader.result === 'string') {
        setImportDraft(reader.result);
      }
    };
    reader.onerror = () => {
      if (activeReaderRef.current !== reader) return;
      activeReaderRef.current = null;
      setImportError(t('general.importReadError'));
    };
    reader.onabort = () => {
      if (activeReaderRef.current === reader) {
        activeReaderRef.current = null;
      }
    };
    reader.readAsText(file);
    event.target.value = '';
  };

  const handleConfirmImport = async () => {
    if (importDraft.trim().length === 0) return;
    setImporting(true);
    setImportError(null);
    try {
      const ok = await importConfigJson(importDraft);
      if (ok) {
        abortActiveReader();
        setImportOpen(false);
        setImportDraft('');
        setImportError(null);
      } else {
        setImportError(
          useConfigStore.getState().lastError?.message ?? t('general.importValidateError'),
        );
      }
    } finally {
      setImporting(false);
    }
  };

  const handleConfirmReset = async () => {
    setResetting(true);
    try {
      const ok = await resetConfig();
      if (ok) {
        setResetConfirmOpen(false);
      }
    } finally {
      setResetting(false);
    }
  };

  return (
    <div data-testid="page-general" className="space-y-7">
      <header className="space-y-1">
        <h2 className="text-xl font-semibold tracking-tight text-[var(--text-primary)]">
          {t('general.title')}
        </h2>
        <p className="text-sm text-[var(--text-secondary)]">{t('general.subtitle')}</p>
      </header>

      <Tabs
        value={activeTab}
        onValueChange={(next) => {
          if (next === 'startup' || next === 'appearance') {
            setActiveTab(next);
          }
        }}
      >
        <TabsList>
          <TabsTrigger value="startup" data-testid="tab-general-startup">
            {t('general.tabStartup')}
          </TabsTrigger>
          <TabsTrigger value="appearance" data-testid="tab-general-appearance">
            {t('general.tabAppearanceBackup')}
          </TabsTrigger>
        </TabsList>

        <TabsContent value="startup" className="space-y-5">
      <SettingSection
        title={t('general.secStartupTitle')}
        subtitle={t('general.secStartupSub')}
        icon={<Shield className="h-4 w-4" />}
      >
        <SettingCard
          title={t('general.launchAtStartupTitle')}
          description={t('general.launchAtStartupDesc')}
          icon={<Power className="h-4 w-4" />}
          control={
            <Switch
              checked={general.launchAtStartup}
              aria-label={t('general.launchAtStartupTitle')}
              data-testid="general-launch-at-startup"
              onCheckedChange={(launchAtStartup) => updateGeneral({ launchAtStartup })}
            />
          }
        />

        <SettingCard
          title={t('general.runAsAdminTitle')}
          description={t('general.runAsAdminDesc')}
          icon={<Shield className="h-4 w-4" />}
          control={
            <Switch
              checked={general.runAsAdmin}
              aria-label={t('general.runAsAdminTitle')}
              data-testid="general-run-as-admin"
              onCheckedChange={(runAsAdmin) => updateGeneral({ runAsAdmin })}
            />
          }
        >
          <div className="flex flex-wrap items-center justify-between gap-2">
            <AdminStatusBadge
              isElevated={isElevated}
              showAction={false}
              testId="general-admin-status-badge"
            />
            <Button
              size="sm"
              variant="outline"
              disabled={isElevated || requestingAdmin}
              data-testid="general-request-admin-btn"
              onClick={() => {
                void handleRequestAdminRestart();
              }}
            >
              {isElevated
                ? t('general.alreadyAdmin')
                : requestingAdmin
                  ? t('admin.requesting')
                  : t('general.requestAdminBtn')}
            </Button>
          </div>
          {general.runAsAdmin && !isElevated && (
            <div
              role="status"
              data-testid="general-admin-pending-banner"
              className="mt-2.5 rounded-[var(--radius-control)] border border-[var(--status-warning)] bg-[var(--status-warning-subtle)] px-3 py-2 text-xs leading-relaxed text-[var(--status-warning)]"
            >
              {general.launchAtStartup
                ? t('general.adminPendingBoth')
                : t('general.adminPendingOnly')}
            </div>
          )}
        </SettingCard>

        <SettingCard
          title={t('general.pauseFullscreenTitle')}
          description={t('general.pauseFullscreenDesc')}
          icon={<Gamepad2 className="h-4 w-4" />}
          control={
            <Switch
              checked={general.pauseInFullscreen}
              aria-label={t('general.pauseFullscreenTitle')}
              data-testid="general-pause-fullscreen"
              onCheckedChange={(pauseInFullscreen) => updateGeneral({ pauseInFullscreen })}
            />
          }
        />

        <SettingCard
          title={t('general.allowScreenCaptureTitle')}
          description={t('general.allowScreenCaptureDesc')}
          icon={<Camera className="h-4 w-4" />}
          control={
            <Switch
              checked={general.allowScreenCapture}
              aria-label={t('general.allowScreenCaptureTitle')}
              data-testid="general-allow-screen-capture"
              onCheckedChange={(allowScreenCapture) => updateGeneral({ allowScreenCapture })}
            />
          }
        />

        <SettingCard
          title={t('general.storageModeTitle')}
          description={t('general.storageModeDesc')}
          icon={<FolderArchive className="h-4 w-4" />}
          control={
            <Badge
              variant={isPortable ? 'default' : 'secondary'}
              data-testid="general-portable-badge"
            >
              {isPortable ? t('sidebar.portableBadge') : t('general.standardModeBadge')}
            </Badge>
          }
        />

      </SettingSection>
        </TabsContent>

        <TabsContent value="appearance" className="space-y-6">
          <SettingSection
            title={t('general.tabAppearanceBackup')}
            subtitle={t('general.secStartupSub')}
            icon={<Palette className="h-4 w-4" />}
          >
            <SettingCard
              title={t('general.languageTitle')}
              description={t('general.languageDesc')}
              icon={<Globe className="h-4 w-4" />}
              control={
                <Select
                  value={general.language}
                  onValueChange={(language) => updateGeneral({ language })}
                >
                  <SelectTrigger
                    className="w-40"
                    aria-label={t('general.languageTitle')}
                    data-testid="general-language-select"
                  >
                    <SelectValue placeholder={t('general.languagePlaceholder')} />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="zh-CN">简体中文</SelectItem>
                    <SelectItem value="zh-TW">繁體中文</SelectItem>
                    <SelectItem value="en-US">English</SelectItem>
                    <SelectItem value="ko-KR">한국어</SelectItem>
                    <SelectItem value="de-DE">Deutsch</SelectItem>
                  </SelectContent>
                </Select>
              }
            />

            <SettingCard
              title={t('general.settingsThemeTitle')}
              description={t('general.settingsThemeDesc')}
              icon={<SunMoon className="h-4 w-4" />}
              control={
                <Select
                  value={general.settingsTheme}
                  onValueChange={(value) =>
                    updateGeneral({ settingsTheme: value as SettingsThemeMode })
                  }
                >
                  <SelectTrigger
                    className="w-40"
                    aria-label={t('general.settingsThemeTitle')}
                    data-testid="general-settings-theme-select"
                  >
                    <SelectValue placeholder={t('general.settingsThemePlaceholder')} />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="system">{t('general.settingsThemeSystem')}</SelectItem>
                    <SelectItem value="light">{t('general.settingsThemeLight')}</SelectItem>
                    <SelectItem value="dark">{t('general.settingsThemeDark')}</SelectItem>
                  </SelectContent>
                </Select>
              }
            />

            <SettingCard
              title={t('general.settingsAccentTitle')}
              description={t('general.settingsAccentDesc')}
              icon={<Palette className="h-4 w-4" />}
              control={
                <Select
                  value={general.settingsAccent}
                  onValueChange={(value) =>
                    updateGeneral({ settingsAccent: value as SettingsAccentColor })
                  }
                >
                  <SelectTrigger
                    className="w-40"
                    aria-label={t('general.settingsAccentTitle')}
                    data-testid="general-settings-accent-select"
                  >
                    <SelectValue placeholder={t('general.settingsAccentPlaceholder')} />
                  </SelectTrigger>
                  <SelectContent>
                    <SelectItem value="blue">{t('colorPicker.preset.micaBlue')}</SelectItem>
                    <SelectItem value="cyan">{t('colorPicker.preset.skyCyan')}</SelectItem>
                    <SelectItem value="emerald">{t('colorPicker.preset.emeraldGreen')}</SelectItem>
                    <SelectItem value="amber">{t('colorPicker.preset.amberGold')}</SelectItem>
                    <SelectItem value="coral">{t('colorPicker.preset.coralRed')}</SelectItem>
                    <SelectItem value="violet">{t('colorPicker.preset.violet')}</SelectItem>
                  </SelectContent>
                </Select>
              }
            />
          </SettingSection>

      <SettingSection
        title={t('general.secRecoveryTitle')}
        subtitle={t('general.secRecoverySub')}
        icon={<RotateCcw className="h-4 w-4" />}
        action={
          <Button
            size="sm"
            variant="secondary"
            disabled={refreshingStatus}
            data-testid="general-refresh-status-btn"
            onClick={() => {
              void handleRefreshStatus();
            }}
          >
            <RefreshCw
              className={refreshingStatus ? 'h-3.5 w-3.5 animate-spin' : 'h-3.5 w-3.5'}
              aria-hidden="true"
            />
            <span>{t('general.refreshStatusBtn')}</span>
          </Button>
        }
      >
        <SettingCard
          title={t('general.restoreAllTitle')}
          description={t('general.restoreAllDesc')}
          icon={<RotateCcw className="h-4 w-4" />}
          control={
            <Button
              variant="outline"
              size="sm"
              disabled={restoringWindows}
              data-testid="general-restore-all-btn"
              onClick={() => {
                void handleRestoreAll();
              }}
            >
              {restoringWindows ? t('general.restoringBtn') : t('general.restoreAllBtn')}
            </Button>
          }
        >
          <div className="grid grid-cols-2 gap-2 sm:grid-cols-5">
            {[
              { label: t('general.metricManaged'), value: runtimeStatus?.managedWindowCount ?? 0 },
              { label: t('general.metricTopmost'), value: runtimeStatus?.topmostWindowCount ?? 0 },
              { label: t('general.metricPip'), value: runtimeStatus?.pipWindowCount ?? 0 },
              { label: t('general.metricAnchors'), value: runtimeStatus?.anchorCount ?? 0 },
              { label: t('general.metricFilters'), value: runtimeStatus?.filterOverlayCount ?? 0 },
            ].map((metric) => (
              <div
                key={metric.label}
                className="rounded-[var(--radius-control)] border border-[var(--border-subtle)] bg-[var(--surface-control)] px-3 py-2 text-center"
              >
                <div className="text-base font-semibold text-[var(--text-primary)]">
                  {metric.value}
                </div>
                <div className="text-[11px] text-[var(--text-muted)]">{metric.label}</div>
              </div>
            ))}
          </div>
        </SettingCard>

        <SettingCard
          title={t('general.jsonCardTitle')}
          description={t('general.jsonCardDesc')}
          icon={<FileJson className="h-4 w-4" />}
          control={
            <div className="flex items-center gap-2">
              <Button
                size="sm"
                variant="secondary"
                data-testid="general-export-json-btn"
                onClick={() => {
                  void handleOpenExport();
                }}
              >
                <Download className="h-3.5 w-3.5" aria-hidden="true" />
                <span>{t('general.exportJsonBtn')}</span>
              </Button>
              <Button
                size="sm"
                variant="secondary"
                data-testid="general-import-json-btn"
                onClick={() => handleImportDialogOpenChange(true)}
              >
                <Upload className="h-3.5 w-3.5" aria-hidden="true" />
                <span>{t('general.importJsonBtn')}</span>
              </Button>
            </div>
          }
        />

        <SettingCard
          title={t('general.resetCardTitle')}
          description={t('general.resetCardDesc')}
          icon={<Trash2 className="h-4 w-4" />}
          control={
            <Button
              size="sm"
              variant="destructive"
              data-testid="general-reset-config-btn"
              onClick={() => setResetConfirmOpen(true)}
            >
              {t('general.resetBtn')}
            </Button>
          }
        />
      </SettingSection>
        </TabsContent>
      </Tabs>

      {/* Export JSON Dialog */}
      <Dialog open={exportOpen} onOpenChange={setExportOpen}>
        <DialogContent data-testid="json-config-dialog" className="max-w-xl">
          <DialogHeader>
            <DialogTitle>{t('general.exportDialogTitle')}</DialogTitle>
            <DialogDescription>{t('general.exportDialogDesc')}</DialogDescription>
          </DialogHeader>
          <textarea
            readOnly
            value={exportedJson}
            rows={12}
            aria-label={t('general.exportDialogTitle')}
            data-testid="json-export-textarea"
            className="w-full rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-control)] p-3 font-mono text-xs text-[var(--text-primary)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-primary)]"
          />
          <DialogFooter>
            <Button
              variant="secondary"
              size="sm"
              data-testid="json-export-copy-btn"
              onClick={() => {
                void handleCopyExported();
              }}
            >
              {copied ? (
                <>
                  <Check className="h-3.5 w-3.5" aria-hidden="true" />
                  <span>{t('general.copiedBtn')}</span>
                </>
              ) : (
                <>
                  <Copy className="h-3.5 w-3.5" aria-hidden="true" />
                  <span>{t('general.copyBtn')}</span>
                </>
              )}
            </Button>
            <Button
              size="sm"
              data-testid="json-export-download-btn"
              onClick={handleDownloadJson}
            >
              <Download className="h-3.5 w-3.5" aria-hidden="true" />
              <span>{t('general.downloadBtn')}</span>
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Import JSON Dialog */}
      <Dialog open={importOpen} onOpenChange={handleImportDialogOpenChange}>
        <DialogContent data-testid="json-import-dialog" className="max-w-xl">
          <DialogHeader>
            <DialogTitle>{t('general.importDialogTitle')}</DialogTitle>
            <DialogDescription>{t('general.importDialogDesc')}</DialogDescription>
          </DialogHeader>

          <div className="space-y-3">
            <div className="flex items-center justify-between gap-2">
              <span className="text-xs text-[var(--text-muted)]">
                {t('general.importUtf8Hint')}
              </span>
              <input
                ref={fileInputRef}
                type="file"
                accept="application/json,.json"
                data-testid="json-import-file-input"
                onChange={handleImportFileChange}
                className="hidden"
              />
              <Button
                size="sm"
                variant="outline"
                disabled={importing}
                data-testid="json-import-file-btn"
                onClick={() => fileInputRef.current?.click()}
              >
                <Upload className="h-3.5 w-3.5" aria-hidden="true" />
                <span>{t('general.chooseFileBtn')}</span>
              </Button>
            </div>
            <textarea
              value={importDraft}
              disabled={importing}
              onChange={(event) => {
                setImportDraft(event.target.value);
                if (importError) setImportError(null);
              }}
              rows={10}
              placeholder='{"schemaVersion": 1, ...}'
              aria-label={t('general.importDialogTitle')}
              aria-invalid={importError !== null ? true : undefined}
              data-testid="json-import-textarea"
              className="w-full rounded-[var(--radius-control)] border border-[var(--border-strong)] bg-[var(--surface-control)] p-3 font-mono text-xs text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent-primary)] disabled:opacity-60"
            />
            {importError && (
              <p
                role="alert"
                data-testid="json-import-error"
                className="text-xs text-[var(--status-danger)]"
              >
                {importError}
              </p>
            )}
          </div>

          <DialogFooter>
            <Button
              variant="secondary"
              size="sm"
              disabled={importing}
              data-testid="json-import-cancel-btn"
              onClick={() => handleImportDialogOpenChange(false)}
            >
              {t('general.cancelBtn')}
            </Button>
            <Button
              size="sm"
              disabled={importing || importDraft.trim().length === 0}
              data-testid="json-import-confirm-btn"
              onClick={() => {
                void handleConfirmImport();
              }}
            >
              {importing ? t('general.importingBtn') : t('general.confirmImportBtn')}
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Confirm Factory Reset */}
      <ConfirmDialog
        open={resetConfirmOpen}
        onOpenChange={(open) => {
          if (!open && resetting) return;
          setResetConfirmOpen(open);
        }}
        title={t('general.resetConfirmTitle')}
        description={t('general.resetConfirmDesc')}
        confirmLabel={t('general.resetConfirmBtn')}
        cancelLabel={t('general.cancelBtn')}
        variant="destructive"
        busy={resetting}
        onConfirm={handleConfirmReset}
        testId="confirm-reset-config"
      />
    </div>
  );
}
