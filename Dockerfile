# One static program in an otherwise empty image.
FROM rust:1-slim-bookworm AS build
# Fewer jobs use less memory and leave CPU for anything else on the machine.
ARG JOBS=1
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY engine engine
COPY server server
# Naming the target keeps the static flag away from build-time macros.
RUN target="$(rustc -vV | sed -n 's/^host: //p')" \
    && RUSTFLAGS="-C target-feature=+crt-static" \
        cargo build --release --locked -j "$JOBS" -p server --target "$target" \
    && install -D "target/$target/release/server" /out/server

FROM scratch
COPY --from=build /out/server /server
USER 10001:10001
ENV CASINO_ADDR=0.0.0.0:8000 CASINO_DB=/data/casino.db
EXPOSE 8000
ENTRYPOINT ["/server"]
