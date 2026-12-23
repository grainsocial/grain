// The `hud` server of a version, as HUD's release-server workflow publishes
// it, and its preview workflow each preview of HUD's main: a static x86_64
// Linux binary, fetched from HUD's releases on knotless in seconds where
// building HUD from source took minutes. The checks that run a HUD (web,
// e2e, e2e-groups) fetch it, and build it (harness/hud-source.sh) only for
// a version that has none.
//
//   node harness/hud-binary.mjs <version> <path to write it to>
//
// A preview's binary is published some minutes after its npm packages, which
// a branch may already name: one not there yet is waited for, two minutes at
// most, where building it takes over four. A release is not.
//
// Exits 2, writing nothing, when the version has no binary or this is no
// x86_64 machine: the caller builds it then. Any other failure, such as a
// file that is not what its release says, is an error.

import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { chmodSync, copyFileSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const [version, out] = process.argv.slice(2);
if (!version || !out) {
	console.error('usage: node harness/hud-binary.mjs <version> <path>');
	process.exit(1);
}
if (process.platform !== 'linux' || process.arch !== 'x64') {
	console.log(`no hud binary for ${process.platform} ${process.arch}: building it`);
	process.exit(2);
}

const name = `hud-${version}-x86_64-unknown-linux-musl`;
const url = `https://knotless.dev/chadtmiller.com/hud/releases/download/hud/${version}/${name}.tar.gz`;
const until = Date.now() + (version.includes('-main.') ? 120_000 : 0);
let res = await fetch(url);
if (res.status === 404 && Date.now() < until) {
	console.log(`hud ${version} has no binary published yet: waiting for it`);
	while (res.status === 404 && Date.now() < until) {
		await new Promise((done) => setTimeout(done, 5_000));
		res = await fetch(url);
	}
}
if (res.status === 404) {
	console.log(`hud ${version} has no binary published: building it`);
	process.exit(2);
}
if (!res.ok) throw new Error(`${url}: ${res.status} ${await res.text()}`);
const bytes = Buffer.from(await res.arrayBuffer());

// knotless answers with the file's SHA-256 from its release record as the
// ETag, having checked what it read from the owner's PDS against it.
const sha = createHash('sha256').update(bytes).digest('hex');
const etag = res.headers.get('etag')?.replaceAll('"', '');
if (etag !== sha) throw new Error(`${url}: its SHA-256 is ${sha}, its release says ${etag}`);

const dir = mkdtempSync(join(tmpdir(), 'hud-'));
try {
	writeFileSync(join(dir, 'hud.tar.gz'), bytes);
	execFileSync('tar', ['-xzf', join(dir, 'hud.tar.gz'), '-C', dir]);
	copyFileSync(join(dir, name, 'hud'), out);
	chmodSync(out, 0o755);
} finally {
	rmSync(dir, { recursive: true, force: true });
}
console.log(`hud ${version} from its release, ${sha.slice(0, 12)}`);
