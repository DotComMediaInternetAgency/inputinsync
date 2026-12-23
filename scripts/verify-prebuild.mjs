#!/usr/bin/env node
// Run all independent static & unit verification checks and report failures in one pass.

import { spawn } from 'node:child_process';
import path from 'node:path';
import process from 'node:process';
import { fileURLToPath } from 'node:url';

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..');
const isWindows = process.platform === 'win32';
const npm = isWindows ? 'npm.cmd' : 'npm';

const checks = [
  { name: 'TypeScript typecheck', command: npm, args: ['run', 'typecheck'] },
  { name: 'Rust formatting', command: 'cargo', args: ['fmt', '--all', '--', '--check'] },
  { name: 'Rust Clippy', command: 'cargo', args: ['clippy', '--workspace', '--all-targets', '--', '-D', 'warnings'] },
  { name: 'Rust unit tests', command: 'cargo', args: ['test', '--workspace'] },
];

function runCheck(check) {
  return new Promise((resolve) => {
    const child = spawn(check.command, check.args, {
      cwd: root,
      shell: isWindows && check.command.endsWith('.cmd'),
      stdio: ['ignore', 'pipe', 'pipe'],
    });
    const chunks = [];
    child.stdout.on('data', (d) => chunks.push(d));
    child.stderr.on('data', (d) => chunks.push(d));
    child.on('error', (err) => {
      resolve({ check, status: 1, error: err.message, output: Buffer.concat(chunks).toString('utf8') });
    });
    child.on('close', (code) => {
      resolve({ check, status: code ?? 1, error: null, output: Buffer.concat(chunks).toString('utf8') });
    });
  });
}

const failures = [];
for (const check of checks) {
  const { status, error, output } = await runCheck(check);
  console.log(`\n[verify:prebuild] ${check.name}`);
  if (output.trim()) process.stdout.write(output.endsWith('\n') ? output : `${output}\n`);
  if (error || status !== 0) {
    failures.push(`${check.name}: ${error ?? `exit status ${status}`}`);
  }
}

if (failures.length > 0) {
  console.error(`\n[verify:prebuild] ${failures.length} check(s) failed:`);
  for (const f of failures) console.error(`  - ${f}`);
  process.exitCode = 1;
} else {
  console.log('\n[verify:prebuild] All checks passed.');
}
