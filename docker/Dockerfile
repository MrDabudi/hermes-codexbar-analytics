# Сборка консольного отчёта. Контекст ограничен Dockerfile.dockerignore.
FROM rust:slim-bookworm@sha256:e7e97f5b70b6b2ddad4aa07a235d2cf56863618ea254483aebf9e93fbac6f3bc AS builder
WORKDIR /src
COPY backend/Cargo.toml backend/Cargo.lock ./
COPY backend/src/*.rs ./src/
RUN cargo build --release --locked --bin hermes-analytics && strip target/release/hermes-analytics
COPY scripts/rust-notices.sh ./
RUN bash rust-notices.sh Cargo.toml host-tuple > RUST-NOTICES.txt && test -s RUST-NOTICES.txt

FROM debian:bookworm-slim@sha256:e67eeead736ff7bbe258ef088bff683635c561b1fcfefad0806c1df4ab49ce0e
COPY --from=builder /src/target/release/hermes-analytics /usr/local/bin/hermes-analytics
WORKDIR /app
COPY --from=builder --chmod=0444 /src/RUST-NOTICES.txt ./
COPY --chmod=0444 backend/pricing-routes.json LICENSE ./
USER 65532:65532
RUN test -r /app/pricing-routes.json && test -r /app/LICENSE && test -x /usr/local/bin/hermes-analytics
ENTRYPOINT ["/usr/local/bin/hermes-analytics", "--report", "--state", "/tmp/analytics", "--root", "/input", "--feeds", "/app/pricing-routes.json"]
