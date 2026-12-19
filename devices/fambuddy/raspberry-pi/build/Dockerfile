# syntax=docker/dockerfile:1
# Compile Rust and the screen on the builder CPU; the native speech bundle and the
# final ARM64 smoke checks run as ARM64 (emulated on other builders).
FROM --platform=$BUILDPLATFORM node:24-bookworm-slim@sha256:55fb5f5a527ea2c5c4a95f963e48ef90aa38c7b346054fdc8ee9957a2b55d205 AS screen
WORKDIR /src
RUN corepack enable && corepack prepare pnpm@10.25.0 --activate
COPY package.json pnpm-lock.yaml pnpm-workspace.yaml ./
# The lockfile records a patch hash, so pnpm reads the patch itself on install.
COPY patches ./patches
COPY apps/device-display ./apps/device-display
RUN pnpm install --frozen-lockfile && pnpm display:build

# The reviewed ARM64 native speech bundle (libpiper, libvosk, ONNX Runtime, espeak-ng
# data and licenses) from pinned sources and checksums, as in
# docs/platform-build-deploy.md. Releases carry it, so a Pi needs no separate step.
# It runs as ARM64 (the target platform; emulated on other builders) because
# Piper's build downloads ARM64 ONNX Runtime and builds espeak-ng for its machine.
FROM debian:bookworm-slim@sha256:7ff6ba31527b9e336162fa061746c366c4b2032f4d2cff2078bea43f78efe3f8 AS native
RUN apt-get update && apt-get install -y --no-install-recommends build-essential git curl ca-certificates unzip pkg-config && rm -rf /var/lib/apt/lists/*
WORKDIR /b
RUN curl -fL https://github.com/Kitware/CMake/releases/download/v4.4.5/cmake-4.4.5-linux-aarch64.tar.gz -o cmake.tar.gz \
 && printf '%s  %s\n' 301d5063ab259577c1b57ce5490b1aab9ea5c56dc4c822f73499553dab94925f cmake.tar.gz | sha256sum --check \
 && tar -xzf cmake.tar.gz
RUN git init piper-source && git -C piper-source remote add origin https://github.com/OHF-Voice/piper1-gpl.git \
 && git -C piper-source fetch --depth 1 origin 74ac24e7e8e2e57a5e1fada5505c74e3d9c1843a \
 && git -C piper-source checkout --detach FETCH_HEAD
RUN ./cmake-4.4.5-linux-aarch64/bin/cmake -S piper-source/libpiper -B piper-build -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=/b/native -DCMAKE_INSTALL_LIBDIR=lib \
 && ./cmake-4.4.5-linux-aarch64/bin/cmake --build piper-build --config Release --parallel 6 \
 && ./cmake-4.4.5-linux-aarch64/bin/cmake --install piper-build --config Release
RUN curl -fL https://github.com/alphacep/vosk-api/releases/download/v0.3.45/vosk-linux-aarch64-0.3.45.zip -o vosk.zip \
 && printf '%s  %s\n' 45e95d37755deb07568e79497d7feba8c03aee5a9e071df29961aa023fd94541 vosk.zip | sha256sum --check \
 && unzip -q vosk.zip && cp vosk-linux-aarch64-0.3.45/libvosk.so native/lib/ \
 && mkdir -p native/share/licenses && cp piper-source/COPYING native/share/licenses/piper-COPYING \
 && curl -fL https://raw.githubusercontent.com/alphacep/vosk-api/v0.3.45/COPYING -o native/share/licenses/vosk-COPYING \
 && LD_LIBRARY_PATH=/b/native/lib ldd native/lib/libpiper.so native/lib/libvosk.so | tee /b/ldd.txt \
 && ! grep -q "not found" /b/ldd.txt
# Piper's build links espeak-ng into libpiper.so and ships ONNX Runtime beside it, so a
# release redistributes both. Carry their notices and record the exact revision each
# binary was built from, read from the build itself so it cannot drift from the sources.
RUN <<'NOTICES' bash -e
licenses=/b/native/share/licenses
espeak=/b/piper-build/espeak_ng/src/espeak_ng_external
onnx=$(echo /b/piper-source/libpiper/lib/onnxruntime-linux-aarch64-*)
for notice in COPYING COPYING.APACHE COPYING.BSD2 COPYING.UCD; do
  cp "$espeak/$notice" "$licenses/espeak-ng-$notice"
done
cp "$onnx/LICENSE" "$licenses/onnxruntime-LICENSE"
cp "$onnx/ThirdPartyNotices.txt" "$licenses/onnxruntime-ThirdPartyNotices.txt"
piper_commit=$(git -C /b/piper-source rev-parse HEAD)
espeak_commit=$(sed -n "s/.*Failed to checkout tag: '\([0-9a-f]\{40\}\)'.*/\1/p" \
  /b/piper-build/espeak_ng/tmp/espeak_ng_external-gitclone.cmake | head -1)
vosk_version=$(echo /b/vosk-linux-aarch64-* | sed 's/.*-//')
onnx_version=$(cat "$onnx/VERSION_NUMBER")
onnx_commit=$(cat "$onnx/GIT_COMMIT_ID")
for value in "$piper_commit" "$espeak_commit" "$vosk_version" "$onnx_version" "$onnx_commit"; do
  test -n "$value"
done
cat >"$licenses/speech-SOURCES.md" <<SOURCES
# Corresponding sources for the native speech bundle

Every library in \`lib/\` and the phonemizer data in \`share/espeak-ng-data\` was built
from the exact upstream revision below by
\`devices/fambuddy/raspberry-pi/build/Dockerfile\`. espeak-ng is linked into
\`libpiper.so\`, so its GPL-3 terms cover that library as redistributed here; the
notices are in this directory.

| Component | Revision | Upstream source |
| --- | --- | --- |
| libpiper (piper1-gpl) | $piper_commit | https://github.com/OHF-Voice/piper1-gpl |
| espeak-ng | $espeak_commit | https://github.com/espeak-ng/espeak-ng |
| ONNX Runtime | v$onnx_version ($onnx_commit) | https://github.com/microsoft/onnxruntime/releases/tag/v$onnx_version |
| libvosk (vosk-api) | v$vosk_version | https://github.com/alphacep/vosk-api/releases/tag/v$vosk_version |

A request for the corresponding source of a GPL component in this bundle is answered
from those revisions; see docs/platform-build-deploy.md for the build that produced it.
SOURCES
NOTICES

# The on-device AI server (docs/local-ai.md): llama.cpp's llama-server from the pinned,
# checksum-verified v0.8.0 source, cross-compiled for ARM64 on the builder CPU. Two static
# builds with the same sources: baseline Armv8 (Pi 4) and Armv8.2 with the dot-product
# instructions (Pi 5); the installer picks the one the CPU supports.
FROM --platform=$BUILDPLATFORM debian:bookworm-slim@sha256:7ff6ba31527b9e336162fa061746c366c4b2032f4d2cff2078bea43f78efe3f8 AS llama
ARG BUILDARCH
RUN apt-get update \
    && if [ "$BUILDARCH" = arm64 ]; then \
         apt-get install -y --no-install-recommends cmake make gcc g++ binutils curl ca-certificates; \
       elif [ "$BUILDARCH" = amd64 ]; then \
         apt-get install -y --no-install-recommends cmake make gcc-aarch64-linux-gnu g++-aarch64-linux-gnu binutils-aarch64-linux-gnu curl ca-certificates; \
       else exit 1; fi \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /b
RUN curl -fL https://github.com/ggml-org/llama.cpp/archive/refs/tags/v0.8.0.tar.gz -o llama.tar.gz \
 && printf '%s  %s\n' 51b1e025d7b12e83fa55736e65bc254acd9d23e49f546be7531368fef82210ee llama.tar.gz | sha256sum --check \
 && mkdir src && tar -xzf llama.tar.gz -C src --strip-components=1
RUN set -e; \
    if [ "$BUILDARCH" = arm64 ]; then prefix=; else prefix=aarch64-linux-gnu-; fi; \
    mkdir -p native/libexec native/share/licenses; \
    for variant in "llama-server armv8-a" "llama-server-dotprod armv8.2-a+dotprod"; do \
      set -- $variant; \
      cmake -S src -B "build-$1" -DCMAKE_BUILD_TYPE=Release \
        -DCMAKE_SYSTEM_NAME=Linux -DCMAKE_SYSTEM_PROCESSOR=aarch64 \
        -DCMAKE_C_COMPILER="${prefix}gcc" -DCMAKE_CXX_COMPILER="${prefix}g++" \
        -DCMAKE_C_FLAGS="-march=$2" -DCMAKE_CXX_FLAGS="-march=$2" \
        -DBUILD_SHARED_LIBS=OFF -DGGML_NATIVE=OFF -DGGML_OPENMP=OFF \
        -DLLAMA_CURL=OFF -DLLAMA_BUILD_TESTS=OFF -DLLAMA_BUILD_EXAMPLES=OFF -DLLAMA_BUILD_SERVER=ON; \
      cmake --build "build-$1" --config Release --parallel 4 --target llama-server; \
      install -m 755 "build-$1/bin/llama-server" "native/libexec/$1"; \
      "${prefix}strip" --strip-unneeded "native/libexec/$1"; \
      "${prefix}readelf" -h "native/libexec/$1" | grep 'Machine:.*AArch64'; \
    done; \
    cp src/LICENSE native/share/licenses/llama.cpp-LICENSE

# `scripts/build/build-native-sdk.sh` exports only the native bundle.
FROM scratch AS native-export
COPY --from=native /b/native /

FROM --platform=$BUILDPLATFORM rust:1.98.1-bookworm@sha256:93ce27a88655056a51dbdd8f5f2d7ddc071c7b0070fb288a37b5a285fc83971e AS rust
ARG BUILDARCH
ARG TARGETARCH
RUN test "$TARGETARCH" = arm64 && apt-get update \
    && if [ "$BUILDARCH" = arm64 ]; then \
         apt-get install -y --no-install-recommends gcc g++ binutils perl pkg-config; \
       elif [ "$BUILDARCH" = amd64 ]; then \
         apt-get install -y --no-install-recommends gcc-aarch64-linux-gnu g++-aarch64-linux-gnu binutils-aarch64-linux-gnu perl pkg-config; \
       else exit 1; fi \
    && rm -rf /var/lib/apt/lists/* \
    && rustup target add aarch64-unknown-linux-gnu
ENV CARGO_TARGET_AARCH64_UNKNOWN_LINUX_GNU_LINKER=aarch64-linux-gnu-gcc \
    CC_aarch64_unknown_linux_gnu=aarch64-linux-gnu-gcc \
    CXX_aarch64_unknown_linux_gnu=aarch64-linux-gnu-g++ \
    AR_aarch64_unknown_linux_gnu=aarch64-linux-gnu-ar \
    CARGO_BUILD_JOBS=2 CARGO_INCREMENTAL=0
WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY crates ./crates
COPY contracts ./contracts
COPY vendor ./vendor
# A development SAP's license key, for local builds only; the hub's build.rs refuses it
# whenever RELEASE_VERSION is set. See docs/licensing.md.
ARG DEV_LICENSE_KEY=
ARG RELEASE_VERSION=
RUN --mount=type=cache,id=vbuddy-pi-registry-${BUILDARCH},target=/usr/local/cargo/registry,sharing=locked \
    --mount=type=cache,id=vbuddy-pi-target-${BUILDARCH},target=/src/target,sharing=locked \
    FAMBUDDY_DEV_LICENSE_KEY="$DEV_LICENSE_KEY" FAMBUDDY_RELEASE_VERSION="$RELEASE_VERSION" \
    cargo build --locked --release --target aarch64-unknown-linux-gnu \
      -p fambuddy --features server,remote-relay --bin fambuddy-hub \
    && cargo build --locked --release --target aarch64-unknown-linux-gnu \
      -p fambuddy-device --no-default-features --features linux --bin fambuddy-device \
    && mkdir -p /out/target/release \
    && install -m 755 target/aarch64-unknown-linux-gnu/release/fambuddy-hub /out/target/release/ \
    && install -m 755 target/aarch64-unknown-linux-gnu/release/fambuddy-device /out/target/release/ \
    && aarch64-linux-gnu-strip --strip-unneeded /out/target/release/fambuddy-hub /out/target/release/fambuddy-device \
    && aarch64-linux-gnu-readelf -h /out/target/release/fambuddy-hub | grep 'Machine:.*AArch64' \
    && aarch64-linux-gnu-readelf -h /out/target/release/fambuddy-device | grep 'Machine:.*AArch64'
RUN (rustc -Vv; cargo -V; aarch64-linux-gnu-gcc --version; dpkg-query -W) > /out/BUILD-TOOLCHAIN.txt

FROM debian:bookworm-slim@sha256:7ff6ba31527b9e336162fa061746c366c4b2032f4d2cff2078bea43f78efe3f8 AS package
ARG SOURCE_REVISION=unknown
ARG SOURCE_STATE=unknown
ARG SOURCE_DATE_EPOCH=0
# The release tag (CI only). The signed updater compares it with the installed VERSION;
# local builds have none and are never updated automatically.
ARG RELEASE_VERSION=
# Recorded in BUILD-INFO.txt: whether the hub trusts a development license key, worked
# out from the key itself so a direct `docker buildx build` cannot record it wrongly.
ARG DEV_LICENSE_KEY=
COPY --from=rust /out /bundle
COPY --from=screen /src/target/device-display /bundle/target/device-display
COPY --from=native /b/native /bundle/target/native
COPY --from=llama /b/native /bundle/target/native
COPY devices/fambuddy/linux /bundle/devices/fambuddy/linux
COPY devices/fambuddy/raspberry-pi/fambuddy-indicator.service /bundle/devices/fambuddy/raspberry-pi/
# Keep optional templates available after the curl staging directory is removed.
COPY devices/fambuddy/linux/systemd/fambuddy-capture.service devices/fambuddy/raspberry-pi/fambuddy-indicator.service /bundle/target/native/share/fambuddy/units/
COPY docs /bundle/docs
COPY README.md IMPORT.md AGENTS.md Cargo.lock /bundle/
# The one-command installer is published next to the archive and listed in SHA256SUMS.
COPY scripts/install/fambuddy-pi.sh /export-installer/fambuddy-pi.sh
COPY vendor/README.md /bundle/vendor/README.md
RUN /bundle/target/release/fambuddy-device --help \
    && ldd /bundle/target/release/fambuddy-hub > /tmp/hub-libraries \
    && ldd /bundle/target/release/fambuddy-device > /tmp/device-libraries \
    && ldd /bundle/target/native/libexec/llama-server /bundle/target/native/libexec/llama-server-dotprod > /tmp/ai-libraries \
    && /bundle/target/native/libexec/llama-server --version \
    && cat /tmp/hub-libraries /tmp/device-libraries /tmp/ai-libraries \
    && ! grep 'not found' /tmp/hub-libraries /tmp/device-libraries /tmp/ai-libraries
WORKDIR /bundle
RUN printf '%s\n' "revision=$SOURCE_REVISION" "source_state=$SOURCE_STATE" \
      'target=aarch64-unknown-linux-gnu' 'os_baseline=Debian 12 Bookworm (glibc 2.36)' \
      'rust=1.98.1' "release_version=$RELEASE_VERSION" \
      "development_license_key=$([ -n "$DEV_LICENSE_KEY" ] && echo yes || echo no)" > BUILD-INFO.txt \
    && if [ -n "$RELEASE_VERSION" ]; then printf '%s\n' "$RELEASE_VERSION" > VERSION; fi \
    && find . -type f ! -name SHA256SUMS -print0 | sort -z | xargs -0 sha256sum > SHA256SUMS \
    && mkdir /export \
    && tar --sort=name --mtime="@$SOURCE_DATE_EPOCH" --owner=0 --group=0 --numeric-owner \
      -czf /export/vbuddy-raspberry-pi-aarch64.tar.gz . \
    && install -m 755 /export-installer/fambuddy-pi.sh /export/fambuddy-pi.sh \
    && cd /export && sha256sum vbuddy-raspberry-pi-aarch64.tar.gz fambuddy-pi.sh > SHA256SUMS

FROM scratch AS export
COPY --from=package /export/ /
