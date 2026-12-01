// Grain's own rules for the app HUD loads from next/, past what HUD checks
// itself (`hud check next`, which the next check runs first, loads it as
// hud-next does and refuses all it would refuse): that each view is a
// place.hud.view of Grain's named for its file (grain-*.json), and no two
// answer the same method; that each footer link and sign-in screen link to
// a path opens a page or a route; that the first route naming a record is
// its own screen; that each permission set it names
// (`permissions`) is one of grain's lexicons and grants the collections
// under its namespace the views write (with the parts they share,
// parts/), in the repository and in spaces of a type under it (HUD asks
// for those through the set alone), and the methods under it they, push
// and refresh call at its service (a set grants nothing outside its
// namespace); that each font
// file its look names (`look.fonts.faces`) is under static/fonts/, named
// by the start of its SHA-256, as serve.js keeps it for good; and that
// lexicons/, the lexicons HUD checks the views against and serves them
// with, is the repository's lexicons/social/grain as it is, file for file.
// `node check-apps.mjs` in next/; after a change to
// ../lexicons/social/grain, copy it over:
// `rm -rf lexicons/social/grain && cp -R ../lexicons/social/grain lexicons/social/`.
import { createHash } from "node:crypto";
import { readFileSync, readdirSync } from "node:fs";
import { join, relative } from "node:path";
import { fileURLToPath } from "node:url";

const fail = [];
const read = (f) => {
  try { return JSON.parse(readFileSync(new URL(f, import.meta.url), "utf8")); }
  catch (e) { fail.push(`${f}: ${e.message}`); return null; }
};

const methods = new Map();
const writes = new Map(); // collection -> view file
const spaceWrites = new Map(); // "space type collection" -> view file
const calls = new Map(); // "method service" -> where
const gather = (o, f) => {
  if (Array.isArray(o)) return o.forEach((x) => gather(x, f));
  if (!o || typeof o !== "object") return;
  const wrote = (w) => {
    if (typeof w?.collection !== "string") return;
    if (typeof w.space?.type === "string") spaceWrites.set(`${w.space.type} ${w.collection}`, f);
    else writes.set(w.collection, f);
  };
  wrote(o.create);
  if (Array.isArray(o.writes)) o.writes.forEach(wrote);
  if (typeof o.method === "string" && typeof o.service === "string") calls.set(`${o.method} ${o.service}`, f);
  for (const v of Object.values(o)) gather(v, f);
};
const files = readdirSync(new URL("views/", import.meta.url)).filter((f) => f.endsWith(".json"));
for (const f of files) {
  const v = read(`views/${f}`);
  if (!v) continue;
  if (!/^grain-[a-z0-9-]+\.json$/.test(f)) fail.push(`views/${f}: not named grain-<id>.json`);
  if (v.$type !== "place.hud.view") fail.push(`views/${f}: $type is not place.hud.view`);
  if (v.app !== "Grain") fail.push(`views/${f}: app is not Grain`);
  if (!v.method && v.domain !== "grain.social") fail.push(`views/${f}: neither a method nor grain.social's`);
  if (v.method) {
    if (methods.has(v.method)) fail.push(`views/${f}: ${v.method} is answered by ${methods.get(v.method)} too`);
    methods.set(v.method, f);
  }
  gather(v, `views/${f}`);
}

// The parts the views share, placed in them as HUD loads them: what a
// part writes and calls, its views do.
const parts = readdirSync(new URL("parts/", import.meta.url)).filter((f) => f.endsWith(".json"));
for (const f of parts) {
  const p = read(`parts/${f}`);
  if (p) gather(p, `parts/${f}`);
}

const app = read("grain.social.json");
const own = new Set((app?.pages ?? []).map((p) => p.path));
const shapeOf = (p) => p.split("?")[0].split("/");
const routed = (path) => (app?.routes ?? []).some((r) => {
  const want = shapeOf(r.path);
  const have = shapeOf(path);
  return want.length === have.length && want.every((s, j) => s === have[j] || /^\{.*\}$/.test(s));
});
for (const [i, link] of (app?.frame?.links ?? []).entries())
  if (link.href?.startsWith("/") && !own.has(link.href) && !routed(link.href)) fail.push(`grain.social.json frame.links[${i}]: no page or route has ${link.href}`);
for (const k of ["text", "legal"])
  for (const [, href] of (app?.signIn?.[k] ?? "").matchAll(/\]\(([^)]*)\)/g))
    if (href.startsWith("/") ? href.startsWith("//") || (!own.has(href) && !routed(href)) : !href.startsWith("https://"))
      fail.push(`grain.social.json signIn.${k}: no page or route has ${href}`);

// A record's screen is the first route whose call names it, as the shells
// find it: so a gallery just posted opens there, and that route's path
// ends at the record (not its favorited-by).
const naming = new Map(); // at:// pattern -> first route's path
for (const r of app?.routes ?? [])
  for (const uri of JSON.stringify(r.call ?? {}).match(/at:\/\/[^"]*\}/g) ?? [])
    if (!naming.has(uri)) naming.set(uri, r.path);
for (const [uri, path] of naming)
  if (!path.split("?")[0].endsWith(`/${uri.split("/").at(-1)}`))
    fail.push(`grain.social.json routes: ${path} is the first route naming ${uri}, so a record just written opens there, not on its own screen`);

for (const k of ["register", "unregister"]) {
  const m = app?.push?.[k];
  if (typeof m?.method === "string" && typeof m.service === "string") calls.set(`${m.method} ${m.service}`, `grain.social.json push.${k}`);
}
if (typeof app?.refresh?.method === "string" && typeof app.refresh.service === "string")
  calls.set(`${app.refresh.method} ${app.refresh.service}`, "grain.social.json refresh");
for (const [i, { include, service } = {}] of (Array.isArray(app?.permissions) ? app.permissions : []).entries()) {
  const at = `grain.social.json permissions[${i}]`;
  if (typeof include !== "string" || !include.startsWith("social.grain.")) { fail.push(`${at}.include: not one of grain's lexicons: ${include}`); continue; }
  const doc = read(`../lexicons/${include.split(".").join("/")}.json`);
  if (!doc) continue;
  if (doc.defs?.main?.type !== "permission-set") { fail.push(`${at}: ${include} is no permission-set`); continue; }
  const perms = doc.defs.main.permissions ?? [];
  const needed = (nsid) => nsid.startsWith(include.split(".").slice(0, -1).join(".") + ".");
  const repo = new Set(perms.filter((p) => p.resource === "repo" && !p.action).flatMap((p) => p.collection ?? []));
  for (const [collection, f] of writes)
    if (needed(collection) && !repo.has(collection)) fail.push(`${f}: writes ${collection}, which ${include} grants no repo permission (all actions) for`);
  // A space's writes: create, update and delete of the collection, as HUD
  // asks them, by a permission naming its type for any authority.
  const writing = ["create", "update", "delete"];
  const spaces = perms.filter((p) => p.resource === "space" && p.authority === "*" && writing.every((a) => p.action?.includes(a)));
  for (const [key, f] of spaceWrites) {
    const [type, collection] = key.split(" ");
    if (needed(type) && !spaces.some((p) => p.spaceType === type && p.collection?.includes(collection)))
      fail.push(`${f}: writes ${collection} in ${type}, which ${include} grants no space permission (create, update, delete, any authority) for`);
  }
  if (typeof service !== "string") continue;
  const rpc = new Set(perms.filter((p) => p.resource === "rpc" && p.inheritAud === true).flatMap((p) => p.lxm ?? []));
  for (const [key, f] of calls) {
    const [method, s] = key.split(" ");
    if (s === service && needed(method) && !rpc.has(method)) fail.push(`${f}: calls ${method} at ${service}, which ${include} grants no rpc permission (inheritAud) for`);
  }
}

// Each font file under static/fonts/, named <name>.<first 8 hex of its SHA-256>.woff2.
for (const [i, { src } = {}] of (app?.look?.fonts?.faces ?? []).entries()) {
  if (src === undefined) continue;
  const at = `grain.social.json look.fonts.faces[${i}].src`;
  const hash = /^\/fonts\/[a-z0-9-]+\.([0-9a-f]{8})\.woff2$/.exec(src)?.[1];
  if (!hash) { fail.push(`${at}: not /fonts/<name>.<hash>.woff2: ${src}`); continue; }
  let file;
  try { file = readFileSync(new URL(`static${src}`, import.meta.url)); }
  catch { fail.push(`${at}: no static${src}`); continue; }
  if (!createHash("sha256").update(file).digest("hex").startsWith(hash)) fail.push(`${at}: its name's hash isn't its SHA-256's start`);
}

// lexicons/social/grain against ../lexicons/social/grain, file for file.
const tree = (dir) => {
  const at = fileURLToPath(new URL(dir, import.meta.url));
  return readdirSync(at, { recursive: true, withFileTypes: true })
    .filter((e) => e.isFile())
    .map((e) => relative(at, join(e.parentPath, e.name)))
    .sort();
};
const ours = tree("lexicons/social/grain/");
const root = tree("../lexicons/social/grain/");
for (const f of root.filter((f) => !ours.includes(f))) fail.push(`lexicons/social/grain/${f}: missing, but in ../lexicons`);
for (const f of ours.filter((f) => !root.includes(f))) fail.push(`lexicons/social/grain/${f}: not in ../lexicons`);
for (const f of ours.filter((f) => root.includes(f)))
  if (!readFileSync(new URL(`lexicons/social/grain/${f}`, import.meta.url)).equals(readFileSync(new URL(`../lexicons/social/grain/${f}`, import.meta.url))))
    fail.push(`lexicons/social/grain/${f}: differs from ../lexicons's`);

if (fail.length) { console.error(fail.join("\n")); process.exit(1); }
console.log(`Grain's ${files.length} views and their parts (${parts.join(", ")}), its links, permission sets and ${ours.length} lexicons look right`);
