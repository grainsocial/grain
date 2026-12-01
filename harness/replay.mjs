// That the replay (crates/grain-serve/tests/replay.rs) replays every
// method grain's clients call at grain-serve: each NSID of a query or
// procedure under lexicons/ that the web (web/src), the next grain.social
// (next/'s app file, views, parts and pages) or the iOS and Android apps
// (ios/, android/) name must be among replay.json's calls, unless it is
// called elsewhere than grain-serve (ELSEWHERE). A client given a new call
// fails here until the replay sends it too, as the client does.
//
//   node harness/replay.mjs
//
// It reads the sources, not the test binary, so it runs every time rather
// than with the binary's stored runs.

import { readdirSync, readFileSync } from "node:fs";
import { dirname, extname, join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");

/// Methods the clients call at other servers than grain-serve, by NSID or
/// by the prefix of their namespace, and where.
const ELSEWHERE = {
  "com.atproto.repo.getRecord": "the account's own PDS (web/src/lib/pds.ts)",
  "org.atgrp.": "the group's host",
};

/// The clients' sources: the directory or file, and the extensions read.
const CLIENTS = [
  ["web/src", [".ts", ".js", ".svelte"]],
  ["next/grain.social.json", [".json"]],
  ["next/views", [".json"]],
  ["next/parts", [".json"]],
  ["next/src", [".ts", ".js", ".svelte"]],
  ["ios", [".swift"]],
  ["android", [".kt", ".kts"]],
];
/// What the clients hold that is not theirs: generated lexicon types,
/// installed packages and builds.
const SKIP = new Set(["node_modules", "build", ".gradle", ".build", "lexicons", ".svelte-kit"]);

const files = (path, exts) => {
  let entries;
  try {
    entries = readdirSync(path, { withFileTypes: true });
  } catch (e) {
    if (e.code === "ENOTDIR") return exts.includes(extname(path)) ? [path] : [];
    if (e.code === "ENOENT") return [];
    throw e;
  }
  return entries.flatMap((e) => {
    if (SKIP.has(e.name)) return [];
    const p = join(path, e.name);
    return e.isDirectory() ? files(p, exts) : exts.includes(extname(e.name)) ? [p] : [];
  });
};

// The methods the lexicons name: grain's and the copies of others'.
const methods = new Set();
for (const f of files(join(root, "lexicons"), [".json"])) {
  const doc = JSON.parse(readFileSync(f, "utf8"));
  if (["query", "procedure"].includes(doc.defs?.main?.type)) methods.add(doc.id);
}

const replay = JSON.parse(readFileSync(join(root, "crates/grain-serve/tests/replay.json"), "utf8"));
const replayed = new Set(
  replay.map((c) => c.call.match(/^\w+ \/xrpc\/([^?]+)/)?.[1]).filter(Boolean),
);

const elsewhere = (nsid) =>
  Object.keys(ELSEWHERE).some((k) => (k.endsWith(".") ? nsid.startsWith(k) : nsid === k));

// Each method a client names, and the first place it names it.
const named = new Map();
for (const [dir, exts] of CLIENTS) {
  for (const f of files(join(root, dir), exts)) {
    const text = readFileSync(f, "utf8");
    for (const m of text.matchAll(/[a-z][a-z0-9-]*(?:\.[a-z][a-z0-9-]*)+\.[a-z][a-zA-Z0-9]*/g)) {
      const nsid = m[0];
      if (!methods.has(nsid) || named.has(nsid)) continue;
      const line = text.slice(0, m.index).split("\n").length;
      named.set(nsid, `${relative(root, f)}:${line}`);
    }
  }
}

const missing = [...named].filter(([nsid]) => !replayed.has(nsid) && !elsewhere(nsid));
for (const [nsid, where] of missing.sort())
  console.log(`${nsid}: ${where} calls it, and replay.json does not`);
if (missing.length) {
  console.log(
    "Add the call to crates/grain-serve/tests/replay.json as the client sends it, " +
      "and record its answer (replay.rs says how).",
  );
  process.exit(1);
}
console.log(`replay: the ${named.size} methods the clients call are replayed or called elsewhere`);
