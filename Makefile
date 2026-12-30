# Build Sekisho, run every test, build the images and run the end-to-end
# suite. `make check` runs it all, in order; docs/testing-on-linux.md says
# what each target proves. Needs GNU make, bash, cargo (through rustup),
# git 2.37 or later, and Docker with Compose v2.

SHELL := bash
.SHELLFLAGS := -euo pipefail -c
.ONESHELL:
.NOTPARALLEL:
.DEFAULT_GOAL := help
MAKEFLAGS += --no-print-directory

COMPOSE := docker compose -f e2e/docker-compose.yml
# Each target's test output, kept for reading after a failure.
LOGS := target/check
# KEEP=1 leaves the end-to-end stack running after `make e2e`.
KEEP ?=
# The suites `make e2e-suites` runs: files of crates/sekisho-e2e/tests.
SUITES ?=
# Which of their tests, by parts of their names, or `--skip` and a part: what
# cargo test takes after `--`. All of them when empty.
TESTS ?=
# `make test` runs the tests with cargo-nextest when it is installed, and with
# `cargo test` when it isn't or with NEXTEST=no.
NEXTEST ?= $(shell cargo nextest --version > /dev/null 2>&1 && echo yes || echo no)
# A file `docker save` wrote from the end-to-end image of this same code:
# `make e2e-images` loads it instead of compiling. The workflow sets it.
E2E_IMAGE ?=

# Shell helpers, at the top of each recipe.
define LIB
step() { printf '\n==> %s\n' "$$*"; }
ok() { printf 'ok    %s\n' "$$*"; }
fail() { printf 'FAIL  %s\n' "$$*" >&2; exit 1; }
# Whether version $$1 is $$2 or later.
ver_ge() { [ "$$(printf '%s\n' "$$2" "$$1" | sort -V | head -n 1)" = "$$2" ]; }
# Passed and failed tests in a log of cargo test's or cargo-nextest's. One that
# nextest stopped or couldn't start counts as failed.
count() {
  awk '
    /^test result:/ { p += $$4; f += $$6 }
    /^ +Summary \[/ {
      p = f = 0
      sub(/.* tests? run: /, "")
      # "passed (1 slow, 1 leaky)": what passed, told apart.
      gsub(/ \([^)]*\)/, "")
      n = split($$0, part, ", ")
      for (i = 1; i <= n; i++) {
        split(part[i], word, " ")
        if (word[2] == "passed") p = word[1]
        else if (word[2] != "skipped") f += word[1]
      }
    }
    END { print p + 0, f + 0 }' "$$1"
}
# Fails unless $$1, what `sekisho --help` printed, lists every command.
lists_commands() {
  local command
  for command in serve migrate admin-link gateway-agent login logout token mcp env keys connections agents grants use uninstall status check run; do
    grep -qw -- "$$command" <<< "$$1" || fail "sekisho --help doesn't list $$command"
  done
}
# Runs cargo test or cargo-nextest into a log, shows each test's result as it
# finishes, and fails unless every test passed (exactly $$2 of them, when
# given, so a filter that matches nothing can't pass).
tests() {
  local name=$$1 want=$$2 status=0 p f
  shift 2
  mkdir -p $(LOGS)
  # The status is cargo's: grep's only says whether a line matched.
  "$$@" 2>&1 | tee $(LOGS)/$$name.log \
    | grep --line-buffered -E '^ +(Running|Starting|Finished|Summary) |^test .* \.\.\. |^ *[A-Z][A-Z0-9 +/-]*\[' \
    || status=$${PIPESTATUS[0]}
  read -r p f < <(count $(LOGS)/$$name.log)
  [ "$$status" = 0 ] && [ "$$f" = 0 ] && [ "$$p" -gt 0 ] \
    || fail "$$name: $$p passed, $$f failed; see $(LOGS)/$$name.log"
  [ -z "$$want" ] || [ "$$p" = "$$want" ] \
    || fail "$$name: $$p passed, expected $$want; see $(LOGS)/$$name.log"
  ok "$$name: $$p passed, 0 failed"
}
# Starts the end-to-end stack and keeps what its containers log. It follows
# them, since some tests replace a container, whose log then goes with it.
stack_start() {
  mkdir -p $(LOGS)
  $(COMPOSE) up -d --wait || {
    $(COMPOSE) logs --no-color --timestamps > $(LOGS)/e2e-stack.log 2>&1 || true
    fail "the stack didn't start; see $(LOGS)/e2e-stack.log"
  }
  $(COMPOSE) logs -f --no-color --timestamps > $(LOGS)/e2e-stack.log 2>&1 &
  follower=$$!
  trap stack_end EXIT
}
# When a recipe with a running stack ends, however it does.
stack_end() {
  [ "$$?" = 0 ] || echo "What the containers logged: $(LOGS)/e2e-stack.log" >&2
  # The last lines are still on their way.
  sleep 1
  # When following ended early, what the containers of now logged is added.
  kill "$$follower" 2> /dev/null \
    || $(COMPOSE) logs --no-color --timestamps >> $(LOGS)/e2e-stack.log 2>&1 || true
  if [ -z '$(KEEP)' ]; then $(COMPOSE) down -v > /dev/null 2>&1 || true; fi
}
endef

# Stops Sekisho in the running stack, which must exit 0 in time.
define SIGTERM
step 'SIGTERM'
start=$$SECONDS
$(COMPOSE) stop -t 10 sekisho
took=$$((SECONDS - start))
code=$$(docker inspect --format '{{.State.ExitCode}}' "$$($(COMPOSE) ps -aq sekisho)")
[ "$$code" = 0 ] || fail "sekisho exited with $$code on SIGTERM, not 0"
[ "$$took" -lt 10 ] || fail "sekisho took $${took}s to stop: SIGTERM wasn't handled"
logs=$$($(COMPOSE) logs sekisho)
grep -q 'shutting down' <<< "$$logs" || fail "sekisho didn't log 'shutting down'"
ok "SIGTERM: sekisho exited 0 in $${took}s and logged 'shutting down'"
endef

.PHONY: help check prereqs build lint test unix images release-image e2e-images e2e e2e-suites e2e-down

help:
	@echo 'make check      everything below, in order (about two and a half hours the first time)'
	echo 'make prereqs    cargo, git 2.37 or later, Docker and Compose v2'
	echo 'make build      the workspace, the release binaries, sekisho --help'
	echo 'make lint       cargo fmt --check and clippy -D warnings'
	echo 'make test       every workspace test (Docker must be running); faster with cargo-nextest'
	echo 'make unix       what only Linux and other Unix systems exercise'
	echo 'make images     the release image, the end-to-end image and the coding tools image'
	echo 'make e2e-images only the end-to-end and coding tools images'
	echo 'make e2e        the end-to-end suite once, the scale test, then SIGTERM (KEEP=1 keeps the stack)'
	echo 'make e2e-suites SUITES="audit people"   only those end-to-end suites, on a fresh stack (TESTS="codex": only tests so named)'
	echo 'make e2e-down   remove the end-to-end stack and its volumes'
	echo "Logs: $(LOGS)/"

check: prereqs build lint test unix images e2e
	@echo
	echo 'All checks passed.'

prereqs:
	@$(LIB)
	step 'Prerequisites'
	command -v cargo > /dev/null || fail 'cargo not found: install rustup'
	ok "$$(cargo --version)"
	v=$$(git --version | awk '{ print $$3 }')
	ver_ge "$$v" 2.37 || fail "git $$v is older than 2.37: catalog syncs need 2.37 or later"
	ok "git $$v"
	docker info > /dev/null 2>&1 \
	  || fail "Docker isn't reachable: start it, or add yourself to the docker group"
	ok "Docker $$(docker version --format '{{.Server.Version}}')"
	docker compose version > /dev/null 2>&1 || fail 'docker compose (v2) not found'
	ok "$$(docker compose version)"

build:
	@$(LIB)
	step 'Build'
	cargo build --workspace --locked --all-targets
	cargo build --release --locked -p sekisho-server -p sekisho-testkit --bins
	help=$$(./target/release/sekisho --help)
	lists_commands "$$help"
	ok 'build; sekisho --help lists every command'

lint:
	@$(LIB)
	step 'Format and lint'
	cargo fmt --all -- --check
	cargo clippy --workspace --all-targets --locked -- -D warnings
	ok 'cargo fmt and clippy are clean'

test:
	@$(LIB)
	step "Workspace tests (log: $(LOGS)/workspace.log)"
	docker image inspect postgres:18 > /dev/null 2>&1 || docker pull postgres:18
	# One server for the run, where each test copies a database
	# (crates/sekisho-testkit/src/shared.rs). fsync is off: its data is thrown
	# away, with the server, when it stops. The label is what a later run
	# finds it by if this one is killed.
	server=$$(docker run --rm -d --label sekisho.test.started=$$(date +%s) \
	  -e POSTGRES_PASSWORD=sekisho -p 127.0.0.1::5432 \
	  postgres:18 -c fsync=off -c max_connections=500)
	trap 'docker stop "$$server" > /dev/null 2>&1 || true' EXIT
	# Over TCP: while it sets itself up, the server answers on its socket only.
	ready=
	for _ in {1..60}; do
	  if docker exec "$$server" pg_isready -q -h 127.0.0.1 -U postgres; then ready=1; break; fi
	  sleep 1
	done
	[ -n "$$ready" ] || fail "PostgreSQL didn't start: $$(docker logs "$$server" 2>&1 | tail -n 5)"
	address=$$(docker port "$$server" 5432/tcp)
	export SEKISHO_TEST_POSTGRES_URL="postgres://postgres:sekisho@$$address/postgres"
	if [ '$(NEXTEST)' != no ]; then
	  # It runs the test programs side by side, not one after another. No
	  # retries, whatever someone's own nextest settings say: they hide races.
	  # What a failed test printed comes again at the end, where it is looked for.
	  tests workspace '' cargo nextest run --workspace --locked --no-fail-fast \
	    --retries 0 --failure-output immediate-final --color never
	else
	  tests workspace '' cargo test --workspace --locked --no-fail-fast
	fi

unix:
	@$(LIB)
	case "$$(uname -s)" in
	  Linux | Darwin | *BSD) ;;
	  *) fail "make unix needs Linux or another Unix, not $$(uname -s)" ;;
	esac
	step 'What only Unix exercises'
	# --workspace, not -p: with one package's features alone, Cargo would
	# compile again what `make test` has compiled.
	tests unix-symlinks 1 cargo test --locked --workspace --test catalog_source \
	  symlinks_and_escaping_paths_are_refused -- --nocapture
	if grep -q 'skipping the symlink case' $(LOGS)/unix-symlinks.log; then
	  fail 'the symlink case was skipped'
	fi
	tests unix-git-links 1 cargo test --locked --workspace --test catalog_sync \
	  symlinks_and_submodules_in_git_are_refused
	tests unix-executable-bit 1 cargo test --locked --workspace --test content_sources \
	  a_skills_executable_bit_is_kept
	tests unix-config-0600 1 cargo test --locked --workspace --test agent \
	  write_atomic_makes_the_file_private
	tests unix-install 3 cargo test --locked --workspace --test install -- \
	  symlinks_are_never_written_through a_rollback_keeps_the_executable_bit \
	  a_rewrite_keeps_a_private_files_mode
	tests unix-git-hardened 2 cargo test --locked --workspace --test catalog_sync -- \
	  git_pins_the_checked_address the_token_never_appears_in_errors_or_argv
	tests unix-git-version 2 cargo test --locked --workspace --lib -- \
	  only_git_that_honours_the_pin_is_used every_git_call_is_hardened

images: release-image e2e-images

release-image:
	@$(LIB)
	step 'Release image'
	docker build -t sekisho:check .
	v=$$(docker run --rm sekisho:check --version)
	[[ "$$v" == 'sekisho '[0-9]* ]] || fail "sekisho --version in the image printed: $$v"
	help=$$(docker run --rm sekisho:check --help)
	lists_commands "$$help"
	ok "release image: $$v; sekisho --help lists every command"

e2e-images:
	@$(LIB)
	step 'End-to-end image'
	if [ -n '$(E2E_IMAGE)' ]; then
	  docker load -i '$(E2E_IMAGE)'
	  # Compose would compile the first image again to build the second.
	  docker buildx build --load --build-context sekisho=docker-image://sekisho-e2e:dev \
	    -f e2e/tools.Dockerfile -t sekisho-e2e-tools:dev e2e
	else
	  $(COMPOSE) build
	fi
	g=$$(docker run --rm --entrypoint git sekisho-e2e:dev --version | awk '{ print $$3 }')
	ver_ge "$$g" 2.37 || fail "git $$g in the image is older than 2.37"
	# id's -u goes after the image: before it, docker reads it as --user.
	u=$$(docker run --rm --entrypoint id sekisho-e2e:dev -u)
	[ "$$u" = 65532 ] || fail "the image runs as uid $$u, not 65532"
	ok "end-to-end image: git $$g, uid $$u"
	# The coding tools image (plan 4): each tool and sekisho answer --version.
	for t in claude codex gemini opencode copilot pi qwen kilo uvx pipx sekisho; do
	  docker run --rm sekisho-e2e-tools:dev $$t --version > /dev/null 2>&1 \
	    || fail "$$t --version failed in the tools image"
	done
	ok "tools image: the eight coding tools, uv, pipx and sekisho"

e2e:
	@$(LIB)
	step 'End-to-end stack'
	stack_start
	# The scale test leaves 300 environments behind, which slows every later
	# config load, so it runs once, after the rest.
	step "End-to-end suite (log: $(LOGS)/e2e.log)"
	tests e2e '' cargo test -p sekisho-e2e --locked --no-fail-fast -- \
	  --ignored --test-threads=1 --skip many_environments_add_no_latency
	step "End-to-end scale (log: $(LOGS)/e2e-scale.log)"
	# It holds 1,000 streams open, each a connection of the test's.
	ulimit -S -n 4096
	tests e2e-scale 1 cargo test -p sekisho-e2e --locked --test scale -- \
	  --ignored --nocapture
	$(SIGTERM)
	if [ -n '$(KEEP)' ]; then echo 'The stack is still running: make e2e-down removes it.'; fi

e2e-suites:
	@$(LIB)
	[ -n '$(SUITES)' ] || fail 'name the suites: make e2e-suites SUITES="audit people"'
	names=()
	for suite in $(SUITES); do
	  [ -f "crates/sekisho-e2e/tests/$$suite.rs" ] || fail "no end-to-end suite $$suite"
	  names+=(--test "$$suite")
	done
	step 'End-to-end stack'
	stack_start
	step "End-to-end suites $(SUITES) (log: $(LOGS)/e2e-suites.log)"
	# The scale test holds 1,000 streams open.
	ulimit -S -n 4096
	tests e2e-suites '' cargo test -p sekisho-e2e --locked --no-fail-fast \
	  "$${names[@]}" -- --ignored --test-threads=1 $(TESTS)
	$(SIGTERM)

e2e-down:
	@$(COMPOSE) down -v
