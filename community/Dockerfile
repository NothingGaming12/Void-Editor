# syntax=docker/dockerfile:1
# Void Community. Build context: this folder.
FROM node:24-alpine
RUN apk add --no-cache ffmpeg
WORKDIR /app
# Only what runs: no tests, no development sign-in (see .dockerignore).
COPY package.json ./
COPY src/ src/
COPY public/ public/
RUN mkdir -p /data && chown node:node /data
USER node
ENV NODE_ENV=production DATA_DIR=/data PORT=8080
VOLUME /data
EXPOSE 8080
HEALTHCHECK --interval=60s --timeout=5s --start-period=10s --retries=3 CMD wget -q -O /dev/null http://127.0.0.1:8080/healthz || exit 1
CMD ["node", "src/main.mjs"]
