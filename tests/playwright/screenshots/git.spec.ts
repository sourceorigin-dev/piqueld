import { expect, test } from '@playwright/test';
import { mkdir } from 'node:fs/promises';
import { join } from 'node:path';
import { GitHost } from './docs.js';

test('a Git hook cannot redirect screenshot commits to its checkout', async ({}, info) => {
  const example = info.outputPath('example');
  await mkdir(example, { recursive: true });
  const host = new GitHost(example);
  const original = process.env;
  try {
    process.env = {
      PATH: original.PATH,
      GIT_DIR: info.outputPath('caller.git'),
      GIT_WORK_TREE: info.outputDir,
      GIT_INDEX_FILE: info.outputPath('caller.index'),
    };
    await host.git(example, 'init', '--initial-branch=main');
    const paths = await host.git(example, 'rev-parse', '--path-format=absolute', '--git-dir', '--show-toplevel', '--git-path', 'index');
    expect(paths.trim().split('\n')).toEqual([join(example, '.git'), example, join(example, '.git', 'index')]);
  } finally { process.env = original; }
});
