import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import {
  stackBrowserCreatedTextFileRenamePlan
} from '../dist-tests/lib/stackPopupViewModel.js';
import { extractFunctionBody } from './support/sourceExtract.mjs';

const surface = readFileSync(new URL('../src/components/StackPopupSurface.svelte', import.meta.url), 'utf8');

test('created text file rename plan selects created row and immediately enters rename editor', () => {
  assert.deepEqual(
    stackBrowserCreatedTextFileRenamePlan({
      path: 'C:\\Users\\me\\Documents\\New Text Document.txt',
      name: 'New Text Document.txt'
    }),
    {
      selectedPath: 'C:\\Users\\me\\Documents\\New Text Document.txt',
      renameDraft: 'New Text Document.txt',
      focusTarget: 'inline-editor'
    }
  );
});
