import { execFile, spawn, type ChildProcess } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import path from 'node:path';
import { promisify } from 'node:util';
import { test as base, chromium, expect, type Browser, type BrowserContext, type Page } from '@playwright/test';
import { bootstrapRoleSession } from '../runtime/auth';
import {
  createEvidenceAndDiagnostics,
  defineBrowserCase,
  type DiagnosticsController,
  type EvidenceController,
  type ForensicsBundle,
} from './support';

const execFileAsync = promisify(execFile);

export interface LiveTauriSession {
  page: Page;
  daemonPid: number;
  dataDir: string;
  configPath: string;
  cdpPort: number;
  readConfigFromDisk: <T = Record<string, unknown>>() => T | null;
  isDaemonAlive: () => boolean;
  countWebView2Descendants: () => Promise<number>;
  closeSettingsWindow: () => Promise<void>;
}

export interface LiveFixtures {
  role: string;
  evidence: EvidenceController;
  diagnostics: DiagnosticsController;
  liveTauriSession: LiveTauriSession;
  _autoForensics: ForensicsBundle;
}

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function resolveLumaPaneBinary(): string {
  const envBin = process.env.LUMAPANE_BIN?.trim();
  if (envBin) {
    const resolvedEnv = path.resolve(envBin);
    if (fs.existsSync(resolvedEnv)) {
      return resolvedEnv;
    }
    throw new Error(`[LIVE_TAURI] 环境变量 LUMAPANE_BIN 指向的二进制不存在: ${resolvedEnv}`);
  }

  const repoRoot = process.cwd();
  const releaseBin = path.join(repoRoot, 'target', 'release', 'lumapane.exe');
  const debugBin = path.join(repoRoot, 'target', 'debug', 'lumapane.exe');

  const releaseExists = fs.existsSync(releaseBin);
  const debugExists = fs.existsSync(debugBin);

  if (releaseExists && debugExists) {
    const releaseMtime = fs.statSync(releaseBin).mtimeMs;
    const debugMtime = fs.statSync(debugBin).mtimeMs;
    return releaseMtime >= debugMtime ? releaseBin : debugBin;
  }
  if (releaseExists) return releaseBin;
  if (debugExists) return debugBin;

  throw new Error(
    `[LIVE_TAURI] 未找到编译产物 lumapane.exe（已检查 ${releaseBin} 与 ${debugBin}）；请先执行 "pnpm build:web && cargo build -p lumapane"。`,
  );
}

async function allocateFreePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const server = net.createServer();
    server.unref();
    server.once('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const address = server.address();
      if (!address || typeof address === 'string') {
        server.close(() => reject(new Error('[LIVE_TAURI] 无法分配本机空闲 TCP 端口')));
        return;
      }
      const { port } = address;
      server.close((err) => {
        if (err) reject(err);
        else resolve(port);
      });
    });
  });
}

function httpGetJson(url: string, timeoutMs = 1500): Promise<unknown> {
  return new Promise((resolve, reject) => {
    const req = http.get(url, { timeout: timeoutMs }, (res) => {
      const chunks: Buffer[] = [];
      res.on('data', (chunk: Buffer) => chunks.push(chunk));
      res.on('end', () => {
        const status = res.statusCode ?? 0;
        if (status < 200 || status >= 300) {
          reject(new Error(`HTTP ${status}`));
          return;
        }
        try {
          resolve(JSON.parse(Buffer.concat(chunks).toString('utf8')));
        } catch (err) {
          reject(err);
        }
      });
    });
    req.once('timeout', () => {
      req.destroy(new Error('HTTP timeout'));
    });
    req.once('error', reject);
  });
}

function isProcessAlive(pid: number): boolean {
  if (!Number.isInteger(pid) || pid <= 0) return false;
  try {
    process.kill(pid, 0);
    return true;
  } catch (err) {
    const code = (err as NodeJS.ErrnoException)?.code;
    return code === 'EPERM';
  }
}

async function waitForCdpReady(
  cdpPort: number,
  child: ChildProcess,
  timeoutMs = 20_000,
): Promise<string> {
  const endpoint = `http://127.0.0.1:${cdpPort}`;
  const versionUrl = `${endpoint}/json/version`;
  const deadline = Date.now() + timeoutMs;

  while (Date.now() < deadline) {
    if (child.exitCode !== null) {
      throw new Error(
        `[LIVE_TAURI] lumapane.exe 在 WebView2 CDP 就绪前提前退出 (exitCode=${child.exitCode})`,
      );
    }
    try {
      const version = (await httpGetJson(versionUrl, 1200)) as { webSocketDebuggerUrl?: string };
      if (version && typeof version.webSocketDebuggerUrl === 'string') {
        return endpoint;
      }
    } catch {
      // WebView2 正在冷启动初始化中
    }
    await sleep(150);
  }

  throw new Error(`[LIVE_TAURI] 等待 WebView2 CDP 端口 ${cdpPort} 超时 (${timeoutMs}ms)`);
}

async function findSettingsPage(
  browser: Browser,
  timeoutMs = 15_000,
): Promise<{ context: BrowserContext; page: Page }> {
  const deadline = Date.now() + timeoutMs;

  while (Date.now() < deadline) {
    for (const ctx of browser.contexts()) {
      for (const candidate of ctx.pages()) {
        if (candidate.isClosed()) continue;
        const url = candidate.url();
        if (!url || url === 'about:blank' || url.startsWith('devtools://')) {
          continue;
        }
        try {
          const hasRoot = await candidate.evaluate(() => Boolean(document.querySelector('#root')));
          if (hasRoot) {
            return { context: ctx, page: candidate };
          }
        } catch {
          // 页面正在导航或水合，下一轮重试
        }
      }
    }
    await sleep(120);
  }

  throw new Error(`[LIVE_TAURI] 已连接 WebView2 CDP，但在 ${timeoutMs}ms 内未定位到 LumaPane 设置中心页面`);
}

async function listWebView2PidsForSession(
  rootPid: number,
  webview2Dir: string,
): Promise<number[]> {
  const normalizedDir = path.resolve(webview2Dir);
  const psScript = `
$rootPid = ${rootPid}
$targetDir = $env:LUMAPANE_WV2_MATCH_DIR
$procs = @(Get-CimInstance Win32_Process | Select-Object ProcessId, ParentProcessId, Name, CommandLine)
$byParent = @{}
foreach ($p in $procs) {
  $ppid = [int]$p.ParentProcessId
  if (-not $byParent.ContainsKey($ppid)) {
    $byParent[$ppid] = New-Object System.Collections.Generic.List[object]
  }
  $byParent[$ppid].Add($p)
}
$queue = New-Object System.Collections.Generic.Queue[int]
$visited = New-Object System.Collections.Generic.HashSet[int]
$matchedWv2 = New-Object System.Collections.Generic.HashSet[int]

if ($rootPid -gt 0) {
  $queue.Enqueue($rootPid)
  $null = $visited.Add($rootPid)
}

if (-not [string]::IsNullOrWhiteSpace($targetDir)) {
  foreach ($p in $procs) {
    if ($p.Name -ieq 'msedgewebview2.exe' -and -not [string]::IsNullOrEmpty($p.CommandLine)) {
      if ($p.CommandLine.IndexOf($targetDir, [System.StringComparison]::OrdinalIgnoreCase) -ge 0) {
        $cid = [int]$p.ProcessId
        $null = $matchedWv2.Add($cid)
        if ($visited.Add($cid)) {
          $queue.Enqueue($cid)
        }
      }
    }
  }
}

while ($queue.Count -gt 0) {
  $curr = $queue.Dequeue()
  if ($byParent.ContainsKey($curr)) {
    foreach ($child in $byParent[$curr]) {
      $cid = [int]$child.ProcessId
      if ($child.Name -ieq 'msedgewebview2.exe') {
        $null = $matchedWv2.Add($cid)
      }
      if ($visited.Add($cid)) {
        $queue.Enqueue($cid)
      }
    }
  }
}

foreach ($wvPid in $matchedWv2) {
  Write-Output $wvPid
}
`.trim();

  const { stdout } = await execFileAsync(
    'powershell.exe',
    ['-NoProfile', '-NonInteractive', '-Command', psScript],
    {
      env: { ...process.env, LUMAPANE_WV2_MATCH_DIR: normalizedDir },
      timeout: 15_000,
      windowsHide: true,
    },
  );

  const pids: number[] = [];
  for (const rawLine of stdout.split(/\r?\n/u)) {
    const trimmed = rawLine.trim();
    if (!trimmed) continue;
    const parsed = Number.parseInt(trimmed, 10);
    if (!Number.isNaN(parsed) && parsed > 0) {
      pids.push(parsed);
    }
  }
  return pids;
}

async function countWebView2DescendantsOfPid(
  rootPid: number,
  webview2Dir: string,
): Promise<number> {
  const pids = await listWebView2PidsForSession(rootPid, webview2Dir);
  return pids.length;
}

async function sendWmCloseToSettingsWindow(daemonPid: number): Promise<boolean> {
  const psScript = `
Add-Type -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;

public static class LumaPaneWinCloseHelper {
    public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

    [DllImport("user32.dll")]
    public static extern bool EnumWindows(EnumWindowsProc lpEnumFunc, IntPtr lParam);

    [DllImport("user32.dll")]
    public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);

    [DllImport("user32.dll")]
    public static extern bool IsWindowVisible(IntPtr hWnd);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern int GetWindowTextW(IntPtr hWnd, StringBuilder lpString, int nMaxCount);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern int GetClassNameW(IntPtr hWnd, StringBuilder lpClassName, int nMaxCount);

    [DllImport("user32.dll", SetLastError = true)]
    public static extern bool PostMessageW(IntPtr hWnd, uint Msg, IntPtr wParam, IntPtr lParam);

    private const uint WM_CLOSE = 0x0010;

    public static int CloseByPid(uint targetPid) {
        var matched = new List<IntPtr>();
        var fallback = new List<IntPtr>();
        EnumWindows((hWnd, lParam) => {
            uint pid;
            GetWindowThreadProcessId(hWnd, out pid);
            if (pid != targetPid || !IsWindowVisible(hWnd)) {
                return true;
            }
            var classSb = new StringBuilder(256);
            GetClassNameW(hWnd, classSb, classSb.Capacity);
            string className = classSb.ToString();
            if (className.StartsWith("LumaPane", StringComparison.OrdinalIgnoreCase)) {
                return true;
            }
            var titleSb = new StringBuilder(256);
            GetWindowTextW(hWnd, titleSb, titleSb.Capacity);
            string title = titleSb.ToString();
            if (title.Contains("LumaPane")) {
                matched.Add(hWnd);
            } else {
                fallback.Add(hWnd);
            }
            return true;
        }, IntPtr.Zero);

        var targets = matched.Count > 0 ? matched : fallback;
        int sent = 0;
        foreach (var hWnd in targets) {
            if (PostMessageW(hWnd, WM_CLOSE, IntPtr.Zero, IntPtr.Zero)) {
                sent++;
            }
        }
        return sent;
    }
}
"@
$sent = [LumaPaneWinCloseHelper]::CloseByPid(${daemonPid})
Write-Output $sent
`.trim();

  const { stdout } = await execFileAsync(
    'powershell.exe',
    ['-NoProfile', '-NonInteractive', '-Command', psScript],
    { timeout: 15_000, windowsHide: true },
  );
  return Number.parseInt(stdout.trim(), 10) > 0;
}

async function shutdownIsolatedDaemon(
  exePath: string,
  daemonPid: number,
  env: NodeJS.ProcessEnv,
  webview2Dir: string,
): Promise<void> {
  if (isProcessAlive(daemonPid)) {
    try {
      await execFileAsync(exePath, ['--quit'], {
        env,
        timeout: 5_000,
        windowsHide: true,
      });
    } catch {
      // 若单实例转发超时或进程已提前退出，进入下方存活轮询与兜底强杀
    }

    const deadline = Date.now() + 3_000;
    while (Date.now() < deadline && isProcessAlive(daemonPid)) {
      await sleep(100);
    }

    if (isProcessAlive(daemonPid)) {
      try {
        await execFileAsync('taskkill.exe', ['/PID', String(daemonPid), '/T', '/F'], {
          timeout: 5_000,
          windowsHide: true,
        });
      } catch {
        try {
          process.kill(daemonPid, 'SIGKILL');
        } catch {
          // 进程已退出
        }
      }
    }
  }

  // 无论主进程通过 --quit 退出、崩溃还是强杀，都额外核查隔离 WebView2 子进程是否全部排空，防止孤儿进程残留
  const wv2DrainDeadline = Date.now() + 2_500;
  let survivingWv2Pids: number[] = [];
  while (Date.now() < wv2DrainDeadline) {
    try {
      survivingWv2Pids = await listWebView2PidsForSession(daemonPid, webview2Dir);
    } catch {
      survivingWv2Pids = [];
      break;
    }
    if (survivingWv2Pids.length === 0) {
      return;
    }
    await sleep(150);
  }

  for (const wv2Pid of survivingWv2Pids) {
    try {
      await execFileAsync('taskkill.exe', ['/PID', String(wv2Pid), '/T', '/F'], {
        timeout: 5_000,
        windowsHide: true,
      });
    } catch {
      try {
        process.kill(wv2Pid, 'SIGKILL');
      } catch {
        // 进程已退出
      }
    }
  }
}

export const test = base.extend<LiveFixtures>({
  role: async ({}, use) => {
    await use(process.env.BROWSER_ROLE || 'admin');
  },

  _autoForensics: [
    async ({}, use, testInfo) => {
      const bundle = createEvidenceAndDiagnostics(null, null, testInfo);
      await use(bundle);
      await bundle.finalizeForensics();
      bundle.diagnostics.assertClean();
    },
    { auto: true },
  ],

  page: async ({ context, page, role, baseURL, _autoForensics }, use) => {
    const resolvedBase = baseURL || process.env.BROWSER_BASE_URL || 'http://127.0.0.1:5173';
    await bootstrapRoleSession(context, { role, baseURL: resolvedBase });
    _autoForensics.bindTargetPage(page, context);
    try {
      await use(page);
    } finally {
      try {
        await _autoForensics.finalizeForensics();
      } catch {
        // 失败取证异常不得阻塞夹具清理
      }
    }
  },

  liveTauriSession: async ({ _autoForensics }, use) => {
    const exePath = resolveLumaPaneBinary();
    const runDir =
      process.env.BROWSER_RUN_DIR || path.resolve(process.cwd(), '.tmp', 'browser', 'adhoc');
    const suffix = `${Date.now()}-${crypto.randomBytes(2).toString('hex')}`;
    const dataDir = path.join(runDir, `e2e-live-${suffix}`);
    const webview2Dir = path.join(dataDir, 'webview2');
    fs.mkdirSync(webview2Dir, { recursive: true });

    const cdpPort = await allocateFreePort();
    const childEnv: NodeJS.ProcessEnv = {
      ...process.env,
      LUMAPANE_DATA_DIR: dataDir,
      WEBVIEW2_USER_DATA_FOLDER: webview2Dir,
      WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${cdpPort}`,
    };

    const stdioLogPath = path.join(dataDir, 'daemon-stdio.log');
    let stdioFd: number | null = fs.openSync(stdioLogPath, 'a');
    let child: ChildProcess | null = null;
    let cdpBrowser: Browser | null = null;
    let cdpClosed = false;

    try {
      child = spawn(exePath, ['--open-settings'], {
        cwd: process.cwd(),
        env: childEnv,
        stdio: ['ignore', stdioFd, stdioFd],
        windowsHide: false,
      });
      fs.closeSync(stdioFd);
      stdioFd = null;

      const daemonPid = child.pid;
      if (!daemonPid) {
        throw new Error(`[LIVE_TAURI] 启动 ${exePath} 未返回有效进程 PID`);
      }

      const cdpEndpoint = await waitForCdpReady(cdpPort, child);
      cdpBrowser = await chromium.connectOverCDP(cdpEndpoint);
      const { context: cdpContext, page: settingsPage } = await findSettingsPage(cdpBrowser);
      _autoForensics.bindTargetPage(settingsPage, cdpContext);

      const configPath = path.join(dataDir, 'config.json');

      const session: LiveTauriSession = {
        page: settingsPage,
        daemonPid,
        dataDir,
        configPath,
        cdpPort,
        readConfigFromDisk<T = Record<string, unknown>>(): T | null {
          if (!fs.existsSync(configPath)) return null;
          try {
            const raw = fs.readFileSync(configPath, 'utf8');
            return JSON.parse(raw) as T;
          } catch {
            return null;
          }
        },
        isDaemonAlive(): boolean {
          return isProcessAlive(daemonPid);
        },
        async countWebView2Descendants(): Promise<number> {
          return countWebView2DescendantsOfPid(daemonPid, webview2Dir);
        },
        async closeSettingsWindow(): Promise<void> {
          if (cdpBrowser && !cdpClosed) {
            cdpClosed = true;
            await cdpBrowser.close().catch(() => {});
          }
          const sent = await sendWmCloseToSettingsWindow(daemonPid);
          if (!sent) {
            throw new Error(
              `[LIVE_TAURI] 未找到 PID=${daemonPid} 对应的可见 LumaPane 设置中心顶层窗口，无法发送 WM_CLOSE`,
            );
          }
        },
      };

      await use(session);
    } finally {
      try {
        await _autoForensics.finalizeForensics();
      } catch {
        // 失败取证异常不得阻塞后续进程清理
      }
      if (stdioFd !== null) {
        try {
          fs.closeSync(stdioFd);
        } catch {
          // 文件描述符已关闭
        }
        stdioFd = null;
      }
      if (cdpBrowser && !cdpClosed) {
        cdpClosed = true;
        await cdpBrowser.close().catch(() => {});
      }
      if (child?.pid) {
        await shutdownIsolatedDaemon(exePath, child.pid, childEnv, webview2Dir);
      }
    }
  },

  evidence: async ({ _autoForensics }, use) => {
    await use(_autoForensics.evidence);
  },

  diagnostics: async ({ _autoForensics }, use) => {
    await use(_autoForensics.diagnostics);
  },
});

export { expect, defineBrowserCase };
