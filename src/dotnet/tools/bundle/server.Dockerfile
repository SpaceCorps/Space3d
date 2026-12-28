# syntax=docker/dockerfile:1
# The server of a multiplayer game in C#, from the bundle and the built game: no Rust, no .NET SDK.
#
#   1. Unpack space3d-dotnet-server-linux-x64.zip into the game's space3d folder.
#   2. dotnet build -c Release                                          (makes bin/page, the game's web page)
#   3. docker build -f space3d/server/Dockerfile -t my-game-server .    (in the game's folder)
#
# It takes players, their guest accounts and health checks (/healthz, /readyz) on port 7777, serves the game's web
# page there too, and drains and ends on SIGTERM. It is set for production: it wants the secrets SPACE3D_KEYS (`k1:`
# and 32 random bytes in base64) and SPACE3D_ADMIN_TOKENS (16 characters or more), and takes no player who only gives a
# name. Players on other machines need a proxy with TLS before it and SPACE3D__GAME__PUBLIC_URL=wss://HOST/play: see
# "Put it online" in the README. Settings: SPACE3D__SECTION__KEY variables (`--print-default-config` shows them).
ARG PLATFORM=linux/amd64
FROM --platform=$PLATFORM mcr.microsoft.com/dotnet/runtime-deps:11.0-resolute-chiseled
WORKDIR /app
# A zip unpacked on Windows loses the right to run the program.
COPY --chmod=755 space3d/server/linux-x64/ ./
# The web page of the game. The server plays the game of page/game.
COPY bin/page/ ./page/
COPY --chown=1654:1654 space3d/server/data/ /data/
ENV SPACE3D__ENV=production \
    SPACE3D__LOG__FORMAT=json \
    SPACE3D__GAME__BIND=0.0.0.0:7777 \
    SPACE3D__PLAYER_SERVICE__BIND=0.0.0.0:7777 \
    SPACE3D__GAME__ALLOW_DEV_AUTH=false \
    SPACE3D__GAME__WEB_DIR=/app/page \
    SPACE3D__PERSISTENCE__DATA_DIR=/data \
    SPACE3D__PLAYER_SERVICE__DB_PATH=/data/players.db
VOLUME ["/data"]
EXPOSE 7777
# The user `app` of the base image.
USER 1654
STOPSIGNAL SIGTERM
HEALTHCHECK --interval=10s --timeout=5s --start-period=30s CMD ["/app/Space3d.Server", "healthcheck", "--ready"]
ENTRYPOINT ["/app/Space3d.Server"]
