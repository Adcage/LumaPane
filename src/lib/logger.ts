export type LogLevel = 'debug' | 'info' | 'warn' | 'error';

export interface LogEntry {
  timestamp: string;
  level: LogLevel;
  module: string;
  action: string;
  traceId?: string;
  data?: unknown;
}

export type LogMeta = Record<string, unknown> & {
  traceId?: string;
};

export interface Logger {
  debug(action: string, meta?: LogMeta): void;
  info(action: string, meta?: LogMeta): void;
  warn(action: string, meta?: LogMeta): void;
  error(action: string, err?: unknown, meta?: LogMeta): void;
}

const REDACTED = '[REDACTED]';
const DEFAULT_MAX_STRING_LEN = 512;
const MAX_RECENT_LOGS = 200;

const SENSITIVE_KEY_PATTERN =
  /password|secret|token|api[_-]?key|authorization|cookie|dsn|private[_-]?key/i;

const INLINE_BEARER_PATTERN = /\b(bearer)\s+([^\s,;'"&}\])]+)/gi;
const INLINE_KV_PATTERN =
  /\b([a-z0-9_-]*(?:password|secret|token|api[_-]?key|authorization|cookie|dsn|private[_-]?key)[a-z0-9_-]*)\s*([=:])\s*(?:"([^"]*)"|'([^']*)'|((?:bearer|basic)\s+[^\s,;'"&}\])]+|[^\s,;'"&}\])]+))/gi;

const recentLogs: LogEntry[] = [];
let globalHandlersInstalled = false;

export function redactSensitiveText(input: string): string {
  return input
    .replace(
      INLINE_KV_PATTERN,
      (
        _match,
        key: string,
        sep: string,
        dqVal: string | undefined,
        sqVal: string | undefined,
      ) => {
        if (dqVal !== undefined) {
          return `${key}${sep}"${REDACTED}"`;
        }
        if (sqVal !== undefined) {
          return `${key}${sep}'${REDACTED}'`;
        }
        return `${key}${sep}${REDACTED}`;
      },
    )
    .replace(INLINE_BEARER_PATTERN, (_match, scheme: string) => `${scheme} ${REDACTED}`);
}

function truncateString(input: string, maxStrLen: number): string {
  const chars = Array.from(input);
  if (chars.length <= maxStrLen) {
    return input;
  }
  const prefix = chars.slice(0, maxStrLen).join('');
  const truncated = chars.length - maxStrLen;
  return `${prefix}...[truncated ${truncated} chars]`;
}

function sanitizeInternal(
  value: unknown,
  maxStrLen: number,
  seen: WeakSet<object>,
): unknown {
  if (value === null || value === undefined) {
    return value;
  }

  if (typeof value === 'string') {
    return truncateString(redactSensitiveText(value), maxStrLen);
  }

  if (typeof value === 'number' || typeof value === 'boolean') {
    return value;
  }

  if (typeof value === 'bigint') {
    return value.toString();
  }

  if (typeof value === 'symbol' || typeof value === 'function') {
    return String(value);
  }

  if (value instanceof Date) {
    return value.toISOString();
  }

  if (typeof value === 'object') {
    if (seen.has(value)) {
      return '[Circular]';
    }
    seen.add(value);
    try {
      if (value instanceof Error) {
        const errRecord: Record<string, unknown> = {
          name: value.name,
          message: truncateString(redactSensitiveText(value.message), maxStrLen),
        };
        if (value.stack) {
          errRecord.stack = truncateString(redactSensitiveText(value.stack), maxStrLen);
        }
        const extra = value as unknown as Record<string, unknown>;
        for (const key of Object.keys(extra)) {
          if (SENSITIVE_KEY_PATTERN.test(key)) {
            errRecord[key] = REDACTED;
          } else {
            errRecord[key] = sanitizeInternal(extra[key], maxStrLen, seen);
          }
        }
        return errRecord;
      }

      if (Array.isArray(value)) {
        return value.map((item) => sanitizeInternal(item, maxStrLen, seen));
      }

      const out: Record<string, unknown> = {};
      for (const [key, fieldVal] of Object.entries(value as Record<string, unknown>)) {
        if (SENSITIVE_KEY_PATTERN.test(key)) {
          out[key] = REDACTED;
        } else {
          out[key] = sanitizeInternal(fieldVal, maxStrLen, seen);
        }
      }
      return out;
    } finally {
      seen.delete(value);
    }
  }

  return String(value);
}

export function sanitizeForLog(
  value: unknown,
  maxStrLen: number = DEFAULT_MAX_STRING_LEN,
): unknown {
  return sanitizeInternal(value, maxStrLen, new WeakSet<object>());
}

function recordEntry(entry: LogEntry): void {
  recentLogs.push(entry);
  if (recentLogs.length > MAX_RECENT_LOGS) {
    recentLogs.splice(0, recentLogs.length - MAX_RECENT_LOGS);
  }
}

function writeToConsole(entry: LogEntry): void {
  switch (entry.level) {
    case 'debug':
      console.debug(entry);
      break;
    case 'info':
      console.info(entry);
      break;
    case 'warn':
      console.warn(entry);
      break;
    case 'error':
      console.error(entry);
      break;
  }
}

function buildEntry(
  level: LogLevel,
  module: string,
  action: string,
  meta?: LogMeta,
  err?: unknown,
): LogEntry {
  const entry: LogEntry = {
    timestamp: new Date().toISOString(),
    level,
    module,
    action,
  };

  let traceId: string | undefined;
  const payload: Record<string, unknown> = {};

  if (meta) {
    for (const [key, val] of Object.entries(meta)) {
      if (key === 'traceId' && typeof val === 'string' && val.length > 0) {
        traceId = val;
      } else {
        payload[key] = val;
      }
    }
  }

  if (err !== undefined) {
    payload.error = err;
    if (
      !traceId &&
      typeof err === 'object' &&
      err !== null &&
      'traceId' in err &&
      typeof (err as { traceId?: unknown }).traceId === 'string'
    ) {
      traceId = (err as { traceId: string }).traceId;
    }
  }

  if (traceId) {
    entry.traceId = traceId;
  }

  if (Object.keys(payload).length > 0) {
    entry.data = sanitizeForLog(payload);
  }

  return entry;
}

export function createLogger(moduleName: string): Logger {
  return {
    debug(action: string, meta?: LogMeta): void {
      const entry = buildEntry('debug', moduleName, action, meta);
      recordEntry(entry);
      writeToConsole(entry);
    },
    info(action: string, meta?: LogMeta): void {
      const entry = buildEntry('info', moduleName, action, meta);
      recordEntry(entry);
      writeToConsole(entry);
    },
    warn(action: string, meta?: LogMeta): void {
      const entry = buildEntry('warn', moduleName, action, meta);
      recordEntry(entry);
      writeToConsole(entry);
    },
    error(action: string, err?: unknown, meta?: LogMeta): void {
      const entry = buildEntry('error', moduleName, action, meta, err);
      recordEntry(entry);
      writeToConsole(entry);
    },
  };
}

export function getRecentLogs(): readonly LogEntry[] {
  return [...recentLogs];
}

export function clearRecentLogs(): void {
  recentLogs.length = 0;
}

const globalErrorLogger = createLogger('global');

export function installGlobalErrorHandlers(): void {
  if (globalHandlersInstalled || typeof window === 'undefined') {
    return;
  }
  globalHandlersInstalled = true;

  window.addEventListener('error', (event: ErrorEvent) => {
    globalErrorLogger.error('window_error', event.error ?? event.message, {
      filename: event.filename,
      lineno: event.lineno,
      colno: event.colno,
    });
  });

  window.addEventListener('unhandledrejection', (event: PromiseRejectionEvent) => {
    globalErrorLogger.error('unhandled_rejection', event.reason);
  });
}
