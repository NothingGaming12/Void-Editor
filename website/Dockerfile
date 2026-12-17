# syntax=docker/dockerfile:1
# Build context: the repository root (docker-compose.yml sets it), because the
# site is generated from files outside website/: the guide, the changelog, the
# theme and the logo. Dockerfile.dockerignore keeps the rest out of the context.

# ---- 1: generate both sites (Python standard library only)
FROM python:3-alpine AS build
WORKDIR /repo
COPY Cargo.toml CHANGELOG.md ./
COPY docs/guide/ docs/guide/
COPY docs/screenshot.png docs/
COPY assets/logo/ assets/logo/
COPY crates/app/assets/theme.toml crates/app/assets/
COPY crates/app/assets/icons/ crates/app/assets/icons/
COPY crates/app/src/theme.rs crates/app/src/
COPY website/ website/
RUN python website/build.py --out /out

# ---- 2: serve them
FROM nginx:alpine
COPY website/nginx/default.conf /etc/nginx/conf.d/default.conf
COPY --from=build /out/ /usr/share/nginx/html/
EXPOSE 80
HEALTHCHECK --interval=60s --timeout=5s --retries=3 CMD wget -q -O /dev/null http://127.0.0.1/ || exit 1
