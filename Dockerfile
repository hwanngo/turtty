# syntax=docker/dockerfile:1@sha256:572cebbc2b15e6f84c077742952674889cb63cd5e9b80abdffcbe587b6f19183
# The direct hub, without the machine service: terminals live outside the container.

FROM node:26.15.1-alpine@sha256:5f34ae846dc28d3666d2929d94301a3cf79ca946c36f467525ee869dfb171e33 AS web
WORKDIR /web
RUN npm install --global corepack@0.37.0 && corepack enable
COPY web/package.json web/pnpm-lock.yaml ./
RUN pnpm install --frozen-lockfile
COPY web/ ./
RUN pnpm build

# The release workflow builds for macOS with this same version.
FROM rust:1.101.0-alpine@sha256:fe64528d8717657eee4fabfeebf47335ac9e4f3b942008276853e8e0adb12c09 AS build
RUN apk add --no-cache build-base cmake perl
WORKDIR /src
# Dependencies first, against empty crates, so that this layer survives source changes.
COPY Cargo.toml Cargo.lock ./
COPY --parents crates/*/Cargo.toml ./
RUN rm -rf crates/hub-worker && for crate in crates/*; do \
        mkdir -p "$crate/src" && touch "$crate/src/lib.rs"; \
    done \
    && echo 'fn main() {}' > crates/turtty/src/main.rs \
    && cargo build --release --locked -p turtty
COPY migrations migrations
COPY crates crates
COPY --from=web /web/dist web/dist
# Cargo compares timestamps, and the copied files may be older than the empty ones.
RUN rm -rf crates/hub-worker && find crates -name '*.rs' -exec touch {} + \
    && cargo build --release --locked -p turtty \
    && mkdir /data

FROM scratch
COPY --from=build /src/target/release/turtty /usr/local/bin/turtty
COPY --from=build --chown=65532:65532 --chmod=700 /data /data
USER 65532:65532
VOLUME /data
EXPOSE 7681
ENV TURTTY_LISTEN=0.0.0.0:7681 \
    TURTTY_DATA_DIR=/data \
    TURTTY_CONFIG_DIR=/data/config \
    TURTTY_BEHIND_PROXY=true \
    TURTTY_HUB_ONLY=true
ENTRYPOINT ["/usr/local/bin/turtty"]
CMD ["serve"]
