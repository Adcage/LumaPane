import * as React from 'react';
import {
  Check,
  Copy,
  Download,
  FileJson,
  FolderArchive,
  Gamepad2,
  Globe,
  Power,
  RefreshCw,
  RotateCcw,
  Shield,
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
import { useConfigStore } from '@/stores/useConfigStore';

export function GeneralPage() {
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
      setImportError('读取 JSON 文件失败，请检查文件权限或编码后重试');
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
          useConfigStore.getState().lastError?.message ?? '配置校验失败，请检查 JSON 格式',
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
          常规与系统
        </h2>
        <p className="text-sm text-[var(--text-secondary)]">
          管理开机静默自启、管理员 UIPI 权限、全屏免打扰与窗口应急恢复。
        </p>
      </header>

      <SettingSection
        title="系统启动与运行权限"
        subtitle="所有变更即时驱动后台常驻内核生效，无需额外点击保存"
        icon={<Shield className="h-4 w-4" />}
      >
        <SettingCard
          title="开机自动启动"
          description="随 Windows 登录在后台静默启动。开启管理员常驻时自动通过系统计划任务实现零 UAC 弹窗静默自启。"
          icon={<Power className="h-4 w-4" />}
          control={
            <Switch
              checked={general.launchAtStartup}
              aria-label="开机自动启动"
              data-testid="general-launch-at-startup"
              onCheckedChange={(launchAtStartup) => updateGeneral({ launchAtStartup })}
            />
          }
        />

        <SettingCard
          title="以管理员权限常驻"
          description="启用后可跨 UIPI 边界操控任务管理器、管理员终端与游戏启动器等高权限窗口。"
          icon={<Shield className="h-4 w-4" />}
          control={
            <Switch
              checked={general.runAsAdmin}
              aria-label="以管理员权限常驻"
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
                ? '已是管理员权限'
                : requestingAdmin
                  ? '正在请求提权...'
                  : '立即提权重启'}
            </Button>
          </div>
        </SettingCard>

        <SettingCard
          title="全屏游戏 / 视频自动免打扰"
          description="检测到独占全屏游戏或全屏播放器时，自动暂停顶部工具栏感应与悬浮锚点弹出。"
          icon={<Gamepad2 className="h-4 w-4" />}
          control={
            <Switch
              checked={general.pauseInFullscreen}
              aria-label="全屏游戏或视频自动免打扰"
              data-testid="general-pause-fullscreen"
              onCheckedChange={(pauseInFullscreen) => updateGeneral({ pauseInFullscreen })}
            />
          }
        />

        <SettingCard
          title="配置存储运行模式"
          description="在程序根目录放置 portable.flag 文件即可切换为绿色便携模式，所有配置与账本随目录携带。"
          icon={<FolderArchive className="h-4 w-4" />}
          control={
            <Badge
              variant={isPortable ? 'default' : 'secondary'}
              data-testid="general-portable-badge"
            >
              {isPortable ? '绿色便携模式 (portable.flag)' : '标准 AppData 模式'}
            </Badge>
          }
        />

        <SettingCard
          title="界面显示语言"
          description="切换设置中心与托盘菜单的界面显示语言。"
          icon={<Globe className="h-4 w-4" />}
          control={
            <Select
              value={general.language}
              onValueChange={(language) => updateGeneral({ language })}
            >
              <SelectTrigger
                className="w-40"
                aria-label="界面显示语言"
                data-testid="general-language-select"
              >
                <SelectValue placeholder="选择语言" />
              </SelectTrigger>
              <SelectContent>
                <SelectItem value="zh-CN">简体中文</SelectItem>
                <SelectItem value="en-US">English</SelectItem>
              </SelectContent>
            </Select>
          }
        />
      </SettingSection>

      <SettingSection
        title="窗口应急恢复与配置备份"
        subtitle="实时查看当前内核托管窗口数量，支持一键清场与 JSON 配置迁移"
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
            <span>刷新运行状态</span>
          </Button>
        }
      >
        <SettingCard
          title="一键还原全部受管窗口"
          description="安全撤销所有窗口的置顶、半透明、点击穿透、画中画与着色器滤镜，恢复窗口原始样式与位置。"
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
              {restoringWindows ? '正在还原...' : '立即还原全部窗口'}
            </Button>
          }
        >
          <div className="grid grid-cols-2 gap-2 sm:grid-cols-5">
            {[
              { label: '受管窗口', value: runtimeStatus?.managedWindowCount ?? 0 },
              { label: '已置顶', value: runtimeStatus?.topmostWindowCount ?? 0 },
              { label: '画中画 PiP', value: runtimeStatus?.pipWindowCount ?? 0 },
              { label: '悬浮锚点', value: runtimeStatus?.anchorCount ?? 0 },
              { label: '滤镜叠层', value: runtimeStatus?.filterOverlayCount ?? 0 },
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
          title="JSON 配置文件导出与导入"
          description="导出格式化配置用于多台设备迁移，或导入已有 JSON 配置（导入前自动进行字段边界与正则校验）。"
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
                <span>导出 JSON 配置</span>
              </Button>
              <Button
                size="sm"
                variant="secondary"
                data-testid="general-import-json-btn"
                onClick={() => handleImportDialogOpenChange(true)}
              >
                <Upload className="h-3.5 w-3.5" aria-hidden="true" />
                <span>导入 JSON 配置</span>
              </Button>
            </div>
          }
        />

        <SettingCard
          title="恢复出厂默认配置"
          description="将所有外观、热键、画中画、锚点与应用规则还原为初始默认值。此操作不可撤销。"
          icon={<Trash2 className="h-4 w-4" />}
          control={
            <Button
              size="sm"
              variant="destructive"
              data-testid="general-reset-config-btn"
              onClick={() => setResetConfirmOpen(true)}
            >
              恢复默认配置
            </Button>
          }
        />
      </SettingSection>

      {/* Export JSON Dialog */}
      <Dialog open={exportOpen} onOpenChange={setExportOpen}>
        <DialogContent data-testid="json-config-dialog" className="max-w-xl">
          <DialogHeader>
            <DialogTitle>导出 JSON 配置</DialogTitle>
            <DialogDescription>
              可直接复制下方格式化 JSON，或保存为 `.json` 文件用于备份和迁移。
            </DialogDescription>
          </DialogHeader>
          <textarea
            readOnly
            value={exportedJson}
            rows={12}
            aria-label="导出的 JSON 配置内容"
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
                  <span>已复制</span>
                </>
              ) : (
                <>
                  <Copy className="h-3.5 w-3.5" aria-hidden="true" />
                  <span>复制到剪贴板</span>
                </>
              )}
            </Button>
            <Button
              size="sm"
              data-testid="json-export-download-btn"
              onClick={handleDownloadJson}
            >
              <Download className="h-3.5 w-3.5" aria-hidden="true" />
              <span>下载 .json 文件</span>
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      {/* Import JSON Dialog */}
      <Dialog open={importOpen} onOpenChange={handleImportDialogOpenChange}>
        <DialogContent data-testid="json-import-dialog" className="max-w-xl">
          <DialogHeader>
            <DialogTitle>导入 JSON 配置</DialogTitle>
            <DialogDescription>
              粘贴配置 JSON 或从本地选择 `.json` 文件，校验通过后将立即覆盖当前配置并同步内核。
            </DialogDescription>
          </DialogHeader>

          <div className="space-y-3">
            <div className="flex items-center justify-between gap-2">
              <span className="text-xs text-[var(--text-muted)]">支持 UTF-8 编码 JSON 文件</span>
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
                <span>选择 .json 文件</span>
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
              placeholder='在此粘贴导出的 JSON 配置，例如 {"schemaVersion": 1, ...}'
              aria-label="待导入的 JSON 配置内容"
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
              取消
            </Button>
            <Button
              size="sm"
              disabled={importing || importDraft.trim().length === 0}
              data-testid="json-import-confirm-btn"
              onClick={() => {
                void handleConfirmImport();
              }}
            >
              {importing ? '正在校验导入...' : '确认导入'}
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
        title="确认恢复出厂默认配置？"
        description="所有常规选项、置顶边框、快捷键绑定、画中画参数以及已保存的单应用规则与黑白名单都将重置为初始值，且无法撤销。"
        confirmLabel="确认恢复默认"
        cancelLabel="取消"
        variant="destructive"
        busy={resetting}
        onConfirm={handleConfirmReset}
        testId="confirm-reset-config"
      />
    </div>
  );
}
