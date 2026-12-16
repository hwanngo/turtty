# syntax=docker/dockerfile:1
# The direct hub, without the machine service: terminals live outside the container.

FROM node:24-alpine AS web
WORKDIR /web
RUN corepack enable
COPY web/package.json web/pnpm-lock.yaml ./
RUN pnpm install --frozen-lockfile
COPY web/ ./
RUN pnpm build

FROM rust:1.95-alpine AS build
RUN apk add --no-cache build-base cmake perl
WORKDIR /src
# Dependencies first, against empty crates, so that this layer survives source changes.
COPY Cargo.toml Cargo.lock ./
COPY --parents crates/*/Cargo.toml ./
RUN rm -rf crates/hub-worker && for crate in crates/*; do \
        mkdir -p "$crate/src" && touch "$crate/src/lib.rs"; \
    done \
    && echo 'fn main() {}' > crates/tmux-browser/src/main.rs \
    && cargo build --release --locked -p tmux-browser
COPY migrations migrations
COPY crates crates
COPY --from=web /web/dist web/dist
# Cargo compares timestamps, and the copied files may be older than the empty ones.
RUN rm -rf crates/hub-worker && find crates -name '*.rs' -exec touch {} + \
    && cargo build --release --locked -p tmux-browser \
    && mkdir /data

FROM scratch
COPY --from=build /src/target/release/tmux-browser /usr/local/bin/tmux-browser
COPY --from=build --chown=65532:65532 --chmod=700 /data /data
USER 65532:65532
VOLUME /data
EXPOSE 7681
ENV TMUX_BROWSER_LISTEN=0.0.0.0:7681 \
    TMUX_BROWSER_DATA_DIR=/data \
    TMUX_BROWSER_CONFIG_DIR=/data/config \
    TMUX_BROWSER_BEHIND_PROXY=true \
    TMUX_BROWSER_HUB_ONLY=true
ENTRYPOINT ["/usr/local/bin/tmux-browser"]
CMD ["serve"]
