// `just parity [routes…]`: each of web/grain.social.json's routes taken on
// the web, iOS and Android, signed in as one test account of the local
// world (`just groups`, harness/README.md), in dark and light, and put side
// by side: target/parity/<route>-<scheme>.png, a triptych per route and
// scheme, and target/parity/index.html, all of them on one page.
//
// - The web: Chromium (Playwright) at the simulator's size in points, less
//   its status bar, at its scale, its colour scheme the pass's.
// - iOS: the Debug app built from this checkout (`-derivedDataPath
//   target/parity/ios-build`), installed on a booted simulator that trusts
//   portless's CA, signed in once by GrainUITests' `testSignedIn`, launched
//   `-signInVia <dir>` so that Chromium approves its request (the
//   simulator's WebKit keeps no secure cookies of the PDS at
//   http://localhost), each screen opened by launching it with `-server
//   <world> -open <path>` (GrainApp's Debug-only hook), the simulator's
//   appearance the pass's, `xcrun simctl io screenshot`.
// - Android: the debug build from this checkout, installed on the emulator,
//   pointed at the world (`--es server`), signed in through its sign-in
//   screen and Chrome's tab once, each screen opened by its route's link as
//   an intent to MainActivity, night mode the pass's, `adb exec-out
//   screencap`. The emulator reaches the world's https names as
//   harness/README.md's "Parity" says.
//
// Each native screen is taken once it stops changing. Each is cropped below
// its status bar and drawn at one point (or dp) to a CSS pixel, so the three
// compare at the size a person sees them.
//
// node harness/parity/parity.mjs [route…] [--scheme dark|light] [--only
// web,ios,android] [--as alice] [--sim <udid>] [--bundle <id>] [--serial
// <adb serial>] [--apk <debug apk>] [--no-build] [--world <world.json>]
// [--out <dir>]
//
// `--apk` installs a debug build made elsewhere (another checkout's, a
// kit's before and after) in place of this checkout's. The web is taken at
// the simulator's size, else, with no simulator's kept, the emulator's.
//
// A route is a pattern as the app file has it (`/profile/{actor}`), a part
// of a triptych's name (`messages` takes every Messages screen), or a path
// to take as it is (`/profile/carol.test`). With none, every route.

import { execFile, execFileSync, spawn, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { chromium } from '@playwright/test';
import { postGallery, scene, session } from '../groups-seed.mjs';

const ROOT = resolve(dirname(fileURLToPath(import.meta.url)), '../..');
const APP = JSON.parse(readFileSync(join(ROOT, 'web/grain.social.json'), 'utf8'));

// Options.

const argv = process.argv.slice(2);
const flags = {};
const wanted = [];
for (let i = 0; i < argv.length; i++) {
	const a = argv[i];
	if (a === '--no-build') flags.noBuild = true;
	else if (a.startsWith('--')) {
		const key = a.slice(2);
		flags[key] = [...(flags[key] ?? []), argv[++i]];
	} else wanted.push(a);
}
const flag = (key, otherwise) => flags[key]?.at(-1) ?? otherwise;
const SCHEMES = flags.scheme ?? ['dark', 'light'];
const PLATFORMS = (flag('only', 'web,ios,android') ?? '').split(',');
const OUT = resolve(flag('out', join(ROOT, 'target/parity')));
const RAW = join(OUT, 'raw');
const BUNDLE = flag('bundle', 'social.grain.parity');
const PACKAGE = 'social.grain.debug';
const TEAM = process.env.APPLE_TEAM_ID ?? 'YN68LN9T7Z';
for (const dir of ['web', 'ios', 'android'].map((p) => join(RAW, p)))
	mkdirSync(dir, { recursive: true });

const log = (...args) => console.log(...args);
const run = (cmd, args, opts = {}) =>
	execFileSync(cmd, args, { maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'pipe'], ...opts });
/// A command's output as bytes, without holding up the other platforms' takes.
const output = (cmd, args) =>
	new Promise((done, fail) =>
		execFile(cmd, args, { maxBuffer: 1 << 28, encoding: 'buffer' }, (e, out) =>
			e ? fail(e) : done(out)
		)
	);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const hash = (buf) => createHash('sha256').update(buf).digest('hex');

// The world: the one --world names, else this checkout's, else that of
// the `just groups` running behind portless's grain-world name.

function findWorld() {
	const given = flag('world', process.env.GRAIN_WORLD);
	if (given) return JSON.parse(readFileSync(given, 'utf8'));
	const candidates = [join(ROOT, 'target/groups/world.json')];
	const pids = spawnSync('pgrep', ['-f', 'node groups.mjs']).stdout.toString().trim().split('\n');
	for (const pid of pids.filter(Boolean)) {
		const cwd = spawnSync('lsof', ['-a', '-p', pid, '-d', 'cwd', '-Fn']).stdout.toString();
		const dir = cwd
			.split('\n')
			.find((l) => l.startsWith('n'))
			?.slice(1);
		if (dir) candidates.push(join(dir, '../target/groups/world.json'));
	}
	// portless names grain-serve's pictures by its port: the world on it.
	const routes = JSON.parse(readFileSync(join(process.env.HOME, '.portless/routes.json'), 'utf8'));
	const pictures = routes.find((r) => r.hostname === 'grain-pictures.localtest.me')?.port;
	for (const file of candidates.filter((f) => existsSync(f))) {
		const world = JSON.parse(readFileSync(file, 'utf8'));
		if (!pictures || new URL(world.grainServe).port === String(pictures)) {
			log(`world: ${file}`);
			return world;
		}
	}
	throw new Error(
		'No local world is up behind https://grain-world.localtest.me: start one with `just groups` (harness/README.md), or name its world.json with --world.'
	);
}

const world = findWorld();
const SHELL = world.shell;
const ME = world.accounts[flag('as', 'alice')];
const OTHER = Object.values(world.accounts).find((a) => a.did !== ME.did);
const GROUP = world.groups.find((g) => g.members?.[flag('as', 'alice')]) ?? world.groups[0];
const xrpc = async (method, params = {}) => {
	const res = await fetch(`${world.grainServe}/xrpc/${method}?${new URLSearchParams(params)}`);
	return res.ok ? res.json() : {};
};

// What the routes need that the seed lacks, written once as people write
// it: a gallery of the account's with a place, a camera and a hashtag, a
// story, and the other account's favorite of the gallery.

const PARITY_GALLERY = {
	title: 'Harbor at first light',
	description: 'Fog lifting off the water before the ferries start. #harbor',
	scenes: ['lake', 'ferry', 'firs'],
	location: {
		$type: 'community.lexicon.location.hthree',
		value: '8928308280fffff',
		name: 'San Francisco'
	},
	address: {
		$type: 'community.lexicon.location.address',
		country: 'US',
		region: 'CA',
		locality: 'San Francisco'
	},
	exif: {
		make: 'FUJIFILM',
		model: 'X100V',
		fNumber: 5600000,
		exposureTime: 4000,
		iSO: 200000000,
		focalLengthIn35mmFormat: 35000000,
		dateTimeOriginal: '2026-11-02T07:12:00Z'
	}
};

async function pds(account, method, input, { query, body, type = 'application/json' } = {}) {
	const url = `${world.pds}/xrpc/${method}${query ? `?${new URLSearchParams(query)}` : ''}`;
	const res = await fetch(url, {
		method: query ? 'GET' : 'POST',
		headers: {
			authorization: `Bearer ${await session(world.pds, account)}`,
			...(query ? {} : { 'content-type': type })
		},
		body: query ? undefined : (body ?? JSON.stringify(input))
	});
	if (!res.ok) throw new Error(`${method} as ${account.handle}: ${res.status} ${await res.text()}`);
	return res.json();
}

const records = async (account, collection) =>
	(
		await pds(account, 'com.atproto.repo.listRecords', null, {
			query: { repo: account.did, collection, limit: 100 }
		})
	).records;

async function seedParity() {
	let gallery = (await records(ME, 'social.grain.gallery')).find(
		(r) => r.value.title === PARITY_GALLERY.title
	)?.uri;
	if (!gallery) {
		gallery = await postGallery(world, ME, PARITY_GALLERY);
		log(`seeded: ${ME.handle}'s gallery ${gallery}`);
	}
	let story = (await records(ME, 'social.grain.story'))[0]?.uri;
	if (!story) {
		const { blob } = await pds(ME, 'com.atproto.repo.uploadBlob', null, {
			body: scene('ferry'),
			type: 'image/png'
		});
		story = (
			await pds(ME, 'com.atproto.repo.createRecord', {
				repo: ME.did,
				collection: 'social.grain.story',
				record: {
					$type: 'social.grain.story',
					media: blob,
					aspectRatio: { width: 900, height: 600 },
					location: PARITY_GALLERY.location,
					createdAt: new Date().toISOString()
				}
			})
		).uri;
		log(`seeded: ${ME.handle}'s story ${story}`);
	}
	if (!(await records(OTHER, 'social.grain.favorite')).some((r) => r.value.subject === gallery)) {
		await pds(OTHER, 'com.atproto.repo.createRecord', {
			repo: OTHER.did,
			collection: 'social.grain.favorite',
			record: {
				$type: 'social.grain.favorite',
				subject: gallery,
				createdAt: new Date().toISOString()
			}
		});
		log(`seeded: ${OTHER.handle}'s favorite of it`);
	}
	// grain-serve reads them from Jetstream in a moment.
	let cameras = [];
	let locations = [];
	for (let i = 0; i < 30 && !(cameras.length && locations.length); i++) {
		if (i) await sleep(1000);
		cameras = (await xrpc('social.grain.gallery.getCameras')).cameras ?? [];
		locations = (await xrpc('social.grain.gallery.getLocations')).locations ?? [];
	}
	const rkey = (uri) => uri.split('/').at(-1);
	return { gallery: rkey(gallery), story: rkey(story), camera: cameras[0], location: locations[0] };
}

// The screens: every route of the app file, its parameters filled from
// the world, and Home.

const slug = (pattern) => {
	const [path, query] = pattern.split('?');
	const name =
		path === '/'
			? 'home'
			: path
					.replace(/[{}]/g, '')
					.replace(/^\//, '')
					.replace(/[^a-z0-9.]+/gi, '-');
	return query?.includes('tab=people') ? `${name}-people` : name;
};

function screens(found) {
	const camera = found.camera?.camera ?? found.camera?.name ?? found.camera?.model ?? 'X100V';
	const place = found.location ?? {};
	const params = (pattern) => ({
		actor: /\/(members|rules)$/.test(pattern)
			? GROUP.handle
			: /known-followers|messages\/with/.test(pattern)
				? OTHER.handle
				: ME.handle,
		rkey: pattern.includes('/story/') ? found.story : found.gallery,
		tag: 'harbor',
		name: pattern.startsWith('/location') ? (place.name ?? PARITY_GALLERY.location.name) : camera,
		h3: place.h3Index ?? PARITY_GALLERY.location.value,
		q: pattern.includes('tab=people') ? OTHER.handle.split('.')[0] : 'harbor',
		year: String(new Date().getFullYear()),
		authority: found.convo?.[0],
		key: found.convo?.[1]
	});
	const fill = (pattern) => {
		const p = params(pattern);
		const missing = [...pattern.matchAll(/\{(\w+)\}/g)].map((m) => m[1]).filter((k) => !p[k]);
		if (missing.length) return { why: `the world has no ${missing.join(', ')} for it` };
		return { path: pattern.replace(/\{(\w+)\}/g, (_, k) => encodeURIComponent(p[k])) };
	};
	const patterns = ['/', ...new Set(APP.routes.map((r) => r.path))];
	const all = patterns.map((pattern) => ({ pattern, name: slug(pattern), ...fill(pattern) }));
	all.push({
		pattern: '/profile/{actor}',
		name: 'profile-other',
		path: `/profile/${OTHER.handle}`
	});
	all.push({
		pattern: '/profile/{actor}',
		name: 'profile-group',
		path: `/profile/${GROUP.handle}`
	});
	if (!wanted.length) return all;
	return wanted.flatMap((w) => {
		if (w.startsWith('/') && !w.includes('{') && !patterns.includes(w))
			return [{ pattern: w, name: slug(w).replace(/[^a-z0-9.-]/gi, '-'), path: w }];
		const some = all.filter((s) => s.pattern === w || s.name.includes(w));
		if (!some.length) throw new Error(`No route is ${w}: ${all.map((s) => s.name).join(', ')}`);
		return some;
	});
}

// Waiting for a screen to settle: taken again until three takes a moment
// apart match, so a screen still blank while it reads is not taken for one
// drawn.

async function settled(take, { least = 3000, most = 25_000 } = {}) {
	const started = Date.now();
	await sleep(least);
	let last = hash(await take());
	let same = 0;
	let now;
	while (Date.now() - started < most) {
		await sleep(800);
		now = await take();
		same = hash(now) === last ? same + 1 : 0;
		if (same === 2) return now;
		last = hash(now);
	}
	return now ?? take();
}

// The web.

async function webSignIn(browser, size) {
	const context = await browser.newContext({ ...size, ignoreHTTPSErrors: true });
	const page = await context.newPage();
	await page.goto(`${SHELL}/auth/signin?back=%2F`);
	await page.locator('input[name="handle"]').fill(ME.handle);
	await page.locator('form').getByRole('button', { name: 'Sign in' }).click();
	// HUD's own page, then the PDS's.
	await page.locator('input[name="handle"]').fill(ME.handle);
	await page.getByRole('button', { name: 'Continue' }).click();
	await page.locator('input[type="password"]').fill(ME.password);
	await page.getByRole('button', { name: 'Sign in' }).click();
	await page.getByRole('button', { name: 'Authorize' }).click();
	await page.waitForURL(`${SHELL}/`);
	const state = await context.storageState();
	// The conversation with the other account, as Messages links it.
	await page.goto(`${SHELL}/messages`);
	await page.waitForLoadState('networkidle', { timeout: 15_000 }).catch(() => {});
	const hrefs = await page.$$eval('a[href^="/messages/"]', (as) =>
		as.map((a) => a.getAttribute('href'))
	);
	const convo = hrefs
		.map((h) => h.split('?')[0].split('/').slice(2))
		.find((parts) => parts.length === 2 && parts[0] !== 'with');
	await context.close();
	return { state, convo };
}

async function webShots(browser, state, size, list, scheme) {
	const context = await browser.newContext({
		viewport: { width: size.width, height: size.height },
		deviceScaleFactor: size.scale,
		isMobile: true,
		hasTouch: true,
		colorScheme: scheme,
		ignoreHTTPSErrors: true,
		storageState: state
	});
	const page = await context.newPage();
	for (const screen of list) {
		const file = join(RAW, 'web', `${screen.name}-${scheme}.png`);
		try {
			await page.goto('about:blank');
			await page.goto(SHELL + screen.path);
			await page.waitForLoadState('networkidle', { timeout: 15_000 }).catch(() => {});
			writeFileSync(file, await settled(() => page.screenshot(), { least: 800, most: 15_000 }));
			screen.shots[`web-${scheme}`] = { file, scale: size.scale, top: 0 };
		} catch (e) {
			screen.shots[`web-${scheme}`] = { why: String(e.message).split('\n')[0] };
		}
		log(`web      ${scheme} ${screen.name}`);
	}
	await context.close();
}

// iOS.

/// The simulator's screen, as a PNG.
async function simShot(sim) {
	const file = join(OUT, `ios-screen-${process.pid}.png`);
	await output('xcrun', ['simctl', 'io', sim.udid, 'screenshot', '--type=png', file]);
	return readFileSync(file);
}

function simulator() {
	const booted = JSON.parse(
		run('xcrun', ['simctl', 'list', 'devices', 'booted', '--json']).toString()
	);
	const devices = Object.values(booted.devices).flat();
	const sim = flag('sim')
		? devices.find((d) => d.udid === flag('sim'))
		: devices.find((d) => /iPhone/.test(d.name));
	if (!sim)
		throw new Error(
			`No booted iPhone simulator${flag('sim') ? ` ${flag('sim')}` : ''}: boot one, or name it with --sim.`
		);
	return sim;
}

async function iosPrepare(sim, browser, state) {
	const products = join(ROOT, 'target/parity/ios-build/Build/Products');
	if (!flags.noBuild) {
		log(`ios: building ${BUNDLE} for ${sim.name}`);
		run('xcodegen', ['generate'], {
			cwd: join(ROOT, 'ios'),
			env: { ...process.env, APPLE_TEAM_ID: TEAM, BUNDLE_ID: BUNDLE, GRAIN_SERVER: SHELL }
		});
		const built = spawnSync(
			'xcodebuild',
			[
				...['-project', 'Grain.xcodeproj', '-scheme', 'Grain', '-configuration', 'Debug'],
				...['-destination', `platform=iOS Simulator,id=${sim.udid}`],
				...['-derivedDataPath', '../target/parity/ios-build', 'build-for-testing']
			],
			{ cwd: join(ROOT, 'ios'), maxBuffer: 1 << 28 }
		);
		if (built.status !== 0)
			throw new Error(`xcodebuild: ${built.stdout.toString().split('\n').slice(-30).join('\n')}`);
	}
	// portless's names are https, its CA the one they trust.
	run('xcrun', [
		'simctl',
		'keychain',
		sim.udid,
		'add-root-cert',
		join(process.env.HOME, '.portless/ca.pem')
	]);
	run('xcrun', ['simctl', 'install', sim.udid, join(products, 'Debug-iphonesimulator/Grain.app')]);
	log(`ios: signing in as ${ME.handle} unless signed in`);
	const metrics = join(OUT, 'ios-metrics.json');
	const via = join(OUT, 'ios-sign-in');
	mkdirSync(via, { recursive: true });
	for (const f of ['authorize', 'callback', '../ios-metrics.json'])
		spawnSync('rm', ['-f', join(via, f)]);
	const xctestrun = run('ls', [products])
		.toString()
		.split('\n')
		.find((f) => f.endsWith('.xctestrun'));
	const test = spawn(
		'xcodebuild',
		[
			...['test-without-building', '-xctestrun', join(products, xctestrun)],
			...['-destination', `platform=iOS Simulator,id=${sim.udid}`],
			'-only-testing:GrainUITests/SignInTests/testSignedIn'
		],
		{
			env: {
				...process.env,
				TEST_RUNNER_GRAIN_SERVER: SHELL,
				TEST_RUNNER_GRAIN_TEST_HANDLE: ME.handle,
				TEST_RUNNER_GRAIN_SIGN_IN_VIA: via,
				TEST_RUNNER_GRAIN_PARITY_METRICS: metrics
			}
		}
	);
	let said = '';
	test.stdout.on('data', (d) => (said = (said + d).slice(-20_000)));
	const ended = new Promise((done) => test.on('exit', done));
	// The app asks at <via>/authorize when it signs in; Chromium approves.
	let status;
	while ((status = await Promise.race([ended, sleep(500).then(() => undefined)])) === undefined) {
		const asked = join(via, 'authorize');
		if (!existsSync(asked)) continue;
		const url = readFileSync(asked, 'utf8');
		spawnSync('rm', ['-f', asked]);
		const back = await approve(browser, state, url).catch((e) => {
			test.kill();
			throw e;
		});
		writeFileSync(join(via, 'callback'), back);
	}
	if (status !== 0) throw new Error(`signing in: ${said.split('\n').slice(-30).join('\n')}`);
	return JSON.parse(readFileSync(metrics, 'utf8'));
}

/// The app's authorization request at `url` approved in Chromium as the
/// account, the browser signed in as `state` has it: where it came back to,
/// the app's `place.hud.app:/oauth/callback?…`.
async function approve(browser, state, url) {
	const context = await browser.newContext({ ignoreHTTPSErrors: true, storageState: state });
	const page = await context.newPage();
	let back;
	const seen = (u) => {
		if (u?.startsWith('place.hud.app:')) back = u;
	};
	page.on('response', (r) => seen(r.headers().location));
	page.on('request', (r) => seen(r.url()));
	page.on('framenavigated', (f) => seen(f.url()));
	await page.goto(url).catch(() => {});
	const visible = (l) => l.isVisible().catch(() => false);
	for (let i = 0; i < 120 && !back; i++) {
		const handle = page.locator('input[name="handle"]');
		const password = page.locator('input[type="password"]');
		if (await visible(handle)) {
			await handle.fill(ME.handle);
			await page
				.getByRole('button', { name: 'Continue' })
				.click()
				.catch(() => {});
		} else if (await visible(password)) {
			await password.fill(ME.password);
			await page
				.getByRole('button', { name: 'Sign in' })
				.click()
				.catch(() => {});
		} else {
			for (const name of ['Authorize', 'Accept', 'Allow']) {
				const button = page.getByRole('button', { name, exact: true });
				if (await visible(button)) await button.click().catch(() => {});
			}
		}
		await sleep(500);
	}
	await context.close();
	if (!back) throw new Error(`Approving the app's sign-in at ${url} never came back to it`);
	return back;
}

async function iosShots(sim, metrics, list, scheme) {
	run('xcrun', ['simctl', 'ui', sim.udid, 'appearance', scheme]);
	const take = () => simShot(sim);
	for (const screen of list) {
		const file = join(RAW, 'ios', `${screen.name}-${scheme}.png`);
		try {
			run('xcrun', [
				...['simctl', 'launch', '--terminate-running-process', sim.udid, BUNDLE],
				...['-server', SHELL, '-open', screen.path]
			]);
			writeFileSync(file, await settled(take));
			screen.shots[`ios-${scheme}`] = { file, scale: metrics.scale, top: metrics.top };
		} catch (e) {
			screen.shots[`ios-${scheme}`] = { why: String(e.message).split('\n')[0] };
		}
		log(`ios      ${scheme} ${screen.name}`);
	}
}

// Android.

/// adb on the PATH, else the Android SDK's (ANDROID_HOME, else Android Studio's on a Mac).
const ADB =
	spawnSync('which', ['adb']).status === 0
		? 'adb'
		: join(
				process.env.ANDROID_HOME ?? join(process.env.HOME, 'Library/Android/sdk'),
				'platform-tools/adb'
			);
const adb = (serial, ...args) => run(ADB, ['-s', serial, ...args]);

function emulator() {
	const listed = run(ADB, ['devices']).toString().split('\n').slice(1);
	const serials = listed.filter((l) => /\tdevice$/.test(l)).map((l) => l.split('\t')[0]);
	const serial = flag('serial') ?? (serials.length === 1 ? serials[0] : null);
	if (!serial)
		throw new Error(
			`Name the emulator with --serial: ${serials.length ? serials.join(', ') : 'none is attached'}.`
		);
	return serial;
}

/// What the screen shows, as uiautomator dumps it: each node's text,
/// description, class, package, whether a password, and its centre.
function nodes(serial) {
	const xml = adb(serial, 'exec-out', 'uiautomator', 'dump', '/dev/tty').toString();
	return [...xml.matchAll(/<node ([^>]*?)\/?>/g)].map(([, attrs]) => {
		const at = (k) => attrs.match(new RegExp(`${k}="([^"]*)"`))?.[1] ?? '';
		const [x1, y1, x2, y2] = at('bounds').match(/\d+/g)?.map(Number) ?? [0, 0, 0, 0];
		return {
			text: at('text'),
			desc: at('content-desc'),
			cls: at('class'),
			pkg: at('package'),
			password: at('password') === 'true',
			button: at('class') === 'android.widget.Button' || at('clickable') === 'true',
			x: Math.round((x1 + x2) / 2),
			y: Math.round((y1 + y2) / 2)
		};
	});
}

const tap = (serial, node) => adb(serial, 'shell', 'input', 'tap', String(node.x), String(node.y));

function open(serial, path) {
	adb(serial, 'shell', 'am', 'force-stop', PACKAGE);
	adb(
		serial,
		...['shell', 'am', 'start', '-W', '-n', `${PACKAGE}/social.grain.MainActivity`],
		...['-a', 'android.intent.action.VIEW', '-d', `'https://${APP.domain}${path}'`]
	);
}

async function androidSignIn(serial) {
	open(serial, '/notifications');
	await sleep(4000);
	const offered = nodes(serial).find((n) => n.text === 'Sign in' && n.pkg === PACKAGE);
	if (!offered) return;
	log(`android: signing in as ${ME.handle}`);
	tap(serial, offered);
	await sleep(1500);
	const field = nodes(serial).find((n) => n.desc === 'Your handle' || n.cls.endsWith('EditText'));
	if (!field) throw new Error('No handle field on the sign-in screen');
	tap(serial, field);
	adb(serial, 'shell', 'input', 'text', ME.handle);
	adb(serial, 'shell', 'input', 'keyevent', '66');
	// HUD's page and the PDS's, in Chrome's tab, and Chrome's own first
	// screens on a fresh emulator, until the app is back, signed in.
	const press = [
		'Continue',
		'Sign in',
		'Authorize',
		'Accept',
		'Accept & continue',
		'Use without an account',
		'No thanks',
		'Got it'
	];
	let typed = false;
	for (let i = 0; i < 40; i++) {
		await sleep(1500);
		const now = nodes(serial);
		const password = now.find((n) => n.password);
		if (password && !typed) {
			tap(serial, password);
			adb(serial, 'shell', 'input', 'text', ME.password);
			adb(serial, 'shell', 'input', 'keyevent', '66');
			typed = true;
			continue;
		}
		const inApp = now.length && now.every((n) => n.pkg === PACKAGE);
		if (inApp && !now.some((n) => n.desc === 'Your handle' || n.text === 'Sign in')) return;
		// A button, not the heading of the same word (the PDS's Authorize),
		// scrolled to where it is below the fold.
		const named = now.filter((n) => n.pkg !== PACKAGE && press.includes(n.text || n.desc));
		const button = named.find((n) => n.button);
		const [, high] = adb(serial, 'shell', 'wm', 'size')
			.toString()
			.match(/x(\d+)\s*$/);
		if (button && button.y < Number(high) * 0.92) tap(serial, button);
		else if (named.length) adb(serial, 'shell', 'input', 'swipe', '540', '1800', '540', '600');
	}
	throw new Error('Signing in did not come back to the app');
}

async function androidPrepare(serial) {
	if (!flags.noBuild && !flag('apk')) {
		// At grain.social's minimum versionCode, which the update gate reads
		// from there whatever server the build calls.
		const gate = await fetch('https://grain.social/app-version.json')
			.then((r) => r.json())
			.catch(() => ({}));
		const code = Math.max(17, gate.android?.minimumVersionCode ?? 0);
		log(`android: building the debug build, versionCode ${code}`);
		run('./gradlew', [':app:assembleDebug', '--console=plain', '-q', `-PversionCode=${code}`], {
			cwd: join(ROOT, 'android')
		});
	}
	// The world's names: *.localtest.me is 127.0.0.1 on the emulator too,
	// so 443 there goes to portless's here (binding it takes root), and
	// the PDS's sign-in page is http://localhost:<port>; portless's CA in
	// the user store, which the debug build and Chrome trust.
	adb(serial, 'root');
	adb(serial, 'wait-for-device');
	const port = new URL(world.pds).port;
	adb(serial, 'reverse', 'tcp:443', 'tcp:443');
	adb(serial, 'reverse', `tcp:${port}`, `tcp:${port}`);
	const ca = join(process.env.HOME, '.portless/ca.pem');
	const name = `${run('openssl', ['x509', '-inform', 'PEM', '-subject_hash_old', '-in', ca, '-noout']).toString().trim()}.0`;
	const added = `/data/misc/user/0/cacerts-added/${name}`;
	adb(serial, 'push', ca, `/data/local/tmp/${name}`);
	adb(
		serial,
		'shell',
		`mkdir -p /data/misc/user/0/cacerts-added && cp /data/local/tmp/${name} ${added} && chown system:system ${added} && chmod 644 ${added}`
	);
	// --apk installs a debug build made elsewhere, as another checkout's.
	adb(
		serial,
		'install',
		'-r',
		resolve(flag('apk', join(ROOT, 'android/app/build/outputs/apk/debug/app-debug.apk')))
	);
	// Screens settle without the system's animations between them.
	for (const scale of [
		'window_animation_scale',
		'transition_animation_scale',
		'animator_duration_scale'
	])
		adb(serial, 'shell', 'settings', 'put', 'global', scale, '0');
	adb(
		serial,
		'shell',
		'am',
		'start',
		'-W',
		'-n',
		`${PACKAGE}/social.grain.MainActivity`,
		'--es',
		'server',
		SHELL
	);
	const density = Number(
		adb(serial, 'shell', 'wm', 'density')
			.toString()
			.match(/(\d+)\s*$/)[1]
	);
	const windows = adb(serial, 'shell', 'dumpsys', 'window').toString();
	const bar = windows.match(/type=statusBars[^\n]*?frame=\[\d+,\d+\]\[\d+,(\d+)\]/)?.[1];
	const scale = density / 160;
	const top = Number(bar ?? Math.ceil(24 * scale)) / scale;
	const [w, h] = adb(serial, 'shell', 'wm', 'size')
		.toString()
		.match(/(\d+)x(\d+)\s*$/)
		.slice(1)
		.map(Number);
	const model = adb(serial, 'shell', 'getprop', 'ro.product.model').toString().trim();
	return {
		width: Math.round(w / scale),
		height: Math.round(h / scale - top),
		top,
		scale,
		label: `${model} (${serial})`
	};
}

async function androidShots(serial, metrics, list, scheme) {
	adb(serial, 'shell', 'cmd', 'uimode', 'night', scheme === 'dark' ? 'yes' : 'no');
	const take = () => output(ADB, ['-s', serial, 'exec-out', 'screencap', '-p']);
	for (const screen of list) {
		const file = join(RAW, 'android', `${screen.name}-${scheme}.png`);
		try {
			open(serial, screen.path);
			writeFileSync(file, await settled(take));
			screen.shots[`android-${scheme}`] = { file, scale: metrics.scale, top: metrics.top };
		} catch (e) {
			screen.shots[`android-${scheme}`] = { why: String(e.message).split('\n')[0] };
		}
		log(`android  ${scheme} ${screen.name}`);
	}
}

// The triptychs and the index.

const PLATFORM_NAMES = { web: 'Web', ios: 'iOS', android: 'Android' };

function panel(platform, shot, width, height, label) {
	const head = `<figcaption>${PLATFORM_NAMES[platform]}${label ? ` · ${label}` : ''}</figcaption>`;
	if (!shot?.file) {
		const why = shot?.why ?? (PLATFORMS.includes(platform) ? 'not taken' : 'not asked for');
		return `<figure>${head}<div class="frame missing" style="width:${width}px;height:${height}px">${why.replace(/</g, '&lt;')}</div></figure>`;
	}
	const png = readFileSync(shot.file).toString('base64');
	// One point (dp, CSS pixel) to one pixel here, cropped below the status bar.
	return `<figure>${head}<div class="frame" style="width:${width}px;height:${height}px"><img src="data:image/png;base64,${png}" style="width:${width}px;margin-top:-${shot.top}px"></div></figure>`;
}

async function compose(browser, list, sizes, labels) {
	const page = await browser.newPage({
		deviceScaleFactor: 2,
		viewport: { width: 1400, height: 1000 }
	});
	const height = Math.max(sizes.web.height, sizes.ios.height, sizes.android.height);
	for (const screen of list) {
		for (const scheme of SCHEMES) {
			const dark = scheme === 'dark';
			const html = `<!doctype html><meta charset="utf-8"><style>
				body{margin:0;padding:16px;background:${dark ? '#111' : '#eee'};color:${dark ? '#ddd' : '#222'};font:13px -apple-system,system-ui,sans-serif;display:inline-block}
				h1{font-size:15px;margin:0 0 10px}h1 code{font-weight:400;opacity:.7}
				.row{display:flex;gap:16px;align-items:flex-start}figure{margin:0}figcaption{margin-bottom:6px;opacity:.8}
				.frame{overflow:hidden;border-radius:6px;outline:1px solid ${dark ? '#333' : '#ccc'};background:${dark ? '#000' : '#fff'}}
				.missing{display:flex;align-items:center;justify-content:center;text-align:center;padding:0 24px;box-sizing:border-box;opacity:.6}
				img{display:block}</style>
				<h1>${screen.name} · ${scheme} <code>${screen.path ?? screen.pattern}</code></h1>
				<div class="row">${['web', 'ios', 'android']
					.map((p) =>
						panel(
							p,
							screen.shots[`${p}-${scheme}`],
							sizes[p].width,
							Math.min(height, sizes[p].height),
							labels[p]
						)
					)
					.join('')}</div>`;
			await page.setContent(html, { waitUntil: 'load' });
			const file = join(OUT, `${screen.name}-${scheme}.png`);
			await page.locator('body').screenshot({ path: file });
			screen.triptychs = { ...screen.triptychs, [scheme]: `${screen.name}-${scheme}.png` };
		}
	}
	await page.close();
}

function index(list, labels) {
	const rows = list
		.map(
			(
				s
			) => `<section id="${s.name}"><h2><a href="#${s.name}">${s.name}</a> <code>${s.path ?? s.pattern}</code></h2>
			${
				s.why
					? `<p>Not taken: ${s.why}.</p>`
					: SCHEMES.map(
							(scheme) =>
								`<a href="${s.triptychs?.[scheme]}"><img loading="lazy" src="${s.triptychs?.[scheme]}" alt="${s.name} ${scheme}"></a>`
						).join('')
			}</section>`
		)
		.join('\n');
	const html = `<!doctype html><meta charset="utf-8"><title>grain parity</title><style>
		body{margin:0;padding:24px;background:#181818;color:#ddd;font:14px -apple-system,system-ui,sans-serif}
		a{color:#9cf}code{opacity:.7;font-size:12px}nav a{margin-right:10px;line-height:1.8}
		section{margin:28px 0}section img{width:calc(50% - 8px);margin-right:8px;vertical-align:top}</style>
		<h1>grain parity</h1>
		<p>${new Date().toISOString()} · signed in as ${ME.handle} on ${SHELL} · web ${labels.web}, iOS ${labels.ios}, Android ${labels.android}</p>
		<nav>${list.map((s) => `<a href="#${s.name}">${s.name}</a>`).join(' ')}</nav>
		${rows}`;
	writeFileSync(join(OUT, 'index.html'), html);
	writeFileSync(
		join(OUT, 'parity.json'),
		JSON.stringify(
			list.map(({ name, pattern, path, why, shots }) => ({
				name,
				pattern,
				path,
				why,
				shots: Object.fromEntries(Object.entries(shots).map(([k, v]) => [k, v.file ?? v.why]))
			})),
			null,
			'\t'
		)
	);
}

// The run.

/// What a platform's shots were taken at, kept beside them: its screen's
/// size in points less the status bar (`width`, `height`), the status bar
/// (`top`), its scale and its name. A platform this run leaves out (--only)
/// is shown as an earlier run took it, where one did.
const kept = (platform) => join(RAW, platform, 'platform.json');
const keep = (platform, metrics) => writeFileSync(kept(platform), JSON.stringify(metrics));
const earlier = (platform) =>
	existsSync(kept(platform)) ? JSON.parse(readFileSync(kept(platform), 'utf8')) : null;

const browser = await chromium.launch();
const found = await seedParity();
const signedIn = await webSignIn(browser, { viewport: { width: 402, height: 812 } });
found.convo = signedIn.convo;
const list = screens(found).map((s) => ({ ...s, shots: {} }));
for (const s of list.filter((s) => s.why)) log(`skipped  ${s.name}: ${s.why}`);
const todo = list.filter((s) => s.path);

const platforms = {};
let sim;
if (PLATFORMS.includes('ios')) {
	sim = simulator();
	const metrics = await iosPrepare(sim, browser, signedIn.state);
	const png = await simShot(sim);
	platforms.ios = {
		width: Math.round(metrics.width),
		height: Math.round(metrics.height - metrics.top),
		top: metrics.top,
		scale: png.readUInt32BE(16) / metrics.width,
		label: sim.name
	};
} else platforms.ios = earlier('ios');
let serial;
if (PLATFORMS.includes('android')) {
	serial = emulator();
	platforms.android = await androidPrepare(serial);
	await androidSignIn(serial);
} else platforms.android = earlier('android');
// The web at the simulator's size, less its status bar, else the emulator's.
const phone = platforms.ios ?? platforms.android ?? { width: 402, height: 812, scale: 3 };
platforms.web = {
	width: phone.width,
	height: phone.height,
	top: 0,
	scale: phone.scale,
	label: `Chromium ${phone.width}×${phone.height}`
};
for (const p of PLATFORMS) keep(p, platforms[p]);

// One platform at a time, a simulator and an emulator drawing at once
// being more than a laptop takes; the simulator's appearance and the
// emulator's night mode put back as they were after.
if (PLATFORMS.includes('web'))
	for (const scheme of SCHEMES)
		await webShots(browser, signedIn.state, platforms.web, todo, scheme);
if (PLATFORMS.includes('ios')) {
	const was = run('xcrun', ['simctl', 'ui', sim.udid, 'appearance']).toString().trim();
	for (const scheme of SCHEMES) await iosShots(sim, platforms.ios, todo, scheme);
	if (was === 'dark' || was === 'light')
		run('xcrun', ['simctl', 'ui', sim.udid, 'appearance', was]);
}
if (PLATFORMS.includes('android')) {
	const was = adb(serial, 'shell', 'cmd', 'uimode', 'night')
		.toString()
		.match(/: (\w+)/)?.[1];
	for (const scheme of SCHEMES) await androidShots(serial, platforms.android, todo, scheme);
	if (was) adb(serial, 'shell', 'cmd', 'uimode', 'night', was);
}
// What this run left out, as an earlier one took it.
for (const p of ['web', 'ios', 'android'].filter((p) => !PLATFORMS.includes(p) && platforms[p])) {
	for (const screen of todo) {
		for (const scheme of SCHEMES) {
			const file = join(RAW, p, `${screen.name}-${scheme}.png`);
			if (existsSync(file)) screen.shots[`${p}-${scheme}`] = { file, ...platforms[p] };
		}
	}
	platforms[p].label += ', an earlier run';
}
const sizes = Object.fromEntries(
	['web', 'ios', 'android'].map((p) => [p, platforms[p] ?? { width: 411, height: 840 }])
);
const labels = Object.fromEntries(
	['web', 'ios', 'android'].map((p) => [p, platforms[p]?.label ?? ''])
);
await compose(browser, todo, sizes, labels);
index(list, labels);
await browser.close();
log(`\n${todo.length} screens × ${SCHEMES.length} schemes: ${join(OUT, 'index.html')}`);
