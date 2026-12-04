// `just groups`: a world on this machine for Groups, as grain.social meets
// them. The reference PDS and a PLC directory
// (harness/pds.mjs) with alice, bob, carol and dave on it; the group host
// (group-host, built from its checkout) over that directory, its groups'
// handles under grain-groups.localtest.me; grain-serve, fed from a
// Jetstream of the PDS's and the host's firehoses
// (harness/groups-net.mjs); a HUD server drawing Grain's views in web/; and
// the web on its dev server, at https://grain-world.localtest.me. The
// groups and galleries are those of harness/groups-seed.mjs. Every start is
// empty; ctrl-c stops it all.
//
//   node harness/groups.mjs --hud <hud binary> --group-host <group-host checkout>
//
// The services keep the DIDs Grain's views name, did:web:grain.social for
// grain-serve and did:web:opensocial.fyi for the group host, and are
// reached here: HUD is told so (HUD_SERVICES), the PDS too (`--services`),
// and the group host takes that DID as its own (SERVICE_DID).
//
// grain-serve is a confidential OAuth client of the group host, which
// fetches its client document, and tells it of its spaces' changes, at
// `--groups-url`: here grain-serve's own http://127.0.0.1:<port>, which the
// host takes while it is on http itself. Its https name under
// localtest.me would not do: the host trusts only the web's CAs, not
// portless's. Its console is at an https name (CONSOLE_URL), as a PDS
// sends no browser back to http://localhost.
// HUD's account search (HUD_TYPEAHEAD) asks grain-serve's typeahead, as the
// network's (typeahead.waow.tech) knows no account here.
//
// Signing in takes https at a name: the PDS fetches HUD's client metadata,
// and HUD the shell's. portless (group-host's harness package) serves it,
// as group-host's `just dev` does: its proxy on 443 sends each name under
// localtest.me, which public DNS resolves to 127.0.0.1, to the port
// registered for it, with a certificate from a local CA the system trusts.
// The PDS, grain-serve and HUD are told to trust that CA too.
//
// Start a group works here as on grain.social: grain-serve vouches for an
// account to the group host (docs/groups.md, "Starting a group"), which
// takes grain-serve's word (FOUNDER_ISSUERS) and reads its did.json at its
// address here (DID_WEB_HOSTS). Only alice, bob and carol, who make the
// seed's groups, are the host's founders (HOST_ADMINS, INVITE_REQUIRED):
// dave tries it. Every account here is minutes old, so grain-serve asks
// for none of any age (`--founder-age-days 0`), and Cloudflare's testing
// site key's token, which Cloudflare's own testing secret verifies for
// example.com and no action, is verified by a Siteverify of this world's
// own (`siteverify`) for the shell's name and the page's action.

import { execFileSync, spawn } from 'node:child_process';
import {
	createWriteStream,
	existsSync,
	mkdirSync,
	mkdtempSync,
	openSync,
	readFileSync,
	writeFileSync
} from 'node:fs';
import { createServer as createHttpServer } from 'node:http';
import { createServer } from 'node:net';
import { homedir, tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { createInterface } from 'node:readline';
import { randomBytes } from 'node:crypto';
import { fileURLToPath } from 'node:url';
import { images, jetstream } from './groups-net.mjs';
import { seed } from './groups-seed.mjs';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const out = join(root, 'target/groups');
const logs = join(out, 'logs');
mkdirSync(logs, { recursive: true });

const arg = (name) => {
	const i = process.argv.indexOf(name);
	return i === -1 ? undefined : process.argv[i + 1];
};
const hudBin = resolve(arg('--hud') ?? '');
const groupHost = resolve(arg('--group-host') ?? join(homedir(), 'code/group-host'));
const need = [
	[existsSync(hudBin) && hudBin, '--hud, a built hud binary'],
	[
		existsSync(join(groupHost, 'target/debug/group-host')) && groupHost,
		'--group-host, a checkout of group-host with target/debug/group-host and atgrp built'
	],
	[
		existsSync(join(root, 'target/debug/grain-serve')),
		'target/debug/grain-serve (cargo build -p grain-serve)'
	]
];
for (const [have, what] of need)
	if (!have) {
		console.error(`groups.mjs needs ${what}.`);
		process.exit(1);
	}

// portless, its proxy on 443: started once a boot, as group-host's
// `just dev` asks for it.
const DOMAIN = 'localtest.me';
const portless = join(groupHost, 'harness/node_modules/.bin/portless');
const state = process.env.PORTLESS_STATE_DIR ?? join(homedir(), '.portless');
const ca = join(state, 'ca.pem');
const proxyPort = (() => {
	try {
		return readFileSync(join(state, 'proxy.port'), 'utf8').trim();
	} catch {
		return '';
	}
})();
if (!existsSync(portless) || proxyPort !== '443') {
	console.error(`portless's https proxy is not on port 443. Start it once a boot (it asks for your password):

  cd ${join(groupHost, 'harness')} && npm install && PORTLESS_TLD=localhost,${DOMAIN} PORTLESS_WILDCARD=1 PORTLESS_SYNC_HOSTS=0 npx portless proxy start -p 443

and \`npx portless trust\` once, if your browser does not trust its certificate.`);
	process.exit(1);
}
/// The names portless gives this world: the shell, the image CDN,
/// grain-serve's pictures of groups' spaces, the groups, each group's
/// handle a name under it, and the host's console among them.
const NAMES = {
	shell: 'grain-world',
	images: 'grain-img',
	pictures: 'grain-pictures',
	groups: 'grain-groups',
	console: 'console.grain-groups'
};
const named = (name) => `https://${name}.${DOMAIN}`;
const alias = (name, port) =>
	execFileSync(portless, ['alias', name, String(port), '--force'], { stdio: 'ignore' });
const unalias = () => {
	for (const name of Object.values(NAMES))
		try {
			execFileSync(portless, ['alias', '--remove', name], { stdio: 'ignore' });
		} catch {}
};

/// A port free a moment ago.
const free = () =>
	new Promise((done, fail) => {
		const server = createServer();
		server.on('error', fail);
		server.listen(0, '127.0.0.1', () => {
			const { port } = server.address();
			server.close(() => done(port));
		});
	});

const children = [];
const stops = [];
/// `command` with `args`, its output in target/groups/logs/<name>.log; the
/// first line of its output that `wanted` takes, when given.
const start = (name, command, args, { env = {}, cwd = root, wanted } = {}) => {
	const fd = openSync(join(logs, `${name}.log`), 'w');
	const child = spawn(command, args, {
		cwd,
		env: { ...process.env, ...env },
		stdio: ['pipe', wanted ? 'pipe' : fd, fd]
	});
	child.on('error', (e) => console.error(`${name}: ${e}`));
	children.push(child);
	if (!wanted) return { child };
	const rest = createWriteStream(null, { fd });
	const lines = createInterface({ input: child.stdout });
	const line = new Promise((done, fail) => {
		lines.on('line', (l) => {
			rest.write(`${l}\n`);
			if (wanted(l)) done(l);
		});
		child.once('exit', () =>
			fail(new Error(`${name} exited before it was up: see target/groups/logs/${name}.log`))
		);
	});
	return { child, line };
};

/// Until `url` answers at all, or a minute passes.
const until = async (what, url) => {
	const end = Date.now() + 60_000;
	while (Date.now() < end) {
		if (
			await fetch(url).then(
				() => true,
				() => false
			)
		)
			return;
		await new Promise((r) => setTimeout(r, 250));
	}
	throw new Error(`${what} did not come up at ${url}: see target/groups/logs`);
};

/// What the page's Turnstile widget gives with Cloudflare's always-passing
/// testing site key, and that key.
const TURNSTILE_TOKEN = 'XXXX.DUMMY.TOKEN.XXXX';
const TURNSTILE_SITE_KEY = '1x00000000000000000000AA';

/// Siteverify on `port`, answering the testing key's token as Cloudflare
/// answers a real one from the page at `hostname`, for its action, and
/// refusing any other; what stops it.
const siteverify = (port, hostname) =>
	new Promise((done, fail) => {
		const server = createHttpServer((req, res) => {
			let body = '';
			req.on('data', (chunk) => (body += chunk));
			req.on('end', () => {
				const human = new URLSearchParams(body).get('response') === TURNSTILE_TOKEN;
				const said = human
					? { success: true, action: 'start-group', hostname, 'error-codes': [] }
					: { success: false, 'error-codes': ['invalid-input-response'] };
				res.writeHead(200, { 'content-type': 'application/json' });
				res.end(JSON.stringify(said));
			});
		});
		server.on('error', fail);
		server.listen(port, '127.0.0.1', () => done(() => new Promise((r) => server.close(r))));
	});

let stopping = false;
const stop = async (code = 0) => {
	if (stopping) return;
	stopping = true;
	unalias();
	for (const s of stops.reverse()) await Promise.resolve(s()).catch(() => {});
	for (const child of children.reverse()) child.kill('SIGTERM');
	process.exit(code);
};
process.on('SIGINT', () => stop());
process.on('SIGTERM', () => stop());

try {
	const [serve, gh, hud, web, img, js, gc, sv] = await Promise.all(Array.from({ length: 8 }, free));
	const hostUrl = `http://localhost:${gh}`;
	const SERVICES = {
		'did:web:grain.social#grain_appview': `http://127.0.0.1:${serve}`,
		'did:web:opensocial.fyi#atgrp': hostUrl
	};
	const services = Object.entries(SERVICES)
		.map(([s, at]) => `${s}=${at}`)
		.join(',');
	const hostDid = 'did:web:opensocial.fyi';
	const shell = named(NAMES.shell);

	console.log('starting the PDS and PLC directory…');
	// On the Node this runs on, which harness/.node-version names.
	const pds = start(
		'pds',
		process.execPath,
		[
			'harness/pds.mjs',
			...['--accounts', 'alice,bob,carol,dave', '--password', 'password', '--resolve-handles'],
			...['--services', services],
			...['--lexicons', `${join(groupHost, 'lexicons/org')},${join(root, 'web/lexicons')}`]
		],
		{
			env: { NODE_EXTRA_CA_CERTS: ca },
			wanted: (l) => l.startsWith('{"pds"')
		}
	);
	const net = JSON.parse(await pds.line);
	const accounts = Object.fromEntries(net.accounts.map((a) => [a.handle.split('.')[0], a]));
	// The host's founders: those the seed makes groups as. dave is none.
	const founders = ['alice', 'bob', 'carol'].map((name) => accounts[name].did);

	console.log('starting the group host…');
	const host = start('group-host', join(groupHost, 'target/debug/group-host'), [], {
		env: {
			PORT: String(gh),
			PUBLIC_URL: hostUrl,
			SERVICE_DID: hostDid,
			DATA_DIR: mkdtempSync(join(tmpdir(), 'grain-groups-host-')),
			PLC_URL: net.plc,
			DID_WEB_SCHEME: 'http',
			// Its console, where an admin signs in through their PDS and
			// approves Grain, at a name the PDS sends a browser back to.
			CONSOLE_URL: named(NAMES.console),
			HANDLE_DOMAIN: `.${NAMES.groups}.${DOMAIN}`,
			HANDLE_RESOLVERS: net.pds,
			RATE_LIMITS: 'off',
			// Founders: its operators, and whom grain-serve vouches for, its
			// did:web's document read from grain-serve itself.
			INVITE_REQUIRED: 'true',
			HOST_ADMINS: founders.join(','),
			FOUNDER_ISSUERS: 'did:web:grain.social',
			DID_WEB_HOSTS: `grain.social=127.0.0.1:${serve}`
		},
		wanted: (l) => l.includes('listening on')
	});
	await host.line;
	// Its groups' addresses, before anything asks for a group's handle: a
	// handle that failed to resolve is remembered as failing a while.
	alias(NAMES.groups, gh);
	// Its console, where an admin approves Grain for a group: the host's
	// web pages on their dev server, asking the host.
	start(
		'console',
		'npm',
		['run', 'dev', '--', '--port', String(gc), '--strictPort', '--host', '127.0.0.1'],
		{
			cwd: join(groupHost, 'web'),
			env: {
				PORT: String(gc),
				GROUP_HOST: `http://127.0.0.1:${gh}`,
				ORIGIN: named(NAMES.console),
				BODY_SIZE_LIMIT: '64M'
			}
		}
	);
	await until('the console', `http://127.0.0.1:${gc}/`);
	alias(NAMES.console, gc);

	const pdsWs = net.pds.replace(/^http/, 'ws');
	stops.push(
		await jetstream({
			plc: net.plc,
			sources: [pdsWs, hostUrl.replace(/^http/, 'ws')],
			port: js,
			log: (l) => console.error(l)
		})
	);
	stops.push(await images({ plc: net.plc, port: img }));
	alias(NAMES.images, img);
	stops.push(await siteverify(sv, `${NAMES.shell}.${DOMAIN}`));

	console.log('starting grain-serve…');
	const index = mkdtempSync(join(tmpdir(), 'grain-groups-serve-'));
	start(
		'grain-serve',
		join(root, 'target/debug/grain-serve'),
		[
			['--listen', `127.0.0.1:${serve}`],
			['--index', join(index, 'index.db')],
			// Its DID is grain.social's, which the views name it by: as such
			// the PDS proxies to it and its feeds are named.
			['--public-url', 'https://grain.social'],
			['--jetstream', `ws://127.0.0.1:${js}`],
			['--backfill', net.pds],
			['--backfill-mirror', ''],
			['--cdn', named(NAMES.images)],
			// The pictures of groups' spaces, which grain-serve draws itself, at
			// a name the browser reaches it by over https.
			['--group-pictures', named(NAMES.pictures)],
			// Where the group host reaches it, for its client document and its
			// notices.
			['--groups-url', `http://127.0.0.1:${serve}`],
			// Where browsers start connecting a group and come back to, at the
			// https name of it the pictures use, as a view's link must be https.
			['--connect-url', named(NAMES.pictures)],
			// Where an admin lands back from connecting a group: its page on the
			// web.
			['--site-url', shell],
			// Start a group: vouching to the host, at its console's https name
			// and as its own DID, for accounts of any age, their Turnstile
			// tokens verified by this world's Siteverify.
			['--group-host-url', named(NAMES.console)],
			['--group-host-did', hostDid],
			['--founder-age-days', '0'],
			['--turnstile-api', `http://127.0.0.1:${sv}/siteverify`],
			['--turnstile-hostnames', `${NAMES.shell}.${DOMAIN}`]
		].flat(),
		{
			env: {
				GRAIN_CONFIG_DIR: join(index, 'config'),
				GRAIN_CACHE_DIR: join(index, 'cache'),
				GRAIN_PLC_URL: net.plc,
				GRAIN_HANDLE_RESOLVER: net.pds,
				GRAIN_ALLOW_PRIVATE: '1',
				GRAIN_CA_CERTS: ca,
				GRAIN_CDN_KEY: randomBytes(32).toString('hex'),
				GRAIN_CDN_SALT: randomBytes(16).toString('hex'),
				RUST_LOG: 'info',
				TURNSTILE_SECRET: 'grain-world'
			}
		}
	);
	await until('grain-serve', `http://127.0.0.1:${serve}/healthz`);
	alias(NAMES.pictures, serve);

	console.log('starting HUD…');
	const hudData = mkdtempSync(join(tmpdir(), 'grain-groups-hud-'));
	start('hud', hudBin, ['serve'], {
		env: {
			HUD_APPS: join(root, 'web'),
			HUD_WORKSPACE: 'off',
			HUD_PORT: String(hud),
			HUD_BIND: '127.0.0.1',
			HUD_PUBLIC_URL: shell,
			HUD_CACHE_DIR: hudData,
			HUD_DATA_DIR: hudData,
			HUD_PLC_URL: net.plc,
			HUD_HANDLE_RESOLVER: net.pds,
			HUD_ALLOW_PRIVATE: '1',
			HUD_SERVICES: services,
			HUD_CA_CERTS: ca,
			// Accounts suggested as a handle is typed (an Invite's Who), from
			// grain-serve's own typeahead: the network's can't see this PDS.
			HUD_TYPEAHEAD: `http://127.0.0.1:${serve}/xrpc/social.grain.actor.searchActorsTypeahead`,
			// grain-serve's pictures, at the image CDN here, and of groups'
			// spaces, at grain-serve itself.
			HUD_ORIGINS: [named(NAMES.images), named(NAMES.pictures)].join(','),
			HUD_IMAGE_CDN: '',
			HUD_SIGN_UP_PDS: net.pds,
			HUD_BACKLINKS: 'none',
			HUD_FAVICONS: '',
			HUD_RELAY: '',
			RUST_LOG: 'info'
		}
	});
	await until('HUD', `http://127.0.0.1:${hud}/.well-known/oauth-protected-resource`);

	console.log('starting the web…');
	start(
		'web',
		join(root, 'web/node_modules/.bin/vite'),
		['dev', '--port', String(web), '--strictPort', '--host', '127.0.0.1'],
		{
			cwd: join(root, 'web'),
			env: {
				HUD_INTERNAL_URL: `http://127.0.0.1:${hud}`,
				PUBLIC_ORIGIN: shell,
				SESSION_SECRET: randomBytes(32).toString('hex'),
				TURNSTILE_SITE_KEY
			}
		}
	);
	await until('the web', `http://127.0.0.1:${web}/robots.txt`);
	alias(NAMES.shell, web);

	console.log('seeding…');
	const world = {
		shell,
		pds: net.pds,
		plc: net.plc,
		host: hostUrl,
		hostDid,
		grainServe: `http://127.0.0.1:${serve}`,
		hud: `http://127.0.0.1:${hud}`,
		hudData,
		jetstream: `ws://127.0.0.1:${js}`,
		images: named(NAMES.images),
		atgrp: join(groupHost, 'target/debug/atgrp'),
		domain: `.${NAMES.groups}.${DOMAIN}`,
		founders,
		accounts,
		logs
	};
	world.groups = await seed(world, (l) => console.log(`  ${l}`));
	writeFileSync(join(out, 'world.json'), JSON.stringify(world, null, 2));

	const people = Object.values(accounts)
		.map((a) => `  ${a.handle.padEnd(11)} password   ${a.did}`)
		.join('\n');
	const groups = world.groups
		.map(
			(g) =>
				`  ${g.displayName.padEnd(21)} ${shell}/profile/${g.handle}\n  ${''.padEnd(21)} ${g.did}, ${g.joinPolicy}${g.spaces.pool ? ', members-only pool' : ''}`
		)
		.join('\n');
	console.log(`
The web         ${shell}
HUD             ${world.hud}  (its public URL the shell's)
grain-serve     ${world.grainServe}  (as did:web:grain.social#grain_appview)
The group host  ${hostUrl}  (as ${hostDid}#atgrp; groups under ${world.domain})
The PDS         ${net.pds}
The directory   ${net.plc}
Jetstream       ${world.jetstream}
Images          ${world.images}

Accounts, each signing in at the PDS's own page:
${people}

Groups:
${groups}

Sign in at ${shell}: Sign in, the handle alice.test, then at the PDS's
page the password "password", and Accept.

The network checks: node harness/groups-checks.mjs
The command, as alice: ATGRP_HOST=${hostUrl} ATGRP_HOST_DID=${hostDid} PDS_URL=${net.pds} ATGRP_AS=alice.test ATGRP_PASSWORD=password ${world.atgrp} group show rainshadow-riders${world.domain}
Logs: ${logs}

Start a group, as one Grain vouches for: sign in as dave.test at ${shell}/groups/start

ctrl-c stops it all.`);
} catch (e) {
	console.error(e);
	await stop(1);
}
