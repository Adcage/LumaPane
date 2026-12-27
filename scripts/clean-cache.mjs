#!/usr/bin/env node
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { pathToFileURL } from 'node:url';

const DEFAULT_KEEP_BROWSER_RUNS = 5;
const DEFAULT_INCREMENTAL_KEEP = 2;
const DEFAULT_DEPS_KEEP = 4;
const DEFAULT_SWEEP_MAX_GB = 8;
const DEFAULT_WARN_TARGET_GB = 12;
const DEFAULT_INTERVAL_HOURS = 24;
const STATE_REL_PATH = path.join('.tmp', '.cache-clean-state.json');

function parseNonNegativeInt(raw, fallback) {
  if (raw === undefined || raw === null || raw === '') return fallback;
  const n = Number.parseInt(String(raw), 10);
  return Number.isFinite(n) && n >= 0 ? n : fallback;
}

function parsePositiveInt(raw, fallback) {
  const n = parseNonNegativeInt(raw, fallback);
  return n > 0 ? n : fallback;
}

export function formatBytes(bytes) {
  if (bytes >= 1024 ** 3) return `${(bytes / 1024 ** 3).toFixed(2)} GB`;
  if (bytes >= 1024 ** 2) return `${(bytes / 1024 ** 2).toFixed(1)} MB`;
  if (bytes >= 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${bytes} B`;
}

function getPathSize(targetPath) {
  let stat;
  try {
    stat = fs.lstatSync(targetPath);
  } catch {
    return 0;
  }
  if (stat.isSymbolicLink()) return 0;
  if (!stat.isDirectory()) return stat.size;

  let total = 0;
  let entries;
  try {
    entries = fs.readdirSync(targetPath, { withFileTypes: true });
  } catch {
    return 0;
  }
  for (const entry of entries) {
    if (entry.isSymbolicLink()) continue;
    const child = path.join(targetPath, entry.name);
    if (entry.isDirectory()) {
      total += getPathSize(child);
    } else {
      try {
        total += fs.statSync(child).size;
      } catch {
        // Ignore transient or unreadable files.
      }
    }
  }
  return total;
}

function safeRemove(targetPath, dryRun = false) {
  const size = getPathSize(targetPath);
  if (dryRun) {
    return { removed: true, freedBytes: size, locked: false };
  }
  try {
    fs.rmSync(targetPath, { recursive: true, force: true, maxRetries: 2, retryDelay: 50 });
    return { removed: true, freedBytes: size, locked: false };
  } catch (err) {
    const code = err && typeof err === 'object' ? err.code : '';
    if (code === 'ENOENT') {
      return { removed: false, freedBytes: 0, locked: false };
    }
    return { removed: false, freedBytes: 0, locked: true };
  }
}

/**
 * 自动轮转 .tmp/browser/ 下的历史测试目录，保留最近 keepRuns 次运行。
 */
export function pruneBrowserRuns(rootDir, options = {}) {
  const keepRuns = parseNonNegativeInt(
    options.keepRuns ?? process.env.BROWSER_KEEP_RUNS,
    DEFAULT_KEEP_BROWSER_RUNS,
  );
  const dryRun = Boolean(options.dryRun);
  const protectRunId = options.protectRunId ?? null;
  const browserRoot = path.join(rootDir, '.tmp', 'browser');

  if (!fs.existsSync(browserRoot)) {
    return { removedCount: 0, keptCount: 0, freedBytes: 0, lockedCount: 0 };
  }

  let entries;
  try {
    entries = fs.readdirSync(browserRoot, { withFileTypes: true });
  } catch {
    return { removedCount: 0, keptCount: 0, freedBytes: 0, lockedCount: 0 };
  }

  const runDirs = [];
  for (const entry of entries) {
    if (!entry.isDirectory() || entry.isSymbolicLink()) continue;
    const fullPath = path.join(browserRoot, entry.name);
    let mtimeMs = 0;
    try {
      mtimeMs = fs.statSync(fullPath).mtimeMs;
    } catch {
      continue;
    }
    runDirs.push({ name: entry.name, fullPath, mtimeMs });
  }

  runDirs.sort((a, b) => b.mtimeMs - a.mtimeMs || b.name.localeCompare(a.name));

  let keptCount = 0;
  let removedCount = 0;
  let freedBytes = 0;
  let lockedCount = 0;

  for (const dir of runDirs) {
    if (protectRunId && dir.name === protectRunId) {
      keptCount += 1;
      continue;
    }
    if (keptCount < keepRuns) {
      keptCount += 1;
      continue;
    }
    const res = safeRemove(dir.fullPath, dryRun);
    if (res.removed) {
      removedCount += 1;
      freedBytes += res.freedBytes;
    } else if (res.locked) {
      lockedCount += 1;
    }
  }

  if (keptCount === 0 && !dryRun) {
    const lastRunFile = path.join(browserRoot, 'last-run.json');
    if (fs.existsSync(lastRunFile)) {
      safeRemove(lastRunFile, false);
    }
  }

  return { removedCount, keptCount, freedBytes, lockedCount };
}

function pruneIncrementalDirs(profileDir, { keepPerCrate, dryRun }) {
  const incDir = path.join(profileDir, 'incremental');
  if (!fs.existsSync(incDir)) {
    return { removedCount: 0, freedBytes: 0, lockedCount: 0 };
  }

  let entries;
  try {
    entries = fs.readdirSync(incDir, { withFileTypes: true });
  } catch {
    return { removedCount: 0, freedBytes: 0, lockedCount: 0 };
  }

  const groups = new Map();
  for (const entry of entries) {
    if (!entry.isDirectory() || entry.isSymbolicLink()) continue;
    const match = /^(.+)-([0-9a-z]{8,})$/u.exec(entry.name);
    if (!match) continue;
    const crateKey = match[1];
    const fullPath = path.join(incDir, entry.name);
    let mtimeMs = 0;
    try {
      mtimeMs = fs.statSync(fullPath).mtimeMs;
    } catch {
      continue;
    }
    if (!groups.has(crateKey)) groups.set(crateKey, []);
    groups.get(crateKey).push({ fullPath, mtimeMs });
  }

  let removedCount = 0;
  let freedBytes = 0;
  let lockedCount = 0;

  for (const dirs of groups.values()) {
    if (dirs.length <= keepPerCrate) continue;
    dirs.sort((a, b) => b.mtimeMs - a.mtimeMs);
    for (const stale of dirs.slice(keepPerCrate)) {
      const res = safeRemove(stale.fullPath, dryRun);
      if (res.removed) {
        removedCount += 1;
        freedBytes += res.freedBytes;
      } else if (res.locked) {
        lockedCount += 1;
      }
    }
  }

  return { removedCount, freedBytes, lockedCount };
}

function parseDepArtifact(fileName) {
  const match = /^([a-zA-Z0-9_]+)-([0-9a-f]{16})(\.[a-zA-Z0-9._-]+)$/u.exec(fileName);
  if (!match) return null;
  let crateKey = match[1];
  const hash = match[2];
  const ext = match[3].toLowerCase();

  // Rust 库产物以 lib<crate>-<hash>.rlib/.rmeta 命名，与同名 .d/.pdb 归一化到同一 crateKey。
  const isLibPrefixedExt =
    ext === '.rlib' || ext === '.rmeta' || ext === '.a' || ext === '.so' || ext === '.dylib';
  if (isLibPrefixedExt && crateKey.startsWith('lib') && crateKey.length > 3) {
    crateKey = crateKey.slice(3);
  }
  return { crateKey, hash };
}

function indexFingerprintDirs(profileDir) {
  const fpDir = path.join(profileDir, '.fingerprint');
  const byKeyHash = new Map();
  if (!fs.existsSync(fpDir)) return byKeyHash;

  let entries;
  try {
    entries = fs.readdirSync(fpDir, { withFileTypes: true });
  } catch {
    return byKeyHash;
  }

  for (const entry of entries) {
    if (!entry.isDirectory() || entry.isSymbolicLink()) continue;
    const match = /^(.+)-([0-9a-f]{16})$/u.exec(entry.name);
    if (!match) continue;
    const normalizedCrate = match[1].replaceAll('-', '_');
    const key = `${normalizedCrate}:${match[2]}`;
    if (!byKeyHash.has(key)) byKeyHash.set(key, []);
    byKeyHash.get(key).push(path.join(fpDir, entry.name));
  }
  return byKeyHash;
}

function pruneStaleDeps(profileDir, { keepHashesPerCrate, dryRun }) {
  const depsDir = path.join(profileDir, 'deps');
  if (!fs.existsSync(depsDir)) {
    return { removedUnits: 0, removedFiles: 0, freedBytes: 0, lockedCount: 0 };
  }

  let entries;
  try {
    entries = fs.readdirSync(depsDir, { withFileTypes: true });
  } catch {
    return { removedUnits: 0, removedFiles: 0, freedBytes: 0, lockedCount: 0 };
  }

  const crates = new Map();
  for (const entry of entries) {
    if (!entry.isFile() || entry.isSymbolicLink()) continue;
    const parsed = parseDepArtifact(entry.name);
    if (!parsed) continue;
    const fullPath = path.join(depsDir, entry.name);
    let mtimeMs = 0;
    try {
      mtimeMs = fs.statSync(fullPath).mtimeMs;
    } catch {
      continue;
    }
    if (!crates.has(parsed.crateKey)) crates.set(parsed.crateKey, new Map());
    const hashMap = crates.get(parsed.crateKey);
    if (!hashMap.has(parsed.hash)) {
      hashMap.set(parsed.hash, { hash: parsed.hash, files: [], latestMtimeMs: 0 });
    }
    const unit = hashMap.get(parsed.hash);
    unit.files.push(fullPath);
    if (mtimeMs > unit.latestMtimeMs) unit.latestMtimeMs = mtimeMs;
  }

  let fpIndex = null;
  let removedUnits = 0;
  let removedFiles = 0;
  let freedBytes = 0;
  let lockedCount = 0;

  for (const [crateKey, hashMap] of crates.entries()) {
    if (hashMap.size <= keepHashesPerCrate) continue;
    if (!fpIndex) fpIndex = indexFingerprintDirs(profileDir);

    const units = [...hashMap.values()].sort((a, b) => b.latestMtimeMs - a.latestMtimeMs);
    for (const staleUnit of units.slice(keepHashesPerCrate)) {
      removedUnits += 1;
      for (const filePath of staleUnit.files) {
        const res = safeRemove(filePath, dryRun);
        if (res.removed) {
          removedFiles += 1;
          freedBytes += res.freedBytes;
        } else if (res.locked) {
          lockedCount += 1;
        }
      }
      const fpMatches = fpIndex.get(`${crateKey}:${staleUnit.hash}`) ?? [];
      for (const fpPath of fpMatches) {
        const res = safeRemove(fpPath, dryRun);
        if (res.removed) freedBytes += res.freedBytes;
        else if (res.locked) lockedCount += 1;
      }
    }
  }

  return { removedUnits, removedFiles, freedBytes, lockedCount };
}

function hasCargoSweep() {
  const res = spawnSync('cargo', ['sweep', '--version'], { stdio: 'ignore' });
  return res.status === 0;
}

function collectTargetProfileDirs(targetDir) {
  const result = [];
  if (!fs.existsSync(targetDir)) return result;

  let entries;
  try {
    entries = fs.readdirSync(targetDir, { withFileTypes: true });
  } catch {
    return result;
  }

  for (const entry of entries) {
    if (!entry.isDirectory() || entry.isSymbolicLink()) continue;
    const candidate = path.join(targetDir, entry.name);
    if (fs.existsSync(path.join(candidate, 'deps')) || fs.existsSync(path.join(candidate, 'incremental'))) {
      result.push(candidate);
    }
  }
  return result;
}

export function pruneTargetCache(rootDir, options = {}) {
  const dryRun = Boolean(options.dryRun);
  const full = Boolean(options.full);
  const incrementalKeep = parsePositiveInt(options.incrementalKeep, DEFAULT_INCREMENTAL_KEEP);
  const depsKeep = parsePositiveInt(options.depsKeep, DEFAULT_DEPS_KEEP);
  const sweepMaxGb = parsePositiveInt(options.sweepMaxGb, DEFAULT_SWEEP_MAX_GB);
  const targetDir = path.join(rootDir, 'target');

  if (!fs.existsSync(targetDir)) {
    return {
      mode: full ? 'full' : 'incremental',
      freedBytes: 0,
      remainingBytes: 0,
      incrementalRemoved: 0,
      depUnitsRemoved: 0,
      lockedCount: 0,
      usedCargoSweep: false,
    };
  }

  const sizeBefore = getPathSize(targetDir);

  if (full) {
    const args = dryRun ? ['clean', '--dry-run'] : ['clean'];
    spawnSync('cargo', args, { cwd: rootDir, stdio: 'inherit' });
    const remainingBytes = dryRun ? sizeBefore : getPathSize(targetDir);
    return {
      mode: 'full',
      freedBytes: dryRun ? sizeBefore : Math.max(0, sizeBefore - remainingBytes),
      remainingBytes,
      incrementalRemoved: 0,
      depUnitsRemoved: 0,
      lockedCount: 0,
      usedCargoSweep: false,
    };
  }

  let usedCargoSweep = false;
  let incrementalRemoved = 0;
  let depUnitsRemoved = 0;
  let freedBytes = 0;
  let lockedCount = 0;

  if (hasCargoSweep()) {
    usedCargoSweep = true;
    const sweepArgs = ['sweep', '--maxsize', `${sweepMaxGb}GB`];
    if (dryRun) sweepArgs.push('--dry-run');
    spawnSync('cargo', sweepArgs, { cwd: rootDir, stdio: 'inherit' });
  }

  for (const profileDir of collectTargetProfileDirs(targetDir)) {
    const inc = pruneIncrementalDirs(profileDir, { keepPerCrate: incrementalKeep, dryRun });
    incrementalRemoved += inc.removedCount;
    freedBytes += inc.freedBytes;
    lockedCount += inc.lockedCount;

    if (!usedCargoSweep) {
      const deps = pruneStaleDeps(profileDir, { keepHashesPerCrate: depsKeep, dryRun });
      depUnitsRemoved += deps.removedUnits;
      freedBytes += deps.freedBytes;
      lockedCount += deps.lockedCount;
    }
  }

  const remainingBytes = dryRun ? Math.max(0, sizeBefore - freedBytes) : getPathSize(targetDir);
  if (usedCargoSweep && !dryRun) {
    freedBytes = Math.max(freedBytes, sizeBefore - remainingBytes);
  }

  return {
    mode: usedCargoSweep ? 'cargo-sweep' : 'builtin-prune',
    freedBytes,
    remainingBytes,
    incrementalRemoved,
    depUnitsRemoved,
    lockedCount,
    usedCargoSweep,
  };
}

export function runCacheClean(rootDir, options = {}) {
  const dryRun = Boolean(options.dryRun);
  const full = Boolean(options.full);
  const warnTargetGb = parsePositiveInt(options.warnTargetGb, DEFAULT_WARN_TARGET_GB);
  const keepBrowserRuns = full
    ? parseNonNegativeInt(options.keepBrowserRuns, 0)
    : parseNonNegativeInt(options.keepBrowserRuns ?? process.env.BROWSER_KEEP_RUNS, DEFAULT_KEEP_BROWSER_RUNS);

  const browser = pruneBrowserRuns(rootDir, { keepRuns: keepBrowserRuns, dryRun });
  let extraTmpFreed = 0;
  if (full) {
    for (const rel of ['e2e', 'logo-preview', 'verify-prod-protocol']) {
      const dir = path.join(rootDir, '.tmp', rel);
      if (fs.existsSync(dir)) {
        const res = safeRemove(dir, dryRun);
        if (res.removed) extraTmpFreed += res.freedBytes;
      }
    }
  }

  const target = pruneTargetCache(rootDir, {
    dryRun,
    full,
    incrementalKeep: options.incrementalKeep,
    depsKeep: options.depsKeep,
    sweepMaxGb: options.sweepMaxGb,
  });

  const totalFreed = browser.freedBytes + extraTmpFreed + target.freedBytes;
  const prefix = dryRun ? '[cache-clean:dry-run]' : '[cache-clean]';

  console.log(
    `==> ${prefix} mode=${target.mode} freed=${formatBytes(totalFreed)} ` +
      `(browser=${browser.removedCount} dirs/${formatBytes(browser.freedBytes)}, ` +
      `target-inc=${target.incrementalRemoved} dirs, target-deps=${target.depUnitsRemoved} units, ` +
      `target-now=${formatBytes(target.remainingBytes)})`,
  );

  if (browser.lockedCount > 0 || target.lockedCount > 0) {
    console.log(
      `==> ${prefix} skipped ${browser.lockedCount + target.lockedCount} locked item(s) in use by another process.`,
    );
  }

  if (!full && target.remainingBytes > warnTargetGb * 1024 ** 3) {
    console.log(
      `==> ${prefix} tip: target/ 仍占用 ${formatBytes(target.remainingBytes)}，如需彻底回收可执行 pnpm clean:cache:full`,
    );
  }

  return { browser, target, extraTmpFreed, totalFreed };
}

/**
 * 节流自动维护入口（供 pnpm check / pnpm build:app 末尾调用，默认 24 小时最多自动执行一次）。
 */
export function runAutoCacheClean(rootDir, options = {}) {
  if (process.env.SKIP_AUTO_CACHE_CLEAN === '1') {
    return { skipped: true, reason: 'disabled-by-env' };
  }

  const intervalHours = parsePositiveInt(
    options.intervalHours ?? process.env.CACHE_CLEAN_INTERVAL_HOURS,
    DEFAULT_INTERVAL_HOURS,
  );
  const statePath = path.join(rootDir, STATE_REL_PATH);
  const now = Date.now();

  if (!options.force && fs.existsSync(statePath)) {
    try {
      const state = JSON.parse(fs.readFileSync(statePath, 'utf8'));
      const elapsedMs = now - Number(state.lastRunAt || 0);
      if (elapsedMs >= 0 && elapsedMs < intervalHours * 3600 * 1000) {
        return { skipped: true, reason: 'throttled' };
      }
    } catch {
      // Corrupt state file will be overwritten below.
    }
  }

  try {
    const summary = runCacheClean(rootDir, { ...options, full: false });
    if (!options.dryRun) {
      fs.mkdirSync(path.dirname(statePath), { recursive: true });
      fs.writeFileSync(
        statePath,
        JSON.stringify(
          {
            lastRunAt: now,
            lastRunIso: new Date(now).toISOString(),
            freedBytes: summary.totalFreed,
            targetRemainingBytes: summary.target.remainingBytes,
          },
          null,
          2,
        ),
        'utf8',
      );
    }
    return { skipped: false, summary };
  } catch (err) {
    console.warn(`==> [cache-clean] 自动清理跳过（非阻断）: ${err instanceof Error ? err.message : String(err)}`);
    return { skipped: true, reason: 'error' };
  }
}

function printHelp() {
  console.log(`项目构建缓存与测试临时产物自动清理脚本 (scripts/clean-cache.mjs)

用法:
  node scripts/clean-cache.mjs [选项]

选项:
  --auto                    节流自动清理模式（默认每 24 小时最多执行一次，支持 CACHE_CLEAN_INTERVAL_HOURS）
  --full                    彻底清理（执行 cargo clean 并清空 .tmp/browser 与 .tmp/e2e，保留 .tmp/release*）
  --dry-run                 仅预览将释放的空间，不实际删除
  --keep-browser-runs <N>   保留最近 N 次 .tmp/browser/ 运行记录（默认 5，或读 BROWSER_KEEP_RUNS）
  --incremental-keep <N>    每个 crate 保留最近 N 个 target/*/incremental/ 目录（默认 2）
  --deps-keep <N>           每个 crate 保留最近 N 组 target/*/deps/ 哈希产物（默认 4，未安装 cargo-sweep 时生效）
  --target-max-gb <N>       若本机已安装 cargo-sweep，自动裁剪 target/ 至 N GB 以内（默认 8）
  --help, -h                显示帮助信息
`);
}

function parseArgs(argv) {
  const opts = {
    help: false,
    auto: false,
    full: false,
    dryRun: false,
    keepBrowserRuns: undefined,
    incrementalKeep: undefined,
    depsKeep: undefined,
    sweepMaxGb: undefined,
  };

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    const next = () => {
      if (i + 1 >= argv.length) throw new Error(`参数 ${arg} 缺少取值`);
      i += 1;
      return argv[i];
    };

    if (arg === '--') continue;
    else if (arg === '--help' || arg === '-h') opts.help = true;
    else if (arg === '--auto') opts.auto = true;
    else if (arg === '--full') opts.full = true;
    else if (arg === '--dry-run') opts.dryRun = true;
    else if (arg === '--keep-browser-runs') opts.keepBrowserRuns = next();
    else if (arg === '--incremental-keep') opts.incrementalKeep = next();
    else if (arg === '--deps-keep') opts.depsKeep = next();
    else if (arg === '--target-max-gb') opts.sweepMaxGb = next();
    else throw new Error(`未知参数: ${arg}（使用 --help 查看支持的参数）`);
  }
  return opts;
}

const isDirectEntry =
  process.argv[1] && import.meta.url === pathToFileURL(path.resolve(process.argv[1])).href;

if (isDirectEntry) {
  const opts = parseArgs(process.argv.slice(2));
  if (opts.help) {
    printHelp();
    process.exit(0);
  }
  const rootDir = process.cwd();
  if (opts.auto) {
    runAutoCacheClean(rootDir, opts);
  } else {
    runCacheClean(rootDir, opts);
  }
}
