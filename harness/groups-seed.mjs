// What the groups world (harness/groups.mjs) starts with, written as
// people and their apps write it: each account's Grain profile and
// galleries on its own PDS, and four groups on the group host, made and
// run with the host's command (atgrp) and its methods, each called with
// service auth from the caller's own PDS. The groups stand as Grain's
// group views were drawn to:
//
// - Rainshadow Riders: members-only, joined by request, three rules;
//   alice runs it, bob moderates, carol is a member, dave asked to join.
// - Desert Bike Gang: public and open; bob runs it, alice is a member,
//   and dave is invited.
// - Cascade Night Riders: by invite only; carol runs it.
// - Gravel Grinders: members-only; alice runs it, bob is a member.
//
// A members-only group's galleries are its pool, the space
// `social.grain.group.pool`, which its members read and write. Every
// picture is drawn here, so nothing is fetched.
//
// Each group's admin then connects Grain to it, as the proposal has it
// (connectGrain): grain-serve's /groups/connect sends the browser to the
// group host with its request for a session as the group, the admin signs
// in to the host's console through their PDS (harness/authorize.mjs, as a
// browser), approves it there, and the host sends the browser back to
// grain-serve, which reads the group. Gravel Grinders is left not
// connected, to show that state.

import { execFile } from 'node:child_process';
import { createHash, generateKeyPairSync, randomBytes, sign } from 'node:crypto';
import { crc32, deflateSync } from 'node:zlib';
import { promisify } from 'node:util';

const exec = promisify(execFile);

// Pictures.

/// A PNG of `width` by `height`, each pixel's [r, g, b] from `at(x, y)`.
function png(width, height, at) {
	const row = width * 3 + 1;
	const raw = Buffer.alloc(row * height);
	const prev = Buffer.alloc(width * 3);
	const cur = Buffer.alloc(width * 3);
	for (let y = 0; y < height; y++) {
		for (let x = 0; x < width; x++) {
			const [r, g, b] = at(x, y);
			cur[x * 3] = r;
			cur[x * 3 + 1] = g;
			cur[x * 3 + 2] = b;
		}
		// Each row as it differs from the one above (PNG's Up filter).
		raw[y * row] = 2;
		for (let i = 0; i < cur.length; i++) raw[y * row + 1 + i] = (cur[i] - prev[i]) & 0xff;
		cur.copy(prev);
	}
	const chunk = (type, data) => {
		const head = Buffer.alloc(4);
		head.writeUInt32BE(data.length);
		const body = Buffer.concat([Buffer.from(type, 'latin1'), data]);
		const sum = Buffer.alloc(4);
		sum.writeUInt32BE(crc32(body));
		return Buffer.concat([head, body, sum]);
	};
	const ihdr = Buffer.alloc(13);
	ihdr.writeUInt32BE(width, 0);
	ihdr.writeUInt32BE(height, 4);
	ihdr[8] = 8; // bits per channel
	ihdr[9] = 2; // RGB
	return Buffer.concat([
		Buffer.from([0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a]),
		chunk('IHDR', ihdr),
		chunk('IDAT', deflateSync(raw, { level: 9 })),
		chunk('IEND', Buffer.alloc(0))
	]);
}

const hex = (c) => [1, 3, 5].map((i) => parseInt(c.slice(i, i + 2), 16));
const mix = (a, b, t) => a.map((v, i) => Math.round(v + (b[i] - v) * Math.min(1, Math.max(0, t))));

/// A landscape: a sky from `sky[0]` to `sky[1]`, a sun, and ridges in
/// front of each other, each a colour, a height and a roughness.
function landscape({ sky, sun, ridges }, width = 900, height = 600) {
	const [top, bottom] = sky.map(hex);
	const glow = hex(sun.color);
	const layers = ridges.map(([color, base, rough], i) => ({
		color: hex(color),
		line: Array.from(
			{ length: width },
			(_, x) =>
				height *
				(base -
					rough *
						(Math.sin(x / (61 + i * 23) + i * 1.7) * 0.6 + Math.sin(x / (17 + i * 7) + i) * 0.25))
		)
	}));
	return png(width, height, (x, y) => {
		for (let i = layers.length - 1; i >= 0; i--)
			if (y >= layers[i].line[x])
				return mix(layers[i].color, [0, 0, 0], (y - layers[i].line[x]) / height / 2);
		const d = Math.hypot(x - sun.x * width, y - sun.y * height);
		const sky_ = mix(top, bottom, y / height);
		return d < sun.r ? glow : mix(glow, sky_, (d - sun.r) / (sun.r * 2.5) + 0.35);
	});
}

/// An avatar: a disc of `color` on `ground`, its ring of spokes a wheel's.
function avatar(ground, color, size = 400) {
	const [g, c] = [hex(ground), hex(color)];
	const mid = size / 2;
	return png(size, size, (x, y) => {
		const d = Math.hypot(x - mid, y - mid);
		const a = Math.atan2(y - mid, x - mid);
		const rim = Math.abs(d - size * 0.34) < size * 0.035;
		const hub = d < size * 0.06;
		const spoke = d < size * 0.34 && Math.abs(Math.sin(a * 8)) < 0.06;
		return rim || hub || spoke ? c : mix(g, [255, 255, 255], (d / size) * 0.5);
	});
}

const SCENES = {
	dawn: {
		sky: ['#f6c9a8', '#fde7d2'],
		sun: { x: 0.7, y: 0.42, r: 38, color: '#fff4dc' },
		ridges: [
			['#8a8fb5', 0.62, 0.06],
			['#5a6a8e', 0.74, 0.05],
			['#2f3f5c', 0.86, 0.03]
		]
	},
	lake: {
		sky: ['#9ec9e8', '#e4f1fa'],
		sun: { x: 0.25, y: 0.3, r: 30, color: '#ffffff' },
		ridges: [
			['#7d9fb0', 0.58, 0.08],
			['#3e6e74', 0.7, 0.04],
			['#5d93b8', 0.82, 0.005]
		]
	},
	ferry: {
		sky: ['#b8c4cf', '#eef1f4'],
		sun: { x: 0.5, y: 0.35, r: 26, color: '#fafafa' },
		ridges: [
			['#9aa6ae', 0.6, 0.03],
			['#4f7a95', 0.75, 0.004],
			['#2b4f66', 0.9, 0.002]
		]
	},
	firs: {
		sky: ['#c7d8c4', '#eef3e8'],
		sun: { x: 0.8, y: 0.25, r: 22, color: '#fffbe6' },
		ridges: [
			['#6f8f6a', 0.55, 0.1],
			['#3f6340', 0.7, 0.12],
			['#1f3a24', 0.85, 0.1]
		]
	},
	desert: {
		sky: ['#f2a65a', '#fbe3b9'],
		sun: { x: 0.3, y: 0.5, r: 44, color: '#fff1c9' },
		ridges: [
			['#c97b4a', 0.6, 0.09],
			['#a4552f', 0.73, 0.05],
			['#6e3720', 0.88, 0.02]
		]
	},
	night: {
		sky: ['#0d1b2a', '#33415c'],
		sun: { x: 0.75, y: 0.22, r: 18, color: '#e8e6d9' },
		ridges: [
			['#1b263b', 0.6, 0.07],
			['#121a29', 0.74, 0.06],
			['#070b12', 0.88, 0.03]
		]
	}
};
export const scene = (name, shift = 0) => {
	const s = SCENES[name];
	return landscape({ ...s, sun: { ...s.sun, x: (s.sun.x + shift) % 1 } });
};

// Calls.

/// The answer of `res` as JSON, or a throw naming `what` and why.
async function answer(res, what) {
	const text = await res.text();
	if (!res.ok) throw new Error(`${what}: ${res.status} ${text}`);
	return text ? JSON.parse(text) : {};
}

const sessions = new Map();
/// `account`'s session at `pds`, signed in with its password, kept.
export async function session(pds, account) {
	if (!sessions.has(account.did)) {
		const res = await fetch(`${pds}/xrpc/com.atproto.server.createSession`, {
			method: 'POST',
			headers: { 'content-type': 'application/json' },
			body: JSON.stringify({ identifier: account.handle, password: account.password })
		});
		sessions.set(account.did, (await answer(res, `createSession ${account.handle}`)).accessJwt);
	}
	return sessions.get(account.did);
}

/// `account`'s service auth for `aud` and `lxm`, from its own PDS.
export async function serviceAuth(pds, account, aud, lxm) {
	const asked = `${pds}/xrpc/com.atproto.server.getServiceAuth?aud=${encodeURIComponent(aud)}&lxm=${lxm}`;
	const res = await fetch(asked, {
		headers: { authorization: `Bearer ${await session(pds, account)}` }
	});
	return (await answer(res, `getServiceAuth ${lxm} for ${account.handle}`)).token;
}

/// The procedure `nsid` with `input` at `pds`, as `account`.
async function call(pds, account, nsid, input, { body, type = 'application/json' } = {}) {
	const res = await fetch(`${pds}/xrpc/${nsid}`, {
		method: 'POST',
		headers: { 'content-type': type, authorization: `Bearer ${await session(pds, account)}` },
		body: body ?? JSON.stringify(input)
	});
	return answer(res, `${nsid} as ${account.handle}`);
}

/// The group host's method `nsid` as `account`, with service auth from its
/// PDS: a query with `params`, or a procedure with `input`.
export async function host(world, account, nsid, { params, input } = {}) {
	const token = await serviceAuth(world.pds, account, world.hostDid, nsid);
	const query = params ? `?${new URLSearchParams(params)}` : '';
	const res = await fetch(`${world.host}/xrpc/${nsid}${query}`, {
		method: input ? 'POST' : 'GET',
		headers: {
			authorization: `Bearer ${token}`,
			...(input ? { 'content-type': 'application/json' } : {})
		},
		body: input ? JSON.stringify(input) : undefined
	});
	return answer(res, `${nsid} as ${account.handle}`);
}

const sleep = (ms) => new Promise((done) => setTimeout(done, ms));

/// The cookies a response sets, into `jar`.
const keep = (jar, res) => {
	for (const c of res.headers.getSetCookie()) {
		const [pair] = c.split(';');
		jar.set(pair.slice(0, pair.indexOf('=')), pair.slice(pair.indexOf('=') + 1));
	}
};
const cookies = (jar) => [...jar].map(([k, v]) => `${k}=${v}`).join('; ');

const consoles = new Map();
/// `account` signed in to the group host's console, as a browser is: the
/// console sends it to its PDS, where harness/authorize.mjs signs in and
/// approves, and back. The console's session cookie, kept.
async function console_(world, account) {
	if (consoles.has(account.did)) return consoles.get(account.did);
	const jar = new Map();
	const start = await fetch(`${world.host}/console/login?handle=${account.handle}`, {
		redirect: 'manual'
	});
	keep(jar, start);
	const to = start.headers.get('location');
	if (!to)
		throw new Error(
			`the console's sign-in: ${start.status} ${await start.text()} (is CONSOLE_URL an https name?)`
		);
	const authorize = new URL('authorize.mjs', import.meta.url).pathname;
	const back = new URL(
		(
			await exec(process.execPath, [authorize, account.handle, account.password, '--stop', to])
		).stdout.trim()
	);
	// The console is the host at its own name: reached here at the host's.
	const done = await fetch(`${world.host}${back.pathname}${back.search}`, {
		redirect: 'manual',
		headers: { cookie: cookies(jar) }
	});
	keep(jar, done);
	const session = [...jar]
		.filter(([k]) => k.includes('session'))
		.map(([k, v]) => `${k}=${v}`)
		.join('; ');
	if (!session)
		throw new Error(`the console's sign-in for ${account.handle} kept no session: ${done.status}`);
	const id = await answer(
		await fetch(`${world.host}/console/client-metadata.json`),
		"the console's client metadata"
	);
	const signedIn = { cookie: session, origin: new URL(id.client_id).origin };
	consoles.set(account.did, signedIn);
	return signedIn;
}

/// `account`, an admin of `group` (its DID), connects Grain to it: at
/// grain-serve's /groups/connect, then at the host's approval page, which
/// sends the browser to its console, where it approves, and back to
/// grain-serve, which keeps the session as the group and reads it.
export async function connectGrain(world, account, group) {
	// grain-serve takes a group once Jetstream brought its declaration.
	let start;
	for (let tries = 0; tries < 120; tries++) {
		start = await fetch(`${world.grainServe}/groups/connect?group=${group}`, {
			redirect: 'manual'
		});
		if (start.status === 303) break;
		await sleep(250);
	}
	if (start.status !== 303)
		throw new Error(`connecting ${group}: ${start.status} ${await start.text()}`);
	const started = start.headers
		.getSetCookie()
		.map((c) => c.split(';')[0])
		.join('; ');
	const authorize = new URL(start.headers.get('location'));
	const requestUri = authorize.searchParams.get('request_uri');
	const page = await fetch(authorize, { redirect: 'manual' });
	if (page.status < 300 || page.status >= 400)
		throw new Error(`the host's approval page: ${page.status}`);
	const { cookie, origin } = await console_(world, account);
	const approved = await fetch(`${world.host}/xrpc/org.atgrp.internal.approveAuthorization`, {
		method: 'POST',
		headers: { 'content-type': 'application/json', cookie, origin },
		body: JSON.stringify({ requestUri, group })
	});
	const { redirectUrl } = await answer(
		approved,
		`approving Grain for ${group} as ${account.handle}`
	);
	// grain-serve sends the browser on to the group's page, saying what
	// came of it. The return is at the https name browsers use; reached
	// here at grain-serve's own address, as the same server.
	const back = new URL(redirectUrl);
	const direct = new URL(world.grainServe);
	back.protocol = direct.protocol;
	back.host = direct.host;
	const returned = await fetch(back, { headers: { cookie: started }, redirect: 'manual' });
	const to = returned.headers.get('location') ?? '';
	if (returned.status !== 303 || !to.endsWith('?connect=connected')) {
		throw new Error(
			`grain-serve's return from ${group}'s host: ${returned.status} ${to} ${await returned.text()}`
		);
	}
}

/// The host's command, as `account`, its output: run beside other work,
/// as the seed makes its groups at once.
async function atgrp(world, account, ...args) {
	const { stdout } = await exec(world.atgrp, args, {
		encoding: 'utf8',
		env: {
			...process.env,
			ATGRP_HOST: world.host,
			ATGRP_HOST_DID: world.hostDid,
			PDS_URL: world.pds,
			ATGRP_AS: account.handle,
			ATGRP_PASSWORD: account.password
		}
	});
	return stdout;
}

const b64 = (bytes) => Buffer.from(bytes).toString('base64url');

/// A record key that is a TID, after every one made before it here. Its
/// clock id is this process's own, its pid's low ten bits, so the groups
/// flows' workers, posting as the same person in the same millisecond, make
/// no key twice: their pids are a few apart, never 1024.
const S32 = '234567abcdefghijklmnopqrstuvwxyz';
const clock = BigInt(process.pid & 1023);
let lastTid = 0;
function tid() {
	lastTid = Math.max(Date.now() * 1000, lastTid + 1);
	let n = (BigInt(lastTid) << 10n) | clock;
	let out = '';
	for (let i = 0; i < 13; i++, n >>= 5n) out = S32[Number(n & 31n)] + out;
	return out;
}

/// Acting as a group in one of its spaces, as its member `account` may:
/// a token from getGroupAuth, bound to a DPoP key of its own, as the
/// console and the command take one.
class GroupSession {
	keys = generateKeyPairSync('ec', { namedCurve: 'P-256' });
	nonce;

	static async start(world, account, group, space) {
		const meta = await fetch(`${world.host}/.well-known/oauth-protected-resource`);
		const s = new GroupSession(
			world,
			(await answer(meta, "the host's metadata")).resource,
			group,
			space
		);
		const lxm = 'org.atgrp.internal.getGroupAuth';
		const service = await serviceAuth(world.pds, account, world.hostDid, lxm);
		const given = await s.post(
			lxm,
			JSON.stringify({ group, space }),
			'application/json',
			`Bearer ${service}`
		);
		s.token = (await answer(given, `${lxm} as ${account.handle}`)).accessJwt;
		return s;
	}

	constructor(world, resource, group, space) {
		Object.assign(this, { world, resource, group, space });
	}

	proof(nsid, token) {
		const jwk = this.keys.publicKey.export({ format: 'jwk' });
		const claims = {
			jti: b64(randomBytes(12)),
			htm: 'POST',
			htu: `${this.resource}/xrpc/${nsid}`,
			iat: Math.floor(Date.now() / 1000)
		};
		if (this.nonce) claims.nonce = this.nonce;
		if (token) claims.ath = b64(createHash('sha256').update(token).digest());
		const body = `${b64(JSON.stringify({ typ: 'dpop+jwt', alg: 'ES256', jwk }))}.${b64(JSON.stringify(claims))}`;
		return `${body}.${b64(sign('sha256', Buffer.from(body), { key: this.keys.privateKey, dsaEncoding: 'ieee-p1363' }))}`;
	}

	async post(nsid, body, type, authorization, token) {
		for (let tries = 0; ; tries++) {
			const res = await fetch(`${this.world.host}/xrpc/${nsid}`, {
				method: 'POST',
				headers: { 'content-type': type, authorization, dpop: this.proof(nsid, token) },
				body
			});
			this.nonce = res.headers.get('dpop-nonce') ?? this.nonce;
			if (!res.headers.get('www-authenticate')?.includes('use_dpop_nonce') || tries > 0) return res;
		}
	}

	/// The write `nsid` with `input`, in the session's space, as the group.
	async write(nsid, input) {
		const body = JSON.stringify({ repo: this.group, space: this.space, ...input });
		return answer(
			await this.post(nsid, body, 'application/json', `DPoP ${this.token}`, this.token),
			`${nsid} as ${this.group}`
		);
	}

	/// `bytes`, a PNG, uploaded as the group's: the blob.
	async upload(bytes) {
		const res = await this.post(
			'com.atproto.repo.uploadBlob',
			bytes,
			'image/png',
			`DPoP ${this.token}`,
			this.token
		);
		return (await answer(res, `uploadBlob as ${this.group}`)).blob;
	}
}

// What there is.

const PEOPLE = {
	alice: {
		displayName: 'Alice',
		description: 'Lake loops before work, ferries on weekends.',
		avatar: ['#fde7d2', '#c0392b']
	},
	bob: {
		displayName: 'Bob',
		description: 'Desert miles and night rides.',
		avatar: ['#fbe3b9', '#a4552f']
	},
	carol: {
		displayName: 'Carol',
		description: 'Lights on, after dark.',
		avatar: ['#33415c', '#e8e6d9']
	},
	dave: {
		displayName: 'Dave',
		description: 'New in town, looking for people to ride with.',
		avatar: ['#e4f1fa', '#3e6e74']
	}
};

const GALLERIES = {
	alice: [
		{
			title: 'Lake loop at dawn',
			description: 'Twenty miles around the lake before anyone else was up.',
			scenes: ['dawn', 'lake', 'dawn']
		},
		{
			title: 'Ferry to the islands',
			description: 'Bikes on the car deck, coffee on the top one.',
			scenes: ['ferry', 'ferry', 'lake']
		},
		{ title: 'Gravel under the firs', scenes: ['firs', 'firs'] }
	],
	bob: [
		{
			title: 'Desert switchbacks',
			description: 'Out past the last water stop.',
			scenes: ['desert', 'desert', 'dawn']
		},
		{ title: 'Night ride', scenes: ['night', 'night'] }
	]
};

const GROUPS = [
	{
		name: 'rainshadow-riders',
		displayName: 'Rainshadow Riders',
		description:
			'Group rides out of Seattle: lake loops, ferry rides to the islands, and gravel under the firs on the dry side of the Olympics.',
		joinPolicy: 'approval',
		pool: true,
		website: 'https://rainshadow-riders.example',
		avatar: ['#e4f1fa', '#2b4f66'],
		admin: 'alice',
		rules: [
			['Ride ready', 'Bring a working bike, a spare tube and lights after dusk.'],
			[
				'No e-bikes on Tuesday rides',
				'Tuesdays are the no-motor training loop. Every other ride, anything with pedals.'
			],
			['Respect closures', 'If a trail or road is closed, we turn around.']
		],
		members: { bob: ['member', 'moderator'], carol: ['member'] },
		requests: {
			dave: 'New in town and looking for people to ride gravel with. I have a Tuesday-legal bike, promise.'
		}
	},
	{
		name: 'desert-bike-gang',
		displayName: 'Desert Bike Gang',
		description: 'more of a southwest vibe',
		joinPolicy: 'open',
		pool: false,
		avatar: ['#fbe3b9', '#c97b4a'],
		admin: 'bob',
		rules: [['Share the trail', 'Horses first, then walkers, then us.']],
		members: { alice: ['member'] },
		invites: { dave: 'Come ride the washes with us.' }
	},
	{
		name: 'night-riders',
		displayName: 'Cascade Night Riders',
		description: 'Lights on, after dark.',
		joinPolicy: 'invite',
		pool: true,
		avatar: ['#0d1b2a', '#e8e6d9'],
		admin: 'carol',
		rules: [['Lights on', 'Front and back, every ride.']]
	},
	{
		name: 'gravel-grinders',
		displayName: 'Gravel Grinders',
		description: 'Just started: forest roads east of the Cascades.',
		joinPolicy: 'approval',
		pool: true,
		avatar: ['#c7d8c4', '#3f6340'],
		admin: 'alice',
		members: { bob: ['member'] },
		connect: false
	}
];

/// The pool's policy: its members read it and write their galleries there.
const POOL = { grants: [{ role: 'member', read: true, write: true }] };

/// A public gallery of `account`'s, `{title, description?, scenes,
/// location?, address?, exif?}`, its photos and items written at once at
/// the world's PDS, as an app writes them, each photo with `exif` where
/// given; with `group`, a `social.grain.group.submission` naming it beside
/// them, as Post to wrote one to a public group. Its URI.
export async function postGallery(world, account, gallery, { group } = {}) {
	const now = () => new Date().toISOString();
	const writes = [];
	const galleryKey = tid();
	const galleryUri = `at://${account.did}/social.grain.gallery/${galleryKey}`;
	const create = (collection, rkey, value) =>
		writes.push({
			$type: 'com.atproto.repo.applyWrites#create',
			collection,
			rkey,
			value: { $type: collection, ...value, createdAt: now() }
		});
	const given = (key) => (gallery[key] ? { [key]: gallery[key] } : {});
	create('social.grain.gallery', galleryKey, {
		title: gallery.title,
		...given('description'),
		...given('location'),
		...given('address')
	});
	for (const [i, s] of gallery.scenes.entries()) {
		const { blob } = await call(world.pds, account, 'com.atproto.repo.uploadBlob', null, {
			body: scene(s, i * 0.17),
			type: 'image/png'
		});
		const photoKey = tid();
		create('social.grain.photo', photoKey, {
			photo: blob,
			alt: `${gallery.title}, ${i + 1}`,
			aspectRatio: { width: 900, height: 600 }
		});
		create('social.grain.gallery.item', tid(), {
			gallery: galleryUri,
			item: `at://${account.did}/social.grain.photo/${photoKey}`,
			position: i
		});
		if (gallery.exif)
			create('social.grain.photo.exif', tid(), {
				...gallery.exif,
				photo: `at://${account.did}/social.grain.photo/${photoKey}`
			});
	}
	if (group) create('social.grain.group.submission', tid(), { group, gallery: galleryUri });
	await call(world.pds, account, 'com.atproto.repo.applyWrites', { repo: account.did, writes });
	return galleryUri;
}

/// `group`'s members-only pool, made by its admin `account`: the space
/// `social.grain.group.pool` keyed `self`, its members reading and writing
/// it. Its URI.
export async function makePool(world, account, group) {
	const policy = JSON.stringify(POOL);
	await atgrp(
		world,
		account,
		'space',
		'create',
		group,
		'social.grain.group.pool',
		'--policy',
		policy,
		'--skey',
		'self'
	);
	return `at:space/${group}/social.grain.group.pool/self`;
}

/// `group`'s picture, drawn in `colors`, uploaded as the group by
/// `account`, one of its admins, as its console does, and its about record
/// set to it (with `website`) by the host's command.
export async function setPicture(world, account, group, meta, colors, website) {
	const asGroup = await GroupSession.start(world, account, group, meta);
	const picture = await asGroup.upload(avatar(...colors));
	const site = website ? ['--website', website] : [];
	await atgrp(
		world,
		account,
		'profile',
		'set',
		group,
		'--avatar',
		JSON.stringify(picture),
		...site
	);
}

/// A group made on the host as `g` says, `{name, displayName, description,
/// joinPolicy, admin, pool?, secret?, avatar?, website?, rules?, members?,
/// requests?, invites?, connect?}`, its admin and people by name in
/// `world.accounts`: by the host's command, or where it is `secret`, its
/// face its members' alone (no declaration), by its createGroup with
/// `metaPublicRead` false, as its console makes one. Not yet connected to
/// Grain (`connectGrain`). What the seed and the tests know of it.
export async function makeGroup(world, g) {
	const { accounts } = world;
	const handle = `${g.name}${world.domain}`;
	const admin = accounts[g.admin];
	let did, meta, members;
	if (g.secret) {
		({ did, meta, members } = await host(world, admin, 'org.atgrp.internal.createGroup', {
			input: {
				handle,
				displayName: g.displayName,
				description: g.description,
				joinPolicy: g.joinPolicy,
				metaPublicRead: false
			}
		}));
	} else {
		const made = await atgrp(
			world,
			admin,
			'group',
			'create',
			handle,
			'--display-name',
			g.displayName,
			'--description',
			g.description,
			'--join-policy',
			g.joinPolicy
		);
		const field = (name) => made.match(new RegExp(`^${name}\\s+(\\S+)(?:\\s+(\\S+))?`, 'm'));
		did = field('group')[2];
		meta = field('meta')[1];
		members = field('members')[1];
	}

	if (g.avatar) await setPicture(world, admin, did, meta, g.avatar, g.website);

	for (const [n, [title, text]] of (g.rules ?? []).entries())
		await atgrp(
			world,
			admin,
			'rule',
			'set',
			did,
			'--title',
			title,
			'--text',
			text,
			'--order',
			String(n + 1)
		);
	const pool = g.pool ? await makePool(world, admin, did) : null;

	let moderator = false;
	for (const [name, roles] of Object.entries(g.members ?? {})) {
		if (roles.includes('moderator') && !moderator) {
			await atgrp(
				world,
				admin,
				'role',
				'set',
				did,
				'moderator',
				'--display-name',
				'Moderator',
				'--description',
				'Keeps the group to its rules.',
				'--permissions',
				'include:org.atgrp.authModerate,space:*?collection=com.atproto.label.record'
			);
			moderator = true;
		}
		// They ask, as their own client would, and are let in: at once to
		// an open group, there only given the roles past `member`. A group
		// joined by invite alone invites them first, which their asking takes.
		if (g.joinPolicy === 'invite')
			await atgrp(world, admin, 'invite', 'send', did, accounts[name].handle);
		await host(world, accounts[name], 'org.atgrp.requestJoin', { input: { group: did } });
		if (g.joinPolicy !== 'open' || roles.length > 1)
			await atgrp(world, admin, 'member', 'assign', did, accounts[name].did, roles.join(','));
	}
	for (const [name, message] of Object.entries(g.requests ?? {}))
		await host(world, accounts[name], 'org.atgrp.requestJoin', {
			input: { group: did, message }
		});
	for (const [name, message] of Object.entries(g.invites ?? {}))
		await atgrp(world, admin, 'invite', 'send', did, accounts[name].handle, '--message', message);

	return {
		handle,
		did,
		displayName: g.displayName,
		joinPolicy: g.joinPolicy,
		...(g.website ? { website: g.website } : {}),
		spaces: { meta, members, ...(pool ? { pool } : {}) },
		admin: g.admin,
		members: Object.fromEntries([[g.admin, ['admin']], ...Object.entries(g.members ?? {})]),
		requests: Object.keys(g.requests ?? {}),
		invites: Object.keys(g.invites ?? {}),
		rules: (g.rules ?? []).length,
		secret: Boolean(g.secret),
		connected: g.connect !== false
	};
}

/// Seeds `world`: `{pds, host, hostDid, atgrp, domain, accounts}`, each
/// account by its name. Says each step with `log`, with how long it took.
/// The groups, each with its handle, DID, spaces and who stands where.
///
/// What depends on nothing else here is made at once: each person's
/// profile, each person's galleries (one after another, so they stand in
/// order), and each group, connected to Grain once made.
export async function seed(world, log) {
	const { pds, accounts } = world;
	const now = () => new Date().toISOString();
	const took = (since) => `${((Date.now() - since) / 1000).toFixed(1)}s`;

	const profiles = Object.entries(PEOPLE).map(async ([name, p]) => {
		const since = Date.now();
		const account = accounts[name];
		const { blob } = await call(pds, account, 'com.atproto.repo.uploadBlob', null, {
			body: avatar(...p.avatar),
			type: 'image/png'
		});
		const record = {
			$type: 'social.grain.actor.profile',
			displayName: p.displayName,
			description: p.description,
			avatar: blob,
			createdAt: now()
		};
		await call(pds, account, 'com.atproto.repo.putRecord', {
			repo: account.did,
			collection: 'social.grain.actor.profile',
			rkey: 'self',
			record
		});
		log(`profile: ${name}, in ${took(since)}`);
	});

	const galleries = Object.entries(GALLERIES).map(async ([name, theirs]) => {
		const since = Date.now();
		for (const gallery of theirs) await postGallery(world, accounts[name], gallery);
		log(`galleries: ${name}'s ${theirs.map((g) => g.title).join(', ')}, in ${took(since)}`);
	});

	const groups = GROUPS.map(async (g) => {
		let since = Date.now();
		const made = await makeGroup(world, g);
		log(`group: ${made.handle} (${made.did}), in ${took(since)}`);
		if (g.connect === false) return made;
		since = Date.now();
		await connectGrain(world, accounts[g.admin], made.did);
		log(`connected: ${made.handle}, approved by ${g.admin}, in ${took(since)}`);
		return made;
	});

	const [made] = await Promise.all([
		Promise.all(groups),
		Promise.all(profiles),
		Promise.all(galleries)
	]);
	return made;
}
