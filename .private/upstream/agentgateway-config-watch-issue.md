Config file replaced during a reload is never loaded (local config file watch)

**Version:** v1.7.0 (`26f5aeb`); the same code is on `main` (`18f83707`).

**What happens**

agentgateway runs with `-f /config/config.yaml`. A sidecar replaces that file atomically (writes a temporary file, then renames it over the config), as config writers usually do. When a replacement lands while agentgateway is still reloading the previous one, the new file is never loaded: agentgateway keeps serving the older config until some later write happens to arrive while it is idle.

With a small config the window is a few tens of milliseconds, so it is rare. With a large config it is common: at about 1.5 MB (an `llm:` block with about 7,500 model entries), each reload takes about 0.6 s, and after a burst of changes the last one is often lost.

**Evidence from one run** (a burst of about 300 replacements over about 6 s):

- the last replacement was written at `09:47:27.512Z`;
- agentgateway's last `loaded config from File("/config/config.yaml")` was at `09:47:27.505Z`;
- no further `loaded config` line appeared in the next 24 s, and requests that needed the last change kept getting the router's 404.

**Cause**

- `crates/agentgateway/src/util.rs`, `watch_files_with_options`: when a debounced batch replaces the watched file (`invalidated`, with `close_on_removal(true)`), the watch task sends one `FileWatchChange` and then breaks out of its loop, dropping the watcher.
- `crates/agentgateway/src/state_manager.rs`, `watch_config_file`: on that change the loop calls `reload_config_after_change` and only afterwards calls `watch_files_with_options` again for the path.

Between the two, nothing watches the file, so a replacement during the reload produces no event.

**Reproduce**

1. Run agentgateway with `-f config.yaml` and a config large enough that a reload takes a noticeable time (a few thousand `llm.models` entries).
2. Replace the file atomically many times in quick succession, each version differing, for example adding one route or model per write.
3. After the last write, the routes that answer often match an earlier version, and stay so until the next write; the log shows no `loaded config` line after the last replacement.

**Suggested fix**

Re-create the watch before reloading (or keep it alive across replacements), so a replacement during the reload queues another reload. Alternatively, after reloading on an invalidated watch, check whether the file changed again (modification time or a content hash) and reload once more if it did. A test like the existing `reloads_when_vim_replaces_watched_file_before_debounce`, with the replacement landing while the reload runs, would cover it.

**Workaround we use**

The writer writes the latest config once more after a quiet spell (2 s without a newer version), so agentgateway always ends on the latest config.

Related, for a different watcher: #2700 (model catalog watcher after atomic file replacement).
