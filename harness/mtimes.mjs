// The checkout's files given back the times they had in the run whose
// build a cached target holds, so cargo builds again only what changed:
// cargo tells a stale crate by its files being newer than its build, and a
// fresh checkout makes every file new, so without this each run rebuilt
// every workspace crate, and every test binary, even for a change to none.
//
//   node harness/mtimes.mjs target/mtimes.json
//
// It is run first in a workflow that caches `target`, before cargo. The
// manifest, kept in that target, holds each tracked file's blob and the
// time it had in the last run to write it. A file whose blob is the same
// now takes that time back; any other keeps the checkout's, which is newer
// than anything built before. Then the manifest is written again, as the
// files are now: written before the build, so that it describes the tree
// whatever the build leaves in the target, even a build that failed. That
// is the working tree a checkout kept between runs would be, which is what
// cargo assumes. A workflow's caches are its own (knotless's
// docs/design/runner.md, "Caches"), so no other build writes to its target.

import { execFileSync } from 'node:child_process';
import {
	existsSync,
	lstatSync,
	mkdirSync,
	readFileSync,
	renameSync,
	utimesSync,
	writeFileSync
} from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const [manifest] = process.argv.slice(2);
if (!manifest) {
	console.error('usage: node harness/mtimes.mjs <manifest>');
	process.exit(2);
}
const path = resolve(root, manifest);

// The checkout is another user's: git reads it only once told it may.
const git = (...args) =>
	execFileSync('git', ['-c', `safe.directory=${root}`, ...args], {
		cwd: root,
		encoding: 'utf8',
		maxBuffer: 64 << 20
	});

// Each tracked file's blob, from the index: regular files alone, as a
// link's time is not what cargo reads. One changed since the index is
// left out, its blob unknown, so it is never taken for unchanged.
const changed = new Set(git('diff', '--name-only', '-z').split('\0'));
const blobs = new Map();
for (const entry of git('ls-files', '-s', '-z').split('\0')) {
	const m = entry.match(/^(100644|100755) ([0-9a-f]+) 0\t(.+)$/s);
	if (m && !changed.has(m[3])) blobs.set(m[3], m[2]);
}

const before = existsSync(path) ? JSON.parse(readFileSync(path, 'utf8')) : {};
let kept = 0;
for (const [file, blob] of blobs) {
	const was = before[file];
	if (was?.blob !== blob) continue;
	const at = was.mtime / 1000;
	utimesSync(join(root, file), at, at);
	kept++;
}

const now = {};
for (const [file, blob] of blobs) now[file] = { blob, mtime: lstatSync(join(root, file)).mtimeMs };
mkdirSync(dirname(path), { recursive: true });
writeFileSync(`${path}.tmp`, JSON.stringify(now));
renameSync(`${path}.tmp`, path);

console.log(
	Object.keys(before).length
		? `${kept} of ${blobs.size} files as the cached build saw them, ${blobs.size - kept} changed`
		: `no manifest in the cache: all ${blobs.size} files as checked out`
);
