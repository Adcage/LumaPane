#!/usr/bin/env node
import { spawnSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import { runAutoCacheClean } from './clean-cache.mjs';

const rootDir = process.cwd();

function runStep(label, command, args) {
  console.log(`\n==> [check] ${label}: ${command} ${args.join(' ')}`);
  const isWinCmd = process.platform === 'win32' && /\.(?:cmd|bat)$/iu.test(command);
  const res = isWinCmd
    ? spawnSync('cmd.exe', ['/d', '/s', '/c', `${command} ${args.join(' ')}`], {
        cwd: rootDir,
        stdio: 'inherit',
      })
    : spawnSync(command, args, {
        cwd: rootDir,
        stdio: 'inherit',
      });
  if (res.status !== 0) {
    console.error(`==> [check] FAILED at step: ${label}`);
    process.exit(res.status ?? 1);
  }
}

// 1. 项目静态规范门禁与版本同步校验（始终执行）
runStep('Project static governance rules', process.execPath, ['scripts/check-rules.mjs']);
if (fs.existsSync(path.join(rootDir, 'scripts', 'check-browser-rules.mjs'))) {
  runStep('Browser testing isolation rules', process.execPath, ['scripts/check-browser-rules.mjs']);
}
if (fs.existsSync(path.join(rootDir, 'scripts', 'check-version-sync.mjs'))) {
  runStep('Version synchronization check', process.execPath, ['scripts/check-version-sync.mjs']);
}

// 2. Rust Workspace 编译、静态检查与毫秒级零桌面安全单测（脚手架初始化后自动激活）
if (fs.existsSync(path.join(rootDir, 'Cargo.toml'))) {
  runStep('Rust workspace check', 'cargo', ['check', '--workspace']);
  runStep('Rust clippy lint', 'cargo', ['clippy', '--workspace', '--all-targets', '--', '-D', 'warnings']);
  runStep('Rust core & ledger safety tests', 'cargo', ['test', '-p', 'lumapane-core']);
  runStep('Rust win32 fail-retain safety tests', 'cargo', ['test', '-p', 'lumapane-win32', '--lib']);
} else {
  console.log('==> [check] Cargo.toml not yet initialized (skipping Rust checks until Phase 1 scaffold).');
}

// 3. 前端 TypeScript 类型检查（脚手架初始化后自动激活）
if (fs.existsSync(path.join(rootDir, 'tsconfig.json')) && fs.existsSync(path.join(rootDir, 'node_modules'))) {
  const pnpmCmd = process.platform === 'win32' ? 'pnpm.cmd' : 'pnpm';
  runStep('Frontend TypeScript check', pnpmCmd, ['exec', 'tsc', '--noEmit']);
} else {
  console.log('==> [check] tsconfig.json / node_modules not yet initialized (skipping TS checks until Phase 1 scaffold).');
}

// 4. 节流自动维护本地构建缓存与浏览器历史测试产物（默认 24 小时最多执行一次，非阻断）
runAutoCacheClean(rootDir);

console.log('\n==> [check] All active checks PASSED.');
