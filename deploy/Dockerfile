# syntax=docker/dockerfile:1
FROM node:24-bookworm-slim AS console
WORKDIR /src/apps/console
COPY apps/console/package*.json ./
RUN --mount=type=cache,target=/root/.npm npm ci --ignore-scripts --no-audit --no-fund
COPY apps/console/ ./
COPY crates/icons/assets/ /src/crates/icons/assets/
COPY assets/SourceCodePro-*.ttf assets/LICENSE-SourceCodePro /src/assets/
RUN npm run build

FROM rust:1.100.1-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY apps/ ./apps/
COPY crates/ ./crates/
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --locked --release -p termferry-server -p termferry-gateway && \
    install -D target/release/termferry-server /out/server && \
    install -D target/release/termferry-gateway /out/gateway

FROM debian:bookworm-slim AS runtime
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /opt/termferry
COPY LICENSE ./
USER 65532:65532
STOPSIGNAL SIGINT

FROM runtime AS server
COPY --from=build /out/server ./server
COPY --from=console /src/apps/console/dist ./console
ENV TF_BIND=0.0.0.0:8080 TF_CONSOLE_DIR=/opt/termferry/console
EXPOSE 8080
HEALTHCHECK --interval=15s --timeout=4s --start-period=20s --retries=3 \
    CMD ["curl","-fsS","http://127.0.0.1:8080/healthz"]
ENTRYPOINT ["/opt/termferry/server"]

FROM runtime AS gateway
COPY --from=build /out/gateway ./gateway
ENV TF_GATEWAY_BIND=0.0.0.0:8081
EXPOSE 8081
HEALTHCHECK --interval=15s --timeout=4s --start-period=20s --retries=3 \
    CMD ["curl","-fsS","http://127.0.0.1:8081/healthz"]
ENTRYPOINT ["/opt/termferry/gateway"]
