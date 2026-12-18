# The two programs a source's owner needs beside the source itself:
#   inflow-bridge   carries a source's feed from where the hub cannot reach to the relay beside the hub
#   inflow-check    asks a channel's address as the hub would and says whether what answers is a channel
#
#   docker build -t inflow-bridge https://github.com/freiberg-roman/inflow-source-template.git
#   docker run --rm --network host --entrypoint inflow-check inflow-bridge 'http://127.0.0.1:7200/page?url=…'

FROM rust:1-trixie AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY protocol protocol
COPY kit kit
COPY pipe pipe
COPY bridge bridge
COPY check check
# The protocol crate carries the skills, to hand them out.
COPY skills skills
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked -p inflow-bridge -p inflow-check \
    && cp target/release/inflow-bridge target/release/inflow-check /usr/local/bin/

FROM debian:trixie-slim
# The system's certificates: the bridge trusts what its machine trusts, so that it gets through a network
# that opens TLS with its own authority. Add that authority's certificate here if the image must know it.
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
COPY --from=build /usr/local/bin/inflow-bridge /usr/local/bin/inflow-check /usr/local/bin/
# Where the bridge keeps its key, its pairing and its spool: mount a folder there.
ENV INFLOW_BRIDGE_DIR=/data
# Never root.
USER 65534:65534
ENTRYPOINT ["inflow-bridge"]
CMD ["run"]
