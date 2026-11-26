// Whether Grain can read a group's spaces the Atmosphere Groups way, with a
// shared application session: an admin approves, at the group host, an
// OAuth session for the group's DID, which the app then uses for every
// member. Run over a world `just groups` keeps up (target/groups/world.json),
// each printed as passing or failing with what the servers said:
//
// (1) an app, a confidential client this script serves itself, signs in as
//     Rainshadow Riders at the group host, asking to read its meta, members
//     and pool spaces; alice, its admin, signs in to the console through
//     her PDS and approves it there; (1b) the session calls listJoinRequests
//     with the rpc: scope approval kept, and not a method it wasn't given;
// (2) with that session, the app reads meta and members through
//     com.atproto.space.*: about and config in meta; rules, roles,
//     memberships and confirmations in members;
// (3) it reads the pool: carol's galleries and photos at carol's PDS, and a
//     photo's blob;
// (4) it registers for the pool's changes (authorizeSpaceSync with notify),
//     and hears of carol's next write;
// (6) it reads the group's `!takedown` labels in the pool and members spaces;
// (5) alice stops being an admin: what the session can still do, whether
//     the host lists it (internal.listGroupTokens) and ends it
//     (internal.revokeGroupToken), and with it the pool credential and the
//     notify registration (4) bought, and a delegation token it was given;
//     then alice and bob get their roles back;
// (7) an app holding dave's own OAuth session at his PDS reads his inbox
//     space, where Desert Bike Gang's invite to him is.
//
//   CONSOLE_URL=https://console.grain-groups.localtest.me just groups …   (once)
//   node harness/shared-session-check.mjs
//
// The console's sign-in at the PDS needs the host's console at a name the
// PDS takes a redirect to: with CONSOLE_URL unset it is the host's
// http://localhost:<port>, which the PDS refuses (RFC 8252), and approval
// falls back to alice's service auth. Reading needs a group-host that
// answers com.atproto.space.getDelegationToken for a group's session.
//
// It acts on the world, and puts back most of what it changed: the labels
// it puts on, alice's and bob's roles, and carol's records it writes. Dave
// keeps the inbox space (7) makes, with Desert Bike Gang's invite in it.

import { execFileSync } from "node:child_process";
import { createHash, generateKeyPairSync, randomBytes, sign } from "node:crypto";
import { readFileSync, realpathSync } from "node:fs";
import { createServer } from "node:http";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { scene, serviceAuth, session } from "./groups-seed.mjs";

const root = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const world = JSON.parse(readFileSync(join(root, "target/groups/world.json"), "utf8"));
const { pds, accounts } = world;
const HOST = world.host;
const ATGRP = `${world.hostDid}#atgrp`;
const group = (name) => world.groups.find((g) => g.handle.startsWith(`${name}.`));
const [riders, desert] = [group("rainshadow-riders"), group("desert-bike-gang")];
const META = riders.spaces.meta;
const MEMBERS = riders.spaces.members;
const POOL = riders.spaces.pool;
const LABEL = "com.atproto.label.record";

const devPackage = (name) => {
  const pdsDir = realpathSync(join(world.devEnv, "node_modules/@atproto/pds"));
  return import(
    pathToFileURL(join(realpathSync(join(pdsDir, "node_modules", name)), "dist/index.js")).href
  );
};
const { P256Keypair } = await devPackage("@atproto/crypto");
const space = await devPackage("@atproto/space");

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
const short = (v, n = 400) => (typeof v === "string" ? v : JSON.stringify(v)).slice(0, n);
const said = (r) => `${r.status} ${short(r.body)}`;
const b64 = (x) => Buffer.from(x).toString("base64url");
const enc = encodeURIComponent;
const sleep = (ms) => new Promise((d) => setTimeout(d, ms));

/// `nsid` at `account`'s PDS with its password session.
async function atPds(account, nsid, { params, input, body, type } = {}) {
  const query = params ? `?${new URLSearchParams(params)}` : "";
  const headers = { authorization: `Bearer ${await session(pds, account)}` };
  if (input || body) headers["content-type"] = type ?? "application/json";
  return asked(`${pds}/xrpc/${nsid}${query}`, {
    method: input || body ? "POST" : "GET",
    headers,
    body: body ?? (input ? JSON.stringify(input) : undefined),
  });
}

/// The group host's own method `nsid` as `account`, by service auth, as
/// `{ok, status, body}` rather than throwing.
async function asMember(account, nsid, { params, input } = {}) {
  const token = await serviceAuth(pds, account, world.hostDid, nsid);
  const query = params ? `?${new URLSearchParams(params)}` : "";
  return asked(`${HOST}/xrpc/${nsid}${query}`, {
    method: input ? "POST" : "GET",
    headers: {
      authorization: `Bearer ${token}`,
      ...(input ? { "content-type": "application/json" } : {}),
    },
    body: input ? JSON.stringify(input) : undefined,
  });
}

/// The host's command, as `account`.
function atgrp(account, ...args) {
  try {
    const out = execFileSync(world.atgrp, args, {
      encoding: "utf8",
      stdio: ["ignore", "pipe", "pipe"],
      env: {
        ...process.env,
        ATGRP_HOST: HOST,
        ATGRP_HOST_DID: world.hostDid,
        PDS_URL: pds,
        ATGRP_AS: account.handle,
        ATGRP_PASSWORD: account.password,
      },
    });
    return { ok: true, out: out.trim() };
  } catch (e) {
    return { ok: false, out: `${e.stdout ?? ""}${e.stderr ?? ""}`.trim() || e.message };
  }
}

const results = [];
/// Runs `steps`, a list of [what, async () => [passed, detail, fix?]]:
/// `null` for a step that only says what is there.
async function check(id, title, steps) {
  const lines = [];
  let ok = true;
  console.log(`\n(${id}) ${title}`);
  for (const [what, step] of steps) {
    let passed, detail, fix;
    try {
      [passed, detail, fix] = await step();
    } catch (e) {
      [passed, detail] = [false, e.stack ?? e.message];
    }
    ok &&= passed !== false;
    const mark = passed === null ? "·" : passed ? "✓" : "✗";
    const line = `  ${mark} ${what}: ${detail}${passed === false && fix ? `\n      fix: ${fix}` : ""}`;
    lines.push(line);
    console.log(line);
  }
  results.push({ id, title, ok });
  console.log(`(${id}) ${ok ? "PASS" : "FAIL"}`);
}

// DPoP, client assertions.

/// A DPoP key and the nonces each server gave it.
class Dpop {
  keys = generateKeyPairSync("ec", { namedCurve: "P-256" });
  nonces = new Map();

  jwk() {
    const { kty, crv, x, y } = this.keys.publicKey.export({ format: "jwk" });
    return { kty, crv, x, y };
  }

  proof(method, url, token) {
    const u = new URL(url);
    const claims = {
      jti: b64(randomBytes(12)),
      htm: method,
      htu: `${u.origin}${u.pathname}`,
      iat: Math.floor(Date.now() / 1000),
    };
    const nonce = this.nonces.get(u.origin);
    if (nonce) claims.nonce = nonce;
    if (token) claims.ath = b64(createHash("sha256").update(token).digest());
    return jws({ typ: "dpop+jwt", alg: "ES256", jwk: this.jwk() }, claims, this.keys.privateKey);
  }

  /// `url` asked with this key's proof, and `token` if given; once more
  /// with the nonce the server asks for. `body` is a function, so that a
  /// client assertion in it is made afresh for the second try.
  async fetch(url, { method = "GET", headers = {}, body, token } = {}) {
    for (let tries = 0; ; tries++) {
      const h = { ...headers, dpop: this.proof(method, url, token) };
      if (token) h.authorization = `DPoP ${token}`;
      const r = await asked(url, {
        method,
        headers: h,
        body: typeof body === "function" ? body() : body,
      });
      const nonce = r.headers.get("dpop-nonce");
      if (nonce) this.nonces.set(new URL(url).origin, nonce);
      const wants =
        (r.headers.get("www-authenticate") ?? "").includes("use_dpop_nonce") ||
        r.body?.error === "use_dpop_nonce";
      if (!wants || tries > 0) return r;
    }
  }
}

/// A compact JWS, ES256, over `header` and `claims`.
function jws(header, claims, key) {
  const body = `${b64(JSON.stringify(header))}.${b64(JSON.stringify(claims))}`;
  return `${body}.${b64(sign("sha256", Buffer.from(body), { key, dsaEncoding: "ieee-p1363" }))}`;
}

const form = (fields) => new URLSearchParams(fields).toString();
const FORM = { "content-type": "application/x-www-form-urlencoded" };
const pkce = () => {
  const verifier = b64(randomBytes(32));
  return { verifier, challenge: createHash("sha256").update(verifier).digest("base64url") };
};

// The app: a confidential OAuth client, and the endpoint it hears of a
// space's changes at, served here.

const clientKeys = generateKeyPairSync("ec", { namedCurve: "P-256" });
const clientJwk = {
  ...clientKeys.publicKey.export({ format: "jwk" }),
  kid: "grain-check-1",
  alg: "ES256",
  use: "sig",
};

const READ_SCOPES = [
  "space:org.atgrp.meta?action=read",
  "space:org.atgrp.members?action=read",
  "space:social.grain.group.pool?action=read",
  `rpc:org.atgrp.listJoinRequests?aud=${enc(ATGRP)}`,
];
/// Ways the same reads might be asked for, to see which the host keeps.
const PROBE_SCOPES = [
  ...READ_SCOPES,
  "space:social.grain.group.pool?action=read_self",
  "space:social.grain.group.pool?authority=self&skey=self&action=read",
  `space:social.grain.group.pool?authority=${riders.did}&action=read`,
  "space:social.grain.group.pool",
  "space:*?action=read",
  "space:group.opensocial.meta?action=read",
  `rpc:org.atgrp.listJoinRequests?aud=${enc(world.hostDid)}`,
  "include:org.atgrp.authModerate",
  `space:*?collection=${LABEL}&action=read`,
];

const notices = [];
const confirmations = [];
let hear;
const app = createServer((req, res) => {
  const chunks = [];
  req.on("data", (c) => chunks.push(c));
  req.on("end", () => {
    const body = chunks.length ? JSON.parse(Buffer.concat(chunks).toString()) : undefined;
    const json = (status, value) => {
      res.writeHead(status, { "content-type": "application/json" });
      res.end(JSON.stringify(value));
    };
    if (req.url === "/client-metadata.json") return json(200, metadata);
    if (req.url === "/xrpc/com.atproto.space.confirmRegistration") {
      confirmations.push({ body, headers: req.headers });
      return json(200, { challenge: body.challenge });
    }
    if (req.url === "/xrpc/com.atproto.space.notifySpaceUpdate") {
      notices.push({ body, headers: req.headers, at: Date.now() });
      hear?.();
      return json(200, {});
    }
    json(404, { error: "NotFound" });
  });
});
await new Promise((d) => app.listen(0, "127.0.0.1", d));
const APP = `http://127.0.0.1:${app.address().port}`;
const clientId = `${APP}/client-metadata.json`;
const redirectUri = `${APP}/callback`;
const metadata = {
  client_id: clientId,
  client_name: "Grain (shared-session check)",
  client_uri: APP,
  application_type: "web",
  grant_types: ["authorization_code", "refresh_token"],
  response_types: ["code"],
  redirect_uris: [redirectUri],
  scope: ["atproto", ...PROBE_SCOPES].join(" "),
  token_endpoint_auth_method: "private_key_jwt",
  token_endpoint_auth_signing_alg: "ES256",
  jwks: { keys: [clientJwk] },
  dpop_bound_access_tokens: true,
};
const assertion = () => {
  const iat = Math.floor(Date.now() / 1000);
  return jws(
    { alg: "ES256", kid: clientJwk.kid, typ: "JWT" },
    { iss: clientId, sub: clientId, aud: HOST, jti: b64(randomBytes(16)), iat, exp: iat + 60 },
    clientKeys.privateKey,
  );
};
const authenticated = (fields) => () =>
  form({
    ...fields,
    client_id: clientId,
    client_assertion_type: "urn:ietf:params:oauth:client-assertion-type:jwt-bearer",
    client_assertion: assertion(),
  });

const appDpop = new Dpop();
/// Pushes a request to sign in as `groupDid` asking `scopes`.
async function push(scopes, groupHandle) {
  const { verifier, challenge } = pkce();
  const r = await appDpop.fetch(`${HOST}/oauth/par`, {
    method: "POST",
    headers: FORM,
    body: authenticated({
      response_type: "code",
      redirect_uri: redirectUri,
      scope: ["atproto", ...scopes].join(" "),
      state: b64(randomBytes(8)),
      code_challenge: challenge,
      code_challenge_method: "S256",
      login_hint: groupHandle,
    }),
  });
  return { r, verifier };
}

// The group session, with the app's DPoP key.
const grant = {};
const asGroup = (nsid, params) =>
  appDpop.fetch(`${HOST}/xrpc/${nsid}${params ? `?${new URLSearchParams(params)}` : ""}`, {
    token: grant.access,
  });

/// The DID document of `did`, from PLC.
const docs = new Map();
async function didDoc(did) {
  if (!docs.has(did)) docs.set(did, (await asked(`${world.plc}/${did}`)).body);
  return docs.get(did);
}
/// Where `did`'s repo is: its PDS, or the group host.
async function pdsOf(did) {
  const doc = await didDoc(did);
  return doc.service?.find((s) => s.id.endsWith("#atproto_pds"))?.serviceEndpoint;
}
async function kemKey(did) {
  const doc = await didDoc(did);
  const vm = doc.verificationMethod?.find((m) => m.id.endsWith("#atproto_kem"));
  if (!vm) throw new Error(`no #atproto_kem key for ${did}`);
  return `did:key:${vm.publicKeyMultibase}`;
}

/// A space credential for `spaceUri`, as `authorize` answered it, and the
/// key it is bound to.
class Credential {
  constructor(spaceUri, credential, key, spaceRev) {
    Object.assign(this, { spaceUri, credential, key, spaceRev });
  }

  claims() {
    return JSON.parse(Buffer.from(this.credential.split(".")[1], "base64url").toString());
  }

  /// `nsid` with `params` at `at` (a server's origin), for the repo
  /// `audience`, with a MAC asked for when `mac` names its profile.
  async get(at, nsid, params, audience, { mac, raw } = {}) {
    const { headers } = await space.createSpaceSigHeaders({
      authorization: `Atproto-Space-Credential ${this.credential}`,
      audience,
      keypair: this.key,
    });
    if (mac) {
      const encapsulation = await space.encapsulate(await kemKey(audience));
      headers["accept-signature"] = space.formatMacRequest(mac, encapsulation.keyShare);
    }
    const url = `${at}/xrpc/${nsid}?${new URLSearchParams({ space: this.spaceUri, ...params })}`;
    if (raw) return fetch(url, { headers });
    return asked(url, { headers });
  }
}

/// A delegation token for `spaceUri` from the group session, and a
/// credential for it from the host, the space's authority; with `notify`,
/// registering it.
async function credentialFor(spaceUri, notify) {
  const t = await asGroup("com.atproto.space.getDelegationToken", { space: spaceUri });
  if (!t.ok) return { refused: `getDelegationToken: ${said(t)}` };
  const key = await P256Keypair.create({ exportable: true });
  const input = { space: spaceUri, credentialKey: key.did(), delegationToken: t.body.token };
  if (notify) input.notify = notify;
  const c = await asked(`${HOST}/xrpc/com.atproto.space.authorizeSpaceSync`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify(input),
  });
  if (!c.ok) return { refused: `authorizeSpaceSync: ${said(c)}` };
  return {
    cred: new Credential(spaceUri, c.body.credential, key, c.body.spaceRev),
    delegation: t.body.token,
  };
}

/// Every record of `collection` in `repo`'s repo in the credential's space.
async function list(cred, repo, collection) {
  const at = (await pdsOf(repo)) ?? HOST;
  const r = await cred.get(
    at,
    "com.atproto.space.listRecords",
    { repo, ...(collection ? { collection } : {}), limit: "100" },
    repo,
  );
  return r;
}
const rkeys = (r) =>
  (r.body.records ?? []).map((x) => `${x.collection.split(".").pop()}/${x.rkey}`).join(", ");

// (1)
let pushed;
const console_ = {};
let probe;
await check(
  "1",
  "an app signs in as Rainshadow Riders at the group host with read scopes, approved by alice",
  [
    [
      "the app: a confidential client (private_key_jwt, inline jwks) served by this script",
      async () => [null, clientId],
    ],
    [
      "the host takes its client document and its read scopes at PAR",
      async () => {
        probe = await push(PROBE_SCOPES, riders.handle);
        return [
          probe.r.ok,
          probe.r.ok ? `${probe.r.status}, ${probe.r.body.request_uri}` : said(probe.r),
        ];
      },
    ],
    [
      "what alice's roles would let the app keep of each scope asked (getAuthorization, probe)",
      async () => {
        const r = await asMember(accounts.alice, "org.atgrp.internal.getAuthorization", {
          params: { requestUri: probe.r.body.request_uri },
        });
        if (!r.ok) return [false, said(r)];
        const g = r.body.groups.find((x) => x.did === riders.did);
        if (!g)
          return [
            false,
            `Rainshadow Riders not offered: ${short(r.body.groups.map((x) => x.handle))}`,
          ];
        const text = (s) => (typeof s === "string" ? s : (s.scope ?? s.value ?? JSON.stringify(s)));
        const granted = g.granted.map(text);
        const withheld = g.withheld.map(text);
        const lines = PROBE_SCOPES.map(
          (s) =>
            `\n      ${granted.includes(s) ? "kept    " : withheld.includes(s) ? "withheld" : "changed "} ${s}`,
        ).join("");
        const changed = granted.filter((s) => !PROBE_SCOPES.includes(s));
        await asMember(accounts.alice, "org.atgrp.internal.declineAuthorization", {
          input: { requestUri: probe.r.body.request_uri },
        });
        return [
          null,
          `alice holds ${g.roles.map((x) => x.id ?? x.role ?? JSON.stringify(x)).join(", ")}${lines}${changed.length ? `\n      given in their place: ${changed.join(" ")}` : ""}`,
        ];
      },
    ],
    [
      "the app pushes the read-only request: " + READ_SCOPES.join(" "),
      async () => {
        pushed = await push(READ_SCOPES, riders.handle);
        return [pushed.r.ok, pushed.r.ok ? `${pushed.r.status}` : said(pushed.r)];
      },
    ],
    [
      "alice opens the host's approval page: /oauth/authorize sends her to the console",
      async () => {
        const r = await fetch(
          `${HOST}/oauth/authorize?client_id=${enc(clientId)}&request_uri=${enc(pushed.r.body.request_uri)}`,
          { redirect: "manual" },
        );
        console_.url = new URL(
          (await asked(`${HOST}/console/client-metadata.json`)).body.client_id,
        ).origin;
        return [r.status >= 300 && r.status < 400, `${r.status} → ${r.headers.get("location")}`];
      },
    ],
    [
      "alice signs in to the console through her PDS: the host is her PDS's OAuth client (authentication only)",
      async () => {
        const jar = new Map();
        const keep = (res) => {
          for (const c of res.headers.getSetCookie()) {
            const [pair] = c.split(";");
            jar.set(pair.slice(0, pair.indexOf("=")), pair.slice(pair.indexOf("=") + 1));
          }
        };
        const start = await fetch(`${HOST}/console/login?handle=${accounts.alice.handle}`, {
          redirect: "manual",
        });
        keep(start);
        const to = start.headers.get("location");
        if (!to)
          return [
            false,
            `${start.status} ${(await start.text()).slice(0, 300)}`,
            "the PDS refuses the console's sign-in when CONSOLE_URL is http://localhost:<port> (RFC 8252 refuses a localhost redirect_uri): start the world with CONSOLE_URL=https://console.grain-groups.localtest.me",
          ];
        // Alice at her PDS's page: signs in, consents; the browser goes back to the console.
        const back = execFileSync(
          process.execPath,
          [
            join(root, "harness/authorize.mjs"),
            accounts.alice.handle,
            accounts.alice.password,
            "--stop",
            to,
          ],
          { encoding: "utf8" },
        ).trim();
        const callback = new URL(back);
        // The console is the host at its own name; this reaches it at the host's port.
        const done = await fetch(`${HOST}${callback.pathname}${callback.search}`, {
          redirect: "manual",
          headers: { cookie: [...jar].map(([k, v]) => `${k}=${v}`).join("; ") },
        });
        keep(done);
        console_.cookie = [...jar]
          .filter(([k]) => k.includes("session"))
          .map(([k, v]) => `${k}=${v}`)
          .join("; ");
        return [
          !!console_.cookie,
          `${to.split("?")[0]} → ${callback.origin}${callback.pathname} → ${done.status}, cookie ${[...jar.keys()].join(", ")}`,
        ];
      },
    ],
    [
      "alice approves it for Rainshadow Riders in the console (approveAuthorization with the console's cookie)",
      async () => {
        const input = { requestUri: pushed.r.body.request_uri, group: riders.did };
        const nsid = "org.atgrp.internal.approveAuthorization";
        let r;
        let how = "the console's cookie";
        if (console_.cookie) {
          r = await asked(`${HOST}/xrpc/${nsid}`, {
            method: "POST",
            headers: {
              "content-type": "application/json",
              cookie: console_.cookie,
              origin: console_.url,
            },
            body: JSON.stringify(input),
          });
        }
        if (!r?.ok) {
          how = `service auth from her PDS${r ? ` (the cookie: ${said(r)})` : ""}`;
          r = await asMember(accounts.alice, nsid, { input });
        }
        if (!r.ok) return [false, said(r)];
        const back = new URL(r.body.redirectUrl);
        grant.code = back.searchParams.get("code");
        return [
          !!grant.code && how === "the console's cookie",
          `by ${how}: redirect to ${back.origin}${back.pathname} with code, iss=${back.searchParams.get("iss")}`,
        ];
      },
    ],
    [
      "the app exchanges the code for a group-DID session (/oauth/token, DPoP + client assertion)",
      async () => {
        const r = await appDpop.fetch(`${HOST}/oauth/token`, {
          method: "POST",
          headers: FORM,
          body: authenticated({
            grant_type: "authorization_code",
            code: grant.code,
            redirect_uri: redirectUri,
            code_verifier: pushed.verifier,
          }),
        });
        if (!r.ok) return [false, said(r)];
        Object.assign(grant, {
          access: r.body.access_token,
          refresh: r.body.refresh_token,
          scope: r.body.scope,
          sub: r.body.sub,
        });
        return [
          r.body.sub === riders.did,
          `sub ${r.body.sub}, token_type ${r.body.token_type}, expires_in ${r.body.expires_in}\n      granted scope: ${r.body.scope}`,
        ];
      },
    ],
    [
      "which asked scopes the grant kept",
      async () => {
        const kept = grant.scope.split(" ");
        const lost = READ_SCOPES.filter(
          (s) => !kept.includes(s) && !kept.includes(decodeURIComponent(s)),
        );
        const reads = READ_SCOPES.slice(0, 3).every((s) => kept.includes(s));
        const rpc = kept.some((s) =>
          decodeURIComponent(s).startsWith("rpc:org.atgrp.listJoinRequests?"),
        );
        return [
          reads && rpc,
          `kept: ${kept.join(" ")}${lost.length ? `; withheld: ${lost.join(" ")}` : ""}`,
          "approval keeps rpc:org.atgrp.listJoinRequests (for the host, or aud=*) only for a member whose roles hold admit (oauth_scope.rs `own_method`)",
        ];
      },
    ],
    [
      "the session refreshes (/oauth/token refresh_token)",
      async () => {
        const r = await appDpop.fetch(`${HOST}/oauth/token`, {
          method: "POST",
          headers: FORM,
          body: authenticated({ grant_type: "refresh_token", refresh_token: grant.refresh }),
        });
        if (!r.ok) return [false, said(r)];
        Object.assign(grant, { access: r.body.access_token, refresh: r.body.refresh_token });
        return [r.body.scope === grant.scope, `new pair, same scope`];
      },
    ],
    [
      "the session describes the group (com.atproto.server.getSession)",
      async () => {
        const r = await asGroup("com.atproto.server.getSession");
        return [r.ok, r.ok ? `${r.body.did} ${r.body.handle} active=${r.body.active}` : said(r)];
      },
    ],
  ],
);

await check("1b", "the same session lists join requests (rpc: scope)", [
  [
    "listJoinRequests with the group session, by the rpc: scope approval kept",
    async () => {
      const r = await asGroup("org.atgrp.listJoinRequests");
      return [
        r.ok,
        r.ok ? `${r.body.requests?.length} request(s)` : said(r),
        "the host's own methods take a group session's DPoP token whose scope names them (group_api.rs `doing`)",
      ];
    },
  ],
  [
    "a method its scope doesn't name (mod.querySubjects) is refused",
    async () => {
      const r = await asGroup("org.atgrp.mod.querySubjects");
      return [r.status === 403 && r.body?.error === "ScopeMissing", said(r)];
    },
  ],
]);

// (2)
let metaCred, membersCred;
await check("2", "the session reads meta and members through com.atproto.space.*", [
  [
    "getSpace(meta) with the session",
    async () => {
      const r = await asGroup("com.atproto.space.getSpace", { space: META });
      return [r.ok, r.ok ? `policy ${short(r.body.policy, 200)}` : said(r)];
    },
  ],
  [
    "listRecords on the group's own repo in meta with the session itself (DPoP, no credential)",
    async () => {
      const r = await asGroup("com.atproto.space.listRecords", { space: META, repo: riders.did });
      return [
        null,
        r.ok
          ? `${r.body.records?.length} record(s)`
          : `refused: ${said(r)} (space reads take a credential only)`,
      ];
    },
  ],
  [
    "a delegation token for meta from the session, and a credential for it (getDelegationToken, authorizeSpaceSync)",
    async () => {
      const got = await credentialFor(META);
      if (got.refused)
        return [
          false,
          got.refused,
          "group-host, as the group's PDS, must answer com.atproto.space.getDelegationToken for a group session whose scope reads the space, signed with the group's key, as a PDS does for its accounts",
        ];
      metaCred = got.cred;
      const c = metaCred.claims();
      return [
        true,
        `credential iss ${c.iss}, sub ${c.sub}, bound to ${c.cnf?.kid?.slice(0, 24)}…, spaceRev ${metaCred.spaceRev}`,
      ];
    },
  ],
  [
    "the about and config records (listRecords in meta, the group's repo)",
    async () => {
      if (!metaCred) return [false, "no credential"];
      const a = await list(metaCred, riders.did, "org.atgrp.about");
      const c = await list(metaCred, riders.did, "org.atgrp.config");
      if (!a.ok || !c.ok) return [false, `${said(a)} / ${said(c)}`];
      const about = a.body.records[0]?.value ?? {};
      const config = c.body.records[0]?.value ?? {};
      return [
        !!about.displayName &&
          about.website === riders.website &&
          config.joinPolicy === riders.joinPolicy,
        `about "${about.displayName}", website ${about.website}; config joinPolicy ${config.joinPolicy}`,
      ];
    },
  ],
  [
    "the about record again, by getRecord with a MAC",
    async () => {
      if (!metaCred) return [false, "no credential"];
      const r = await metaCred.get(
        HOST,
        "com.atproto.space.getRecord",
        { repo: riders.did, collection: "org.atgrp.about", rkey: "self" },
        riders.did,
        { mac: space.RECORD_MAC_PROFILE },
      );
      return [
        r.ok,
        r.ok
          ? `${r.status}, signature-input ${r.headers.get("signature-input") ? "present" : "absent"}`
          : said(r),
      ];
    },
  ],
  [
    "a credential for members",
    async () => {
      const got = await credentialFor(MEMBERS);
      if (got.refused) return [false, got.refused];
      membersCred = got.cred;
      return [true, `spaceRev ${membersCred.spaceRev}`];
    },
  ],
  [
    "rules, roles, memberships and the permissions record (listRecords in members, the group's repo)",
    async () => {
      if (!membersCred) return [false, "no credential"];
      const r = await list(membersCred, riders.did);
      if (!r.ok) return [false, said(r)];
      const by = {};
      for (const x of r.body.records) (by[x.collection] ??= []).push(x);
      const roles = (by["org.atgrp.role"] ?? []).map((x) => x.rkey);
      const rules = (by["org.atgrp.rule"] ?? []).map((x) => x.value.title);
      const members = (by["org.atgrp.membership"] ?? []).map(
        (x) => `${x.rkey.slice(-6)}:${(x.value.roles ?? []).join("+")}`,
      );
      return [
        roles.length > 0 && members.length > 0 && rules.length === riders.rules,
        `${Object.entries(by)
          .map(([c, l]) => `${c} ×${l.length}`)
          .join(
            ", ",
          )}\n      rules: ${rules.join(", ")}\n      roles: ${roles.join(", ")}\n      memberships: ${members.join(", ")}`,
      ];
    },
  ],
  [
    "confirmations, in members' own repos: the writer set (listWriters), then each writer's repo at its PDS",
    async () => {
      if (!membersCred) return [false, "no credential"];
      const w = await membersCred.get(HOST, "com.atproto.space.listWriters", {}, riders.did);
      if (!w.ok) return [false, `listWriters: ${said(w)}`];
      const writers = (w.body.repos ?? [])
        .filter((x) => x.$type?.endsWith("repoWrite"))
        .map((x) => x.repo)
        .filter((d) => d !== riders.did);
      const found = [];
      for (const d of writers) {
        const r = await list(membersCred, d, "org.atgrp.confirmation");
        found.push(
          `${Object.entries(accounts).find(([, a]) => a.did === d)?.[0] ?? d}: ${r.ok ? `${r.body.records.length} confirmation(s)` : said(r)}`,
        );
      }
      return [
        true,
        `${writers.length} writer(s) besides the group${found.length ? `\n      ${found.join("\n      ")}` : " (the seed writes no confirmations)"}`,
      ];
    },
  ],
]);

// (3)
let poolCred;
let carolPhoto;
/// What this check wrote of carol's, to take away at the end.
const carols = [];
await check("3", "the session reads the pool: carol's records at carol's PDS", [
  [
    "carol's gallery and photo in the pool, written at her PDS as Grain writes them (if the seed left none)",
    async () => {
      const have = await atPds(accounts.carol, "com.atproto.space.listRecords", {
        params: { space: POOL, repo: accounts.carol.did, collection: "social.grain.photo" },
      });
      if (have.ok && have.body.records.length)
        return [null, `${have.body.records.length} photo(s) there already`];
      const now = new Date().toISOString();
      const blob = await atPds(accounts.carol, "com.atproto.repo.uploadBlob", {
        body: scene("night"),
        type: "image/png",
      });
      if (!blob.ok) return [false, `uploadBlob: ${said(blob)}`];
      const gallery = await atPds(accounts.carol, "com.atproto.space.createRecord", {
        input: {
          repo: accounts.carol.did,
          space: POOL,
          collection: "social.grain.gallery",
          record: { $type: "social.grain.gallery", title: "Night loop", createdAt: now },
        },
      });
      const photo = await atPds(accounts.carol, "com.atproto.space.createRecord", {
        input: {
          repo: accounts.carol.did,
          space: POOL,
          collection: "social.grain.photo",
          record: {
            $type: "social.grain.photo",
            photo: blob.body.blob,
            alt: "A night ride",
            aspectRatio: { width: 900, height: 600 },
            createdAt: now,
          },
        },
      });
      for (const r of [gallery, photo]) if (r.ok) carols.push(r.body.uri);
      return [
        gallery.ok && photo.ok,
        gallery.ok && photo.ok
          ? `the seed left none: wrote ${carols.join(", ")}`
          : `${said(gallery)} / ${said(photo)}`,
      ];
    },
  ],
  [
    "a credential for the pool",
    async () => {
      const got = await credentialFor(POOL);
      if (got.refused) return [false, got.refused];
      poolCred = got.cred;
      return [true, `spaceRev ${poolCred.spaceRev}`];
    },
  ],
  [
    "the pool's writers (listWriters at the host)",
    async () => {
      if (!poolCred) return [false, "no credential"];
      const w = await poolCred.get(HOST, "com.atproto.space.listWriters", {}, riders.did);
      if (!w.ok) return [false, said(w)];
      const names = (w.body.repos ?? []).map(
        (x) =>
          `${Object.entries(accounts).find(([, a]) => a.did === x.repo)?.[0] ?? x.repo}${x.$type?.endsWith("repoRemoved") ? " (removed)" : ""}`,
      );
      return [names.includes("carol"), names.join(", ") || "none"];
    },
  ],
  [
    "carol's galleries and photos (listRecords at carol's PDS)",
    async () => {
      if (!poolCred) return [false, "no credential"];
      const g = await list(poolCred, accounts.carol.did, "social.grain.gallery");
      const p = await list(poolCred, accounts.carol.did, "social.grain.photo");
      if (!g.ok || !p.ok) return [false, `${said(g)} / ${said(p)}`];
      carolPhoto = p.body.records.find((x) => x.value.photo);
      return [
        g.body.records.length > 0,
        `${g.body.records.length} galler(ies): ${g.body.records.map((x) => x.value.title).join(", ")}; ${p.body.records.length} photo(s)`,
      ];
    },
  ],
  [
    "one gallery by getRecord with a MAC, at carol's PDS",
    async () => {
      if (!poolCred) return [false, "no credential"];
      const g = await list(poolCred, accounts.carol.did, "social.grain.gallery");
      const first = g.body.records?.[0];
      if (!first) return [false, "no gallery"];
      const r = await poolCred.get(
        pds,
        "com.atproto.space.getRecord",
        { repo: accounts.carol.did, collection: first.collection, rkey: first.rkey },
        accounts.carol.did,
        { mac: space.RECORD_MAC_PROFILE },
      );
      return [r.ok, r.ok ? `${r.status} "${r.body.value?.title}"` : said(r)];
    },
  ],
  [
    "a photo's blob (getBlob at carol's PDS)",
    async () => {
      if (!poolCred) return [false, "no credential"];
      if (!carolPhoto) return [false, "carol has no photo in the pool"];
      const cid = carolPhoto.value.photo.ref.$link;
      const r = await poolCred.get(
        pds,
        "com.atproto.space.getBlob",
        { repo: accounts.carol.did, cid },
        accounts.carol.did,
        { raw: true },
      );
      const bytes = r.ok ? (await r.arrayBuffer()).byteLength : 0;
      return [
        r.ok,
        r.ok
          ? `${r.status}, ${r.headers.get("content-type")}, ${bytes} bytes`
          : `${r.status} ${await r.text()}`,
      ];
    },
  ],
]);

// (4)
let syncCred;
let written;
let sinceWrite;
let writtenAt;
const registration = { endpoint: APP, token: b64(randomBytes(24)) };
await check(
  "4",
  "the session syncs the pool: authorizeSpaceSync with notify, and hears of carol's write",
  [
    [
      "authorizeSpaceSync with notify (endpoint this script serves)",
      async () => {
        const got = await credentialFor(POOL, registration);
        if (got.refused) return [false, got.refused];
        syncCred = got.cred;
        const c = confirmations.at(-1);
        return [
          !!c,
          c
            ? `the host asked ${APP}/xrpc/com.atproto.space.confirmRegistration (authorization header: ${c.headers.authorization ? "yes" : "none"}) with {space, token, challenge}, and the echo registered it`
            : "no confirmRegistration came",
        ];
      },
    ],
    [
      "carol writes a gallery into the pool at her PDS",
      async () => {
        sinceWrite = notices.length;
        writtenAt = Date.now();
        const r = await atPds(accounts.carol, "com.atproto.space.createRecord", {
          input: {
            repo: accounts.carol.did,
            space: POOL,
            collection: "social.grain.gallery",
            record: {
              $type: "social.grain.gallery",
              title: "Shared-session check",
              createdAt: new Date().toISOString(),
            },
          },
        });
        written = r.ok ? r.body : undefined;
        return [r.ok, r.ok ? `${r.body.uri}` : said(r)];
      },
    ],
    [
      "the app is told (notifySpaceUpdate at its endpoint)",
      async () => {
        const since = sinceWrite;
        const deadline = Date.now() + 15000;
        const heard = () =>
          notices.slice(since).find((x) => x.body?.update?.repo === accounts.carol.did);
        while (!heard() && Date.now() < deadline)
          await new Promise((d) => {
            hear = d;
            setTimeout(d, 500);
          });
        const n = heard();
        if (!n)
          return [false, `nothing of carol's in 15 s (${notices.length - since} other notice(s))`];
        const { authorization } = n.headers;
        return [
          n.body.token === registration.token,
          `${n.at - writtenAt} ms after her write: POST ${APP}/xrpc/com.atproto.space.notifySpaceUpdate, authorization: ${authorization ?? "none"}, body ${short(n.body, 300)}`,
        ];
      },
    ],
    [
      "the app reads the new record where it was written (getRecord at carol's PDS)",
      async () => {
        if (!written || !syncCred) return [false, "nothing written, or no credential"];
        const rkey = written.uri.split("/").pop();
        const r = await syncCred.get(
          pds,
          "com.atproto.space.getRecord",
          { repo: accounts.carol.did, collection: "social.grain.gallery", rkey },
          accounts.carol.did,
          { mac: space.RECORD_MAC_PROFILE },
        );
        return [r.ok, r.ok ? `"${r.body.value?.title}"` : said(r)];
      },
    ],
    [
      "what receiving it takes",
      async () => [
        null,
        "an endpoint the host can reach (https, or http while the host is), answering confirmRegistration and notifySpaceUpdate under /xrpc; the notice carries only the registration's token, unsigned. The delegation token is the group's (signed by the group's key at the host), the credential is bound to the app's own P-256 key: grain.social's #atproto key is used nowhere",
      ],
    ],
  ],
);

// (6)
const labelled = [];
await check("6", "the session reads the group's !takedown labels in the pool and members spaces", [
  [
    "alice labels carol's new gallery !takedown (atgrp mod label)",
    async () => {
      if (!written) return [false, "nothing written"];
      const r = atgrp(accounts.alice, "mod", "label", riders.did, written.uri, "!takedown");
      if (r.ok) labelled.push(written.uri);
      return [r.ok, r.out.slice(0, 300)];
    },
  ],
  [
    "and carol's account !takedown, which goes in the members space",
    async () => {
      const r = atgrp(accounts.alice, "mod", "label", riders.did, accounts.carol.did, "!takedown");
      if (r.ok) labelled.push(accounts.carol.did);
      return [r.ok, r.out.slice(0, 300)];
    },
  ],
  [
    "the label records in the pool (listRecords, the group's repo, com.atproto.label.record)",
    async () => {
      if (!poolCred) return [false, "no credential"];
      const r = await list(poolCred, riders.did, LABEL);
      if (!r.ok) return [false, said(r)];
      const mine = r.body.records.filter(
        (x) =>
          x.value.uri === written?.uri ||
          x.value.subject === written?.uri ||
          JSON.stringify(x.value).includes(written?.uri),
      );
      return [
        mine.length > 0,
        `${r.body.records.length} label(s); on carol's gallery: ${short(
          mine.map((x) => x.value),
          300,
        )}`,
      ];
    },
  ],
  [
    "the label records in members",
    async () => {
      if (!membersCred) return [false, "no credential"];
      const r = await list(membersCred, riders.did, LABEL);
      if (!r.ok) return [false, said(r)];
      const mine = r.body.records.filter((x) =>
        JSON.stringify(x.value).includes(accounts.carol.did),
      );
      return [
        mine.length > 0,
        `${r.body.records.length} label(s); on carol: ${short(
          mine.map((x) => x.value),
          300,
        )}`,
      ];
    },
  ],
  [
    "the labels taken off again",
    async () => {
      const out = labelled.map((s) => {
        const r = atgrp(accounts.alice, "mod", "label", riders.did, s, "!takedown", "--undo");
        return `${s.slice(0, 40)}: ${r.ok ? "off" : r.out.slice(0, 200)}`;
      });
      return [true, out.join("; ") || "none on"];
    },
  ],
]);

// (5)
let tokenId;
let spare;
let rolesBefore = {};
const roleOf = async () => {
  const r = await asMember(accounts.alice, "org.atgrp.internal.listMembers", {
    params: { group: riders.did, limit: "100" },
  });
  if (!r.ok) throw new Error(`listMembers: ${said(r)}`);
  return Object.fromEntries(r.body.members.map((m) => [m.actor.did, m.roles.map((x) => x.role)]));
};
const ours = (r) => (r.body.sessions ?? r.body.tokens ?? []).filter((s) => s.clientId === clientId);
await check("5", "narrowing: alice stops being an admin; the host lists and ends the session", [
  [
    "the session among the group's (internal.listGroupTokens, as alice)",
    async () => {
      const r = await asMember(accounts.alice, "org.atgrp.internal.listGroupTokens", {
        params: { group: riders.did },
      });
      if (!r.ok) return [false, said(r)];
      const mine = ours(r);
      tokenId = mine[0]?.tokenId;
      return [
        !!tokenId,
        mine.length ? `${short(mine[0], 400)}` : `not listed: ${short(r.body, 300)}`,
      ];
    },
  ],
  [
    "bob made an admin, then alice made a member alone (atgrp member assign)",
    async () => {
      rolesBefore = await roleOf();
      const bob = atgrp(
        accounts.alice,
        "member",
        "assign",
        riders.did,
        accounts.bob.did,
        [...new Set([...rolesBefore[accounts.bob.did], "admin"])].join(","),
      );
      if (!bob.ok) return [false, `bob: ${bob.out}`];
      const alice = atgrp(
        accounts.bob,
        "member",
        "assign",
        riders.did,
        accounts.alice.did,
        "member",
      );
      const now = await roleOf();
      return [
        alice.ok,
        `${alice.ok ? "" : `${alice.out}; `}alice ${rolesBefore[accounts.alice.did]} → ${now[accounts.alice.did]}, bob ${rolesBefore[accounts.bob.did]} → ${now[accounts.bob.did]}`,
      ];
    },
  ],
  [
    "the session after: getSession, getSpace(members), a fresh pool credential",
    async () => {
      const s = await asGroup("com.atproto.server.getSession");
      const g = await asGroup("com.atproto.space.getSpace", { space: MEMBERS });
      const c = await credentialFor(POOL);
      return [
        null,
        `getSession ${s.status}, getSpace ${g.status}, pool credential ${c.refused ?? "given"} — alice is still a member, and members read all three spaces, so a read-only session keeps reading`,
      ];
    },
  ],
  [
    "still listed, naming alice (listGroupTokens as bob; as alice now)",
    async () => {
      const b = await asMember(accounts.bob, "org.atgrp.internal.listGroupTokens", {
        params: { group: riders.did },
      });
      const a = await asMember(accounts.alice, "org.atgrp.internal.listGroupTokens", {
        params: { group: riders.did },
      });
      const mine = b.ok ? ours(b) : [];
      return [
        mine.length > 0,
        `as bob: ${b.ok ? `${mine.length} of ours, member ${mine[0]?.member === accounts.alice.did ? "alice" : mine[0]?.member}` : said(b)}; as alice: ${a.ok ? "listed" : said(a)}`,
      ];
    },
  ],
  [
    "a spare delegation token for the pool, taken before the revoke",
    async () => {
      const t = await asGroup("com.atproto.space.getDelegationToken", { space: POOL });
      spare = t.ok ? t.body.token : undefined;
      return [t.ok, t.ok ? "given" : said(t)];
    },
  ],
  [
    "bob revokes it (internal.revokeGroupToken)",
    async () => {
      if (!tokenId) return [false, "no tokenId"];
      const r = await asMember(accounts.bob, "org.atgrp.internal.revokeGroupToken", {
        input: { group: riders.did, tokenId },
      });
      return [r.ok, r.ok ? `${r.status}` : said(r)];
    },
  ],
  [
    "the session after: getSession, refresh, a delegation token",
    async () => {
      const s = await asGroup("com.atproto.server.getSession");
      const f = await appDpop.fetch(`${HOST}/oauth/token`, {
        method: "POST",
        headers: FORM,
        body: authenticated({ grant_type: "refresh_token", refresh_token: grant.refresh }),
      });
      const t = await asGroup("com.atproto.space.getDelegationToken", { space: POOL });
      return [
        !s.ok && !f.ok && !t.ok,
        `getSession ${said(s)}; refresh ${said(f)}; getDelegationToken ${said(t)}`,
      ];
    },
  ],
  [
    "a pool credential given before the revoke, at carol's PDS",
    async () => {
      if (!syncCred) return [false, "no credential"];
      const r = await list(syncCred, accounts.carol.did, "social.grain.gallery");
      const left = syncCred.claims().exp - Math.floor(Date.now() / 1000);
      return [
        !r.ok,
        r.ok
          ? `still reads (${r.body.records.length} galleries), for ${left} s more`
          : `refused, with ${left} s of it left: ${said(r)}`,
        "the host revokes a grant's credentials with it and tells the writers' PDSes (notifyCredentialsRevoked)",
      ];
    },
  ],
  [
    "the delegation token taken before the revoke buys nothing (authorizeSpaceSync)",
    async () => {
      if (!spare) return [false, "no delegation token"];
      const key = await P256Keypair.create({ exportable: true });
      const c = await asked(`${HOST}/xrpc/com.atproto.space.authorizeSpaceSync`, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ space: POOL, credentialKey: key.did(), delegationToken: spare }),
      });
      return [!c.ok, c.ok ? "a credential, still" : `refused: ${said(c)}`];
    },
  ],
  [
    "the notify registration after the revoke: carol deletes her check gallery",
    async () => {
      if (!written) return [false, "nothing written"];
      const since = notices.length;
      const rkey = written.uri.split("/").pop();
      const d = await atPds(accounts.carol, "com.atproto.space.deleteRecord", {
        input: { repo: accounts.carol.did, space: POOL, collection: "social.grain.gallery", rkey },
      });
      const deadline = Date.now() + 8000;
      while (notices.length === since && Date.now() < deadline)
        await new Promise((r) => {
          hear = r;
          setTimeout(r, 500);
        });
      const told = notices.slice(since).filter((n) => n.body?.token === registration.token);
      return [
        d.ok && told.length === 0,
        `delete ${d.status}; ${told.length ? `still told: ${short(told.at(-1).body, 200)}` : "not told in 8 s"}`,
      ];
    },
  ],
  [
    "alice's and bob's roles put back",
    async () => {
      const a = atgrp(
        accounts.bob,
        "member",
        "assign",
        riders.did,
        accounts.alice.did,
        rolesBefore[accounts.alice.did].join(","),
      );
      const b = atgrp(
        accounts.alice,
        "member",
        "assign",
        riders.did,
        accounts.bob.did,
        rolesBefore[accounts.bob.did].join(","),
      );
      const now = await roleOf();
      const same =
        JSON.stringify(now[accounts.alice.did]) ===
          JSON.stringify(rolesBefore[accounts.alice.did]) &&
        JSON.stringify(now[accounts.bob.did]) === JSON.stringify(rolesBefore[accounts.bob.did]);
      return [
        same,
        `alice ${now[accounts.alice.did]}, bob ${now[accounts.bob.did]}${a.ok ? "" : `; ${a.out}`}${b.ok ? "" : `; ${b.out}`}`,
      ];
    },
  ],
]);

// (7)
const INBOX = `at:space/${accounts.dave.did}/org.atgrp.inbox/self`;
const daveDpop = new Dpop();
const dave = {};
const DAVE_SCOPE = "atproto space:org.atgrp.inbox?action=read&manage=create";
const asDave = (nsid, { params, input } = {}) =>
  daveDpop.fetch(`${pds}/xrpc/${nsid}${params ? `?${new URLSearchParams(params)}` : ""}`, {
    method: input ? "POST" : "GET",
    headers: input ? { "content-type": "application/json" } : {},
    body: input ? JSON.stringify(input) : undefined,
    token: dave.access,
  });
/// Dave's credential for his inbox, from his PDS, its authority.
async function inboxCredential() {
  const t = await asDave("com.atproto.space.getDelegationToken", { params: { space: INBOX } });
  if (!t.ok) return { refused: `getDelegationToken: ${said(t)}` };
  const key = await P256Keypair.create({ exportable: true });
  const c = await asked(`${pds}/xrpc/com.atproto.space.authorizeSpaceSync`, {
    method: "POST",
    headers: { "content-type": "application/json" },
    body: JSON.stringify({ space: INBOX, credentialKey: key.did(), delegationToken: t.body.token }),
  });
  if (!c.ok) return { refused: `authorizeSpaceSync: ${said(c)}` };
  return { cred: new Credential(INBOX, c.body.credential, key, c.body.spaceRev) };
}
/// The invites in dave's inbox, read as the space's sync says: its writers
/// at his PDS, then each writer's repo where it is.
async function readInbox(cred) {
  const w = await cred.get(pds, "com.atproto.space.listWriters", {}, accounts.dave.did);
  if (!w.ok) return { refused: `listWriters at dave's PDS: ${said(w)}` };
  const writers = (w.body.repos ?? [])
    .filter((x) => x.$type?.endsWith("repoWrite"))
    .map((x) => x.repo);
  const invites = [];
  for (const d of writers) {
    const at = (await pdsOf(d)) ?? HOST;
    const r = await cred.get(
      at,
      "com.atproto.space.listRecords",
      { repo: d, collection: "org.atgrp.invite" },
      d,
    );
    invites.push({ from: d, at, r });
  }
  return { writers, invites };
}
await check("7", "an app with dave's own PDS session reads his inbox space", [
  [
    `dave signs in at his PDS, asking ${DAVE_SCOPE} (loopback client, as HUD's sign-in asks)`,
    async () => {
      const { verifier, challenge } = pkce();
      const redirect = "http://127.0.0.1/callback";
      const cid = `http://localhost?redirect_uri=${enc(redirect)}&scope=${enc(DAVE_SCOPE)}`;
      const par = await daveDpop.fetch(`${pds}/oauth/par`, {
        method: "POST",
        headers: FORM,
        body: form({
          client_id: cid,
          response_type: "code",
          redirect_uri: redirect,
          scope: DAVE_SCOPE,
          state: "s",
          code_challenge: challenge,
          code_challenge_method: "S256",
          login_hint: accounts.dave.handle,
        }),
      });
      if (!par.ok) return [false, `PAR: ${said(par)}`];
      const url = `${pds}/oauth/authorize?client_id=${enc(cid)}&request_uri=${enc(par.body.request_uri)}`;
      const back = execFileSync(
        process.execPath,
        [
          join(root, "harness/authorize.mjs"),
          accounts.dave.handle,
          accounts.dave.password,
          "--stop",
          url,
        ],
        { encoding: "utf8" },
      ).trim();
      const code = new URL(back).searchParams.get("code");
      if (!code) return [false, `no code: ${back}`];
      const t = await daveDpop.fetch(`${pds}/oauth/token`, {
        method: "POST",
        headers: FORM,
        body: form({
          grant_type: "authorization_code",
          code,
          redirect_uri: redirect,
          code_verifier: verifier,
          client_id: cid,
        }),
      });
      if (!t.ok) return [false, `token: ${said(t)}`];
      dave.access = t.body.access_token;
      return [t.body.sub === accounts.dave.did, `granted ${t.body.scope}`];
    },
  ],
  [
    "his inbox at his PDS (getSpace)",
    async () => {
      const r = await asDave("com.atproto.space.getSpace", { params: { space: INBOX } });
      dave.inbox = r.ok;
      return [null, r.ok ? `exists: ${short(r.body, 250)}` : `none: ${said(r)}`];
    },
  ],
  [
    "a credential for it from his PDS, and the invites in it",
    async () => {
      if (!dave.inbox)
        return [
          null,
          "no inbox yet: an invite is the group's record in the invitee's inbox, which exists only once the invitee's app makes it (createSpace, memberspace policy, publicWrite); until then the invite waits on the host's own list (internal.getActorInvites). The next step makes it",
        ];
      const got = await inboxCredential();
      if (got.refused) return [false, got.refused];
      const read = await readInbox(got.cred);
      if (read.refused) return [false, read.refused];
      const found = read.invites.find((x) => x.from === desert.did);
      return [
        !!found?.r.ok && found.r.body.records.length > 0,
        `writers: ${read.writers.join(", ") || "none"}; ${read.invites.map((x) => `${x.from === desert.did ? "Desert Bike Gang" : x.from}: ${x.r.ok ? `${x.r.body.records.length} invite(s)` : said(x.r)}`).join("; ") || "no invites"}`,
      ];
    },
  ],
  [
    "if his inbox was missing: his app makes it (createSpace with his session), bob invites him again, and the app reads it",
    async () => {
      if (dave.inbox) return [null, "it was there"];
      const made = await asDave("com.atproto.space.createSpace", {
        input: {
          spaceType: "org.atgrp.inbox",
          skey: "self",
          policy: { $type: "com.atproto.memberspace.policy", publicWrite: true },
        },
      });
      if (!made.ok) return [false, `createSpace: ${said(made)}`];
      const undo = atgrp(
        accounts.bob,
        "invite",
        "send",
        desert.did,
        accounts.dave.handle,
        "--undo",
      );
      const again = atgrp(
        accounts.bob,
        "invite",
        "send",
        desert.did,
        accounts.dave.handle,
        "--message",
        "Come ride the washes with us.",
      );
      if (!again.ok)
        return [false, `invite again: ${again.out}${undo.ok ? "" : ` (undo: ${undo.out})`}`];
      await sleep(1500);
      const got = await inboxCredential();
      if (got.refused) return [false, got.refused];
      const read = await readInbox(got.cred);
      if (read.refused) return [false, read.refused];
      const found = read.invites.find((x) => x.from === desert.did);
      return [
        !!found?.r.ok && found.r.body.records.length > 0,
        `inbox ${made.body.space}; writers: ${read.writers.join(", ") || "none"}; ${
          read.invites
            .map(
              (x) =>
                `${x.from === desert.did ? "Desert Bike Gang" : x.from} at ${x.at}: ${
                  x.r.ok
                    ? `${x.r.body.records.length} invite(s) ${short(
                        x.r.body.records.map((y) => y.value),
                        200,
                      )}`
                    : said(x.r)
                }`,
            )
            .join("; ") || "no invites"
        }`,
      ];
    },
  ],
]);

// What this check wrote of carol's in the pool, taken away.
for (const uri of carols) {
  const [collection, rkey] = uri.split("/").slice(-2);
  await atPds(accounts.carol, "com.atproto.space.deleteRecord", {
    input: { repo: accounts.carol.did, space: POOL, collection, rkey },
  });
}

console.log(
  `\n${results
    .sort((a, b) => a.id.localeCompare(b.id))
    .map((r) => `(${r.id}) ${r.ok ? "PASS" : "FAIL"}  ${r.title}`)
    .join("\n")}`,
);
app.close();
process.exit(0);
