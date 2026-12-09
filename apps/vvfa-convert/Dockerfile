# Build from the repository root:
#   docker build -f apps/vvfa-convert/Dockerfile -t vvfa-convert .
#   docker run --rm -p 8080:8080 vvfa-convert
# Put a TLS-terminating proxy (or your platform's HTTPS) in front of it.
FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
RUN cargo build --release --locked -p vvfa-convert

FROM debian:bookworm-slim
RUN apt-get update \
 && apt-get install --yes --no-install-recommends ffmpeg ca-certificates \
 && rm -rf /var/lib/apt/lists/* \
 && useradd --system --home /nonexistent --shell /usr/sbin/nologin vvfa \
 && mkdir -p /work && chown vvfa /work
COPY --from=build /src/target/release/vvfa-convertd /usr/local/bin/vvfa-convertd
USER vvfa
EXPOSE 8080
HEALTHCHECK --interval=30s --timeout=5s CMD ["bash", "-c", "exec 3<>/dev/tcp/127.0.0.1/8080"]
# Mount a Brave Creators verification file and add
#   --brave-verification /etc/vvfa/brave-rewards-verification.txt
# to enable BAT tipping on the page.
ENTRYPOINT ["vvfa-convertd", "--listen", "0.0.0.0:8080", "--temp-dir", "/work"]
