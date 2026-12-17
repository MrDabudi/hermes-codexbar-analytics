FROM rust:slim-bookworm@sha256:e7e97f5b70b6b2ddad4aa07a235d2cf56863618ea254483aebf9e93fbac6f3bc AS rust
RUN rustup component add clippy rustfmt
FROM node:22-bookworm@sha256:a9d1a8d55c021ed343f07bf360b214da01a663c00e1ea1ab925e64b296611a31 AS web
RUN npm install --global --no-audit --no-fund pnpm@10.28.2
FROM rust AS darwin
RUN rustup target add aarch64-apple-darwin && apt-get update && apt-get install -y --no-install-recommends clang llvm && apt-get clean
ENV SDKROOT=/sdk MACOSX_DEPLOYMENT_TARGET=14.0 CC_aarch64_apple_darwin=clang AR_aarch64_apple_darwin=llvm-ar
