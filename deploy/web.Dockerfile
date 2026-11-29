FROM node:24-bookworm-slim AS dashboard
WORKDIR /app
COPY apps/dashboard/package*.json ./
RUN npm ci
COPY apps/dashboard .
RUN npm run build

FROM node:24-bookworm-slim AS demo
WORKDIR /sdk
COPY --from=sdk . .
RUN npm ci && npm run build

FROM caddy:2-alpine AS selfhost
COPY --from=dashboard /app/dist /srv/team
COPY deploy/Caddyfile.production /etc/caddy/Caddyfile

FROM selfhost AS local
COPY --from=demo /sdk/examples/checkout/dist /srv/demo
COPY deploy/Caddyfile /etc/caddy/Caddyfile
