# Runs this bundle: docker build -t yt-downloader . && docker run -p 3000:3000 yt-downloader
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/*
RUN useradd --system --create-home --uid 10001 app && mkdir /data && chown app /data
WORKDIR /app
COPY ytdl-server ./
COPY web ./web
COPY tools ./tools
COPY THIRD_PARTY_NOTICES.md ./
USER app
ENV PORT=3000 DATA_DIR=/data
EXPOSE 3000
HEALTHCHECK --interval=60s --timeout=10s CMD ["/app/ytdl-server", "--healthcheck"]
ENTRYPOINT ["/app/ytdl-server"]
