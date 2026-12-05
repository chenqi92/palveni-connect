# syntax=docker/dockerfile:1
#
# 构建上下文是仓库根目录，两个镜像各取一个目标：
#   docker build --target connect -t palveni-connect .   # 控制端，也可当边缘中转
#   docker build --target node    -t palveni-node .      # 家庭节点

# ---- 1. 编译 ----
# 版本与 rust-toolchain.toml 保持一致。
FROM rust:1.100-bookworm AS build
WORKDIR /src
COPY Cargo.toml Cargo.lock rust-toolchain.toml rustfmt.toml clippy.toml ./
COPY crates/ crates/
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo +1.100.0 build --release --locked -p palveni-connect-server -p palveni-connect-node \
 && cp target/release/palveni-connect target/release/palveni-node /usr/local/bin/

# ---- 2. 运行环境 ----
FROM debian:bookworm-slim AS runtime
RUN set -eux; \
    apt-get update; \
    apt-get install -y --no-install-recommends ca-certificates tini; \
    rm -rf /var/lib/apt/lists/*; \
    mkdir -p /data; \
    chown 1000:1000 /data
# 以非 root 运行；/data 放数据库、签名密钥和凭据，需要持久化。
USER 1000:1000
VOLUME /data

# ---- 3a. 家庭节点 ----
# 需要 network_mode: host：直连打洞要用宿主机的 UDP，转发目标通常在局域网。
FROM runtime AS node
COPY --from=build /usr/local/bin/palveni-node /usr/local/bin/palveni-node
# paln 是 palveni-node console 的简写：docker exec -it <容器> paln
USER root
RUN ln -s palveni-node /usr/local/bin/paln
USER 1000:1000
# 挂了 node.toml 就用它；没挂时用 PALVENI_NODE_CONTROL_URL 等环境变量（见 deploy/node-compose.yaml）。
ENV PALVENI_NODE_CONFIG=/etc/palveni-node/node.toml
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/palveni-node"]
CMD ["run"]

# ---- 3b. 控制端 / 边缘中转（默认目标） ----
FROM runtime AS connect
COPY --from=build /usr/local/bin/palveni-connect /usr/local/bin/palveni-connect
# palc 是 palveni-connect console 的简写：docker exec -it <容器> palc
USER root
RUN ln -s palveni-connect /usr/local/bin/palc
USER 1000:1000
ENV PALVENI_CONNECT_CONFIG=/etc/palveni-connect/connect.toml
# 7270 接口（放在 TLS 反向代理后面）；3340/3341 信令中转；7842/udp 地址探测；
# 3350/3351 数据中转（在设置里打开之前谁也用不了）。
EXPOSE 7270/tcp 3340/tcp 3341/tcp 7842/udp 3350/tcp 3351/tcp
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/palveni-connect"]
CMD ["serve"]
