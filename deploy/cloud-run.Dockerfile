FROM node:24-bookworm AS dashboard
WORKDIR /workspace/hintstitch/apps/dashboard
COPY apps/dashboard/package*.json ./
RUN npm ci
COPY apps/dashboard ./
# The demo and dashboard share the OTP control with the SDK release.
RUN mkdir -p /workspace/hintstitch-sdk/packages/browser/src && \
    curl -fsSL https://raw.githubusercontent.com/hintstitch/hintstitch-sdk/376e3cc5f13e02943d0e7f5a1371a07754e26630/packages/browser/src/verification-code.ts -o /workspace/hintstitch-sdk/packages/browser/src/verification-code.ts && \
    echo '0a058344eb6c6f68d7bd4d3e1ab6e10b92e7090cb0f2aa89ffc434b0c5029c09  /workspace/hintstitch-sdk/packages/browser/src/verification-code.ts' | sha256sum -c - && npm run build

FROM rust:slim-bookworm AS build
RUN apt-get update && apt-get install -y --no-install-recommends pkg-config libsqlite3-dev && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.* ./
COPY crates crates
RUN cargo build --release --locked -p hintstitch-server --features postgres

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates libsqlite3-0 && rm -rf /var/lib/apt/lists/* && useradd -M -u 10001 hintstitch
COPY --from=build /src/target/release/hintstitch-server /usr/local/bin/
COPY --from=dashboard /workspace/hintstitch/apps/dashboard/dist /srv/team
USER hintstitch
EXPOSE 8080
ENTRYPOINT ["hintstitch-server"]
