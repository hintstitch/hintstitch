FROM node:24-bookworm-slim AS dashboard
WORKDIR /workspace/hintstitch/apps/dashboard
COPY apps/dashboard/package*.json ./
RUN npm ci
COPY apps/dashboard .
COPY --from=sdk /packages/browser/src/verification-code.ts /workspace/hintstitch-sdk/packages/browser/src/verification-code.ts
RUN npm run build

FROM node:24-bookworm-slim AS demo
WORKDIR /sdk
COPY --from=sdk . .
RUN npm ci && npm run build

FROM caddy:2-alpine AS selfhost
COPY --from=dashboard /workspace/hintstitch/apps/dashboard/dist /srv/team
COPY deploy/Caddyfile.production /etc/caddy/Caddyfile

FROM selfhost AS local
COPY --from=demo /sdk/examples/checkout/dist /srv/demo
COPY deploy/Caddyfile /etc/caddy/Caddyfile
