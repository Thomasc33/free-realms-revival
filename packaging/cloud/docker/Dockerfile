# The Free Realms Revival server (unofficial fan project) in a container. docs/hosting/Docker.md is the guide.
# It holds no game files and no world content: the first start downloads the world into the volume.
# Build it from the repository's packaging/cloud folder, as compose.yaml does.
# Debian's image as of 24 December 2026, for PCs and ARM. The digest fixes its content; the upgrade below brings Debian's later security fixes.
FROM debian:12-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c AS release
RUN apt-get update -q && apt-get install -yq --no-install-recommends ca-certificates curl openssl python3
COPY install.sh /install.sh
# Empty: the newest release. install.sh takes only what the project's release key signed.
ARG VERSION=
RUN bash /install.sh --fetch-only /server ${VERSION:+--version "$VERSION"}

FROM debian:12-slim@sha256:8fc23199a66929a35c183c2592c022cd5a99f07fd512fc0e1b9cee4b7329fe2c
RUN apt-get update -q \
    && apt-get upgrade -yq \
    && apt-get install -yq --no-install-recommends ca-certificates openssl python3 \
    && rm -rf /var/lib/apt/lists/* \
    && useradd --uid 10001 --home-dir /data --shell /usr/sbin/nologin free-realms \
    && install -d -m 700 -o free-realms -g free-realms /data
COPY --from=release /server /opt/free-realms-server
COPY --chmod=755 docker/start.sh /usr/local/bin/start.sh
ENV FREEREALMS_SERVER_DATA=/data PATH=/opt/free-realms-server/bin:/usr/local/bin:/usr/bin:/bin
USER 10001:10001
WORKDIR /data
VOLUME /data
EXPOSE 20041/udp 20042/udp 20043/tcp 17782/tcp
# SIGTERM makes it save and stop; give it 90 seconds: docker stop -t 90.
STOPSIGNAL SIGTERM
HEALTHCHECK --interval=60s --timeout=15s --start-period=15m CMD freerealms-server status | grep -q ' is running\.$'
ENTRYPOINT ["start.sh"]
CMD ["run"]
