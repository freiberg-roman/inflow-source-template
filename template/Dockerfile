# The source as an image: one small binary, run as nobody.

FROM rust:1-trixie AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src src
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/usr/local/cargo/git \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked \
    && cp target/release/inflow-source-example /usr/local/bin/

FROM debian:trixie-slim
# Certificates for outgoing HTTPS. Time zones are compiled into the binary.
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=build /usr/local/bin/inflow-source-example /usr/local/bin/
# Where a source that keeps a buffer writes it: mount a folder there, owned by the user the container runs as.
ENV INFLOW_STATE_DIR=/data
# Never root.
USER 65534:65534
CMD ["inflow-source-example"]
