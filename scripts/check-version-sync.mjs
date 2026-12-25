#!/usr/bin/env node
import fs from 'node:fs';
import path from 'node:path';

const rootDir = process.cwd();
const SEMVER_RE = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?$/u;

function parseArgs(argv) {
  let tag = null;
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === '--tag') {
      if (i + 1 >= argv.length) {
        throw new Error('Missing value for --tag');
      }
      tag = argv[i + 1];
      i += 1;
    } else if (arg === '--from-env') {
      if (process.env.GITHUB_REF_TYPE === 'tag' && process.env.GITHUB_REF_NAME) {
        tag = process.env.GITHUB_REF_NAME;
      }
    } else if (arg === '--help' || arg === '-h') {
      console.log('Usage: node scripts/check-version-sync.mjs [--tag vX.Y.Z] [--from-env]');
      process.exit(0);
    } else {
      throw new Error(`Unknown argument: ${arg}`);
    }
  }
  return { tag };
}

function readPackageJsonVersion() {
  const filePath = path.join(rootDir, 'package.json');
  const pkg = JSON.parse(fs.readFileSync(filePath, 'utf8'));
  return String(pkg.version ?? '').trim();
}

function readCargoWorkspaceVersion() {
  const filePath = path.join(rootDir, 'Cargo.toml');
  const content = fs.readFileSync(filePath, 'utf8');
  const lines = content.split(/\r?\n/u);
  let inWorkspacePackage = false;
  for (const rawLine of lines) {
    const line = rawLine.trim();
    if (!line || line.startsWith('#')) continue;
    if (line.startsWith('[')) {
      inWorkspacePackage = line === '[workspace.package]';
      continue;
    }
    if (!inWorkspacePackage) continue;
    const match = /^version\s*=\s*"([^"]+)"/u.exec(line);
    if (match) return match[1].trim();
  }
  throw new Error('Could not find [workspace.package].version in Cargo.toml');
}

function readTauriConfVersion() {
  const filePath = path.join(rootDir, 'src-tauri', 'tauri.conf.json');
  const conf = JSON.parse(fs.readFileSync(filePath, 'utf8'));
  return String(conf.version ?? '').trim();
}

function readLatestChangelogVersion() {
  const filePath = path.join(rootDir, 'CHANGELOG.md');
  if (!fs.existsSync(filePath)) {
    throw new Error('CHANGELOG.md not found at repository root');
  }
  const content = fs.readFileSync(filePath, 'utf8');
  const lines = content.split(/\r?\n/u);
  for (const rawLine of lines) {
    const match = /^##\s+\[([^\]]+)\](?:\s*-\s*(\d{4}-\d{2}-\d{2}))?/u.exec(rawLine.trim());
    if (!match) continue;
    const label = match[1].trim();
    if (label.toLowerCase() === 'unreleased') continue;
    return label;
  }
  throw new Error('No released version heading (e.g. "## [0.1.0] - YYYY-MM-DD") found in CHANGELOG.md');
}

function main() {
  const { tag } = parseArgs(process.argv.slice(2));

  const versions = {
    'package.json': readPackageJsonVersion(),
    'Cargo.toml [workspace.package]': readCargoWorkspaceVersion(),
    'src-tauri/tauri.conf.json': readTauriConfVersion(),
    'CHANGELOG.md (latest entry)': readLatestChangelogVersion(),
  };

  if (tag !== null) {
    versions['git tag (--tag)'] = tag.startsWith('v') ? tag.slice(1) : tag;
  }

  const errors = [];
  for (const [source, ver] of Object.entries(versions)) {
    if (!SEMVER_RE.test(ver)) {
      errors.push(`${source} has invalid semver "${ver}"`);
    }
  }

  const expected = versions['package.json'];
  for (const [source, ver] of Object.entries(versions)) {
    if (ver !== expected) {
      errors.push(`Version mismatch: ${source}="${ver}" != package.json="${expected}"`);
    }
  }

  if (tag !== null && !tag.startsWith('v')) {
    errors.push(`Release tag "${tag}" must start with "v" (e.g. v${expected})`);
  }

  if (errors.length > 0) {
    console.error('[FAIL][VERSION_SYNC] Version synchronization check failed:');
    for (const err of errors) {
      console.error(`  - ${err}`);
    }
    process.exit(1);
  }

  console.log(`[PASS][VERSION_SYNC] Version ${expected} is synchronized across ${Object.keys(versions).length} sources.`);
}

main();
