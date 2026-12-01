// What the groups world (harness/groups.mjs) puts between its servers where
// production has a network service: a Jetstream, re-encoding the firehoses
// of the PDS and the group host as grain-serve reads Bluesky's
// (network.bsky.jetstream.subscribeEvents), and an image CDN, answering
// the signed paths grain-serve gives images as Grain's imgproxy does, from
// the blobs on each account's own PDS. Both read the spaces alpha's
// packages (GRAIN_DEV_ENV), as harness/pds.mjs runs them.

import { createServer } from "node:http";
import { createRequire } from "node:module";
import { existsSync, realpathSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

/// A package the dev-env at `devEnv` runs on, imported: its own
/// dependency, or its PDS's, or its firehose reader's, as each alpha
/// arranges them.
const load = async (devEnv, name) => {
  const own = (dir) => join(realpathSync(dir), "node_modules");
  const pds = own(join(devEnv, "node_modules/@atproto/pds"));
  const sync = own(join(devEnv, "node_modules/@atproto/sync"));
  const found = [join(devEnv, "node_modules"), pds, sync]
    .map((d) => join(d, name))
    .find(existsSync);
  if (!found) throw new Error(`${devEnv} has no ${name}`);
  return import(pathToFileURL(join(realpathSync(found), "dist/index.js")).href);
};

const KIND = "network.bsky.jetstream.subscribeEvents#";

/// A Jetstream on `port` of every commit, identity and account event the
/// firehoses at `sources` (ws:// origins) carry, from the moment it starts:
/// a reader with no cursor is sent them all, one with a cursor those from
/// it on, as Jetstream replays inclusively. Commits are read without their
/// signatures checked, as Jetstream's readers take them. Returns `stop`.
export async function jetstream({ devEnv, plc, sources, port, log }) {
  const { Firehose } = await load(devEnv, "@atproto/sync");
  const { IdResolver } = await load(devEnv, "@atproto/identity");
  const { lexToJson } = await load(devEnv, "@atproto/lex");
  const pds = realpathSync(join(devEnv, "node_modules/@atproto/pds"));
  const { WebSocketServer } = createRequire(join(pds, "package.json"))("ws");

  const sent = [];
  const readers = new Set();
  let last = 0;
  const publish = (payload) => {
    const seq = Math.max(last + 1, Date.now() * 1000);
    last = seq;
    const event = { seq, payload: { ...payload, seq } };
    sent.push(event);
    for (const reader of readers) reader.send(event);
  };
  const handleEvent = (evt) => {
    const base = { did: evt.did };
    if (evt.event === "identity")
      return publish({ $type: `${KIND}identity`, ...base, handle: evt.handle });
    if (evt.event === "account")
      return publish({ $type: `${KIND}account`, ...base, active: evt.active, status: evt.status });
    if (!["create", "update", "delete"].includes(evt.event)) return;
    publish({
      $type: `${KIND}commit`,
      ...base,
      operation: evt.event,
      collection: evt.collection,
      rkey: evt.rkey,
      rev: evt.rev,
      ...(evt.event === "delete" ? {} : { cid: evt.cid.toString(), record: lexToJson(evt.record) }),
    });
  };
  // The PLC here is http, which @atproto/identity's own fetch refuses.
  const idResolver = new IdResolver({ plcUrl: plc, fetch: globalThis.fetch });
  const hoses = sources.map(
    (service) =>
      new Firehose({
        idResolver,
        service,
        handleEvent,
        onError: (e) => log(`jetstream: ${service}: ${e.message}`),
        unauthenticatedCommits: true,
        unauthenticatedHandles: true,
        excludeSync: true,
      }),
  );
  for (const hose of hoses) void hose.start();

  const server = createServer((_, res) => res.writeHead(404).end());
  const sockets = new WebSocketServer({
    noServer: true,
    handleProtocols: (asked) => (asked.has("xrpc.v1.json") ? "xrpc.v1.json" : false),
  });
  server.on("upgrade", (req, socket, head) => {
    const url = new URL(req.url, "http://jetstream");
    if (url.pathname !== "/xrpc/network.bsky.jetstream.subscribeEvents") return socket.destroy();
    const wanted = url.searchParams.getAll("collections");
    const cursor = Number(url.searchParams.get("cursor") ?? 0);
    const takes = ({ payload }) =>
      payload.$type !== `${KIND}commit` ||
      wanted.length === 0 ||
      wanted.some((c) =>
        c.endsWith(".*") ? payload.collection.startsWith(c.slice(0, -1)) : payload.collection === c,
      );
    sockets.handleUpgrade(req, socket, head, (ws) => {
      const reader = {
        send: (event) =>
          takes(event) && ws.send(JSON.stringify({ $type: "message", payload: event.payload })),
      };
      for (const event of sent) if (event.seq >= cursor) reader.send(event);
      readers.add(reader);
      ws.on("close", () => readers.delete(reader));
    });
  });
  await new Promise((done) => server.listen(port, "127.0.0.1", done));
  return async () => {
    server.close();
    for (const ws of sockets.clients) ws.terminate();
    await Promise.all(hoses.map((h) => h.destroy()));
  };
}

/// An image CDN on `port`, answering `/<signature>/<preset>/plain/<did>/<cid>`,
/// the paths grain-serve signs for its `--cdn`, with the blob from the
/// account's own PDS, which the PLC directory at `plc` names. Nothing is
/// resized, and the signature is not checked: it is this machine's.
export async function images({ plc, port }) {
  const pdses = new Map();
  const pdsOf = async (did) => {
    if (!pdses.has(did)) {
      const doc = await fetch(`${plc}/${did}`).then((r) => r.json());
      const pds = doc.service?.find((s) => s.id === "#atproto_pds")?.serviceEndpoint;
      if (!pds) throw new Error(`${did} names no PDS`);
      pdses.set(did, pds.replace(/\/$/, ""));
    }
    return pdses.get(did);
  };
  const server = createServer(async (req, res) => {
    const parts = new URL(req.url, "http://images").pathname.split("/");
    const plain = parts.indexOf("plain");
    // A browser's URL ends in `.jpg` past what is signed (crates/grain-serve/src/cdn.rs).
    const [did, cid] = [parts[plain + 1], parts[plain + 2]?.replace(/(@\w+|\.jpg)$/, "")];
    if (plain < 0 || !did || !cid) return res.writeHead(404).end();
    try {
      const blob = await fetch(
        `${await pdsOf(did)}/xrpc/com.atproto.sync.getBlob?did=${encodeURIComponent(did)}&cid=${cid}`,
      );
      const type = blob.headers.get("content-type") ?? "application/octet-stream";
      res.writeHead(blob.status, { "content-type": type, "cache-control": "public, max-age=3600" });
      res.end(Buffer.from(await blob.arrayBuffer()));
    } catch (e) {
      res.writeHead(502, { "content-type": "text/plain" }).end(String(e));
    }
  });
  await new Promise((done) => server.listen(port, "127.0.0.1", done));
  return () => server.close();
}
