# Builds the web edition from source (used by render.yaml). Release bundles come
# with their own Dockerfile that needs no compiling.
FROM rust:1-bookworm AS build
ENV CARGO_PROFILE_RELEASE_LTO=thin CARGO_PROFILE_RELEASE_CODEGEN_UNITS=8
RUN rustup target add wasm32-unknown-unknown && cargo install wasm-bindgen-cli --version 0.2.130 --locked
WORKDIR /src
COPY . .
RUN cargo build --release --locked --package ytdl-server \
 && cargo xtask web \
 && cargo xtask tools linux-x64 /tools system

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates ffmpeg && rm -rf /var/lib/apt/lists/*
RUN useradd --system --create-home --uid 10001 app && mkdir /data && chown app /data
WORKDIR /app
COPY --from=build /src/target/release/ytdl-server ./
COPY --from=build /src/dist/web ./web
COPY --from=build /tools ./tools
USER app
ENV PORT=3000 DATA_DIR=/data
EXPOSE 3000
HEALTHCHECK --interval=60s --timeout=10s CMD ["/app/ytdl-server", "--healthcheck"]
ENTRYPOINT ["/app/ytdl-server"]
