FROM ubuntu@sha256:008173c23f95b170204355c12626cb5a965d779a7e1283b09e9cffbb1bf33ca3
RUN apt-get update && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends ca-certificates curl xz-utils pkg-config libgtk-4-dev libadwaita-1-dev libfontconfig-dev libfreetype-dev libpng-dev zlib1g-dev libbz2-dev gettext libxml2-utils git g++ && rm -rf /var/lib/apt/lists/*
# Zig finds the system FreeType's bzip2 dependency through pkg-config, which Ubuntu's libbz2-dev omits.
RUN printf 'Name: bzip2\nDescription: bzip2 compression library\nVersion: 1.0.8\nLibs: -lbz2\n' > /usr/lib/x86_64-linux-gnu/pkgconfig/bzip2.pc
RUN curl --fail --location --retry 3 https://ziglang.org/download/0.15.2/zig-x86_64-linux-0.15.2.tar.xz -o /tmp/zig.tar.xz && echo '02aa270f183da276e5b5920b1dac44a63f1a49e55050ebde3aecc9eb82f93239  /tmp/zig.tar.xz' | sha256sum -c - && tar -xJf /tmp/zig.tar.xz -C /opt && rm /tmp/zig.tar.xz
ENV PATH="/opt/zig-x86_64-linux-0.15.2:${PATH}"
ENV ZIG_GLOBAL_CACHE_DIR=/cache
WORKDIR /source
