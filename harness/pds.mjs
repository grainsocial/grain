// Runs the reference PDS (@atproto/pds via @atproto/dev-env) and a PLC
// directory on free ports, creates test accounts, prints one JSON line
// describing them, and shuts down when stdin closes. As knotless's
// harness/pds.mjs.
//
//   node harness/pds.mjs [--accounts alice,bob] [--password <password>] [--rate-limits]
//     [--services <did>#<id>=<origin>,...] [--lexicons <dir>,...] [--resolve-handles]
//
// Its PDS serves permissioned spaces, as @atproto/pds has since 0.6.1.
//
// A confidential OAuth client, as grain-serve is, is reached by the PDS
// only over https at a hostname. So the harness makes a certificate for
// CLIENT_HOST, trusts it, and resolves that name to 127.0.0.1; tests put
// harness/tls-proxy.mjs in front of a client with it.
//
// For a world on one machine (harness/groups.mjs): `--password` gives every
// account that password, in place of `<name>-password`; `--services` has
// the PDS reach each service named at the origin given, whatever its DID's
// document says, so a call proxied to `did:web:grain.social#grain_appview`
// reaches a grain-serve here; and `--lexicons` gives the PDS every space
// and permission set under those directories as resolved, the first of an
// NSID winning, so a sign-in asking for one is granted it; and
// `--resolve-handles` has it resolve a handle not its own itself, as a
// group's on a group host here, where the dev-env would ask an AppView.

import { fileURLToPath } from 'node:url';
import { dirname, join, resolve } from 'node:path';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import dns from 'node:dns';
import tls from 'node:tls';

const here = dirname(fileURLToPath(import.meta.url));
// The PDS's better-sqlite3 is built for the Node harness/.node-version
// names, as CI's is; on another major it fails to load, saying only that
// two ABI numbers differ.
const pinned = readFileSync(join(here, '.node-version'), 'utf8').trim();
if (process.versions.node.split('.')[0] !== pinned.split('.')[0]) {
	console.error(
		`harness/pds.mjs runs on Node ${pinned}, as harness/.node-version says, not ${process.version}`
	);
	process.exit(1);
}
const { TestNetworkNoAppView } = await import('@atproto/dev-env');

const CLIENT_HOST = 'client.grain.internal';
const certs = mkdtempSync(join(tmpdir(), 'grain-tls-'));
const cert = join(certs, 'cert.pem');
const key = join(certs, 'key.pem');
execFileSync(
	'openssl',
	[
		'req',
		'-x509',
		'-newkey',
		'ec',
		'-pkeyopt',
		'ec_paramgen_curve:prime256v1',
		'-nodes',
		'-keyout',
		key,
		'-out',
		cert,
		'-days',
		'7',
		'-subj',
		`/CN=${CLIENT_HOST}`,
		'-addext',
		`subjectAltName=DNS:${CLIENT_HOST}`
	],
	{ stdio: 'ignore' }
);
tls.setDefaultCACertificates([...tls.getCACertificates('default'), readFileSync(cert, 'utf8')]);
const lookup = dns.lookup;
dns.lookup = (hostname, options, callback) => {
	if (typeof options === 'function') [callback, options] = [options, {}];
	if (hostname !== CLIENT_HOST) return lookup(hostname, options, callback);
	return options?.all
		? callback(null, [{ address: '127.0.0.1', family: 4 }])
		: callback(null, '127.0.0.1', 4);
};

const arg = (name) => {
	const i = process.argv.indexOf(name);
	return i === -1 ? undefined : process.argv[i + 1];
};
const names = (arg('--accounts') ?? 'seed').split(',').filter(Boolean);
const list = (name) => (arg(name) ?? '').split(',').filter(Boolean);

const net = await TestNetworkNoAppView.create({
	pds: {
		hostname: 'localhost',
		rateLimitsEnabled: process.argv.includes('--rate-limits')
	}
});

// Each service `--services` names, as its DID's document, made here: the
// PDS reads it in place of the one its DID resolves to, as it proxies a
// call naming it (`atproto-proxy`). Its keys are those the service's own
// document names, at its origin's /.well-known/did.json (grain-serve's
// `#atproto` key), read once the service answers: so a delegation token
// grain-serve signs as did:web:grain.social, to read a conversation's
// space, is checked here as a PDS checks it against the real document.
const documents = new Map();
for (const pair of list('--services')) {
	const [service, origin] = pair.split('=');
	const [did, id] = service.split('#');
	if (!did || !id || !origin) throw new Error(`--services: ${pair} is not <did>#<id>=<origin>`);
	const doc = documents.get(did) ?? {
		'@context': ['https://www.w3.org/ns/did/v1'],
		id: did,
		service: []
	};
	doc.service.push({ id: `#${id}`, type: 'AtprotoService', serviceEndpoint: origin });
	documents.set(did, doc);
}
const keyed = async (doc) => {
	if (doc.verificationMethod) return doc;
	const origin = doc.service[0].serviceEndpoint;
	const own = await fetch(`${origin}/.well-known/did.json`)
		.then((r) => (r.ok ? r.json() : undefined))
		.catch(() => undefined);
	if (own?.id === doc.id && Array.isArray(own.verificationMethod)) {
		doc['@context'] = own['@context'] ?? doc['@context'];
		doc.verificationMethod = own.verificationMethod;
	}
	return doc;
};
if (documents.size > 0) {
	const dids = net.pds.ctx.idResolver.did;
	const found = dids.resolve.bind(dids);
	dids.resolve = async (did, forceRefresh) => {
		const doc = documents.get(did);
		return doc ? keyed(doc) : found(did, forceRefresh);
	};
	// The services here are at loopback addresses, which the PDS's safe
	// fetch refuses whatever the port (an IP host). A call to one goes out
	// with the plain fetch, so the PDS reaches a conversation's notify
	// endpoint (grain-serve's --groups-url, http://127.0.0.1:<port>), to
	// confirm its registration (authorizeSpaceSync) and tell it of writes.
	// Only in a world `--services` makes; the tests' PDS keeps the refusal.
	const safe = net.pds.ctx.safeFetch;
	net.pds.ctx.safeFetch = (input, init) => {
		const url = new URL(input instanceof Request ? input.url : String(input));
		const local = ['127.0.0.1', 'localhost', '[::1]'].includes(url.hostname);
		return local ? globalThis.fetch(input, init) : safe(input, init);
	};
}
// `--resolve-handles`: a handle not the PDS's own resolved by the PDS
// itself, as a PDS with no AppView does, in place of asking the dev-env's
// AppView, which is none (appview.invalid); and, where its own resolver
// finds nothing (it refuses a name at a loopback address), read from the
// handle's https address: so a group's handle on a group host here, behind
// a local proxy, resolves for those asking the PDS.
if (process.argv.includes('--resolve-handles')) {
	net.pds.ctx.bskyAppView = undefined;
	const handles = net.pds.ctx.idResolver.handle;
	const found = handles.resolve.bind(handles);
	handles.resolve = async (handle) =>
		(await found(handle).catch(() => undefined)) ??
		(await fetch(`https://${handle}/.well-known/atproto-did`)
			.then(async (r) => (r.ok ? (await r.text()).split('\n')[0].trim() : undefined))
			.then((did) => (did?.startsWith('did:') ? did : undefined))
			.catch(() => undefined));
}

const accounts = [];
for (const name of names) {
	const password = arg('--password') ?? `${name}-password`;
	const res = await fetch(`${net.pds.url}/xrpc/com.atproto.server.createAccount`, {
		method: 'POST',
		headers: { 'content-type': 'application/json' },
		body: JSON.stringify({ email: `${name}@test.com`, handle: `${name}.test`, password })
	});
	if (!res.ok) throw new Error(`createAccount ${name}: ${await res.text()}`);
	const { did, handle } = await res.json();
	accounts.push({ handle, did, password });
}

// A login asking for a space's scope has its PDS read the space's
// declaration, a lexicon, which it resolves by DNS and keeps; this one is
// given grain's pool as it is published, kept as just resolved, so it
// resolves none.
{
	const lexicon = (name) => JSON.parse(readFileSync(join(here, '..', 'lexicons', name), 'utf8'));
	const declarations = [lexicon('social/grain/group/pool.json')];
	const now = new Date().toISOString();
	for (const doc of declarations) {
		await net.pds.ctx.accountManager.db.db
			.insertInto('lexicon')
			.values({
				nsid: doc.id,
				createdAt: now,
				updatedAt: now,
				lastSucceededAt: now,
				uri: `at://did:plc:harness/com.atproto.lexicon.schema/${doc.id}`,
				lexicon: JSON.stringify(doc)
			})
			.execute();
	}
}

// The spaces and permission sets under `--lexicons`, given the PDS as
// resolved, as those above are: a sign-in asking for `include:` of a set
// or `space:` of a type is granted what the document says.
{
	const { readdirSync, statSync } = await import('node:fs');
	const all = (dir) =>
		readdirSync(dir).flatMap((f) => {
			const path = join(dir, f);
			return statSync(path).isDirectory() ? all(path) : f.endsWith('.json') ? [path] : [];
		});
	const now = new Date().toISOString();
	for (const dir of list('--lexicons')) {
		for (const file of all(resolve(dir))) {
			const doc = JSON.parse(readFileSync(file, 'utf8'));
			if (!['space', 'permission-set'].includes(doc.defs?.main?.type)) continue;
			await net.pds.ctx.accountManager.db.db
				.insertInto('lexicon')
				.values({
					nsid: doc.id,
					createdAt: now,
					updatedAt: now,
					lastSucceededAt: now,
					uri: `at://did:plc:harness/com.atproto.lexicon.schema/${doc.id}`,
					lexicon: JSON.stringify(doc)
				})
				.onConflict((oc) => oc.column('nsid').doNothing())
				.execute();
		}
	}
}

console.log(
	JSON.stringify({
		pds: net.pds.url,
		plc: net.plc.url,
		client: { host: CLIENT_HOST, cert, key },
		accounts
	})
);

const shutdown = async () => {
	await net.close();
	process.exit(0);
};
process.stdin.on('end', shutdown);
process.stdin.on('close', shutdown);
process.stdin.resume();
process.on('SIGTERM', shutdown);
process.on('SIGINT', shutdown);
