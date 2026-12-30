FROM mcr.microsoft.com/devcontainers/rust:latest

COPY rust-toolchain.toml /tmp/rust-toolchain.toml

RUN cd /tmp \
    && rustup toolchain install --no-self-update \
    && rustup default stable \
    && rm rust-toolchain.toml

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
    build-essential \
    jq \
    libsqlite3-dev \
    libssl-dev \
    lldb \
    linux-perf \
    pkg-config \
    ripgrep \
    sqlite3 \
    vim \
    xclip \
    && rm -rf /var/lib/apt/lists/*

RUN cargo install taplo-cli --locked \
    && chmod -R g+w /usr/local/cargo/registry \
    && if [ -d /usr/local/cargo/git ]; then chmod -R g+w /usr/local/cargo/git; fi
