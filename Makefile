.PHONY: all build release test bench lint fmt clean docker run help

# Default target
all: build

## Build in debug mode
build:
	cargo build -p fluxdb-server -p fluxdb-cli

## Build optimized release binaries
release:
	cargo build --release -p fluxdb-server -p fluxdb-cli

## Run all tests
test:
	cargo test --workspace

## Run only core unit tests
test-core:
	cargo test -p fluxdb-core

## Run integration tests
test-integration:
	cargo test --test '*' -p fluxdb-core

## Run criterion benchmarks
bench:
	cargo bench -p fluxdb-core

## Check formatting
fmt-check:
	cargo fmt --all -- --check

## Format code
fmt:
	cargo fmt --all

## Run linter
lint:
	cargo clippy --workspace --all-targets -- -D warnings

## Apply automatic fixes
fix:
	cargo fix --workspace --allow-dirty

## Clean build artifacts
clean:
	cargo clean

## Build Docker image
docker-build:
	docker build -t fluxdb:latest .

## Start FluxDB in Docker
docker-run:
	docker compose up -d fluxdb

## Start full monitoring stack
docker-monitoring:
	docker compose --profile monitoring up -d

## Stop all containers
docker-stop:
	docker compose down

## Run the server locally (debug build)
run:
	RUST_LOG=fluxdb=debug cargo run -p fluxdb-server

## Install CLI to PATH
install:
	cargo install --path crates/fluxdb-cli

## Run a quick health check against local server
health:
	curl -s http://localhost:8086/health | python3 -m json.tool

## Show Prometheus metrics
metrics:
	curl -s http://localhost:8086/metrics

## List all series
series:
	curl -s http://localhost:8086/series | python3 -m json.tool

## Send a test write
write-test:
	curl -s -X POST http://localhost:8086/write \
		-H 'Content-Type: application/json' \
		-d '{"measurement":"cpu","tags":{"host":"localhost"},"fields":{"usage":42.5}}'

## Run a test query
query-test:
	curl -s -X POST http://localhost:8086/query \
		-H 'Content-Type: application/json' \
		-d '{"q":"SELECT usage FROM cpu"}' | python3 -m json.tool

## Generate documentation
docs:
	cargo doc --workspace --no-deps --open

## Show help
help:
	@grep -E '^## ' Makefile | sed 's/## /  /'
