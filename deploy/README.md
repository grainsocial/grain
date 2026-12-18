# Deploying grain-serve

grain-serve runs from one image, the root's `Dockerfile`, as the `serve`
service of the compose project in `deploy/docker-compose.yml`, on 2600.
`deploy/deploy.sh` builds the image on the host and rolls it over with
`deploy/rollout.sh`, as knotless's deploy does. grain.social's pages, the
app in `web/`, are a deploy of their own (`deploy/web-deploy.sh`, by
`.knotless/workflows/web-deploy.yml`).

```sh
cp deploy/local.env.example deploy/local.env   # GRAIN_HOST, GRAIN_DOMAIN, ...
just deploy                                    # deploy/deploy.sh
just logs serve 'select(.level == "WARN")'    # deploy/logs.sh
```

main deploys itself: on each push, `.knotless/workflows/deploy.yml` runs
`deploy/deploy.sh build` on the host while the commit's checks run, then
`deploy/deploy.sh up` once `check`, `test`, `web` and `lexicons` have all
passed, or `deploy/deploy.sh drop` when one fails or main has moved on.
Its `env:` is production's `deploy/local.env`: deploy.sh writes the host's
`/etc/grain-serve/.env` from it, whole, so a setting left out there is
unset on the host.

## On grain's host

grain's host (`~/code/hetzner-infra`, `stacks/grain`) runs one compose
project in `/etc/grain`: Caddy, the PDS, imgproxy and porxie. grain-serve
is a project of its own beside it, in `/etc/grain-serve`, as knotless's is
in `/etc/knotless`: deploy.sh writes `/etc/grain-serve/.env` and copies
`docker-compose.yml` and `rollout.sh` there, and keeps its state in
`GRAIN_DATA` (`/mnt/data/grain-serve`): `index.db`, the push key files
under `certs/`, and under `clips/` the copies of stories' clips it serves
them from until Bunny Stream plays them (`docs/video.md`): 2 GB at most,
a directory of each run's own, which the next run removes as it starts,
so nothing there need be kept or backed up.

The secrets are on the host alone, in `/etc/grain-serve/serve.env`
(mode 600), never in the repository or the deploy's environment:

```sh
GRAIN_CDN_KEY=<hex>            # imgproxy's IMGPROXY_KEY
GRAIN_CDN_SALT=<hex>           # imgproxy's IMGPROXY_SALT
BUNNY_API_KEY=<key>            # Bunny's account API key: purges the CDN of what is taken down or goes
BUNNY_STREAM_LIBRARY=<id>      # the stories' Bunny Stream library (docs/video.md): all five or none
BUNNY_STREAM_KEY=<key>         # its API key
BUNNY_STREAM_CDN=https://vz-….b-cdn.net
BUNNY_STREAM_TOKEN_KEY=<key>   # its pull zone's token authentication key
BUNNY_STREAM_WEBHOOK_SECRET=<key>  # its read-only API key, which signs its webhook
GRAIN_APNS_KEY_FILE=/data/certs/AuthKey.p8
GRAIN_FCM_KEY_FILE=/data/certs/firebase.json
CLOUDFLARE_ACCOUNT_ID=<id>
CLOUDFLARE_AI_TOKEN=<token>    # Workers AI only, for Clef
ARACHNID_SHIELD_USERNAME=<user>  # Arachnid Shield's API user, from C3P
ARACHNID_SHIELD_PASSWORD=<pass>  # its password: both or neither
```

What is not a secret is a flag in `docker-compose.yml`, set from `.env`
(`GRAIN_JETSTREAM`, `GRAIN_BACKFILL`, `GRAIN_CDN`, `GRAIN_APNS_*`, ...:
deploy.sh's header lists them). Empty turns a part off. Without
`BUNNY_API_KEY`, the CDN is still warmed with what arrives, and purged of
nothing (`crates/grain-serve/src/edge.rs`). Without the `BUNNY_STREAM_*`,
no story's clip is given to Bunny Stream, and each is its cover
(`docs/video.md`). Without the
`ARACHNID_SHIELD_*` pair, no image is hashed or checked; with one of the
two alone, serve refuses to start; with both, serve checks each new
image's PDQ hash against known CSAM with Arachnid Shield, sweeps all it
holds daily for what it has not hashed (what it held before, what
backfill puts), and holds a match for review (`docs/csam.md`).
Shield's own URL is the default;
`--arachnid-url` names another, as the tests' stand-in.

The image carries an ffmpeg of its own, `/usr/local/bin/ffmpeg`, which
serve reads stories' clips' frames with before a clip is served or given
to Bunny Stream (`docs/video.md`, "Checked first"): built in a stage of
the `Dockerfile` by `deploy/ffmpeg.sh` from FFmpeg's release tarball,
held to its SHA-256, with nothing but the MP4 and WebM demuxers, the
H.264, HEVC, VP8 and VP9 decoders, scaling and a PPM encoder, and no
network, device or external library: one binary of 6.2 MB on x86-64
(6,212,880 bytes), what it adds to the image. serve runs it without stdin, reading the clip's
copy under `/data/clips` and writing frames to a pipe, two clips at a
time, each held to 20 seconds, 30 seconds of CPU, 2 GB of address space
and no file written (`crates/grain-serve/src/clip/frames.rs`): within
the container's 2 CPUs and 2 GB. Its stage is rebuilt only when the
script changes; a first build takes about a minute.

### The proxy

TLS is Caddy's, in hetzner-infra. It reaches grain-serve on the external
docker network `GRAIN_PROXY_NETWORK` (`grain-serve`), which deploy.sh
makes, by the alias `grain-serve`. hetzner-infra's compose puts Caddy on
that network, as it puts it on `knotless`, and its Caddyfile sends grain's
domain there:

```caddyfile
grain.social, www.grain.social {
	import cf_tls
	reverse_proxy grain-serve:2600
	encode gzip zstd
}
```

grain-serve answers what it serves (XRPC, its DID document, OAuth, the
cards links unfurl into) and nothing else: any other path is not found.

It is reached by name, which docker's DNS answers with every running
container's address, so a rollout's two containers both answer until the
old one stops, and a dial to one not listening goes to the other.

### Deploys without downtime

`rollout.sh serve` moves serve: a second container starts beside the
running one, and the old one is stopped once the new one's healthcheck
(`/healthz`)
passes, or the new one is removed and the old one kept if it never does
within `GRAIN_ROLLOUT_TIMEOUT` (180s). serve is rolled only if the new
build keeps the index as it is, which `grain-serve --check-index
/data/index.db` says: a build whose migrations would change the tables
under the old one stops the old one first, down until the new one
listens; a build older than the index is not started.

## Monitoring

- `/healthz` answers `ok` while grain-serve listens: what docker's
  healthcheck and rollout.sh wait on.
- `/_status` answers 200, or 503, with JSON saying what does not hold:
  Jetstream connected and bringing events in the last two minutes, the
  index answering a read, and the disk under it with room (under 15% free
  is told of, under 5% fails). It says the `version` and `commit` running,
  the commit being the one deploy.sh built (`GRAIN_COMMIT`). It is never
  cached (`no-store`). A monitor off the host polls it.

## Logs

serve logs to the host's journal (the `journald` driver,
`x-logging` in docker-compose.yml), so a container's lines outlive it.
Each names its project and service (`COM_DOCKER_COMPOSE_PROJECT=grain-serve`,
`COM_DOCKER_COMPOSE_SERVICE`). deploy.sh and rollout.sh add a line with
the time for each step of a deploy to `/var/log/grain-serve-deploy.log`.
What serve logs, and `/metrics` and `PUT /log` on `--metrics`
(`0.0.0.0:9464`, unpublished: the container's address on its docker
network, where ops-probe on the host scrapes it), is in
[docs/observability.md](../docs/observability.md).

```sh
just logs serve --since 2h 'select(.level == "WARN" or .level == "ERROR")'
just logs deploys
```
