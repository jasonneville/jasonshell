import assert from 'node:assert/strict';
import test from 'node:test';
import { isIconUrl, sanitizeIconUrl } from '../dist-tests/ipc/iconUrl.js';

const hash = 'a'.repeat(32);

test('isIconUrl accepts only complete icon-protocol URLs with a 128-bit lowercase hex hash', () => {
  assert.equal(isIconUrl(`http://icon.localhost/${hash}`), true);
  assert.equal(isIconUrl(`icon://localhost/${hash}`), true);
  assert.equal(isIconUrl(`http://icon.localhost/preview/${hash}`), true);
  for (const bad of [
    '', null, undefined, 42, `http://icon.localhost/${hash.slice(1)}`, `http://icon.localhost/${hash}0`,
    `http://icon.localhost/${'A'.repeat(32)}`, `https://icon.localhost/${hash}`, `http://icon.localhost.evil.test/${hash}`,
    `http://icon.localhost/${hash}?x=1`, `http://icon.localhost/../${hash}`, 'data:image/png;base64,AAAA',
    'javascript:alert(1)', 'C:\icons\a.png', `http://icon.localhost//${hash}`
  ]) assert.equal(isIconUrl(bad), false, String(bad));
});

test('sanitizeIconUrl turns everything else into the empty "no icon" value', () => {
  assert.equal(sanitizeIconUrl(`http://icon.localhost/${hash}`), `http://icon.localhost/${hash}`);
  assert.equal(sanitizeIconUrl('data:image/png;base64,AAAA'), '');
  assert.equal(sanitizeIconUrl(undefined), '');
});
