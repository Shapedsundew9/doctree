FROM mcr.microsoft.com/devcontainers/rust:latest

COPY rust-toolchain.toml /tmp/rust-toolchain.toml

RUN cd /tmp \
    && rustup toolchain install --no-self-update \
    && rustup default stable \
    && rm rust-toolchain.toml

RUN apt-get update \
    && apt-get install -y --no-install-recommends \
    build-essential \
    fonts-liberation \
    fonts-noto-color-emoji \
    jq \
    libasound2t64 \
    libatk-bridge2.0-0t64 \
    libatk1.0-0t64 \
    libatspi2.0-0t64 \
    libcairo2 \
    libcups2t64 \
    libdbus-1-3 \
    libdrm2 \
    libgbm1 \
    libnspr4 \
    libnss3 \
    libpango-1.0-0 \
    libsqlite3-dev \
    libssl-dev \
    libx11-6 \
    libx11-xcb1 \
    libxcb-dri3-0 \
    libxcb1 \
    libxcomposite1 \
    libxdamage1 \
    libxext6 \
    libxfixes3 \
    libxkbcommon0 \
    libxrandr2 \
    libxshmfence1 \
    lldb \
    linux-perf \
    pkg-config \
    ripgrep \
    sqlite3 \
    vim \
    xclip \
    xvfb \
    && rm -rf /var/lib/apt/lists/*

RUN mkdir -p /opt/playwright /ms-playwright \
    && chown -R vscode:vscode /opt/playwright /ms-playwright

RUN cargo install taplo-cli --locked \
    && chmod -R g+w /usr/local/cargo/registry \
    && if [ -d /usr/local/cargo/git ]; then chmod -R g+w /usr/local/cargo/git; fi
