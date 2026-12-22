# Baton service image. Build from the repo root: docker compose -f serve/compose.yaml build
# It builds only baton-core, the `baton` CLI and baton-serve, so it never downloads Rune.

FROM rust:1-bookworm AS build
WORKDIR /src
COPY rust-toolchain.toml Cargo.lock ./
COPY serve/docker-workspace.toml Cargo.toml
COPY core core
COPY cli cli
COPY serve serve
RUN cargo build --release -p baton-serve -p baton-cli \
 && strip target/release/baton-serve target/release/baton

FROM debian:bookworm-slim
ARG GH_VERSION=2.108.0
RUN apt-get update \
 && apt-get install -y --no-install-recommends ca-certificates git curl bash \
 && rm -rf /var/lib/apt/lists/*
# gh for GitHub, with git using it for HTTPS credentials (GH_TOKEN from the environment).
RUN arch="$(dpkg --print-architecture)" \
 && curl -fsSL "https://github.com/cli/cli/releases/download/v${GH_VERSION}/gh_${GH_VERSION}_linux_${arch}.tar.gz" | tar xz -C /tmp \
 && mv /tmp/gh_*/bin/gh /usr/local/bin/gh && rm -rf /tmp/gh_* \
 && git config --system credential.https://github.com.helper '!gh auth git-credential'
# amp for thread links. Sign in once with `amp login` in the baton container; the sign-in is
# kept in $HOME, on the data volume. Rebuild the image to update amp.
RUN curl -fsSL https://ampcode.com/install.sh | AMP_HOME=/opt/amp bash \
 && ln -sf /opt/amp/bin/amp /usr/local/bin/amp && amp --version
COPY --from=build /src/target/release/baton-serve /src/target/release/baton /usr/local/bin/
# All state lives in /data: Baton's database and mirror, and the tools' own config and caches.
# The mirror is its own volume, which the briefer mounts read-only; new volumes copy this owner.
RUN mkdir -p /data/baton/repos && chown -R 10001:10001 /data
ENV HOME=/data/home BATON_HOME=/data/baton GH_CONFIG_DIR=/data/gh XDG_CONFIG_HOME=/data/home/.config \
    XDG_CACHE_HOME=/data/home/.cache BATON_LISTEN=0.0.0.0:8080
USER 10001:10001
EXPOSE 8080
# Each container checks the port it listens on: 8080 for the service, 8081 for the briefer.
HEALTHCHECK --interval=60s --timeout=5s CMD curl -fsS "http://127.0.0.1:${BATON_LISTEN##*:}/v1/health" || exit 1
ENTRYPOINT ["/bin/sh", "-c", "mkdir -p \"$HOME\" \"$BATON_HOME\" \"$GH_CONFIG_DIR\" && exec baton-serve \"$@\"", "baton-serve"]
