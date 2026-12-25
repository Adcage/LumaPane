#!/usr/bin/env node
import crypto from 'node:crypto';
import fs from 'node:fs';
import path from 'node:path';

const rootDir = process.cwd();

function parseArgs(argv) {
  const opts = {
    version: null,
    changelogPath: path.join(rootDir, 'CHANGELOG.md'),
    outNotes: null,
    artifactsDir: null,
    outManifest: null,
    existingManifest: null,
  };

  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    const next = () => {
      if (i + 1 >= argv.length) throw new Error(`Missing value for ${arg}`);
      i += 1;
      return argv[i];
    };

    if (arg === '--version') opts.version = next();
    else if (arg === '--changelog') opts.changelogPath = path.resolve(rootDir, next());
    else if (arg === '--out-notes') opts.outNotes = path.resolve(rootDir, next());
    else if (arg === '--artifacts-dir') opts.artifactsDir = path.resolve(rootDir, next());
    else if (arg === '--out-manifest') opts.outManifest = path.resolve(rootDir, next());
    else if (arg === '--existing-manifest') opts.existingManifest = path.resolve(rootDir, next());
    else if (arg === '--help' || arg === '-h') {
      console.log(
        'Usage: node scripts/extract-changelog.mjs [--version X.Y.Z] [--out-notes path] [--artifacts-dir dir] [--out-manifest path] [--existing-manifest path]',
      );
      process.exit(0);
    } else {
      throw new Error(`Unknown argument: ${arg}`);
    }
  }
  return opts;
}

function normalizeVersion(raw) {
  const trimmed = String(raw ?? '').trim();
  return trimmed.startsWith('v') ? trimmed.slice(1) : trimmed;
}

function readDefaultVersion() {
  const pkg = JSON.parse(fs.readFileSync(path.join(rootDir, 'package.json'), 'utf8'));
  return normalizeVersion(pkg.version);
}

function parseChangelogReleases(markdown) {
  const lines = markdown.split(/\r?\n/u);
  const releases = [];
  let current = null;

  for (const line of lines) {
    const headingMatch = /^##\s+\[([^\]]+)\](?:\s*-\s*(\d{4}-\d{2}-\d{2}))?/u.exec(line.trim());
    if (headingMatch) {
      if (current) {
        current.notes = current.lines.join('\n').trim();
        delete current.lines;
        releases.push(current);
      }
      const version = headingMatch[1].trim();
      if (version.toLowerCase() === 'unreleased') {
        current = null;
        continue;
      }
      current = {
        version,
        tag: `v${version}`,
        date: headingMatch[2] ? headingMatch[2].trim() : null,
        lines: [],
      };
      continue;
    }

    if (current) {
      current.lines.push(line);
    }
  }

  if (current) {
    current.notes = current.lines.join('\n').trim();
    delete current.lines;
    releases.push(current);
  }

  return releases;
}

function classifyAsset(fileName) {
  const lower = fileName.toLowerCase();
  if (lower.endsWith('-setup.exe')) return 'nsis';
  if (lower.endsWith('.msi')) return 'msi';
  if (lower.endsWith('-portable.zip')) return 'portable';
  if (lower.endsWith('.exe')) return 'executable';
  if (lower.endsWith('.zip')) return 'archive';
  return 'other';
}

function scanReleaseAssets(artifactsDir) {
  if (!artifactsDir || !fs.existsSync(artifactsDir)) return [];
  const entries = fs.readdirSync(artifactsDir, { withFileTypes: true });
  const assets = [];
  for (const entry of entries) {
    if (!entry.isFile()) continue;
    const name = entry.name;
    const lower = name.toLowerCase();
    if (!lower.endsWith('.exe') && !lower.endsWith('.msi') && !lower.endsWith('.zip')) {
      continue;
    }
    const fullPath = path.join(artifactsDir, name);
    const buffer = fs.readFileSync(fullPath);
    const sha256 = crypto.createHash('sha256').update(buffer).digest('hex');
    assets.push({
      name,
      kind: classifyAsset(name),
      size: buffer.byteLength,
      sha256,
    });
  }
  assets.sort((a, b) => a.name.localeCompare(b.name));
  return assets;
}

function loadExistingAssetsMap(existingManifestPath) {
  const map = new Map();
  if (!existingManifestPath || !fs.existsSync(existingManifestPath)) return map;
  try {
    const parsed = JSON.parse(fs.readFileSync(existingManifestPath, 'utf8'));
    if (Array.isArray(parsed.releases)) {
      for (const rel of parsed.releases) {
        if (rel && typeof rel.version === 'string' && Array.isArray(rel.assets)) {
          map.set(rel.version, rel.assets);
        }
      }
    }
  } catch {
    // Ignore invalid prior manifest and rebuild purely from CHANGELOG.md + current artifacts
  }
  return map;
}

function main() {
  const opts = parseArgs(process.argv.slice(2));
  const targetVersion = opts.version ? normalizeVersion(opts.version) : readDefaultVersion();
  const changelogText = fs.readFileSync(opts.changelogPath, 'utf8');
  const releases = parseChangelogReleases(changelogText);

  const targetRelease = releases.find((r) => r.version === targetVersion);
  if (!targetRelease) {
    console.error(`[FAIL][CHANGELOG_EXTRACT] Version "${targetVersion}" not found in ${opts.changelogPath}`);
    process.exit(1);
  }
  if (!targetRelease.notes) {
    console.error(`[FAIL][CHANGELOG_EXTRACT] Version "${targetVersion}" has empty release notes in ${opts.changelogPath}`);
    process.exit(1);
  }

  if (opts.outNotes) {
    fs.mkdirSync(path.dirname(opts.outNotes), { recursive: true });
    fs.writeFileSync(opts.outNotes, `${targetRelease.notes}\n`, 'utf8');
  } else if (!opts.outManifest) {
    console.log(targetRelease.notes);
  }

  if (opts.outManifest) {
    const builtAssets = scanReleaseAssets(opts.artifactsDir);
    const priorAssetsMap = loadExistingAssetsMap(opts.existingManifest);
    const manifestReleases = releases.map((rel) => ({
      version: rel.version,
      tag: rel.tag,
      date: rel.date,
      notes: rel.notes,
      assets: rel.version === targetVersion ? builtAssets : (priorAssetsMap.get(rel.version) ?? []),
    }));

    const manifest = {
      schemaVersion: 1,
      product: 'LumaPane',
      latest: releases[0]?.version ?? targetVersion,
      generatedAt: new Date().toISOString(),
      releases: manifestReleases,
    };

    fs.mkdirSync(path.dirname(opts.outManifest), { recursive: true });
    fs.writeFileSync(opts.outManifest, `${JSON.stringify(manifest, null, 2)}\n`, 'utf8');
  }

  console.log(
    `[PASS][CHANGELOG_EXTRACT] Extracted ${targetVersion} (${targetRelease.notes.length} chars)${
      opts.outManifest ? ` and wrote manifest to ${path.relative(rootDir, opts.outManifest)}` : ''
    }.`,
  );
}

main();
