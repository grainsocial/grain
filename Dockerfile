# syntax=docker/dockerfile:1

# grain-serve, with the grain CLI and grain-mcp, in one image:
# deploy/docker-compose.yml runs it as serve. Its base is node's for the
# healthcheck, which fetches /healthz with node, and its uid 1000 user.
# Built from the repository's root:
#
#   docker build -t grain-serve:current .

# The ffmpeg grain-serve reads stories' clips' frames with: built from
# FFmpeg's release with nothing but the MP4 and WebM demuxers, the H.264,
# HEVC, VP8 and VP9 decoders, scaling and a PPM encoder
# (deploy/ffmpeg.sh), 6.2 MB, in a stage of its own that Docker's
# cache keeps until the script changes.
FROM rust:1.98-bookworm AS ffmpeg
COPY deploy/ffmpeg.sh /ffmpeg.sh
RUN sh /ffmpeg.sh /opt/ffmpeg

FROM rust:1.98-bookworm AS serve
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY .cargo/ .cargo/
COPY crates/ crates/
COPY lexicons/ lexicons/
# The cache mounts keep the registry and the build between builds on the
# same machine, so a change rebuilds the crates it touches and not the rest.
# The deploy profile (Cargo.toml) is release's, built for the build's time.
# GRAIN_COMMIT, from deploy.sh, is the commit grain-serve logs and
# /_status says it runs: only what reads it rebuilds when it changes.
ARG GRAIN_COMMIT
ENV GRAIN_COMMIT=${GRAIN_COMMIT}
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --profile deploy --locked \
        -p grain-serve --bin grain-serve \
        -p grain --bin grain \
        -p grain-mcp --bin grain-mcp \
    && cp target/deploy/grain-serve target/deploy/grain target/deploy/grain-mcp /

FROM node:25-bookworm-slim
RUN apt-get update \
    && apt-get install -y --no-install-recommends ca-certificates tini \
    && rm -rf /var/lib/apt/lists/*
COPY --from=serve /grain-serve /grain /grain-mcp /usr/local/bin/
COPY --from=ffmpeg /opt/ffmpeg/bin/ffmpeg /usr/local/bin/
USER node
ENTRYPOINT ["tini", "--"]
CMD ["grain-serve", "--listen", "0.0.0.0:2600"]
