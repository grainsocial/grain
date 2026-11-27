# syntax=docker/dockerfile:1

# The next grain.social's pages: the SvelteKit app in next/, built with
# adapter-node into one server that needs no node_modules (every package
# is a devDependency, so bundled). HUD fronts it, handing it every request
# it does not answer itself (HUD_WEB). Built from the repository's root,
# from next/ alone (Dockerfile.dockerignore); its npm ci fetches HUD's
# packages from HUD's registry on knotless.dev (next/.npmrc):
#
#   docker build -f next/Dockerfile -t grain-next .
#   docker run -e HUD_INTERNAL_URL=http://hud:8787 -e PUBLIC_ORIGIN=https://next.grain.social \
#     -e SESSION_SECRET=<32+ random bytes> -p 3000:3000 grain-next
#
# /_app/version.json answers without asking HUD: the health check.

FROM node:24-bookworm-slim AS build
WORKDIR /src/next
COPY next/package.json next/package-lock.json next/.npmrc ./
RUN npm ci --no-audit --no-fund
COPY next /src/next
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
COPY --from=build /src/next/build build
COPY --from=build /src/next/package.json /src/next/serve.js ./
USER node
EXPOSE 3000
# Keeps this build's client assets in ASSET_ARCHIVE beside the builds'
# before it, for pages from before a deploy, then runs `node build`.
CMD ["node", "serve.js"]
