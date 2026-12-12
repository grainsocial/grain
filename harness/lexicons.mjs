// The lexicons, as the Lexicon Style Guide and AGENTS.md ("Lexicons") ask:
// goat's lint, less the warnings kept on purpose; what that lint does not
// see; and that each one evolves from what `base` has only as atproto's
// Lexicon evolution allows, since a schema already published has records
// and clients written to it out there.
//
//   node harness/lexicons.mjs [base]    base: a git revision; where this
//                                       branch left origin/main if that
//                                       exists, else none
//
// Prints each problem as `nsid#def.path: what`, failing if there is any.
//
// It reads grain's own, under lexicons/social/grain, less those grain-serve
// does not serve (UNSERVED), which are kept as published rather than
// brought up to the guide: unspecced/, the admin methods grain-serve
// does not answer, and the old pages' writes. The other namespaces under
// lexicons/ are copies of others' schemas, theirs to keep.

import { execFileSync } from 'node:child_process';
import { readdirSync, readFileSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const root = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const dir = join(root, 'lexicons', 'social', 'grain');

// What grain-serve does not serve, by path under lexicons/social/grain,
// a directory ending in `/`. Each comes out of here as grain-serve
// answers it.
const UNSERVED = [
	'unspecced/',
	'admin/actOnReview.json',
	'admin/getInfo.json',
	'admin/getReviewQueue.json',
	'admin/getReviewStats.json',
	'admin/listRepos.json',
	'admin/removeRepos.json',
	'admin/searchRecords.json',
	'admin/startScan.json',
	// The old pages' writes, by their session cookie, which grain-serve
	// made at the account's PDS with the session it held for it: gone with
	// those pages and their login on 2026-12-01. Every client now writes at
	// its own PDS and calls sync.refreshRecords (and gallery.getDeletionPlan
	// before deleting a gallery).
	'repo/',
	'gallery/deleteGallery.json'
];
const unserved = (file) => {
	const at = relative(dir, file).split('\\').join('/');
	return UNSERVED.some((o) => (o.endsWith('/') ? at.startsWith(o) : at === o));
};

/// Every lexicon file under `d` this checks, by its absolute path.
const files = (d) =>
	readdirSync(d, { withFileTypes: true }).flatMap((e) =>
		e.isDirectory()
			? files(join(d, e.name))
			: e.name.endsWith('.json') && !unserved(join(d, e.name))
				? [join(d, e.name)]
				: []
	);

const git = (...args) =>
	execFileSync('git', args, { cwd: root, encoding: 'utf8', stdio: ['ignore', 'pipe', 'ignore'] });

// What is published is main's (publish-lexicons.yml). A branch is judged
// from where it left main, on what it changed: a feature branch behind
// main has not taken back what main added since. A pull into main is
// checked merged with it, so that is main itself.
const base =
	process.argv[2] ??
	(() => {
		try {
			return git('merge-base', 'HEAD', 'origin/main').trim();
		} catch {
			return null;
		}
	})();

// Arrays of bare values kept on purpose: refreshRecords takes `uris` as
// opensocial's fyi.opensocial.refreshRecords does, so a client such as
// HUD, whose app file names the method to call after a write, calls
// either host alike. A record's URI is all it ever names. A gallery's
// `langs` is app.bsky.feed.post's, language tags as atproto's records
// carry them, which HUD's composer writes and a cross-post copies as is.
const bareKept = new Set([
	'social.grain.sync.refreshRecords#main.input.uris',
	'social.grain.gallery#main.record.langs'
]);

// What this branch has that the guide would have otherwise, not yet
// published (none of it is on main), each to be fixed before it is, or
// to come out of here with a reason to keep it. Once fixed, an entry
// matches nothing and goes.
// - Spaces' and pools' inputs, which the pulls bringing them to
//   grain-serve bound.
// - Arrays of bare values that grain-serve and the web already read and
//   write: each made an array of objects in a pull of its own, with the
//   code on both sides.
const PENDING = new Set([
	'social.grain.group.deleteComment#main.input.rkey',
	'social.grain.group.deleteGallery#main.input.rkey',
	'social.grain.group.defs#photoInput.alt',
	'social.grain.server.getSpaceSupport#main.output.missing',
	'social.grain.admin.defs#reviewItem.classifiers',
	'social.grain.gallery.defs#cameraItem.thumbs',
	'social.grain.gallery.defs#locationItem.h3Cells',
	'social.grain.gallery.defs#locationItem.thumbs',
	'social.grain.story.markViewed#main.input.stories',
	'social.grain.sync.indexRecords#main.input.uris',
	'social.grain.sync.indexRecords#main.output.indexed',
	'social.grain.sync.indexRecords#main.output.notFound'
]);

const problems = [];
const say = (at, what) => PENDING.has(at) || problems.push(`${at}: ${what}`);

const checked = files(dir);
const docs = new Map(checked.map((f) => [f, JSON.parse(readFileSync(f, 'utf8'))]));

// goat (github.com/bluesky-social/goat), one finding a line, less what is
// kept on purpose:
// - `id` and `type` as field names, which goat warns are reserved
//   somewhere: they are what Bluesky's own views name them (a report's
//   `id`, a label definition's), and published.
// - permissioned spaces, which goat v0.2.6 does not know: a schema of
//   `type: space` it cannot parse, and the `space` resource of a
//   permission set. Those are linted by hand until goat does.
const kept = new Set([
	'field-name-syntax',
	'lexicon-schema unsupported permission resource: space'
]);
const spaces = checked.filter((f) => docs.get(f).defs?.main?.type === 'space');
let linted;
try {
	const args = [
		'lex',
		'lint',
		'--json',
		...checked.filter((f) => !spaces.includes(f)).map((f) => relative(root, f))
	];
	linted = execFileSync('goat', args, {
		cwd: root,
		encoding: 'utf8',
		stdio: ['ignore', 'pipe', 'ignore']
	});
} catch (e) {
	if (e.code === 'ENOENT') {
		console.log(
			'goat is not installed: brew install goat, or a release from github.com/bluesky-social/goat'
		);
		process.exit(1);
	}
	linted = e.stdout;
}
for (const line of linted.split('\n').filter(Boolean)) {
	const found = JSON.parse(line);
	const name = found['lint-name'];
	if (kept.has(name) || kept.has(`${name} ${found.message}`)) continue;
	say(found.nsid, `${name}: ${found.message}`);
}

/// Walks every schema in `def`, calling `visit(schema, path)`.
const walk = (schema, path, visit) => {
	if (!schema || typeof schema !== 'object') return;
	visit(schema, path);
	if (schema.record) walk(schema.record, `${path}.record`, visit);
	for (const [k, v] of Object.entries(schema.properties ?? {})) walk(v, `${path}.${k}`, visit);
	if (schema.items) walk(schema.items, `${path}[]`, visit);
	for (const part of ['parameters', 'input', 'output', 'message']) {
		const p = schema[part];
		if (p) walk(p.schema ?? p, `${path}.${part}`, visit);
	}
};

/// The lexicon files `base` has that this checks, by path from the root.
const published = () =>
	git('ls-tree', '-r', '--name-only', base, '--', relative(root, dir))
		.split('\n')
		.filter((f) => f.endsWith('.json') && !unserved(join(root, f)));

// Every schema's path in `base`. What would narrow one of these is left as
// it is: it is published, and evolves only as the spec allows (below).
const paths = new Set();
if (base) {
	for (const file of published()) {
		const before = JSON.parse(git('show', `${base}:${file}`));
		for (const [name, def] of Object.entries(before.defs ?? {}))
			walk(def, `${before.id}#${name}`, (_, path) => paths.add(path));
	}
}

// What people write: records, what is sent in, and every shape either
// names, followed through its refs. What the server answers it bounds
// itself, wherever the shape is defined: a defs file of grain's holds
// answers' items as often as records' parts.
const defOf = new Map();
for (const doc of docs.values())
	for (const [name, def] of Object.entries(doc.defs ?? {})) defOf.set(`${doc.id}#${name}`, def);
const written = new Set();
const follow = (schema, id) =>
	walk(schema, id, (s) => {
		for (const r of [s.ref, ...(s.refs ?? [])].filter(Boolean)) {
			const at = r.startsWith('#') ? `${id.split('#')[0]}${r}` : r.includes('#') ? r : `${r}#main`;
			if (written.has(at) || !defOf.has(at)) continue;
			written.add(at);
			follow(defOf.get(at), at);
		}
	});
for (const doc of docs.values()) {
	const main = doc.defs?.main;
	if (main?.type === 'record') {
		written.add(`${doc.id}#main`);
		follow(main, `${doc.id}#main`);
	}
	if (main?.input?.schema) follow(main.input.schema, `${doc.id}#main`);
}

// The style AGENTS.md asks for, of every schema now; of what bounds or
// retypes a field, of those new since `base`.
const now = new Map();
for (const [file, doc] of docs) {
	now.set(relative(root, file), doc);
	for (const [name, def] of Object.entries(doc.defs ?? {})) {
		const at = `${doc.id}#${name}`;
		if (name === 'main' && !def.description) say(at, 'a main def needs a description');
		walk(def, at, (s, path) => {
			const kept = written.has(at) || path.includes('.input');
			const fresh = !paths.has(path);
			if (s.enum) say(path, 'knownValues, not enum: an enum can never grow');
			if (
				kept &&
				fresh &&
				s.type === 'string' &&
				!s.format &&
				!s.enum &&
				!s.knownValues &&
				s.maxLength === undefined &&
				s.const === undefined
			)
				say(path, 'a string without a format needs a maxLength');
			if (s.type === 'union' && s.closed) say(path, 'unions stay open');
			// A handle shown beside the account's DID, as Bluesky's views show
			// one, names no one by it.
			const props = Object.entries(s.properties ?? {});
			const did = props.some(([, p]) => p.format === 'did');
			for (const [k, p] of props)
				if (fresh && !did && p.type === 'string' && p.format === 'handle')
					say(`${path}.${k}`, 'accounts by DID, not handle');
		});
	}
}

// What each schema in `base` was, against what it is now, by atproto's
// rules for a Lexicon's evolution (https://atproto.com/specs/lexicon,
// "Lexicon Evolution"): old data stays valid under the new schema and new
// data under the old. So new fields are optional; a required field is
// never removed, nor made optional; an optional one may go, though the
// spec would rather it stayed, marked deprecated. No type changes. A closed
// union, an enum, a const and a limit (a length, a size, an integer's
// range) never change, added, removed, raised or lowered; an open union
// may gain types and lose them, as its data names its own. A rename is a
// field removed and another added: it passes where the old one was
// optional, as the spec cannot tell them apart either, and is refused
// where it was required.
const shape = (s) =>
	JSON.stringify({ type: s.type, format: s.format, ref: s.ref, refs: s.refs?.slice().sort() });
const LIMITS = [
	'maxLength',
	'minLength',
	'maxGraphemes',
	'minGraphemes',
	'maxSize',
	'maximum',
	'minimum'
];
const loosened = (before, after, path) => {
	if (!before || !after) return;
	if (shape(before) !== shape(after) && !(before.type === 'union' && after.type === 'union')) {
		say(path, `was ${shape(before)}, now ${shape(after)}: a field is never retyped`);
		return;
	}
	if (before.type === 'union' && (before.closed || after.closed)) {
		const [b, a] = [before.refs ?? [], after.refs ?? []];
		if (before.closed !== after.closed || b.length !== a.length || b.some((r) => !a.includes(r)))
			say(path, 'a closed union never changes');
	}
	for (const k of LIMITS)
		if (before[k] !== after[k])
			say(
				path,
				`${k} went from ${before[k] ?? 'none'} to ${after[k] ?? 'none'}: a limit never changes`
			);
	if ((before.enum || after.enum) && JSON.stringify(before.enum) !== JSON.stringify(after.enum))
		say(path, 'an enum never changes');
	if (before.const !== undefined && after.const !== before.const)
		say(path, 'a const never changes');
	const [was, is] = [new Set(before.required ?? []), new Set(after.required ?? [])];
	for (const r of is) if (!was.has(r)) say(path, `${r} is required now: only new optional fields`);
	for (const r of was)
		if (!is.has(r))
			say(
				path,
				after.properties?.[r]
					? `${r} is optional now: a required field stays so`
					: `${r} was required: a required field is never removed`
			);
	for (const [k, v] of Object.entries(before.properties ?? {}))
		if (after.properties?.[k]) loosened(v, after.properties[k], `${path}.${k}`);
	loosened(before.items, after.items, `${path}[]`);
	loosened(before.record, after.record, `${path}.record`);
	for (const part of ['parameters', 'input', 'output', 'message']) {
		const b = before[part]?.schema ?? before[part];
		const a = after[part]?.schema ?? after[part];
		if (b && !a) say(`${path}.${part}`, 'removed');
		else if (b?.type) loosened(b, a, `${path}.${part}`);
	}
};

// Schemas taken out on purpose, each named here as it goes, which a
// change may remove: what is said of each is why.
const RETIRED = new Set([
	// The opensocial prototype's groups: a group's own repo held its pool's
	// items and declines, a member acting as it accepted each submission,
	// and grain-serve served its pool through these methods. Groups are
	// now run by their group-host (org.atgrp), which grain-serve reads as
	// an app the group installed: nothing calls these, and what records of
	// them were written stay in their authors' repos, read by nothing. The
	// pool's space type is social.grain.group.pool, its policy the host's.
	'social.grain.group',
	'social.grain.group.item',
	'social.grain.group.decline',
	'social.grain.group.createComment',
	'social.grain.group.createGallery',
	'social.grain.group.createGroup',
	'social.grain.group.deleteComment',
	'social.grain.group.deleteGallery',
	'social.grain.group.getGallery',
	'social.grain.group.getGroup',
	'social.grain.group.getGroupHost',
	'social.grain.group.getSubmissions',
	'social.grain.group.joinGroup',
	'social.grain.group.leaveGroup',
	'social.grain.group.listFeed',
	'social.grain.group.listGalleries',
	'social.grain.group.putFavorite',
	// A permission set of the pool's space alone, which nothing asked for:
	// social.grain.authFull grants the pool, as it grants the rest of what
	// Grain writes, so a sign-in shows Grain once.
	'social.grain.basePermissions',
	// A gallery of its own author's, shared with whom they chose, as a
	// space anchored on them: the old pages' feature, which the web never
	// had, and which nothing reads, writes or asks a scope of. A group's
	// members-only galleries are its pool, social.grain.group.pool.
	'social.grain.privateGallery'
]);

if (base) {
	for (const file of published()) {
		const before = JSON.parse(git('show', `${base}:${file}`));
		const after = now.get(file);
		if (!after && RETIRED.has(before.id)) continue;
		if (!after) {
			say(before.id, `removed since ${base}`);
			continue;
		}
		for (const [name, def] of Object.entries(before.defs ?? {})) {
			const at = `${before.id}#${name}`;
			if (!after.defs?.[name]) say(at, `removed since ${base}`);
			else loosened(def, after.defs[name], at);
		}
	}
}

// Arrays hold objects, which can grow fields, rather than bare values,
// which cannot: of arrays new since `base`, as those before it are kept.
// A query's parameters are the exception: XRPC lets them hold only values.
if (base) {
	for (const doc of now.values()) {
		for (const [name, def] of Object.entries(doc.defs ?? {})) {
			walk(def, `${doc.id}#${name}`, (s, path) => {
				const param = path.includes('.parameters.');
				const bare =
					s.type === 'array' && !param && !['object', 'ref', 'union'].includes(s.items?.type);
				if (bare && !paths.has(path) && !bareKept.has(path))
					say(path, 'an array holds objects, which can grow, not bare values');
			});
		}
	}
}

for (const p of problems) console.log(p);
if (problems.length) process.exit(1);
console.log(
	`lexicons: as the guide asks${base ? `, and evolved as the spec allows since ${base}` : ''}`
);
