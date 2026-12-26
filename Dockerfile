# Source build; the public repository need not publish a prebuilt container.
FROM rust:1.100.1-bookworm AS build
WORKDIR /work
COPY Cargo.toml Cargo.lock LICENSE README.md ./
COPY src ./src
COPY public ./public
COPY docs ./docs
COPY scripts ./scripts
COPY vendor ./vendor
COPY tests/fixtures ./tests/fixtures
RUN cargo build --release --locked

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates curl && rm -rf /var/lib/apt/lists/* \
 && groupadd --system --gid 10001 openmoot \
 && useradd --system --uid 10001 --gid 10001 --home-dir /data --no-create-home --shell /usr/sbin/nologin openmoot \
 && install -d -o 10001 -g 10001 -m 0700 /data \
 && touch /data/.openmoot-volume && chown 10001:10001 /data/.openmoot-volume && chmod 0600 /data/.openmoot-volume
COPY --from=build /work/target/release/openmoot /usr/local/bin/openmoot
COPY LICENSE THIRD-PARTY-NOTICES.md /usr/share/doc/openmoot/
COPY docs/bricolage-OFL.txt docs/jetbrains-mono-OFL.txt /usr/share/doc/openmoot/
COPY vendor/tiny_http/LICENSE-MIT vendor/tiny_http/LICENSE-APACHE /usr/share/doc/openmoot/
USER 10001:10001
WORKDIR /data
EXPOSE 8787
VOLUME ["/data"]
ENTRYPOINT ["/usr/local/bin/openmoot"]
CMD ["--private","--self-host-dir","/data","--host","0.0.0.0","--port","8787","--no-open"]
