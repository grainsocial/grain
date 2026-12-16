// What a close friends list as a memberspace would be, asked of the
// reference PDS (@atproto/pds, through the dev-env harness/package.json
// pins), as docs/close-friends.md has it. It starts its own network, two
// PDSes and a PLC, and prints what each step found, as
// harness/shared-session-check.mjs does. (1) to (6) ask of friends as
// members who read, the shape first weighed; (7) of the shape Grain
// builds, Grain its only reader:
//
// (1) whether a member, with no list published, can learn who else is on
//     it: the space's records, its writer set, its policy, the member list
//     itself, the answers about other repos, and the notices a member
//     registered for hears; beside a space that publishes its members;
// (2) who the writer set names: members who may write but have not, one
//     who wrote, one whose write was deleted, and whether a reader writes;
// (3) a member removed: their credential bought before, a new one, and
//     the notices they registered for;
// (4) a video story's blob: whether a space takes video/mp4 near the
//     story's 5 MB, and how getBlob answers it, whole and by Range;
// (5) a member on the second PDS: reading the space at the first, and
//     writing into it at their own, Grain told of it, and when;
// (6) Grain's self-signed delegation token, and one used twice or signed
//     with another key;
// (7) the shape Grain builds: one space per account, key self, made as
//     HUD's members makes it, publishing its members, Grain its only
//     reader and its friends members who only write, so the published
//     member list is the list and only Grain reads it. Whether a friend
//     can read, what Grain reads, whose writes the writer set takes, and
//     a friend removed.
//
//   cd harness && node close-friends-check.mjs
//
// It needs nothing running and leaves nothing behind, and ffmpeg for (4).
// ✓ is what the design can rely on, ✗ what would break it, · what is.

import { createServer } from 'node:http';
import { randomBytes } from 'node:crypto';
import { execFileSync } from 'node:child_process';
import { mkdtempSync, readFileSync, rmSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

const { TestNetworkNoAppView } = await import('@atproto/dev-env');
const { P256Keypair } = await import('@atproto/crypto');
const space = await import('@atproto/space');

const STORY = 'social.grain.story';
const FAVORITE = 'social.grain.favorite';
const TYPE = 'social.grain.closeFriends';
const GRAIN = 'did:web:grain.test';

/// The answer to a request: its status, and its body as JSON or text.
async function asked(url, init = {}) {
	const res = await fetch(url, init);
	const text = await res.text();
	let body = text;
	try {
		body = JSON.parse(text);
	} catch {}
	return { ok: res.ok, status: res.status, body, headers: res.headers };
}
const short = (v, n = 300) => (typeof v === 'string' ? v : JSON.stringify(v)).slice(0, n);
const said = (r, n) => `${r.status} ${short(r.body, n)}`;
const sleep = (ms) => new Promise((d) => setTimeout(d, ms));

/// An 8 second H.264 video of about 4 MB, under a story's 5 MB, made with
/// ffmpeg: its bytes, or why there are none.
function mp4() {
	const dir = mkdtempSync(join(tmpdir(), 'grain-cf-'));
	const file = join(dir, 'story.mp4');
	const lavfi = ['-f', 'lavfi', '-i', 'testsrc2=size=1080x1440:rate=30', '-t', '8'];
	const h264 = ['-c:v', 'libx264', '-b:v', '4M', '-pix_fmt', 'yuv420p'];
	try {
		execFileSync('ffmpeg', ['-loglevel', 'error', ...lavfi, ...h264, file], { stdio: 'ignore' });
		return readFileSync(file);
	} catch (e) {
		return `ffmpeg: ${e.message}`;
	} finally {
		rmSync(dir, { recursive: true, force: true });
	}
}

let failed = 0;
/// Runs `steps`, a list of [what, async () => [passed, detail]]: `null`
/// for a step that only says what is there.
async function check(id, title, steps) {
	console.log(`\n(${id}) ${title}`);
	for (const [what, step] of steps) {
		let passed, detail;
		try {
			[passed, detail] = await step();
		} catch (e) {
			[passed, detail] = [false, e.stack ?? e.message];
		}
		if (passed === false) failed++;
		const mark = passed === null ? '·' : passed ? '✓' : '✗';
		console.log(`  ${mark} ${what}: ${detail}`);
	}
}

// The network: two PDSes on one PLC, Grain's did:web resolved to a
// document naming a key this script holds, as grain.social's names its
// own, and the notify endpoint this script serves reachable at loopback.

const net = await TestNetworkNoAppView.create({
	pds: { hostname: 'localhost' },
	extraPdses: 1
});
const [one, two] = [net.pds, net.extraPdses[0]];
const grainKey = await P256Keypair.create({ exportable: true });
const strangerKey = await P256Keypair.create({ exportable: true });
const grainDoc = {
	'@context': ['https://www.w3.org/ns/did/v1', 'https://w3id.org/security/multikey/v1'],
	id: GRAIN,
	verificationMethod: [
		{
			id: `${GRAIN}#atproto`,
			type: 'Multikey',
			controller: GRAIN,
			publicKeyMultibase: grainKey.did().slice('did:key:'.length)
		}
	]
};
for (const pds of [one, two]) {
	const dids = pds.ctx.idResolver.did;
	const found = dids.resolve.bind(dids);
	dids.resolve = async (did, force) => (did === GRAIN ? grainDoc : found(did, force));
	const safe = pds.ctx.safeFetch;
	pds.ctx.safeFetch = (input, init) => {
		const url = new URL(input instanceof Request ? input.url : String(input));
		return url.hostname === '127.0.0.1' ? globalThis.fetch(input, init) : safe(input, init);
	};
}

// Notices, each with the registration's token, when it came and its body.
const notices = [];
const hooks = createServer((req, res) => {
	let data = '';
	req.on('data', (c) => (data += c));
	req.on('end', () => {
		const body = data ? JSON.parse(data) : {};
		res.setHeader('content-type', 'application/json');
		if (req.url.endsWith('com.atproto.space.confirmRegistration')) {
			res.end(JSON.stringify({ challenge: body.challenge }));
			return;
		}
		notices.push({ at: Date.now(), token: body.token, update: body.update });
		res.end('{}');
	});
});
await new Promise((r) => hooks.listen(0, '127.0.0.1', r));
const ENDPOINT = `http://127.0.0.1:${hooks.address().port}`;
const registration = (who) => ({
	endpoint: ENDPOINT,
	token: `${who}-${randomBytes(8).toString('hex')}`
});
/// The notices of `token` since `since` (an index into `notices`).
const heard = (token, since) => notices.slice(since).filter((n) => n.token === token);
/// Waits up to `ms` for a notice of `token` past `since` matching `test`.
async function hear(token, since, test = () => true, ms = 8000) {
	const deadline = Date.now() + ms;
	for (;;) {
		const n = heard(token, since).find((x) => test(x.update));
		if (n || Date.now() > deadline) return n;
		await sleep(100);
	}
}

const accounts = {};
for (const [name, pds] of [
	['alice', one],
	['bob', one],
	['mod', one],
	['erin', one],
	['frank', one],
	['carol', two],
	['dave', two]
]) {
	const handle = `${name}.${pds === one ? 'test' : 'test2'}`;
	const r = await asked(`${pds.url}/xrpc/com.atproto.server.createAccount`, {
		method: 'POST',
		headers: { 'content-type': 'application/json' },
		body: JSON.stringify({ email: `${name}@test.com`, handle, password: `${name}-password` })
	});
	if (!r.ok) throw new Error(`createAccount ${name}: ${said(r)}`);
	accounts[name] = { name, did: r.body.did, jwt: r.body.accessJwt, pds: pds.url };
}
const { alice, bob, mod, erin, frank, carol, dave } = accounts;
const nameOf = (did) =>
	did === GRAIN ? 'grain' : (Object.values(accounts).find((a) => a.did === did)?.name ?? did);

/// `nsid` at `who`'s PDS with their session.
async function atPds(who, nsid, { params, input, body, type } = {}) {
	const query = params ? `?${new URLSearchParams(params)}` : '';
	const headers = { authorization: `Bearer ${who.jwt}` };
	if (input || body) headers['content-type'] = type ?? 'application/json';
	return asked(`${who.pds}/xrpc/${nsid}${query}`, {
		method: input || body ? 'POST' : 'GET',
		headers,
		body: body ?? (input ? JSON.stringify(input) : undefined)
	});
}
const authorityOf = (spaceUri) => spaceUri.slice('at:space/'.length).split('/')[0];

/// A space credential, and the key it is bound to.
class Credential {
	constructor(spaceUri, credential, key) {
		Object.assign(this, { spaceUri, credential, key });
	}
	claims() {
		return JSON.parse(Buffer.from(this.credential.split('.')[1], 'base64url').toString());
	}
	/// `nsid` with `params` at `at`, for the repo `audience`.
	async get(at, nsid, params, audience, { raw, headers: extra } = {}) {
		const { headers } = await space.createSpaceSigHeaders({
			authorization: `Atproto-Space-Credential ${this.credential}`,
			audience,
			keypair: this.key
		});
		const url = `${at}/xrpc/${nsid}?${new URLSearchParams({ space: this.spaceUri, ...params })}`;
		const init = { headers: { ...headers, ...extra } };
		return raw ? fetch(url, init) : asked(url, init);
	}
}

/// A credential for `spaceUri` at its authority's PDS, bought with
/// `delegationToken`; with `notify`, registering it.
async function authorize(spaceUri, delegationToken, notify) {
	const key = await P256Keypair.create({ exportable: true });
	const input = { space: spaceUri, credentialKey: key.did(), delegationToken };
	if (notify) input.notify = notify;
	const host = Object.values(accounts).find((a) => a.did === authorityOf(spaceUri)).pds;
	const c = await asked(`${host}/xrpc/com.atproto.space.authorizeSpaceSync`, {
		method: 'POST',
		headers: { 'content-type': 'application/json' },
		body: JSON.stringify(input)
	});
	if (!c.ok) return { refused: said(c) };
	return { cred: new Credential(spaceUri, c.body.credential, key), spaceRev: c.body.spaceRev };
}
/// A member's credential, its delegation token from their own PDS.
async function asMember(who, spaceUri, notify) {
	const t = await atPds(who, 'com.atproto.space.getDelegationToken', {
		params: { space: spaceUri }
	});
	if (!t.ok) return { refused: `getDelegationToken: ${said(t)}` };
	return authorize(spaceUri, t.body.token, notify);
}
/// Grain's delegation token for `spaceUri`, signed with `key`.
const grainToken = (spaceUri, key = grainKey) =>
	space.createDelegationToken({
		iss: GRAIN,
		sub: spaceUri,
		aud: space.spaceHostAud(authorityOf(spaceUri)),
		keypair: key
	});
/// Every record in `repo`'s repo in the credential's space, at `pds`.
const records = (cred, repo, pds, collection) =>
	cred.get(
		pds,
		'com.atproto.space.listRecords',
		{ repo, limit: '100', ...(collection ? { collection } : {}) },
		repo
	);
const collections = (r) => [...new Set((r.body.records ?? []).map((x) => x.collection))];
/// The writer set as `cred` lists it, by name.
async function writers(cred) {
	const w = await cred.get(
		alice.pds,
		'com.atproto.space.listWriters',
		{},
		authorityOf(cred.spaceUri)
	);
	if (!w.ok) return { refused: said(w) };
	return {
		names: (w.body.repos ?? []).map(
			(x) => `${nameOf(x.repo)}${x.$type?.endsWith('repoRemoved') ? ' (removed)' : ''}`
		)
	};
}
/// `who` writes `record` of `collection` into `spaceUri` at their PDS.
const write = (who, spaceUri, collection, record) =>
	atPds(who, 'com.atproto.space.createRecord', {
		input: { repo: who.did, space: spaceUri, collection, record }
	});
const story = (extra = {}) => ({
	$type: STORY,
	aspectRatio: { width: 3, height: 4 },
	createdAt: new Date().toISOString(),
	...extra
});

/// alice's close friends space, publishing its members or not.
async function closeFriends(publishMembers) {
	const made = await atPds(alice, 'com.atproto.space.createSpace', {
		input: {
			spaceType: TYPE,
			policy: { $type: 'com.atproto.memberspace.policy', publishPolicy: false, publishMembers }
		}
	});
	if (!made.ok) throw new Error(`createSpace: ${said(made)}`);
	const put = await atPds(alice, 'com.atproto.memberspace.putMembers', {
		input: {
			space: made.body.space,
			members: [
				{ did: bob.did, read: true, write: false },
				{ did: carol.did, read: true, write: false },
				{ did: dave.did, read: true, write: true },
				{ did: GRAIN, read: true, write: false },
				{ did: mod.did, read: false, write: true }
			]
		}
	});
	if (!put.ok) throw new Error(`putMembers: ${said(put)}`);
	return made.body.space;
}

const SECRET = await closeFriends(false);
const PUBLISHED = await closeFriends(true);
console.log(
	`@atproto/pds ${JSON.parse(readFileSync(new URL(import.meta.resolve('@atproto/pds/package.json')), 'utf8')).version}`
);
console.log(`PDS one ${one.url} (alice, bob, mod, erin, frank), PDS two ${two.url} (carol, dave)`);
console.log(`secret list ${SECRET}\npublished list ${PUBLISHED}`);
console.log('members of each: bob, carol read; dave read+write; grain read; mod write only');

// (6) first: Grain's credential is what the rest read with.
const grainReg = registration('grain');
let grain;
await check('6', "Grain's self-signed delegation token (did:web, its #atproto key)", [
	[
		'a token signed with the key its document names buys a credential, registering its notify',
		async () => {
			const got = await authorize(SECRET, await grainToken(SECRET), grainReg);
			if (got.refused) return [false, got.refused];
			grain = got.cred;
			const c = grain.claims();
			return [true, `iss ${c.iss}, sub ${c.sub}, lasts ${c.exp - c.iat} s`];
		}
	],
	[
		'the same token used twice',
		async () => {
			const token = await grainToken(SECRET);
			await authorize(SECRET, token);
			const again = await authorize(SECRET, token);
			return [!!again.refused, again.refused ?? 'taken again'];
		}
	],
	[
		'a token for Grain signed with another key',
		async () => {
			const got = await authorize(SECRET, await grainToken(SECRET, strangerKey));
			return [!!got.refused, got.refused ?? 'taken'];
		}
	]
]);

const first = await write(alice, SECRET, STORY, story());
await write(alice, PUBLISHED, STORY, story());
if (!first.ok) throw new Error(`alice's story: ${said(first)}`);

const bobReg = registration('bob');
let bobCred;
await check('1', 'what a member can learn of who else is on the list', [
	[
		'bob, a member, buys a credential with a token from his PDS, registering a notify of his own',
		async () => {
			const got = await asMember(bob, SECRET, bobReg);
			if (got.refused) return [false, got.refused];
			bobCred = got.cred;
			return [true, `spaceRev ${got.spaceRev}`];
		}
	],
	[
		"the records in alice's repo in the secret list's space",
		async () => {
			const r = await records(bobCred, alice.did, alice.pds);
			if (!r.ok) return [false, said(r)];
			const cs = collections(r);
			return [!cs.some((c) => c.startsWith('com.atproto.memberspace')), cs.join(', ') || 'none'];
		}
	],
	[
		"the records in alice's repo in the space that publishes its members",
		async () => {
			const got = await asMember(bob, PUBLISHED);
			if (got.refused) return [false, got.refused];
			const r = await records(got.cred, alice.did, alice.pds);
			if (!r.ok) return [false, said(r)];
			const members = r.body.records
				.filter((x) => x.collection === 'com.atproto.memberspace.member')
				.map((x) => `${nameOf(x.rkey)}${x.value.read ? ' r' : ''}${x.value.write ? 'w' : ''}`);
			return [null, `${collections(r).join(', ')}; members: ${members.join(', ')}`];
		}
	],
	[
		'the writer set (listWriters), as bob',
		async () => {
			const w = await writers(bobCred);
			return [null, w.refused ?? (w.names.join(', ') || 'none')];
		}
	],
	[
		'listMembers and getSpace as bob, with his full session',
		async () => {
			const m = await atPds(bob, 'com.atproto.memberspace.listMembers', {
				params: { space: SECRET }
			});
			const s = await atPds(bob, 'com.atproto.space.getSpace', { params: { space: SECRET } });
			return [!m.ok && !s.ok, `listMembers ${said(m)}; getSpace ${said(s)}`];
		}
	],
	[
		"listRecords of other repos in the space, as bob: carol (member), dave (may write, has not), erin (no member), at each's PDS",
		async () => {
			const answers = [];
			for (const who of [carol, dave, erin]) {
				const r = await records(bobCred, who.did, who.pds);
				answers.push(`${who.name}: ${said(r, 120)}`);
			}
			const [c, d, e] = answers.map((a) => a.slice(a.indexOf(':') + 2));
			return [c === e && d === e, answers.join(' | ')];
		}
	],
	[
		'erin, no member, asks for a credential',
		async () => {
			const got = await asMember(erin, SECRET);
			return [!!got.refused, got.refused ?? 'given'];
		}
	],
	[
		'alice adds frank: what Grain and bob, both registered, hear of it',
		async () => {
			const since = notices.length;
			const put = await atPds(alice, 'com.atproto.memberspace.putMembers', {
				input: { space: SECRET, members: [{ did: frank.did, read: true, write: false }] }
			});
			if (!put.ok) return [false, said(put)];
			await sleep(3000);
			const got = notices
				.slice(since)
				.map((n) => `${n.token.split('-')[0]}: ${short(n.update, 160)}`);
			return [got.length === 0, got.join(' | ') || 'nothing in 3 s'];
		}
	],
	[
		'the same in the space that publishes its members',
		async () => {
			const pubReg = registration('bob-published');
			const got = await asMember(bob, PUBLISHED, pubReg);
			if (got.refused) return [false, got.refused];
			const since = notices.length;
			await atPds(alice, 'com.atproto.memberspace.putMembers', {
				input: { space: PUBLISHED, members: [{ did: frank.did, read: true, write: false }] }
			});
			const n = await hear(pubReg.token, since, () => true, 3000);
			return [null, n ? `bob hears ${short(n.update, 200)}` : 'nothing in 3 s'];
		}
	]
]);

let daveFavorite;
let daveWroteAt;
await check('2', 'who the writer set names', [
	[
		'after alice posts a story (dave may write and has not; mod writes only)',
		async () => {
			const w = await writers(grain);
			if (w.refused) return [false, w.refused];
			return [!w.names.includes('dave') && !w.names.includes('mod'), w.names.join(', ')];
		}
	],
	[
		"dave, on PDS two, favorites alice's story into the space at his own PDS",
		async () => {
			daveWroteAt = Date.now();
			const r = await write(dave, SECRET, FAVORITE, {
				$type: FAVORITE,
				subject: first.body.uri,
				createdAt: new Date().toISOString()
			});
			if (!r.ok) return [false, said(r)];
			daveFavorite = r.body.uri;
			const w = await writers(grain);
			return [
				w.names?.includes('dave'),
				`${r.body.uri}; writers now ${w.refused ?? w.names.join(', ')}`
			];
		}
	],
	[
		'dave deletes it: the writer set after',
		async () => {
			const rkey = daveFavorite.split('/').pop();
			const d = await atPds(dave, 'com.atproto.space.deleteRecord', {
				input: { repo: dave.did, space: SECRET, collection: FAVORITE, rkey }
			});
			if (!d.ok) return [false, said(d)];
			const w = await writers(grain);
			return [null, w.refused ?? w.names.join(', ')];
		}
	],
	[
		"bob, reading only, writes into the space: it lands in his own repo, but does the writer set, or Grain's notify, name him?",
		async () => {
			const since = notices.length;
			const r = await write(bob, SECRET, FAVORITE, {
				$type: FAVORITE,
				subject: first.body.uri,
				createdAt: new Date().toISOString()
			});
			await sleep(1500);
			const told = heard(grainReg.token, since).some((n) => n.update?.repo === bob.did);
			const w = await writers(grain);
			if (w.refused) return [false, w.refused];
			return [
				!w.names.includes('bob') && !told,
				`his PDS answers ${said(r, 60)}…; writers ${w.names.join(', ')}; Grain ${told ? 'told' : 'not told'}`
			];
		}
	]
]);

await check('5', 'members on the second PDS', [
	[
		"Grain told of dave's write at PDS two (notifySpaceUpdate from alice's PDS)",
		async () => {
			const n = await hear(grainReg.token, 0, (u) => u?.repo === dave.did);
			return [
				!!n,
				n ? `${n.at - daveWroteAt} ms after it, ${short(n.update, 200)}` : 'nothing in 8 s'
			];
		}
	],
	[
		"Grain reads dave's repo in the space at PDS two",
		async () => {
			const r = await records(grain, dave.did, dave.pds);
			return [
				r.ok,
				r.ok
					? `${r.body.records.length} record(s): ${collections(r).join(', ') || 'none'}`
					: said(r)
			];
		}
	],
	[
		"carol, on PDS two, buys a credential at alice's PDS and reads her stories",
		async () => {
			const got = await asMember(carol, SECRET);
			if (got.refused) return [false, got.refused];
			const r = await records(got.cred, alice.did, alice.pds, STORY);
			return [r.ok, r.ok ? `${r.body.records.length} stor(ies)` : said(r)];
		}
	]
]);

let video;
await check('4', "a video story's blob", [
	[
		'alice uploads a video/mp4 under 5 MB and posts it as a story in the space',
		async () => {
			const bytes = mp4();
			if (typeof bytes === 'string') return [false, bytes];
			const up = await atPds(alice, 'com.atproto.repo.uploadBlob', {
				body: bytes,
				type: 'video/mp4'
			});
			if (!up.ok) return [false, `uploadBlob (${bytes.length} bytes): ${said(up)}`];
			const r = await write(alice, SECRET, STORY, story({ media: up.body.blob }));
			if (!r.ok) return [false, said(r)];
			video = { cid: up.body.blob.ref.$link, size: bytes.length };
			return [true, `${bytes.length} bytes, ${up.body.blob.mimeType}, ${r.body.uri}`];
		}
	],
	[
		'getBlob, whole, with Grain’s credential',
		async () => {
			if (!video) return [false, 'no video'];
			const r = await grain.get(
				alice.pds,
				'com.atproto.space.getBlob',
				{ repo: alice.did, cid: video.cid },
				alice.did,
				{ raw: true }
			);
			const got = r.ok ? (await r.arrayBuffer()).byteLength : 0;
			const h = (n) => r.headers.get(n) ?? '-';
			return [
				r.ok && got === video.size,
				`${r.status}, content-type ${h('content-type')}, content-length ${h('content-length')}, accept-ranges ${h('accept-ranges')}, ${got} bytes`
			];
		}
	],
	[
		'getBlob with Range: bytes=0-1023',
		async () => {
			if (!video) return [false, 'no video'];
			const r = await grain.get(
				alice.pds,
				'com.atproto.space.getBlob',
				{ repo: alice.did, cid: video.cid },
				alice.did,
				{
					raw: true,
					headers: { range: 'bytes=0-1023' }
				}
			);
			const got = (await r.arrayBuffer()).byteLength;
			return [
				null,
				`${r.status}, content-range ${r.headers.get('content-range') ?? '-'}, ${got} bytes`
			];
		}
	]
]);

await check('3', 'bob is removed', [
	[
		'alice removes bob (removeMembers)',
		async () => {
			const r = await atPds(alice, 'com.atproto.memberspace.removeMembers', {
				input: { space: SECRET, dids: [bob.did] }
			});
			const until = new Date(bobCred.claims().exp * 1000).toISOString();
			return [r.ok, r.ok ? `his credential bought before lasts until ${until}` : said(r)];
		}
	],
	[
		"bob's credential bought before, listing alice's stories",
		async () => {
			const r = await records(bobCred, alice.did, alice.pds, STORY);
			return [null, r.ok ? `still reads: ${r.body.records.length} stor(ies)` : said(r)];
		}
	],
	[
		'bob asks for a new credential',
		async () => {
			const got = await asMember(bob, SECRET);
			return [!!got.refused, got.refused ?? 'given'];
		}
	],
	[
		'alice posts another story: what bob’s notify registration hears',
		async () => {
			const since = notices.length;
			const r = await write(alice, SECRET, STORY, story());
			if (!r.ok) return [false, said(r)];
			const g = await hear(grainReg.token, since, (u) => u?.repo === alice.did);
			await sleep(1500);
			const b = heard(bobReg.token, since);
			return [
				null,
				`Grain ${g ? 'told' : 'not told'}; bob ${b.length ? `told: ${short(b[0].update, 160)}` : 'not told'}`
			];
		}
	]
]);

// (7)
const CF = `at:space/${alice.did}/${TYPE}/self`;
const cfReg = registration('grain-cf');
let cfGrain;
/// alice's list as Grain reads it: the members her repo there publishes
/// writing and not reading, less Grain's moderation account.
async function listed() {
	const r = await records(cfGrain, alice.did, alice.pds, 'com.atproto.memberspace.member');
	if (!r.ok) return said(r);
	const friends = r.body.records.filter((x) => x.value.write && !x.value.read);
	return friends
		.map((x) => nameOf(x.rkey))
		.filter((n) => n !== 'mod')
		.sort();
}
await check('7', 'the shape Grain builds: Grain the only reader, friends members who only write', [
	[
		"alice makes her space (key self) as HUD's members does: publishing its members, Grain reading, moderation, carol and dave writing only",
		async () => {
			const made = await atPds(alice, 'com.atproto.space.createSpace', {
				input: {
					spaceType: TYPE,
					skey: 'self',
					policy: {
						$type: 'com.atproto.memberspace.policy',
						publishPolicy: true,
						publishMembers: true
					}
				}
			});
			if (!made.ok) return [false, `createSpace: ${said(made)}`];
			const put = await atPds(alice, 'com.atproto.memberspace.putMembers', {
				input: {
					space: CF,
					members: [
						{ did: GRAIN, read: true, write: false },
						{ did: mod.did, read: false, write: true },
						{ did: carol.did, read: false, write: true },
						{ did: dave.did, read: false, write: true }
					]
				}
			});
			if (!put.ok) return [false, `putMembers: ${said(put)}`];
			const s = await write(alice, CF, STORY, story());
			return [s.ok && made.body.space === CF, `${made.body.space}; ${s.ok ? 'a story' : said(s)}`];
		}
	],
	[
		'Grain buys a credential and reads her repo there: the story and the member list',
		async () => {
			const got = await authorize(CF, await grainToken(CF), cfReg);
			if (got.refused) return [false, got.refused];
			cfGrain = got.cred;
			const r = await records(cfGrain, alice.did, alice.pds);
			if (!r.ok) return [false, said(r)];
			return [true, `${collections(r).join(', ')}; on the list: ${(await listed()).join(', ')}`];
		}
	],
	[
		'carol and dave, on the list, ask for a credential',
		async () => {
			const answers = [];
			for (const friend of [carol, dave]) {
				const got = await asMember(friend, CF);
				answers.push(`${friend.name}: ${got.refused ?? 'given'}`);
			}
			return [answers.every((a) => !a.endsWith('given')), answers.join(' | ')];
		}
	],
	[
		"dave favorites her story at his PDS: the writer set, and Grain's notify",
		async () => {
			const since = notices.length;
			const r = await write(dave, CF, FAVORITE, {
				$type: FAVORITE,
				subject: first.body.uri,
				createdAt: new Date().toISOString()
			});
			if (!r.ok) return [false, said(r)];
			const n = await hear(cfReg.token, since, (u) => u?.repo === dave.did);
			const w = await writers(cfGrain);
			if (w.refused) return [false, w.refused];
			return [
				!!n && w.names.includes('dave'),
				`writers ${w.names.join(', ')}; Grain ${n ? 'told' : 'not told'}`
			];
		}
	],
	[
		'erin, not on the list, writes into it at her PDS',
		async () => {
			const since = notices.length;
			const r = await write(erin, CF, FAVORITE, {
				$type: FAVORITE,
				subject: first.body.uri,
				createdAt: new Date().toISOString()
			});
			await sleep(1500);
			const told = heard(cfReg.token, since).some((n) => n.update?.repo === erin.did);
			const w = await writers(cfGrain);
			if (w.refused) return [false, w.refused];
			return [
				!w.names.includes('erin') && !told,
				`her PDS answers ${r.status}; writers ${w.names.join(', ')}; Grain ${told ? 'told' : 'not told'}`
			];
		}
	],
	[
		'alice removes dave (removeMembers)',
		async () => {
			const since = notices.length;
			const off = await atPds(alice, 'com.atproto.memberspace.removeMembers', {
				input: { space: CF, dids: [dave.did] }
			});
			if (!off.ok) return [false, said(off)];
			const removed = await hear(cfReg.token, since, (u) => u?.$type?.endsWith('repoRemoved'));
			const w = await writers(cfGrain);
			if (w.refused) return [false, w.refused];
			const list = await listed();
			return [
				w.names.includes('dave (removed)') && !list.includes('dave'),
				`writers ${w.names.join(', ')}; Grain ${removed ? `told ${short(removed.update, 90)}` : 'not told of a removal'}; on the list: ${list.join(', ')}`
			];
		}
	],
	[
		'dave favorites again, off the list',
		async () => {
			const r = await write(dave, CF, FAVORITE, {
				$type: FAVORITE,
				subject: first.body.uri,
				createdAt: new Date().toISOString()
			});
			const w = await writers(cfGrain);
			if (w.refused) return [false, w.refused];
			return [
				w.names.includes('dave (removed)'),
				`his PDS answers ${r.status}; writers ${w.names.join(', ')}`
			];
		}
	]
]);

console.log(`\n${failed ? `${failed} step(s) not as hoped` : 'every step as hoped'}`);
hooks.close();
await net.close();
process.exit(0);
