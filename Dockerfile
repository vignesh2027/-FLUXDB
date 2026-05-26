# Stage 1: Build
FROM rust:1.82-alpine AS builder

RUN apk add --no-cache musl-dev pkgconfig openssl-dev openssl-libs-static

WORKDIR /build

# Cache dependencies first
COPY Cargo.toml Cargo.lock ./
COPY crates/fluxdb-core/Cargo.toml     crates/fluxdb-core/
COPY crates/fluxdb-server/Cargo.toml   crates/fluxdb-server/
COPY crates/fluxdb-cli/Cargo.toml      crates/fluxdb-cli/
COPY crates/fluxdb-python/Cargo.toml   crates/fluxdb-python/

# Create placeholder src files so cargo can cache deps
RUN mkdir -p crates/fluxdb-core/src crates/fluxdb-server/src \
             crates/fluxdb-cli/src crates/fluxdb-python/src && \
    echo 'fn main(){}' > crates/fluxdb-server/src/main.rs && \
    echo 'fn main(){}' > crates/fluxdb-cli/src/main.rs && \
    touch crates/fluxdb-core/src/lib.rs && \
    touch crates/fluxdb-python/src/lib.rs

RUN cargo build --release -p fluxdb-server 2>/dev/null || true

# Now copy actual source
COPY crates crates/
RUN cargo build --release -p fluxdb-server -p fluxdb-cli

# Stage 2: Runtime
FROM alpine:3.19 AS runtime

RUN apk add --no-cache ca-certificates tzdata && \
    addgroup -S fluxdb && adduser -S fluxdb -G fluxdb

WORKDIR /app
COPY --from=builder /build/target/release/fluxdb-server /usr/local/bin/
COPY --from=builder /build/target/release/fluxdb       /usr/local/bin/

RUN mkdir -p /var/lib/fluxdb && chown fluxdb:fluxdb /var/lib/fluxdb

USER fluxdb
EXPOSE 8086
VOLUME ["/var/lib/fluxdb"]

ENV FLUXDB_DATA_DIR=/var/lib/fluxdb \
    FLUXDB_HOST=0.0.0.0 \
    FLUXDB_PORT=8086

HEALTHCHECK --interval=30s --timeout=3s --start-period=5s --retries=3 \
    CMD wget -qO- http://localhost:8086/health || exit 1

ENTRYPOINT ["fluxdb-server"]
