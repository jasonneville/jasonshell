import assert from 'node:assert/strict';
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { HOOK_BODY, installHook } from '../scripts/install-git-hooks.mjs';

test('hook installer writes a managed pre-push hook running validate:fast, is idempotent and uninstallable', () => {
  const dir = mkdtempSync(join(tmpdir(), 'hooks-'));
  try {
    assert.equal(installHook(dir), 'installed');
    assert.equal(installHook(dir), 'installed');
    assert.equal(readFileSync(join(dir, 'pre-push'), 'utf8'), HOOK_BODY);
    assert.equal(HOOK_BODY.includes('npm run validate:fast'), true);
    assert.equal(installHook(dir, { uninstall: true }), 'removed');
    assert.equal(existsSync(join(dir, 'pre-push')), false);
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test('hook installer never overwrites a foreign pre-push hook', () => {
  const dir = mkdtempSync(join(tmpdir(), 'hooks-'));
  try {
    writeFileSync(join(dir, 'pre-push'), '#!/bin/sh\necho mine\n');
    assert.throws(() => installHook(dir), /unmanaged pre-push hook/);
    assert.throws(() => installHook(dir, { uninstall: true }), /unmanaged pre-push hook/);
    assert.equal(readFileSync(join(dir, 'pre-push'), 'utf8'), '#!/bin/sh\necho mine\n');
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});
