FROM rust:slim-bookworm AS build
RUN apt-get update && apt-get install -y --no-install-recommends pkg-config libsqlite3-dev && rm -rf /var/lib/apt/lists/*
WORKDIR /src
COPY Cargo.* ./
COPY crates crates
RUN cargo build --release --locked -p hintstitch-server

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates openssl libsqlite3-0 && rm -rf /var/lib/apt/lists/* && useradd -u 10001 -M hintstitch && install -d -o hintstitch /data
COPY --from=build /src/target/release/hintstitch-server /usr/local/bin/
COPY --chmod=755 deploy/start.sh /usr/local/bin/start
USER hintstitch
ENTRYPOINT ["/usr/local/bin/start"]
