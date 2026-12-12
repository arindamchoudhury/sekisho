//! The coding tools in the stack's `tools` container (plan 4): commands run
//! there with `docker compose exec`, as the image's `node` user, and the
//! mock's npm registry and Python index.

use std::io::Write as _;
use std::process::{Child, Command, Stdio};

use serde_json::{Value, json};

use crate::mock_call;

/// What a command in the tools container did.
#[derive(Debug)]
pub struct Ran {
    pub code: i32,
    pub stdout: String,
    pub stderr: String,
}

impl Ran {
    /// Both streams, for an assertion's message.
    pub fn output(&self) -> String {
        format!(
            "exit {}\n--- stdout\n{}\n--- stderr\n{}",
            self.code, self.stdout, self.stderr
        )
    }

    /// Panics unless the command exited 0.
    pub fn ok(self) -> Self {
        assert_eq!(self.code, 0, "{}", self.output());
        self
    }
}

/// The most a command in the tools container may take.
pub const TOOL_TIMEOUT_SECS: u32 = 240;

fn compose() -> Command {
    let file =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../e2e/docker-compose.yml");
    let mut c = Command::new("docker");
    c.arg("compose").arg("-f").arg(file);
    c
}

/// The service with a credential store, where a person's `sekisho login`
/// lasts between commands (`tools` has none, as over SSH or in CI).
pub const DESK: &str = "tools-desk";

fn exec(service: &str, env: &[(&str, &str)], script: &str) -> Command {
    let mut c = compose();
    c.args(["exec", "-T"]);
    for (k, v) in env {
        c.arg("-e").arg(format!("{k}={v}"));
    }
    c.args([
        service,
        "timeout",
        &TOOL_TIMEOUT_SECS.to_string(),
        "bash",
        "-c",
        script,
    ]);
    c
}

/// Runs `script` with bash in the tools container, with `env` set.
pub fn tools(env: &[(&str, &str)], script: &str) -> Ran {
    tools_in("tools", env, script)
}

/// The same in `service`: `tools`, or [`DESK`].
pub fn tools_in(service: &str, env: &[(&str, &str)], script: &str) -> Ran {
    let out = exec(service, env, script)
        .stdin(Stdio::null())
        .output()
        .expect("docker compose exec (is the tools service up?)");
    Ran {
        code: out.status.code().unwrap_or(-1),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
    }
}

/// Starts `script` in the tools container with its output piped, for a
/// command a test must answer while it runs (the device flow).
pub fn tools_spawn(env: &[(&str, &str)], script: &str) -> Child {
    tools_spawn_in("tools", env, script)
}

/// The same in `service`.
pub fn tools_spawn_in(service: &str, env: &[(&str, &str)], script: &str) -> Child {
    exec(service, env, script)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("docker compose exec")
}

/// Writes `text` to `path` in the tools container, making its folder.
pub fn tools_write(path: &str, text: &str) {
    tools_write_in("tools", path, text);
}

/// The same in `service`.
pub fn tools_write_in(service: &str, path: &str, text: &str) {
    let mut child = compose()
        .args([
            "exec",
            "-T",
            service,
            "bash",
            "-c",
            r#"mkdir -p "$(dirname "$1")" && cat > "$1""#,
            "write",
            path,
        ])
        .stdin(Stdio::piped())
        .spawn()
        .expect("docker compose exec");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(text.as_bytes())
        .unwrap();
    assert!(child.wait().unwrap().success(), "writing {path}");
}

/// The text of `path` in the tools container, if it exists.
pub fn tools_read(path: &str) -> Option<String> {
    tools_read_in("tools", path)
}

/// The same in `service`.
pub fn tools_read_in(service: &str, path: &str) -> Option<String> {
    let ran = tools_in(service, &[], &format!("cat '{path}'"));
    (ran.code == 0).then_some(ran.stdout)
}

/// A fresh project folder in the tools container, a Git repository with
/// one commit (several tools look for the repository's root).
pub fn project(name: &str) -> String {
    project_in("tools", name)
}

/// The same in `service`.
pub fn project_in(service: &str, name: &str) -> String {
    let dir = format!("/home/node/{name}");
    tools_in(
        service,
        &[],
        &format!(
            "mkdir -p {dir} && cd {dir} && git init -q && git -c user.email=e2e@example.com \
             -c user.name=e2e commit -q --allow-empty -m start"
        ),
    )
    .ok();
    dir
}

/// Adds an npm package version to the mock's registry.
pub async fn put_npm(name: &str, version: &str, published: &str, package: Value, files: Value) {
    mock_call(
        reqwest::Method::PUT,
        &format!("/_npm/{name}"),
        json!({ "version": version, "published": published, "package": package, "files": files }),
    )
    .await;
}

/// Adds a Python package version to the mock's index, as a wheel.
pub async fn put_pypi(
    name: &str,
    version: &str,
    published: &str,
    requires: &[&str],
    scripts: Value,
    files: Value,
) {
    mock_call(
        reqwest::Method::PUT,
        &format!("/_pypi/{name}"),
        json!({
            "version": version, "published": published, "requires": requires,
            "scripts": scripts, "files": files,
        }),
    )
    .await;
}
