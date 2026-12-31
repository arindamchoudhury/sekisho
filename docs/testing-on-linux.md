# Testing on Linux

`make check` proves that Sekisho builds, passes every test and runs its
end-to-end stack on a Linux machine. It runs these targets in order and
stops at the first that fails:

| Target | What it proves |
|---|---|
| `make prereqs` | cargo, git 2.37 or later, Docker and Compose v2 are there |
| `make build` | The workspace and the release binaries build with the locked dependencies; `sekisho --help` lists `serve`, `migrate`, `admin-link`, `gateway-agent`, `login`, `logout`, `token`, `mcp`, `env`, `keys`, `connections`, `agents`, `grants`, `use`, `uninstall`, `status`, `check` and `run` |
| `make lint` | `cargo fmt --check` and `cargo clippy -D warnings` are clean |
| `make test` | Every workspace test passes (about 2,200). It starts one `postgres:18` through Docker, where each database test gets a database of its own, and removes it after; a few tests start a server for themselves. It uses cargo-nextest when that is installed, [below](#faster-workspace-tests) |
| `make unix` | What only Linux and other Unix systems exercise, [below](#what-make-unix-checks) |
| `make images` | The release image and the end-to-end image build straight from the `Dockerfile`; the release image's `--version` works and its `sekisho --help` lists every command, and the end-to-end image has git 2.37 or later and runs as uid 65532. The coding tools image (`e2e/tools.Dockerfile`: the eight coding tools from npm, uv, pipx and the end-to-end image's `sekisho`) builds, and each answers `--version`. `make release-image` and `make e2e-images` build only the first, or only the other two |
| `make e2e` | The end-to-end suite passes once (with `tests/delivery.rs` and `tests/tool_mcp.rs`, which run each coding tool in the stack's `tools` and `tools-desk` containers), then the scale test passes once, then Sekisho stops cleanly on SIGTERM; the stack is removed after |

Each target also runs on its own. Plan on about 20 minutes for every target but `make e2e`, which takes about
two hours: the coding tools' MCP sign-in tests (`tests/tool_mcp.rs`) alone
take about 70 minutes.
[Testing on Linux by hand](testing-on-linux-by-hand.md) gives the same
checks as commands to run one at a time. On Windows, run them in WSL 2:
[Testing on WSL 2](testing-on-wsl.md) sets it up. `make unix` alone runs in a
container there, [below](#make-unix-in-a-container).

GitHub Actions (`.github/workflows/ci.yml`) runs `make lint`, `make images`,
`make test` and `make unix` on Ubuntu 24.04 for each push. It leaves out
`make build`, since the others compile the same code, and runs `make images` as
its two halves on separate machines: `make release-image` and
`make e2e-images`. Crates from crates.io come compiled from a cache there, for
the images too; Sekisho's own are always compiled from the pushed code. The
end-to-end suites run there when you start the workflow and name the suites,
or `all`:

```bash
gh workflow run ci.yml -f suites="audit people"
```

They all run one end-to-end image, and so does the push's `make e2e-images`. A
run first looks for one that a push or an earlier run on the branch, or on `main`,
saved for the same code. If GitHub has none, one machine builds it, once, and
saves it for the others and for later runs; a push and an end-to-end run
started together take turns, so only the first builds it. A change to tests or
documents alone doesn't need a new one. The coding tools image is built on
each machine, which takes about a minute.

`tool_mcp`, by far the longest suite, runs on nine machines at once, each with
its own stack and one or two of the coding tools. On one stack two tools at a time
would share a sign-in, a browser and ports. With `all`, the other suites run
on seven more; suites you name, apart from `tool_mcp`, share one.

Each Monday, and when `Cargo.lock` changes, a second workflow
(`.github/workflows/dependencies.yml`) fails if a crate Sekisho is built with
has a published security notice or was withdrawn, or if nobody maintains a
crate Sekisho names itself any more. `deny.toml` holds the rules
and the exceptions, each with its reason and an end date. Dependabot
(`.github/dependabot.yml`) opens pull requests for newer versions each Monday,
once they are 14 days old, and skips rustls after 0.23.47, which deprecates the
cryptography library Sekisho uses.

A suite is a file in `crates/sekisho-e2e/tests`. `make e2e-suites
SUITES="audit people"` runs the same ones on your own machine. `TESTS` picks
tests by a part of their name, as `cargo test` does: `make e2e-suites
SUITES=tool_mcp TESTS="opencode kilo_cli"` runs two of the coding tools.

## Prerequisites

Any x86-64 or arm64 Linux with these works; Ubuntu 24.04 and Debian 13 are
the easiest.

| Need | Version or size | Why |
|---|---|---|
| GNU make and bash | any recent | The `Makefile` uses bash |
| Rust through `rustup` | 1.100.0, from `rust-toolchain.toml` | `rustup` installs it with clippy and rustfmt on the first `cargo` call |
| C compiler and linker | `build-essential` (gcc, make) | `ring` (TLS) compiles C |
| git | **2.37 or later** | Catalog syncs refuse older git, which ignores the address pin ([Running Sekisho](running.md)). Ubuntu 22.04's 2.34 is too old; 24.04 has 2.43, Debian 13 2.47 |
| Docker Engine with the Compose plugin | Compose v2 | The database tests run on `postgres:18`; the end-to-end stack runs on Compose |
| Memory | 8 GB or more | The end-to-end stack runs seven containers |
| Disk | about 15 GB free | `target/`, the images, PostgreSQL |
| Free ports on 127.0.0.1 | 18080, 3000, 3001, 5556, 18000 | The stack publishes Sekisho, two agentgateways, Dex and the mock there |
| Network | crates.io, Docker Hub, `ghcr.io`, the npm registry | Crates, images and the coding tools download on first use |

On Ubuntu or Debian:

```bash
sudo apt-get update
sudo apt-get install -y build-essential git curl ca-certificates pkg-config
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --default-toolchain none
. "$HOME/.cargo/env"
# Docker Engine and Compose: https://docs.docker.com/engine/install/
sudo usermod -aG docker "$USER"   # then log out and in again
```

## Run it

```bash
git clone https://github.com/arindamchoudhury/sekisho.git
cd sekisho
make check
```

Each check prints a line starting `ok`, and the run ends with
`All checks passed.` A failure prints a line starting `FAIL` that says what
failed and which log to read, and `make` exits non-zero.

Each test's name and result appear as it finishes, here and on GitHub's page
of the run. The full output goes to logs in `target/check/`: `workspace.log`,
`unix-*.log`, `e2e.log` and `e2e-scale.log`, or `e2e-suites.log` when the
suites are named, as on GitHub. What the end-to-end stack's containers logged is
in `e2e-stack.log`. On GitHub, an end-to-end run that fails or takes too long
keeps these logs for 14 days as files on the run's page. `make help` lists the
targets.

The scale test leaves 300 environments in the stack, which makes every
later config load take about half a second, so `make e2e` leaves it out of
the suite's run and runs it once at the end.

To look around the end-to-end stack after the suite, keep it running with
`make e2e KEEP=1`, then remove it with `make e2e-down`.

## Faster workspace tests

`cargo test` runs the workspace's test programs one after another.
[cargo-nextest](https://nexte.st) runs their tests side by side, and
`make test` uses it when it is installed. In WSL 2 with 16 CPUs, on a quiet
machine, the tests took 187 seconds with it and 356 without, after the same
build. GitHub Actions installs it; elsewhere it is optional. Install it from the
checkout, whose `rust-toolchain.toml` names the Rust version:

```bash
cargo install cargo-nextest --version 0.9.152 --locked
```

or take [a built one](https://nexte.st/docs/installation/pre-built-binaries/).
`make test NEXTEST=no` uses `cargo test` all the same. cargo-nextest runs no
doc tests; the workspace has none.

Some tests wait only a few seconds for an answer and fail on a busy machine
with either one, so don't run them beside another build.

## What `make unix` checks

`make test` already runs these tests, and `make unix` uses what it compiled.
`make unix` runs each on its own and
checks it ran the expected number of tests, so a test skipped or compiled
out shows up as a failure. On Windows some are skipped, compiled out or
take another path, and `make unix` refuses to run there: use
[a container](#make-unix-in-a-container).

| What | Tests |
|---|---|
| Real symlinks in a source are refused, with no case skipped (Windows skips them without the symlink privilege) | `sekisho-catalog` `catalog_source::symlinks_and_escaping_paths_are_refused` |
| A symlink and a submodule committed to Git are refused after checkout | `sekisho-server` `catalog_sync::symlinks_and_submodules_in_git_are_refused` |
| A skill's executable bit is kept (Unix only) | `sekisho-catalog` `content_sources::a_skills_executable_bit_is_kept` |
| The gateway agent writes its config file with mode `0600` (Unix only) | `sekisho-gateway` `agent::write_atomic_makes_the_file_private` |
| Installing an environment never writes through a symlink, and a failed install puts back a script's executable bit (Unix only) | `sekisho-cli` `install::symlinks_are_never_written_through`, `install::a_rollback_keeps_the_executable_bit` |
| Git runs hardened, with `GIT_CONFIG_GLOBAL=/dev/null` (Windows uses `NUL`), pinned to the checked address | `sekisho-server` `catalog_sync::git_pins_the_checked_address`, `catalog_sync::the_token_never_appears_in_errors_or_argv` |
| Only git 2.37 or later is used | `sekisho-server` `catalog::git` `only_git_that_honours_the_pin_is_used`, `every_git_call_is_hardened` |

SIGTERM, which Docker sends on stop, is checked by `make e2e`: Sekisho
handles it on Unix only, so it must exit 0 well within Compose's 10-second
stop timeout and log `shutting down`.

### `make unix` in a container

On Windows with Docker Desktop, or any machine with Docker Compose v2, this
runs `make unix` on your checkout in a Linux container, with a `postgres:18`
beside it. It needs no WSL distribution and no Rust on the machine:

```bash
docker compose -f e2e/unix.yml up --build --attach unix --exit-code-from unix
```

It exits non-zero when a test fails. The container can only read the checkout,
uncommitted changes included, and keeps what it compiles and downloads in two
Docker volumes, about 2.6 GB. On a Windows machine with 16 CPUs the first run
took about 3 minutes and one with nothing to compile 15 seconds. The logs are in a
volume too; print them with:

```bash
docker compose -f e2e/unix.yml run --rm --no-deps unix sh -c "cat /target/check/*.log"
```

`docker compose -f e2e/unix.yml down -v` removes the containers and the volumes.
The other targets don't run this way.

## Troubleshooting

| Symptom | Likely cause | What to do |
|---|---|---|
| `FAIL  Docker isn't reachable` | Docker isn't running, or your user can't reach its socket | `docker run --rm hello-world` must work without `sudo`; add yourself to the `docker` group and log in again. Rootless Docker: export `DOCKER_HOST` to its socket |
| `FAIL  git … is older than 2.37` | The host's git is older (Ubuntu 22.04 has 2.34) | Install a newer git (on Ubuntu, the `git-core` PPA), then run again |
| Database tests time out on the first run | `postgres:18` is still downloading | `docker pull postgres:18`, then run again |
| Many `postgres:18` (and `dex`) containers, running or stopped, in `docker ps --all` | A test run was stopped before its tests could remove their containers | The next test run removes those over two hours old. To remove them now, when no other test run is going: `docker rm --force --volumes $(docker ps --all --quiet --filter label=sekisho.test.started)` |
| Catalog sync tests can't run `git http-backend` | git installed without its helpers | Install the distribution's full `git` package |
| A gateway agent timing test fails once (`… not seen within 2s`) | A loaded machine; its windows are 2 to 3 seconds | Run `cargo test -p sekisho-gateway --test agent` alone; it is a bug only if it fails there too |
| `docker compose up --wait` fails on a port | Something else holds 18080, 3000, 3001, 5556 or 18000 | Stop it, or run on another machine |
| End-to-end tests refuse every environment save with 409 "kept in Git" | A stopped Git mode test left Git mode on | `make e2e-down`, then `make e2e` again |
| End-to-end tests get 404 where they expect 200, soon after creating an environment | The scale test ran earlier on this stack, and its 300 environments slow every config load | `make e2e-down`, then `make e2e` again; run the scale test only last |
| Docker problems on WSL 2 (no `/var/run/docker.sock`, `exec format error`) | Docker Desktop's setup for WSL | See [Testing on WSL 2](testing-on-wsl.md#troubleshooting) |
| Builds or containers get killed | Out of memory | Use 8 GB or more; build with `CARGO_BUILD_JOBS=2 make check`; don't run two stacks at once |

If something fails that isn't here, keep its log from `target/check/` and
note which target failed.
