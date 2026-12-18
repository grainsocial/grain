// The image's entry: the SvelteKit server (adapter-node's handler) behind
// a plain node:http server that also answers the client assets of the
// builds before this one. A page cached at the edge, or open in a tab,
// from before a deploy names its build's /_app/immutable files, which a
// newer build no longer has (and which SvelteKit answers 404 before any
// hook sees them). So at start this build's files are copied into
// ASSET_ARCHIVE, a volume every build shares, beside the files of the
// builds before it; each build is kept there until a week after a newer
// one replaced it; and an immutable file this build lacks is answered
// from there. The app file's fonts (static/fonts/, each named by its
// content's hash, as check-apps.mjs holds them) are kept for good too.
//
// <ASSET_ARCHIVE>/builds/<version>.json  its files, and when it was retired
// <ASSET_ARCHIVE>/immutable/…             every kept build's files, as under /_app/immutable
//
// Without ASSET_ARCHIVE (locally), it serves this build alone. HOST, PORT
// and SHUTDOWN_TIMEOUT as adapter-node's own server reads them.

import {
	copyFileSync,
	createReadStream,
	existsSync,
	mkdirSync,
	readdirSync,
	readFileSync,
	rmSync,
	statSync,
	writeFileSync
} from 'node:fs';
import { createServer } from 'node:http';
import { dirname, extname, join, normalize, relative } from 'node:path';
import { fileURLToPath } from 'node:url';
import { handler } from './build/handler.js';

/** How long a build's files are kept after a newer build replaced it. */
const KEEP = 7 * 86_400_000;
const IMMUTABLE = '/_app/immutable/';

const archive = process.env.ASSET_ARCHIVE;
const app = fileURLToPath(new URL('./build/client/_app', import.meta.url));
const own = join(app, 'immutable');
const kept = archive && join(archive, 'immutable');

/** Every file under `dir`, relative to it. */
const list = (dir, root = dir) =>
	readdirSync(dir, { withFileTypes: true }).flatMap((entry) => {
		const path = join(dir, entry.name);
		return entry.isDirectory() ? list(path, root) : [relative(root, path)];
	});

/** The app file's font files, by path: each named by its content's hash, so never changed under its name. */
const fonts = fileURLToPath(new URL('./build/client/fonts', import.meta.url));
const LASTING = new Set(
	existsSync(fonts)
		? list(fonts)
				.filter((file) => file.endsWith('.woff2'))
				.map((file) => `/fonts/${file}`)
		: []
);

if (archive) {
	const { version } = JSON.parse(readFileSync(join(app, 'version.json'), 'utf8'));
	const files = list(own).filter((file) => !file.endsWith('.br') && !file.endsWith('.gz'));
	const builds = join(archive, 'builds');
	mkdirSync(builds, { recursive: true });
	for (const file of files) {
		const to = join(kept, file);
		if (existsSync(to)) continue;
		mkdirSync(dirname(to), { recursive: true });
		copyFileSync(join(own, file), to);
	}
	// The builds before this one retired now; those retired over KEEP ago
	// forgotten, and the files no build kept names removed.
	const now = Date.now();
	const named = new Set(files);
	for (const name of readdirSync(builds)) {
		if (name === `${version}.json`) continue;
		const build = JSON.parse(readFileSync(join(builds, name), 'utf8'));
		build.retired ??= now;
		if (now - build.retired > KEEP) {
			rmSync(join(builds, name));
			continue;
		}
		writeFileSync(join(builds, name), JSON.stringify(build));
		for (const file of build.files) named.add(file);
	}
	writeFileSync(join(builds, `${version}.json`), JSON.stringify({ version, files, retired: null }));
	for (const file of list(kept)) if (!named.has(file)) rmSync(join(kept, file));
}

/** The types of what a build's /_app/immutable holds. */
const TYPES = {
	'.js': 'text/javascript',
	'.css': 'text/css',
	'.json': 'application/json',
	'.map': 'application/json',
	'.svg': 'image/svg+xml',
	'.png': 'image/png',
	'.jpg': 'image/jpeg',
	'.webp': 'image/webp',
	'.woff2': 'font/woff2',
	'.woff': 'font/woff',
	'.wasm': 'application/wasm'
};

/** A request URL's path, or null for one `new URL` refuses (such as `//`, a host left empty). */
function pathOf(url) {
	try {
		return new URL(url, 'http://localhost').pathname;
	} catch {
		return null;
	}
}

/** Answers an immutable file of an earlier build that this one lacks; false for any other request. */
function earlier(req, res, pathname) {
	if (!kept || (req.method !== 'GET' && req.method !== 'HEAD')) return false;
	if (!pathname.startsWith(IMMUTABLE)) return false;
	let file;
	try {
		file = normalize(decodeURIComponent(pathname.slice(IMMUTABLE.length)));
	} catch {
		// A malformed escape names no file: the handler answers it.
		return false;
	}
	if (file.startsWith('..') || file.startsWith('/') || existsSync(join(own, file))) return false;
	const path = join(kept, file);
	let found;
	try {
		found = statSync(path);
	} catch {
		return false;
	}
	if (!found.isFile()) return false;
	res.writeHead(200, {
		'content-type': TYPES[extname(file)] ?? 'application/octet-stream',
		'content-length': found.size,
		'cache-control': 'public, max-age=31536000, immutable'
	});
	if (req.method === 'HEAD') res.end();
	else createReadStream(path).pipe(res);
	return true;
}

const server = createServer((req, res) => {
	const pathname = pathOf(req.url);
	// Thrown here, it would end the process.
	if (pathname === null) {
		res.writeHead(400).end('Bad request');
		return;
	}
	if (earlier(req, res, pathname)) return;
	// sirv answers it with no cache-control of its own, so this one stands.
	if (LASTING.has(pathname)) res.setHeader('cache-control', 'public, max-age=31536000, immutable');
	// A story's sticker packs' pictures, drawn into the story on a canvas, which reads them across origins wherever HUD's story composer runs off grain.social.
	if (pathname.startsWith('/stickers/')) res.setHeader('access-control-allow-origin', '*');
	handler(req, res, () => {
		res.writeHead(404).end('Not found');
	});
});
const port = Number(process.env.PORT ?? 3000);
const host = process.env.HOST ?? '0.0.0.0';
server.listen(port, host, () => console.log(`Listening on http://${host}:${port}`));

// Stopped, it finishes the requests it has, for up to SHUTDOWN_TIMEOUT seconds, as adapter-node's own server does.
const shutdown = () => {
	server.close(() => process.exit(0));
	server.closeIdleConnections();
	setTimeout(() => process.exit(0), Number(process.env.SHUTDOWN_TIMEOUT ?? 30) * 1000).unref();
};
process.on('SIGTERM', shutdown);
process.on('SIGINT', shutdown);
