# Headless Downrange: the daemon, the simulator, the launcher, and the benchmark and soak tools.
# No workstation. The UI needs a display and is not in this image.
#
#   docker run --rm ghcr.io/joeyheo/downrange                       # offline demo, prints what the analysis found
#   docker run --rm -v "$PWD:/data" ghcr.io/joeyheo/downrange downranged verify /data/flight.mcap --events
#   docker run --rm -v "$PWD:/data" ghcr.io/joeyheo/downrange downranged export /data/flight.mcap --out /data/csv
#
# The client stream is served on loopback only, by design. Inside a container that means only
# programs in the same network namespace can read it. See docs/08-evaluation-guide.md, section 12.

FROM rust:1-bookworm AS build
WORKDIR /src
COPY . .
# Only the headless packages: this never compiles the UI or its graphics dependencies.
ENV CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_STRIP=symbols
RUN cargo build --release --locked -p downranged -p downrange-gen \
 && mkdir /out \
 && cp target/release/downranged target/release/downrange target/release/downrange-gen \
       target/release/downrange-bench target/release/downrange-soak target/release/downrange-plugin-demo target/release/downrange-feed /out/

FROM debian:bookworm-slim
ARG VERSION=dev
LABEL org.opencontainers.image.title="Downrange (headless)" \
      org.opencontainers.image.description="Offline-first telemetry daemon, simulator and analysis tools. Experimental. Not for operating a vehicle." \
      org.opencontainers.image.source="https://github.com/joeyheo/downrange" \
      org.opencontainers.image.licenses="AGPL-3.0-only" \
      org.opencontainers.image.version="${VERSION}"
RUN useradd --create-home --uid 10001 downrange && mkdir /data && chown downrange /data
COPY --from=build /out/ /usr/local/bin/
COPY missions /opt/downrange/missions
COPY examples /opt/downrange/examples
COPY README.md RELEASE_NOTES.md LICENSE LICENSING.md THIRD-PARTY-NOTICES.txt /opt/downrange/
USER downrange
WORKDIR /data
# Nothing in this image opens a network connection. The demo uses loopback inside the container.
CMD ["sh", "-c", "downrange demo --headless --out /tmp/downrange-demo-$$"]
