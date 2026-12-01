# syntax=docker/dockerfile:1

# grain.social's web: the SvelteKit app in web/, built with adapter-node
# into one server that needs no node_modules (every package is a
# devDependency, so bundled). HUD fronts it, handing it every request it
# does not answer itself (HUD_WEB). Built from the repository's root, from
# web/ alone (Dockerfile.dockerignore); its npm ci fetches HUD's packages
# from HUD's registry on knotless.dev (web/.npmrc):
#
#   docker build -f web/Dockerfile -t grain-web .
#   docker run -e HUD_INTERNAL_URL=http://hud:8787 -e PUBLIC_ORIGIN=https://grain.social \
#     -e SESSION_SECRET=<32+ random bytes> -p 3000:3000 grain-web
#
# /_app/version.json answers without asking HUD: the health check.

FROM node:24-bookworm-slim AS build
WORKDIR /src/web
COPY web/package.json web/package-lock.json web/.npmrc ./
RUN npm ci --no-audit --no-fund
COPY web /src/web
RUN npm run build

FROM node:24-bookworm-slim
# The commit built, as /_status says it: `--build-arg GRAIN_COMMIT=<sha>`.
ARG GRAIN_COMMIT
ENV NODE_ENV=production \
    GRAIN_COMMIT=${GRAIN_COMMIT} \
    HOST=0.0.0.0 \
    PORT=3000 \
    # HUD in front says the request's own host and scheme in these.
    HOST_HEADER=x-forwarded-host \
    PROTOCOL_HEADER=x-forwarded-proto \
    # A photo upload passes through (/api/upload).
    BODY_SIZE_LIMIT=64M
WORKDIR /app
COPY --from=build /src/web/build build
COPY --from=build /src/web/package.json /src/web/serve.js ./
USER node
EXPOSE 3000
# Keeps this build's client assets in ASSET_ARCHIVE beside the builds'
# before it, for pages from before a deploy, then runs `node build`.
CMD ["node", "serve.js"]
