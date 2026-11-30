FROM node:24-bookworm-slim AS dashboard
WORKDIR /workspace/dashboard
COPY apps/dashboard/package*.json ./
RUN npm ci
COPY apps/dashboard .
RUN npm run build

FROM rust:slim-bookworm AS build
RUN apt-get update && apt-get install -y --no-install-recommends pkg-config libsqlite3-dev && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.* ./
COPY crates crates
RUN cargo build --release --locked -p hintstitch-server --features postgres

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libsqlite3-0 && rm -rf /var/lib/apt/lists/* && useradd -M -u 10001 hintstitch
COPY --from=build /src/target/release/hintstitch-server /usr/local/bin/
COPY --from=dashboard /workspace/dashboard/dist /srv/team
ENV HINTSTITCH_DASHBOARD_DIR=/srv/team
USER hintstitch
EXPOSE 8080
ENTRYPOINT ["hintstitch-server"]
