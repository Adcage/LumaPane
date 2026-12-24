import * as React from 'react';
import { AlertCircle, Keyboard, X } from 'lucide-react';

import { Badge } from '@/components/ui/badge';
import { Button } from '@/components/ui/button';
import { useI18n } from '@/lib/i18n';
import {
  ipcClient,
  parseAndNormalizeHotkey,
  type HotkeyAction,
  type HotkeyBindState,
} from '@/lib/ipc';
import { cn } from '@/lib/utils';

const MODIFIER_KEYS = new Set(['Control', 'Alt', 'Shift', 'Meta', 'OS', 'AltGraph']);

const CODE_TO_PRIMARY_KEY: Record<string, string> = {
  Space: 'Space',
  Tab: 'Tab',
  Enter: 'Enter',
  NumpadEnter: 'Enter',
  Backspace: 'Backspace',
  Insert: 'Insert',
  Delete: 'Delete',
  Home: 'Home',
  End: 'End',
  PageUp: 'PageUp',
  PageDown: 'PageDown',
  ArrowUp: 'Up',
  ArrowDown: 'Down',
  ArrowLeft: 'Left',
  ArrowRight: 'Right',
  Minus: 'Minus',
  NumpadSubtract: 'Minus',
  Equal: 'Equal',
  NumpadAdd: 'Plus',
  BracketLeft: 'BracketLeft',
  BracketRight: 'BracketRight',
  Backslash: 'Backslash',
  Semicolon: 'Semicolon',
  Quote: 'Quote',
  Backquote: 'Backquote',
  Comma: 'Comma',
  Period: 'Period',
  Slash: 'Slash',
};

const KEY_TO_PRIMARY_KEY: Record<string, string> = {
  ' ': 'Space',
  spacebar: 'Space',
  tab: 'Tab',
  enter: 'Enter',
  backspace: 'Backspace',
  insert: 'Insert',
  delete: 'Delete',
  home: 'Home',
  end: 'End',
  pageup: 'PageUp',
  pagedown: 'PageDown',
  arrowup: 'Up',
  up: 'Up',
  arrowdown: 'Down',
  down: 'Down',
  arrowleft: 'Left',
  left: 'Left',
  arrowright: 'Right',
  right: 'Right',
  '-': 'Minus',
  '=': 'Equal',
  '+': 'Plus',
  '[': 'BracketLeft',
  ']': 'BracketRight',
  '\\': 'Backslash',
  ';': 'Semicolon',
  "'": 'Quote',
  '`': 'Backquote',
  ',': 'Comma',
  '.': 'Period',
  '/': 'Slash',
};

export interface HotkeyCaptureResult {
  kind: 'captured' | 'cancel' | 'modifierOnly' | 'hint';
  canonical?: string;
  message?: string;
}

function resolvePrimaryKey(
  event: Pick<KeyboardEvent, 'key' | 'code'>,
): string | null {
  const code = event.code ?? '';
  if (/^Key[A-Z]$/.test(code)) {
    return code.slice(3);
  }
  if (/^Digit[0-9]$/.test(code)) {
    return code.slice(5);
  }
  if (/^F([1-9]|1[0-9]|2[0-4])$/.test(code)) {
    return code;
  }
  if (code in CODE_TO_PRIMARY_KEY) {
    return CODE_TO_PRIMARY_KEY[code];
  }

  const key = event.key ?? '';
  if (/^[a-zA-Z]$/.test(key)) {
    return key.toUpperCase();
  }
  if (/^[0-9]$/.test(key)) {
    return key;
  }
  if (/^[fF]([1-9]|1[0-9]|2[0-4])$/.test(key)) {
    return key.toUpperCase();
  }

  const lower = key.toLowerCase();
  if (lower in KEY_TO_PRIMARY_KEY) {
    return KEY_TO_PRIMARY_KEY[lower];
  }

  return null;
}

export function formatKeyboardEventToHotkey(
  event: Pick<KeyboardEvent, 'key' | 'code' | 'ctrlKey' | 'altKey' | 'shiftKey' | 'metaKey'>,
): HotkeyCaptureResult {
  if (event.key === 'Escape' || event.code === 'Escape') {
    return { kind: 'cancel' };
  }

  if (MODIFIER_KEYS.has(event.key)) {
    return { kind: 'modifierOnly' };
  }

  const primaryKey = resolvePrimaryKey(event);
  if (!primaryKey) {
    return {
      kind: 'hint',
      message: '不支持此按键，请使用字母、数字、方向键或 F1–F24 组合键',
    };
  }

  const parts: string[] = [];
  if (event.ctrlKey) parts.push('Ctrl');
  if (event.altKey) parts.push('Alt');
  if (event.shiftKey) parts.push('Shift');
  if (event.metaKey) parts.push('Win');
  parts.push(primaryKey);

  const rawCombo = parts.join('+');
  try {
    const canonical = parseAndNormalizeHotkey(rawCombo);
    if (!canonical) {
      return {
        kind: 'hint',
        message: '请按下有效的组合键',
      };
    }
    return { kind: 'captured', canonical };
  } catch (err) {
    return {
      kind: 'hint',
      message:
        err instanceof Error
          ? err.message
          : '请至少按住一个修饰键（Ctrl / Alt / Shift / Win），或直接按 F1–F24',
    };
  }
}

export interface HotkeyRecorderProps {
  action: HotkeyAction;
  label: string;
  description?: string;
  value: string;
  bindState?: HotkeyBindState;
  onChange: (nextShortcut: string) => void;
  disabled?: boolean;
  className?: string;
  testId?: string;
}

export function HotkeyRecorder({
  action,
  label,
  description,
  value,
  bindState,
  onChange,
  disabled = false,
  className,
  testId,
}: HotkeyRecorderProps) {
  const { t } = useI18n();
  const resolvedTestId = testId ?? `hotkey-${action}`;
  const [recording, setRecording] = React.useState(false);
  const [hint, setHint] = React.useState<string | null>(null);
  const buttonRef = React.useRef<HTMLButtonElement>(null);
  const didSuspendRef = React.useRef(false);
  const isRecording = recording && !disabled;

  React.useEffect(() => {
    if (disabled && recording) {
      setRecording(false);
      setHint(null);
    }
  }, [disabled, recording]);

  React.useEffect(() => {
    if (isRecording) {
      if (!didSuspendRef.current) {
        didSuspendRef.current = true;
        void ipcClient.setHotkeysSuspended(true).catch(() => {});
      }
      return () => {
        if (didSuspendRef.current) {
          didSuspendRef.current = false;
          void ipcClient.setHotkeysSuspended(false).catch(() => {});
        }
      };
    }

    if (didSuspendRef.current) {
      didSuspendRef.current = false;
      void ipcClient.setHotkeysSuspended(false).catch(() => {});
    }
    return undefined;
  }, [isRecording]);

  const conflictMessage =
    bindState &&
    (bindState.status === 'internalConflict' ||
      bindState.status === 'systemConflict' ||
      bindState.status === 'invalid')
      ? bindState.message
      : null;

  const isDisabledBinding = value.trim().length === 0;

  const stopRecording = () => {
    setRecording(false);
    setHint(null);
  };

  const handleToggleRecording = () => {
    if (disabled) return;
    if (isRecording) {
      stopRecording();
    } else {
      setRecording(true);
      setHint(null);
      buttonRef.current?.focus();
    }
  };

  const handleKeyDown = (event: React.KeyboardEvent<HTMLButtonElement>) => {
    if (!isRecording) return;
    event.preventDefault();
    event.stopPropagation();

    const captured = formatKeyboardEventToHotkey(event.nativeEvent);
    if (captured.kind === 'cancel') {
      stopRecording();
      return;
    }
    if (captured.kind === 'modifierOnly') {
      return;
    }
    if (captured.kind === 'hint') {
      setHint(captured.message ?? '请至少按住一个修饰键（Ctrl / Alt / Shift / Win）');
      return;
    }
    if (captured.kind === 'captured' && captured.canonical) {
      stopRecording();
      onChange(captured.canonical);
    }
  };

  const handleClear = () => {
    if (disabled) return;
    stopRecording();
    onChange('');
  };

  return (
    <div
      data-testid={resolvedTestId}
      className={cn(
        'rounded-[var(--radius-card)] border border-[var(--border-subtle)] bg-[var(--surface-card)] px-4 py-3 shadow-[var(--shadow-card)]',
        'transition-colors duration-[var(--motion-fast)] hover:bg-[var(--surface-card-hover)]',
        conflictMessage && 'border-[var(--status-danger)]',
        className,
      )}
    >
      <div className="flex flex-wrap items-center justify-between gap-3 sm:flex-nowrap">
        <div className="min-w-0 flex-1 space-y-0.5">
          <div className="flex flex-wrap items-center gap-2">
            <span className="text-sm font-medium text-[var(--text-primary)]">{label}</span>
            {bindState?.status === 'bound' && !isRecording && (
              <Badge variant="success" className="text-[11px]">
                {t('hotkeys.badgeBound')}
              </Badge>
            )}
            {isDisabledBinding && !isRecording && (
              <Badge variant="secondary" className="text-[11px]">
                {t('hotkeys.badgeUnbound')}
              </Badge>
            )}
          </div>
          {description && (
            <p className="text-xs leading-relaxed text-[var(--text-secondary)]">{description}</p>
          )}
        </div>

        <div className="flex shrink-0 items-center gap-2">
          <Button
            ref={buttonRef}
            variant={isRecording ? 'default' : 'secondary'}
            size="sm"
            disabled={disabled}
            data-testid={`${resolvedTestId}-button`}
            aria-pressed={isRecording}
            aria-label={`${label}快捷键录制按钮`}
            onClick={handleToggleRecording}
            onKeyDown={handleKeyDown}
            onBlur={() => {
              if (isRecording) {
                stopRecording();
              }
            }}
            className={cn(
              'min-w-[172px] justify-center font-mono text-xs',
              isRecording && 'ring-2 ring-[var(--accent-primary)] ring-offset-1',
            )}
          >
            <Keyboard className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
            <span>
              {isRecording
                ? t('hotkeys.pressCombo')
                : isDisabledBinding
                  ? t('hotkeys.clickToRecord')
                  : value}
            </span>
          </Button>
          <Button
            variant="ghost"
            size="sm"
            disabled={disabled || isDisabledBinding}
            data-testid={`${resolvedTestId}-clear`}
            aria-label={`清空${label}快捷键`}
            onClick={handleClear}
          >
            <X className="h-3.5 w-3.5" aria-hidden="true" />
            <span>{t('hotkeys.clear')}</span>
          </Button>
        </div>
      </div>

      {isRecording && hint && (
        <p
          role="status"
          className="mt-2 rounded-[var(--radius-control)] bg-[var(--status-warning-subtle)] px-2.5 py-1.5 text-xs text-[var(--status-warning)]"
        >
          {hint}
        </p>
      )}

      {conflictMessage && (
        <div
          role="alert"
          data-testid={`${resolvedTestId}-conflict`}
          className="mt-2.5 flex items-center gap-2 rounded-[var(--radius-control)] border border-[var(--status-danger)] bg-[var(--status-danger-subtle)] px-2.5 py-1.5 text-xs font-medium text-[var(--status-danger)]"
        >
          <AlertCircle className="h-3.5 w-3.5 shrink-0" aria-hidden="true" />
          <span>{conflictMessage}</span>
        </div>
      )}
    </div>
  );
}
