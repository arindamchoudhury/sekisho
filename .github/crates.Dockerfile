# syntax=docker/dockerfile:1
# Keeps the image build's compiled outside crates between GitHub's machines:
# only the workflow uses this, never a build of an image that is published.
# The Dockerfile compiles in a cache mount at /src/target, which starts empty on
# each new machine. `restore` fills that mount from the build context `crates`,
# and `save` gives back what it holds, without Sekisho's own crates: Cargo goes
# by file times and could take an older commit's output for this one's.

# The same image, folders and mounts as in the Dockerfile, or nothing matches.
FROM rust:1.100.0-slim-trixie AS build
ENV RUSTUP_TOOLCHAIN=1.100.0
WORKDIR /src

FROM build AS restore
RUN --mount=type=cache,target=/src/target \
    --mount=type=bind,from=crates,target=/crates \
    cp -a /crates/. target/

# Without --release, cargo clean leaves release builds alone; the check after
# it is there because what it missed would be run as if it were the new code.
FROM build AS trim
COPY . .
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,id=/src/target,target=/built \
    cp -a /built target \
 && cargo clean --locked --workspace --release \
 && left=$(find target -name '*sekisho*' | head -n 5) \
 && if [ -n "$left" ]; then echo "still there: $left"; exit 1; fi

FROM scratch AS save
COPY --from=trim /src/target /
