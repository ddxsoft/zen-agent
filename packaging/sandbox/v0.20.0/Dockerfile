# syntax=docker/dockerfile:1.7
FROM --platform=linux/amd64 rust:1.91.1-alpine3.22@sha256:8efbfb788786eeb127adc581394349c5fb567712156e0f8c2e499acadbc23756 AS builder
WORKDIR /src
COPY . .
ENV RUSTFLAGS="-C target-feature=+crt-static"
RUN cargo build --locked --release -p zen-agent-sandbox-init

FROM scratch
COPY --from=builder /src/target/release/zen-agent-sandbox-init /usr/local/bin/zen-agent-sandbox-init
USER 65532:65532
ENTRYPOINT ["/usr/local/bin/zen-agent-sandbox-init","--protocol","v1"]
