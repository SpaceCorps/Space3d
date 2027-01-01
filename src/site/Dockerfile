# Build context: repository root (the site bundles docs/, integrations/ and the engine examples).
#   docker build -f src/site/Dockerfile -t space3d-site .
# Stage 1 builds the examples for the web (wasm), stage 2 the static site, stage 3 serves it.
FROM rust:1-bookworm AS wasm
RUN apt-get update && apt-get install -y --no-install-recommends nodejs \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /repo
COPY rust-toolchain.toml Cargo.toml Cargo.lock ./
COPY src/crates ./src/crates
COPY src/examples ./src/examples
COPY src/third_party ./src/third_party
COPY src/site/examples.json src/site/scripts/build-play.sh ./src/site/
# `tr -d '\r'`: checkouts made on Windows have CRLF line endings.
RUN tr -d '\r' < src/site/build-play.sh > /tmp/build-play.sh \
    && rustup target add wasm32-unknown-unknown \
    && v="$(tr -d '\r' < Cargo.lock | grep -A1 '^name = "wasm-bindgen"$' | sed -n 's/^version = "\(.*\)"/\1/p')" \
    && echo "wasm-bindgen $v" && cargo install wasm-bindgen-cli --locked --version "$v" \
    && mkdir -p src/site/scripts && cp /tmp/build-play.sh src/site/scripts/build-play.sh \
    && bash src/site/scripts/build-play.sh

FROM node:24-slim AS build
RUN corepack enable
WORKDIR /repo
COPY README.md ./
COPY src/docs ./src/docs
COPY src/crates/space3d-cli/src/commands/assets/catalog.tsv ./src/crates/space3d-cli/src/commands/assets/catalog.tsv
COPY src/integrations ./src/integrations
COPY src/site ./src/site
COPY --from=wasm /repo/src/site/public/play ./src/site/public/play
WORKDIR /repo/src/site
RUN corepack install && pnpm install --frozen-lockfile && pnpm run build

FROM nginxinc/nginx-unprivileged:stable-alpine
COPY src/site/nginx.conf /etc/nginx/conf.d/default.conf
COPY --from=build /repo/src/site/dist /usr/share/nginx/html
EXPOSE 8080
HEALTHCHECK CMD wget -qO- http://127.0.0.1:8080/ >/dev/null || exit 1
