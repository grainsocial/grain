// The network checks Groups' plan stands on, run over a world `just groups`
// keeps up (target/groups/world.json), each printed as passing or failing
// with what the server said:
//
// (a) the PDS proxies an org.atgrp call (`atproto-proxy:
//     did:web:opensocial.fyi#atgrp`) for a signed-in member to the group
//     host, which takes the service auth it signs;
// (b) a HUD sign-in at the PDS is granted the scope those calls need:
//     what HUD asks for (its client metadata), whether the PDS takes it,
//     and, once someone has signed in through HUD, what it granted and a
//     call made with that very session;
// (c) a member writes a record into their own repo in a group's
//     members-only space, on their PDS, and the group host hears of it;
// (d) a photo's blob is uploaded and a space record holds it, and who
//     may then fetch it.
//
//   node harness/groups-checks.mjs
//
// (a), (c) and (d) sign in with passwords, which grant everything, so they
// check the servers alone; (b) checks the scope.

import { createECDH, createHash, createPrivateKey, randomBytes, sign } from "node:crypto";
import { readFileSync, readdirSync, realpathSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { scene, serviceAuth, session } from "./groups-seed.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const world = JSON.parse(readFileSync(join(root, "target/groups/world.json"), "utf8"));
const { pds, accounts } = world;
const ATGRP = `${world.hostDid}#atgrp`;
const group = (name) => world.groups.find((g) => g.handle.startsWith(`${name}.`));
const [riders, desert] = [group("rainshadow-riders"), group("desert-bike-gang")];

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
const said = (r) =>
  `${r.status} ${typeof r.body === "string" ? r.body.slice(0, 300) : JSON.stringify(r.body).slice(0, 300)}`;

/// `nsid` at `account`'s PDS with its password session, proxied to `proxy`
/// if given: a query with `params`, or a procedure with `input`.
async function atPds(account, nsid, { params, input, proxy, body, type } = {}) {
  const query = params ? `?${new URLSearchParams(params)}` : "";
  const headers = { authorization: `Bearer ${await session(pds, account)}` };
  if (proxy) headers["atproto-proxy"] = proxy;
  if (input || body) headers["content-type"] = type ?? "application/json";
  return asked(`${pds}/xrpc/${nsid}${query}`, {
    method: input || body ? "POST" : "GET",
    headers,
    body: body ?? (input ? JSON.stringify(input) : undefined),
  });
}

const results = [];
/// Runs `steps`, a list of [what, async () => [passed, detail, fix?]].
async function check(id, title, steps) {
  const lines = [];
  let ok = true;
  for (const [what, step] of steps) {
    let passed, detail, fix;
    try {
      [passed, detail, fix] = await step();
    } catch (e) {
      [passed, detail] = [false, e.message];
    }
    ok &&= passed !== false;
    const mark = passed === null ? "·" : passed ? "✓" : "✗";
    lines.push(`  ${mark} ${what}: ${detail}${!passed && fix ? `\n      fix: ${fix}` : ""}`);
  }
  results.push({ id, title, ok });
  console.log(`\n(${id}) ${title}: ${ok ? "PASS" : "FAIL"}\n${lines.join("\n")}`);
}

const devPackage = (name) => {
  const pdsDir = realpathSync(join(world.devEnv, "node_modules/@atproto/pds"));
  return import(
    pathToFileURL(join(realpathSync(join(pdsDir, "node_modules", name)), "dist/index.js")).href
  );
};
const { ScopePermissions } = await devPackage("@atproto/oauth-scopes");

// (a)
await check("a", "the PDS proxies org.atgrp calls to the group host, with service auth", [
  [
    "dave's invites, a query (internal.getActorInvites)",
    async () => {
      const r = await atPds(accounts.dave, "org.atgrp.internal.getActorInvites", {
        params: {},
        proxy: ATGRP,
      });
      const found = r.ok && JSON.stringify(r.body).includes(desert.did);
      return [
        found,
        r.ok
          ? `${r.status}, ${r.body.invites?.length ?? 0} invite(s)${found ? ", Desert Bike Gang's among them" : ""}`
          : said(r),
      ];
    },
  ],
  [
    "carol joins Desert Bike Gang, a procedure (requestJoin)",
    async () => {
      const r = await atPds(accounts.carol, "org.atgrp.requestJoin", {
        input: { group: desert.did },
        proxy: ATGRP,
      });
      return [r.ok, r.ok ? `${r.status} ${JSON.stringify(r.body)}` : said(r)];
    },
  ],
  [
    "and leaves it again (leaveGroup)",
    async () => {
      const r = await atPds(accounts.carol, "org.atgrp.leaveGroup", {
        input: { group: desert.did },
        proxy: ATGRP,
      });
      return [r.ok, r.ok ? `${r.status}` : said(r)];
    },
  ],
]);

// (b)
/// Every method the views call at the group host.
const viewMethods = (() => {
  const found = new Set();
  const walk = (v) => {
    if (Array.isArray(v)) return v.forEach(walk);
    if (!v || typeof v !== "object") return;
    const method = v.method ?? v.query;
    if (typeof method === "string" && v.service === ATGRP) found.add(method);
    Object.values(v).forEach(walk);
  };
  for (const f of readdirSync(join(root, "next/views")).filter((f) => f.endsWith(".json")))
    walk(JSON.parse(readFileSync(join(root, "next/views", f), "utf8")));
  return [...found].sort();
})();
const covered = (scope) => {
  const perms = new ScopePermissions(scope);
  return viewMethods.filter((lxm) => !perms.allowsRpc({ aud: ATGRP, lxm }));
};
/// The HUD session a sign-in through the shell left, if any.
const hudSession = (() => {
  try {
    const dir = join(world.hudData, "oauth/sessions");
    return readdirSync(dir)
      .map((f) => JSON.parse(readFileSync(join(dir, f), "utf8")))
      .find((s) => s.did === accounts.alice.did && !s.ended);
  } catch {
    return undefined;
  }
})();

/// A request made with a DPoP-bound access token, as HUD makes it.
async function withDpop(sessionFile, url, method = "GET", headers = {}) {
  const d = Buffer.from(sessionFile.dpopKey, "base64url");
  const ecdh = createECDH("prime256v1");
  ecdh.setPrivateKey(d);
  const pub = ecdh.getPublicKey();
  const jwk = {
    kty: "EC",
    crv: "P-256",
    x: pub.subarray(1, 33).toString("base64url"),
    y: pub.subarray(33).toString("base64url"),
  };
  const key = createPrivateKey({ key: { ...jwk, d: d.toString("base64url") }, format: "jwk" });
  const b64 = (x) => Buffer.from(x).toString("base64url");
  let nonce;
  for (let tries = 0; ; tries++) {
    const u = new URL(url);
    const claims = {
      jti: b64(randomBytes(12)),
      htm: method,
      htu: `${u.origin}${u.pathname}`,
      iat: Math.floor(Date.now() / 1000),
      ath: b64(createHash("sha256").update(sessionFile.accessToken).digest()),
    };
    if (nonce) claims.nonce = nonce;
    const body = `${b64(JSON.stringify({ typ: "dpop+jwt", alg: "ES256", jwk }))}.${b64(JSON.stringify(claims))}`;
    const proof = `${body}.${b64(sign("sha256", Buffer.from(body), { key, dsaEncoding: "ieee-p1363" }))}`;
    const r = await asked(url, {
      method,
      headers: { ...headers, authorization: `DPoP ${sessionFile.accessToken}`, dpop: proof },
    });
    nonce = r.headers.get("dpop-nonce") ?? nonce;
    if (tries > 0 || !(r.headers.get("www-authenticate") ?? "").includes("use_dpop_nonce"))
      return r;
  }
}

const metadata = await asked(`${world.hud}/oauth/client-metadata.json`);
const hudScope = metadata.body?.scope ?? "";
await check("b", "a HUD sign-in at the PDS is granted the scope the group calls need", [
  [
    "the methods the views call at did:web:opensocial.fyi#atgrp",
    async () => [null, viewMethods.join(", ")],
  ],
  [
    "HUD asks for them (its client metadata's scope)",
    async () => {
      const missing = covered(hudScope);
      const rpc = hudScope.split(" ").filter((s) => s.includes("opensocial.fyi"));
      return [
        missing.length === 0,
        missing.length ? `not asked: ${missing.join(", ")}` : `yes, as ${rpc.join(" ")}`,
      ];
    },
  ],
  [
    "the PDS takes that scope at a pushed authorization request",
    async () => {
      const redirect = "http://127.0.0.1/callback";
      const clientId = `http://localhost?redirect_uri=${encodeURIComponent(redirect)}&scope=${encodeURIComponent(hudScope)}`;
      const verifier = randomBytes(32).toString("base64url");
      const form = new URLSearchParams({
        client_id: clientId,
        response_type: "code",
        redirect_uri: redirect,
        scope: hudScope,
        state: randomBytes(8).toString("hex"),
        code_challenge: createHash("sha256").update(verifier).digest("base64url"),
        code_challenge_method: "S256",
        login_hint: "alice.test",
      });
      const r = await asked(`${pds}/oauth/par`, {
        method: "POST",
        headers: { "content-type": "application/x-www-form-urlencoded" },
        body: form,
      });
      return [
        r.ok,
        r.ok ? `${r.status}, request_uri given` : said(r),
        "an `include:` the PDS cannot resolve is refused at PAR, and HUD asks again without it",
      ];
    },
  ],
  [
    "what the PDS granted alice's HUD sign-in",
    async () => {
      if (!hudSession)
        return [
          null,
          "no one has signed in as alice through the shell yet: sign in, then run this again",
        ];
      const missing = covered(hudSession.scope);
      return [
        missing.length === 0,
        missing.length
          ? `granted ${hudSession.scope}; not granted: ${missing.join(", ")}`
          : `every one: ${hudSession.scope}`,
      ];
    },
  ],
  [
    "a call with that session: alice's invites, through her PDS",
    async () => {
      if (!hudSession) return [null, "needs the sign-in above"];
      const r = await withDpop(
        hudSession,
        `${hudSession.pds}/xrpc/org.atgrp.internal.getActorInvites`,
        "GET",
        { "atproto-proxy": ATGRP },
      );
      return [r.ok, r.ok ? `${r.status} ${JSON.stringify(r.body).slice(0, 200)}` : said(r)];
    },
  ],
]);

// (c) and (d)
const pool = riders.spaces.pool;
const now = () => new Date().toISOString();
let written;
/// The pool's records as its admin reads them from the host.
const listed = async () => {
  for (let i = 0; i < 20; i++) {
    const lxm = "org.atgrp.internal.listSpaceRecords";
    const token = await serviceAuth(pds, accounts.alice, world.hostDid, lxm);
    const r = await asked(
      `${world.host}/xrpc/${lxm}?${new URLSearchParams({ group: riders.did, space: pool })}`,
      { headers: { authorization: `Bearer ${token}` } },
    );
    if (!r.ok) return r;
    if (JSON.stringify(r.body).includes(accounts.carol.did)) return r;
    await new Promise((d) => setTimeout(d, 500));
  }
  return { ok: false, status: "", body: "carol's records never reached the host in 10 s" };
};
await check("c", "a member writes into a group's members-only space", [
  [
    "carol writes a gallery into her repo in Rainshadow Riders' pool (space.createRecord at her PDS)",
    async () => {
      const r = await atPds(accounts.carol, "com.atproto.space.createRecord", {
        input: {
          repo: accounts.carol.did,
          space: pool,
          collection: "social.grain.gallery",
          record: { $type: "social.grain.gallery", title: "Pool check", createdAt: now() },
        },
      });
      written = r.ok ? r.body.uri : undefined;
      return [r.ok, r.ok ? `${r.status} ${r.body.uri}` : said(r)];
    },
  ],
  [
    "the group host has it (internal.listSpaceRecords as alice)",
    async () => {
      if (!written) return [false, "nothing was written"];
      const r = await listed();
      return [
        r.ok,
        r.ok ? `${r.body.records?.length} record(s), carol's among them` : said(r),
        "the PDS tells the space's authority of a write (notifyWrite on this alpha, notifyRepoUpdate on the one group-host's CI runs): both ends must speak the same alpha",
      ];
    },
  ],
]);

let blob;
await check("d", "a photo's blob for a space record", [
  [
    "carol uploads a photo (repo.uploadBlob at her PDS)",
    async () => {
      const r = await atPds(accounts.carol, "com.atproto.repo.uploadBlob", {
        body: scene("night"),
        type: "image/png",
      });
      blob = r.ok ? r.body.blob : undefined;
      return [r.ok, r.ok ? `${r.status} ${blob.ref.$link} (${blob.size} bytes)` : said(r)];
    },
  ],
  [
    "and a photo record in the pool holds it (space.createRecord)",
    async () => {
      if (!blob) return [false, "no blob"];
      const r = await atPds(accounts.carol, "com.atproto.space.createRecord", {
        input: {
          repo: accounts.carol.did,
          space: pool,
          collection: "social.grain.photo",
          record: {
            $type: "social.grain.photo",
            photo: blob,
            alt: "A night ride",
            aspectRatio: { width: 900, height: 600 },
            createdAt: now(),
          },
        },
      });
      return [r.ok, r.ok ? `${r.status} ${r.body.uri}` : said(r)];
    },
  ],
  [
    "anyone can still fetch it by its CID (sync.getBlob, signed out)",
    async () => {
      if (!blob) return [false, "no blob"];
      const r = await asked(
        `${pds}/xrpc/com.atproto.sync.getBlob?did=${accounts.carol.did}&cid=${blob.ref.$link}`,
      );
      // Fetched by anyone is what a members-only photo must not be.
      return [
        !r.ok,
        r.ok
          ? `yes, ${r.status}: a blob a space record alone holds is served to anyone who knows its CID`
          : `no, ${said(r)}`,
        "the PDS should serve a blob only a space record holds to the space's readers alone (com.atproto.space.getBlob)",
      ];
    },
  ],
  [
    "the group host reads it (internal.getSpaceBlob as alice)",
    async () => {
      if (!blob) return [false, "no blob"];
      const lxm = "org.atgrp.internal.getSpaceBlob";
      const token = await serviceAuth(pds, accounts.alice, world.hostDid, lxm);
      const params = new URLSearchParams({
        group: riders.did,
        space: pool,
        repo: accounts.carol.did,
        cid: blob.ref.$link,
      });
      const r = await fetch(`${world.host}/xrpc/${lxm}?${params}`, {
        headers: { authorization: `Bearer ${token}` },
      });
      const text = r.ok
        ? `${r.status}, ${r.headers.get("content-type")}, ${(await r.arrayBuffer()).byteLength} bytes`
        : `${r.status} ${await r.text()}`;
      return [r.ok, text];
    },
  ],
]);

console.log(
  `\n${results.map((r) => `(${r.id}) ${r.ok ? "PASS" : "FAIL"}  ${r.title}`).join("\n")}`,
);
