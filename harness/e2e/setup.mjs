// Before the flows: a world of their own, run as production runs grain.social.
// The reference PDS and a PLC directory (harness/pds.mjs) with alice, bob,
// carol, dave, erin, frank, gina, hank and ivy on it, alice and erin with a
// Bluesky profile and the others with none, so the flows running side by
// side each write as accounts of their own (flows.spec.mjs, push.spec.mjs);
// grain-serve over an index of its own, as did:web:grain.social, the
// appview the views call; a HUD server drawing Grain's views in web/, its
// sign-in on, handing every request it does not answer itself to the web's
// build (HUD_WEB), as hud-grain hands them to grain-web; that build, `node
// serve.js` as web/Dockerfile runs it, calling HUD's /mcp; an image CDN
// for grain-serve's pictures (harness/groups-net.mjs); and a group host
// with no groups in the place of grain's, so nothing leaves the world, its
// page for starting a group the one grain-serve vouches for people to, at
// an https front, as HUD links only there. Where it all is and who is in
// it goes to the flows in E2E_WORLD. Returns the teardown.
//
// HUD is reached at an https origin with no port, as grain.social is: only
// there are the web's sign-ins its own documented client
// (`<origin>/client-metadata.json`, @hud/shell's), which HUD runs the app
// file's account setup for (the Grain profile made from a Bluesky one) and
// fetches that document of, as the PDS fetches HUD's. So the front is on
// 443, one of two:
//
// - harness/tls-proxy.mjs on 443, at `client.grain.internal` with a
//   certificate of the run's own authority, which HUD, grain-serve and the
//   PDS are told to trust. HUD resolves the name with the system's
//   resolver, so a line of /etc/hosts must put it at 127.0.0.1, as the e2e
//   check's does; the browser is told so itself. The image CDN and the
//   group host are behind others, on free ports. The check's way: it runs
//   as root.
// - With E2E_PORTLESS naming a portless binary whose proxy is on 443 (as
//   `just groups` has it, harness/README.md): `grain-e2e.localtest.me`,
//   `grain-e2e-img.localtest.me` and `grain-e2e-groups.localtest.me`,
//   aliased to HUD, the image CDN and the group host, with portless's
//   authority. This machine's way.
//
// E2E_HUD names the hud binary (/opt/hud/hud, where the check has it).
// E2E_WEB_BUILD has the web built here (`npm run build` in web/) while
// the PDS comes up, which takes as long, rather than before: the check's
// way. Without it the build in web/build is served as it is.
// Each server's output goes to target/e2e/logs, for the check to show when
// a flow fails.

import { execFileSync, spawn } from 'node:child_process';
import { randomBytes } from 'node:crypto';
import { lookup } from 'node:dns/promises';
import {
	createWriteStream,
	existsSync,
	mkdirSync,
	mkdtempSync,
	openSync,
	readFileSync,
	writeFileSync
} from 'node:fs';
import { createServer as httpServer, get as http } from 'node:http';
import { get as https } from 'node:https';
import { createServer } from 'node:net';
import { homedir, tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { fileURLToPath } from 'node:url';
import { images } from '../groups-net.mjs';

/// The repository's root.
export const root = resolve(dirname(fileURLToPath(import.meta.url)), '../..');
/// Where the servers' output goes.
export const logs = join(root, 'target/e2e/logs');
/// Each account's browser state once signed in (signing-in.spec.mjs), for
/// the flows after to open their browsers with.
export const signedIn = join(root, 'target/e2e/signed-in');
/// The https name of the front on 443, without portless: the browser is
/// told it is at 127.0.0.1 (playwright.config.mjs).
export const HOST = 'client.grain.internal';
/// The hud binary.
const HUD = resolve(root, process.env.E2E_HUD || '/opt/hud/hud');
/// A portless binary whose proxy is on 443, when one is to front the world.
const PORTLESS = process.env.E2E_PORTLESS;
/// grain-serve's DID's service, as the views name it.
const APPVIEW = 'did:web:grain.social#grain_appview';
/// Grain's group host's service, as the views name it.
const GROUPS = 'did:web:groups.grain.social#atgrp';

/// A group host with no groups on `port`, in the place of grain's: the
/// views ask it for the account's invites, of which there are none, and
/// it implements nothing else, so no call leaves the world for it; its page
/// for starting a group (`/new`), where grain.social sends an account it
/// vouches for with its admission (`?admit=`), is a page saying so. Returns
/// `stop`.
const groupHost = (port) =>
	new Promise((done) => {
		const server = httpServer((req, res) => {
			const path = new URL(req.url, 'http://host').pathname;
			if (req.method === 'GET' && path === '/new') {
				res.setHeader('content-type', 'text/html; charset=utf-8');
				return res.end('<!doctype html><title>Start a group</title><h1>Start a group</h1>');
			}
			const method = path.replace(/^\/xrpc\//, '');
			res.setHeader('content-type', 'application/json');
			if (method === 'org.atgrp.internal.getActorInvites')
				return res.end(JSON.stringify({ invites: [] }));
			res.writeHead(501).end(JSON.stringify({ error: 'MethodNotImplemented', message: method }));
		});
		server.listen(port, '127.0.0.1', () => done(() => server.close()));
	});

/// The profiles alice and erin have on Bluesky, which their first sign-in
/// seeds their Grain profile from (the app file's `setup`).
export const BLUESKY_PROFILES = {
	alice: {
		displayName: 'Alice Liddell',
		description: 'Photographs from down the rabbit hole.'
	},
	erin: {
		displayName: 'Erin Marsh',
		description: 'Salt flats and slow shutters.'
	}
};

/// The web built, `npm run build` in web/, where E2E_WEB_BUILD asks: its
/// output to the logs, and the end of it in the error when it fails. The
/// build is among `children`, stopped with them if the rest fails first.
const built = (children) =>
	new Promise((done, fail) => {
		if (!process.env.E2E_WEB_BUILD) return done();
		const log = join(logs, 'web-build.log');
		const fd = openSync(log, 'w');
		const build = spawn('npm', ['run', 'build'], {
			cwd: join(root, 'web'),
			stdio: ['ignore', fd, fd]
		});
		children.push(build);
		build.on('error', fail);
		build.on('exit', (code) => {
			if (code === 0) return done();
			const end = readFileSync(log, 'utf8').split('\n').slice(-60).join('\n');
			fail(new Error(`the web's build failed (${code}): web-build.log ends\n${end}`));
		});
	});

/// A port free a moment ago, below Linux's ephemeral range (32768 on), so
/// that no part asking for any port (`listen(0)`: the PDS, PLC) is given
/// it before the part it is meant for listens on it, as one was.
const given = new Set();
const free = () =>
	new Promise((done, fail) => {
		const port = 20000 + Math.floor(Math.random() * 12000);
		if (given.has(port)) return free().then(done, fail);
		given.add(port);
		const server = createServer();
		server.on('error', (e) => (e.code === 'EADDRINUSE' ? free().then(done, fail) : fail(e)));
		server.listen(port, '127.0.0.1', () => server.close(() => done(port)));
	});

/// `command` with `args`, its output kept under `name` in the logs; its
/// first line of output, when `first` is asked for.
const start = (name, command, args, { env = {}, cwd = root, first = false } = {}) => {
	const fd = openSync(join(logs, `${name}.log`), 'w');
	const child = spawn(command, args, {
		cwd,
		env: { ...process.env, ...env },
		stdio: ['pipe', first ? 'pipe' : fd, fd]
	});
	child.on('error', (e) => console.error(`${name}: ${e}`));
	if (!first) return { child };
	const lines = createInterface({ input: child.stdout });
	const line = new Promise((done, fail) => {
		lines.once('line', done);
		child.once('exit', () => fail(new Error(`${name} exited before it was up: see ${name}.log`)));
	}).then((said) => {
		// The rest of what it says, after the line, to its log.
		lines.on('line', (more) => rest.write(`${more}\n`));
		return said;
	});
	const rest = createWriteStream(null, { fd });
	return { child, line };
};

/// Whether `url` answers ok: over https trusting `ca`'s authority.
const answers = (url, ca) =>
	new Promise((done) => {
		const asked = (url.startsWith('https:') ? https : http)(url, { ca }, (res) => {
			res.resume();
			done(res.statusCode >= 200 && res.statusCode < 300);
		});
		asked.on('error', () => done(false));
		asked.setTimeout(5_000, () => asked.destroy());
	});

/// Until `url` answers ok, or `what` gives up after a minute.
const until = async (what, url, ca) => {
	const end = Date.now() + 60_000;
	while (Date.now() < end) {
		if (await answers(url, ca)) return;
		await new Promise((r) => setTimeout(r, 250));
	}
	throw new Error(`${what} did not come up at ${url}: see target/e2e/logs`);
};

/// `account`'s session at `pds`, logged in with its password.
export const session = async (pds, account) => {
	const res = await fetch(`${pds}/xrpc/com.atproto.server.createSession`, {
		method: 'POST',
		headers: { 'content-type': 'application/json' },
		body: JSON.stringify({ identifier: account.handle, password: account.password })
	});
	if (!res.ok) throw new Error(`createSession ${account.handle}: ${await res.text()}`);
	return (await res.json()).accessJwt;
};

/// A certificate authority of the run's own, and a certificate it signs for
/// `host`, in `dir`: `{ ca, cert, key }`, each a path. HUD's TLS (webpki)
/// takes an authority, not a self-signed server's certificate, as
/// harness/pds.mjs makes for the Rust tests.
const certificates = (dir, host) => {
	const openssl = (...args) => execFileSync('openssl', args, { stdio: 'ignore' });
	const at = (name) => join(dir, name);
	const ec = ['-newkey', 'ec', '-pkeyopt', 'ec_paramgen_curve:prime256v1', '-nodes'];
	openssl(
		'req',
		'-x509',
		...ec,
		...['-keyout', at('ca-key.pem'), '-out', at('ca.pem'), '-days', '2'],
		...['-subj', '/CN=grain e2e authority'],
		...['-addext', 'basicConstraints=critical,CA:TRUE'],
		...['-addext', 'keyUsage=critical,keyCertSign,cRLSign']
	);
	openssl('req', ...ec, '-keyout', at('key.pem'), '-out', at('cert.csr'), '-subj', `/CN=${host}`);
	writeFileSync(
		at('cert.ext'),
		[
			`subjectAltName=DNS:${host}`,
			'basicConstraints=critical,CA:FALSE',
			'keyUsage=critical,digitalSignature',
			'extendedKeyUsage=serverAuth'
		].join('\n')
	);
	openssl(
		'x509',
		'-req',
		...['-in', at('cert.csr'), '-CA', at('ca.pem'), '-CAkey', at('ca-key.pem')],
		...['-CAcreateserial', '-days', '2', '-extfile', at('cert.ext'), '-out', at('cert.pem')]
	);
	return { ca: at('ca.pem'), cert: at('cert.pem'), key: at('key.pem') };
};

/// The https fronts of HUD (on `hud`), the image CDN (on `img`), the
/// group host (on `groups`), whose page for starting a group the Groups
/// page links to, as HUD links only to https, and grain-serve (on
/// `serve`) for the signed pictures of private accounts' spaces, which a
/// browser fetches from it (`--group-pictures`), either way (above): `{ ca,
/// base, cdn, groups, pictures, open, stop }`, `open` putting them up once
/// their servers listen.
const fronts = async (dir, hud, img, groups, serve, children) => {
	if (PORTLESS) {
		const state = process.env.PORTLESS_STATE_DIR ?? join(homedir(), '.portless');
		const port = (() => {
			try {
				return readFileSync(join(state, 'proxy.port'), 'utf8').trim();
			} catch {
				return '';
			}
		})();
		if (!existsSync(PORTLESS) || port !== '443')
			throw new Error(
				`E2E_PORTLESS: no portless proxy on 443 (${PORTLESS}, ${state}): start it as harness/README.md says`
			);
		const names = {
			'grain-e2e': hud,
			'grain-e2e-img': img,
			'grain-e2e-groups': groups,
			'grain-e2e-pictures': serve
		};
		const portless = (...args) => execFileSync(PORTLESS, args, { stdio: 'ignore' });
		return {
			ca: join(state, 'ca.pem'),
			base: 'https://grain-e2e.localtest.me',
			cdn: 'https://grain-e2e-img.localtest.me',
			groups: 'https://grain-e2e-groups.localtest.me',
			pictures: 'https://grain-e2e-pictures.localtest.me',
			open: async () => {
				for (const [name, at] of Object.entries(names))
					portless('alias', name, String(at), '--force');
			},
			stop: () => {
				for (const name of Object.keys(names))
					try {
						portless('alias', '--remove', name);
					} catch {}
			}
		};
	}
	const resolved = await lookup(HOST).catch(() => null);
	if (resolved?.address !== '127.0.0.1')
		throw new Error(
			`${HOST} resolves to ${resolved?.address ?? 'nothing'} here: HUD reaches the web's client document there. Add "127.0.0.1 ${HOST}" to /etc/hosts, or set E2E_PORTLESS (harness/e2e/setup.mjs).`
		);
	const tls = certificates(dir, HOST);
	const proxy = async (name, target, listen = 0) => {
		const front = start(
			name,
			process.execPath,
			['harness/tls-proxy.mjs', tls.cert, tls.key, String(target), String(listen)],
			{ first: true }
		);
		children.push(front.child);
		return (await front.line).trim();
	};
	const [cdnPort, groupsPort, picturesPort] = await Promise.all([free(), free(), free()]);
	return {
		ca: tls.ca,
		base: `https://${HOST}`,
		cdn: `https://${HOST}:${cdnPort}`,
		groups: `https://${HOST}:${groupsPort}`,
		pictures: `https://${HOST}:${picturesPort}`,
		open: async () => {
			await proxy('tls-proxy', hud, 443);
			await proxy('tls-proxy-images', img, cdnPort);
			await proxy('tls-proxy-groups', groups, groupsPort);
			await proxy('tls-proxy-pictures', serve, picturesPort);
		},
		stop: () => {}
	};
};

export default async function setup() {
	mkdirSync(logs, { recursive: true });
	mkdirSync(signedIn, { recursive: true });
	if (!existsSync(HUD))
		throw new Error(
			`no hud binary at ${HUD}: build HUD's tag of web/grain.social.json's version and name it in E2E_HUD`
		);
	const children = [];
	const stops = [];
	const stop = () => {
		for (const s of stops.reverse()) s();
		for (const child of children.reverse()) child.kill();
	};
	try {
		const dir = mkdtempSync(join(tmpdir(), 'grain-e2e-'));
		const [serve, hud, web, img, groups] = await Promise.all(Array.from({ length: 5 }, free));
		const front = await fronts(dir, hud, img, groups, serve, children);
		stops.push(front.stop);
		const services = [
			`${APPVIEW}=http://127.0.0.1:${serve}`,
			`${GROUPS}=http://127.0.0.1:${groups}`
		].join(',');
		stops.push(await groupHost(groups));
		/// How long each part took to come up, in the check's log.
		const began = Date.now();
		const at = () => `${((Date.now() - began) / 1000).toFixed(1)}s`;
		const up = (what) => console.log(`${what} up at ${at()}`);

		// The web's build, as web/Dockerfile runs it, HUD in front of it
		// saying the request's own host and scheme. It asks HUD nothing until
		// a page is asked of it, so it starts beside the rest, once it is
		// built where that is done here (`built`).
		const pages = built(children).then(() => {
			if (process.env.E2E_WEB_BUILD) console.log(`the web built at ${at()}`);
			const served = start('web', process.execPath, ['serve.js'], {
				cwd: join(root, 'web'),
				env: {
					NODE_ENV: 'production',
					HOST: '127.0.0.1',
					PORT: String(web),
					HOST_HEADER: 'x-forwarded-host',
					PROTOCOL_HEADER: 'x-forwarded-proto',
					BODY_SIZE_LIMIT: '64M',
					HUD_INTERNAL_URL: `http://127.0.0.1:${hud}`,
					PUBLIC_ORIGIN: front.base,
					SESSION_SECRET: randomBytes(32).toString('hex')
				}
			});
			children.push(served.child);
		});
		// Awaited below, once the rest is up: until then a build that fails
		// is no unhandled rejection.
		pages.catch(() => {});

		// On the Node this runs on, which harness/.node-version names. It
		// reaches grain-serve at its port whatever did:web:grain.social's
		// document says, trusts the front's authority, and is given Grain's
		// permission set, which sign-in asks for, as resolved.
		const pds = start(
			'pds',
			process.execPath,
			[
				'harness/pds.mjs',
				// moderation: Grain's moderation account, which each
				// conversation's first send names a writer (docs/chat.md), and a
				// private account's space too (docs/private.md); gina, hank and
				// ivy: the private account, its follower and an outsider; kim and
				// lee: an adult gallery's author and a viewer who turns it on;
				// nell: pins edited from two tabs.
				...['--accounts', 'alice,bob,carol,dave,erin,frank,gina,hank,ivy,kim,lee,nell,moderation'],
				...['--services', services],
				...['--lexicons', join(root, 'web/lexicons')]
			],
			{ env: { NODE_EXTRA_CA_CERTS: front.ca }, first: true }
		);
		children.push(pds.child);
		const net = JSON.parse(await pds.line);
		up('the PDS');
		await Promise.all(
			net.accounts.map(async (account) => {
				const [name] = account.handle.split('.');
				if (!BLUESKY_PROFILES[name]) return;
				const token = await session(net.pds, account);
				const put = await fetch(`${net.pds}/xrpc/com.atproto.repo.putRecord`, {
					method: 'POST',
					headers: { 'content-type': 'application/json', authorization: `Bearer ${token}` },
					body: JSON.stringify({
						repo: account.did,
						collection: 'app.bsky.actor.profile',
						rkey: 'self',
						record: { $type: 'app.bsky.actor.profile', ...BLUESKY_PROFILES[name] }
					})
				});
				if (!put.ok) throw new Error(`${name}'s Bluesky profile: ${await put.text()}`);
			})
		);

		stops.push(await images({ plc: net.plc, port: img }));
		const server = start(
			'grain-serve',
			join(root, 'target/debug/grain-serve'),
			[
				['--listen', `127.0.0.1:${serve}`],
				['--index', join(dir, 'index.db')],
				// Its DID is grain.social's, which the views name it by: as such
				// the PDS proxies to it and its feeds are named.
				['--public-url', 'https://grain.social'],
				// Backfill, as production runs it, reads each account it starts
				// tracking and learns its handle; here from its PDS, with no
				// mirror, and the PDS for a directory, which lists no one.
				['--backfill', net.pds],
				['--backfill-mirror', ''],
				['--cdn', `${front.cdn}/`],
				// Private accounts' pictures, signed URLs of its own, at its front.
				['--group-pictures', front.pictures],
				// Conversations (docs/chat.md): the PDS tells grain-serve of a
				// conversation's writes at its notify endpoint, the groups' own
				// address, here its port (which the PDS reaches, as pds.mjs lets
				// a world's services be); browsers are still sent to
				// grain.social's, as before.
				['--groups-url', `http://127.0.0.1:${serve}`],
				['--connect-url', 'https://grain.social'],
				// Start a group: vouching to the group host above as grain's
				// (did:web:groups.grain.social), at its https front, for
				// accounts of any age, as every account here is minutes old.
				['--group-host-url', front.groups],
				['--group-host-did', 'did:web:groups.grain.social'],
				['--founder-age-days', '0']
			].flat(),
			{
				env: {
					GRAIN_CONFIG_DIR: join(dir, 'config'),
					GRAIN_CACHE_DIR: join(dir, 'cache'),
					GRAIN_PLC_URL: net.plc,
					GRAIN_HANDLE_RESOLVER: net.pds,
					// The PDS is on loopback, over http.
					GRAIN_ALLOW_PRIVATE: '1',
					GRAIN_CA_CERTS: front.ca,
					GRAIN_CDN_KEY: randomBytes(32).toString('hex'),
					GRAIN_CDN_SALT: randomBytes(16).toString('hex'),
					GRAIN_MODERATION_DID: net.accounts.find((a) => a.handle.startsWith('moderation.')).did,
					RUST_LOG: 'info'
				}
			}
		);
		children.push(server.child);
		await until('grain-serve', `http://127.0.0.1:${serve}/healthz`);
		up('grain-serve');

		// HUD, as hud-grain runs it: Grain's apps alone, sign-in on at its
		// https origin, the web behind it.
		const hudData = join(dir, 'hud');
		// HUD's feature flags, as its operators set them (set_flag), read as
		// it starts: private accounts on for gina alone, so no other flow's
		// account can turn private; the grid opening its feed for alice
		// alone, so bob's taps open a gallery's page as everyone's do.
		// grain-serve names no HUD here, so its own gate holds everything on
		// (flags.rs); HUD's gates the views.
		mkdirSync(join(hudData, 'flags'), { recursive: true });
		const did = (name) => net.accounts.find((a) => a.handle.startsWith(`${name}.`)).did;
		const only = (name) => ({ all: false, operators: false, dids: [did(name)] });
		writeFileSync(
			join(hudData, 'flags/grain.social.json'),
			JSON.stringify({ privateAccounts: only('gina'), gridOpensFeed: only('alice') }),
			{ mode: 0o600 }
		);
		const hudServer = start('hud', HUD, ['serve'], {
			env: {
				HUD_APPS: join(root, 'web'),
				HUD_WORKSPACE: 'off',
				HUD_PORT: String(hud),
				HUD_BIND: '127.0.0.1',
				HUD_PUBLIC_URL: front.base,
				HUD_WEB: `http://127.0.0.1:${web}`,
				HUD_CACHE_DIR: hudData,
				HUD_DATA_DIR: hudData,
				HUD_PLC_URL: net.plc,
				// `.test` handles resolve nowhere but at the PDS that made them.
				HUD_HANDLE_RESOLVER: net.pds,
				// The PDS and PLC are on loopback, over http.
				HUD_ALLOW_PRIVATE: '1',
				HUD_SERVICES: services,
				HUD_CA_CERTS: front.ca,
				// Accounts suggested as a handle is typed, from grain-serve's own
				// typeahead: the network's knows no one here.
				HUD_TYPEAHEAD: `http://127.0.0.1:${serve}/xrpc/social.grain.actor.searchActorsTypeahead`,
				// grain-serve's pictures, at the image CDN here, and private
				// accounts' signed ones at grain-serve's own front.
				HUD_ORIGINS: [front.cdn, front.pictures].join(','),
				HUD_IMAGE_CDN: '',
				HUD_SIGN_UP_PDS: net.pds,
				HUD_BACKLINKS: 'none',
				HUD_FAVICONS: '',
				HUD_RELAY: '',
				RUST_LOG: 'info'
			}
		});
		children.push(hudServer.child);
		await until('HUD', `http://127.0.0.1:${hud}/_health`);
		up('HUD');
		await pages;
		await until('the web', `http://127.0.0.1:${web}/_app/version.json`);
		await front.open();
		await until('the front', `${front.base}/_status`, readFileSync(front.ca));
		up('the front');

		process.env.E2E_WORLD = JSON.stringify({
			base: front.base,
			cdn: front.cdn,
			pds: net.pds,
			plc: net.plc,
			accounts: net.accounts,
			groupHost: front.groups,
			pictures: front.pictures,
			// grain-serve's index, which flows read reports from.
			index: join(dir, 'index.db')
		});
	} catch (e) {
		stop();
		throw e;
	}
	return stop;
}
