//! A person's walk through a coding tool's own sign-in (plan 5, task 17): the
//! tool starts, wants a browser, and a script stands in for it. The tool
//! runs in a container, so its "browser" there is a small `xdg-open` that
//! writes the address down; the walk reads it (and the tool's output), signs
//! in at Dex and answers Sekisho's approval page as [`in_browser`] does, and
//! gives the tool its callback with `curl` inside the container, where the
//! tool's listener is.

use std::io::{Read, Write};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use url::Url;

use crate::{Ran, approve_device, in_browser, is_tool_callback, tools_in, tools_write_in};

/// Where the opener in the container writes the addresses it was asked to
/// open, one on a line.
pub const OPENED: &str = "/home/node/e2e-opened-urls";

const OPENER: &str = "#!/bin/bash\nprintf '%s\\n' \"$*\" >> /home/node/e2e-opened-urls\n";

/// What a walk did.
#[derive(Debug)]
pub struct Walk {
    /// The command's end.
    pub ran: Ran,
    /// The sign-in addresses the tool sent the person to, in order.
    pub sent_to: Vec<Url>,
    /// The codes the tool asked the person to enter on another device, each
    /// approved as the person.
    pub codes: Vec<String>,
    /// What each callback was given and answered (status, in the container).
    pub callbacks: Vec<(Url, String)>,
    /// How long after the start each arrived.
    pub at: Vec<Duration>,
}

impl Walk {
    pub fn output(&self) -> String {
        format!(
            "{}\n--- sent to {:?}\n--- callbacks {:?}",
            self.ran.output(),
            self.sent_to.iter().map(Url::as_str).collect::<Vec<_>>(),
            self.callbacks
        )
    }
}

/// The path of Sekisho's own authorization page.
const SEKISHO: &str = "/oauth/authorize";
/// The path of the mock's authorization server's page
/// (`sekisho_testkit::upstream_oauth`), where a tool signs in to a server
/// that has an account system of its own.
const UPSTREAM: &str = "/upstream-oauth/authorize";

/// The sign-in addresses in `text` whose path ends with `path`: what a tool
/// prints or opens.
fn sign_in_urls(text: &str, path: &str) -> Vec<Url> {
    let mut found: Vec<Url> = Vec::new();
    // A terminal's links end in a bell and begin after an escape: control
    // characters end a word as spaces do.
    let ends = |c: char| c.is_whitespace() || c.is_control() || matches!(c, '"' | '\'');
    let mut words: Vec<&str> = text.split(ends).collect();
    // The last word is still being written unless something ended it: a
    // pipe delivers a long address in pieces.
    if !text.ends_with(ends) {
        words.pop();
    }
    for word in words {
        let Some(at) = word.find("http") else {
            continue;
        };
        let word = &word[at..];
        let Ok(url) = Url::parse(word.trim_end_matches(['.', ',', ')', ']'])) else {
            continue;
        };
        if url.path().ends_with(path) && !found.contains(&url) {
            found.push(url);
        }
    }
    found
}

/// The codes in `text` that a tool asks a person to enter on another device
/// ("enter the code ABCD-EFGH"), each once, those that are whole.
fn device_codes(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut rest = text;
    while let Some(at) = rest.find("enter the code ") {
        rest = &rest[at + "enter the code ".len()..];
        let Some(end) = rest.find(|c: char| c.is_whitespace() || c.is_control()) else {
            // Still being written.
            break;
        };
        let code = &rest[..end];
        if !code.is_empty() && !found.iter().any(|c| c == code) {
            found.push(code.to_owned());
        }
    }
    found
}

/// `found` without repeats and without any address that is the start of a
/// longer one in `found` or `known`: a screen draws an address cut to the
/// width of its box, which is a piece of the address the tool opened.
fn without_pieces(found: &[Url], known: &[Url]) -> Vec<Url> {
    let mut whole: Vec<Url> = Vec::new();
    for url in found {
        let piece = found.iter().chain(known).any(|other| {
            other.as_str().len() > url.as_str().len() && other.as_str().starts_with(url.as_str())
        });
        if !piece && !whole.contains(url) {
            whole.push(url.clone());
        }
    }
    whole
}

/// Where an answer's headers (as `curl -D -` writes them) send the browser:
/// its `Location`.
fn sent_to(headers: &str) -> Option<Url> {
    headers.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if name.eq_ignore_ascii_case("location") {
            Url::parse(value.trim()).ok()
        } else {
            None
        }
    })
}

/// Reads a pipe into `into` until it closes.
fn drain(mut pipe: impl Read + Send + 'static, into: Arc<Mutex<Vec<u8>>>) {
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = pipe.read(&mut buf) {
            if n == 0 {
                break;
            }
            into.lock().unwrap().extend_from_slice(&buf[..n]);
        }
    });
}

/// Runs `script` in `service` with `env`, as `email` at a computer whose
/// browser is a script, for at most `patience`. The script runs in `dir`'s
/// shell with the opener first on `PATH` and `BROWSER` set. A tool that asks
/// a question is answered: when its output first holds the left of a pair in
/// `says`, the right is typed to it (a line, as a person ends one).
pub async fn walk(
    service: &str,
    env: &[(&str, &str)],
    script: &str,
    says: &[(&str, &str)],
    email: &str,
    password: &str,
    patience: Duration,
) -> Walk {
    walk_as(None, service, env, script, says, email, password, patience).await
}

/// `back` with `issuer` as the `iss` it carries: the answer of another
/// authorization server (RFC 9207), as a mix-up attack would give it.
pub fn with_issuer(back: &Url, issuer: &str) -> Url {
    let kept: Vec<(String, String)> = back
        .query_pairs()
        .into_owned()
        .filter(|(name, _)| name != "iss")
        .collect();
    let mut other = back.clone();
    other
        .query_pairs_mut()
        .clear()
        .extend_pairs(kept)
        .append_pair("iss", issuer);
    other
}

/// [`walk`], with each callback given `issuer` as its `iss` if one is named.
#[allow(clippy::too_many_arguments)]
pub async fn walk_as(
    issuer: Option<&str>,
    service: &str,
    env: &[(&str, &str)],
    script: &str,
    says: &[(&str, &str)],
    email: &str,
    password: &str,
    patience: Duration,
) -> Walk {
    let browse = Browse::Sekisho {
        email,
        password,
        issuer,
    };
    drive(&browse, service, env, script, says, patience).await
}

/// A walk of a tool that signs in at the mock's authorization server, which
/// has no account or approval page of its own: it sends the browser straight
/// back to the tool. The sign-in addresses are those of the mock, and the
/// walk follows them from the tool's own container, where the mock has the
/// name the tool gave it.
pub async fn walk_upstream(
    service: &str,
    env: &[(&str, &str)],
    script: &str,
    says: &[(&str, &str)],
    patience: Duration,
) -> Walk {
    drive(&Browse::Upstream, service, env, script, says, patience).await
}

/// Whose sign-in a walk takes the person through.
enum Browse<'a> {
    /// Sekisho's, through Dex and its approval pages as the person; each
    /// callback names `issuer` if one is given.
    Sekisho {
        email: &'a str,
        password: &'a str,
        issuer: Option<&'a str>,
    },
    /// The mock server's.
    Upstream,
}

async fn drive(
    browse: &Browse<'_>,
    service: &str,
    env: &[(&str, &str)],
    script: &str,
    says: &[(&str, &str)],
    patience: Duration,
) -> Walk {
    let path = match browse {
        Browse::Sekisho { .. } => SEKISHO,
        Browse::Upstream => UPSTREAM,
    };
    tools_write_in(service, "/home/node/bin/xdg-open", OPENER);
    tools_in(
        service,
        &[],
        &format!("chmod +x /home/node/bin/xdg-open && rm -f {OPENED}"),
    )
    .ok();
    let script =
        format!("export PATH=/home/node/bin:$PATH BROWSER=/home/node/bin/xdg-open; {script}");
    let mut command = std::process::Command::new("docker");
    let file =
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../e2e/docker-compose.yml");
    command
        .arg("compose")
        .arg("-f")
        .arg(file)
        .args(["exec", "-T"]);
    for (k, v) in env {
        command.arg("-e").arg(format!("{k}={v}"));
    }
    command
        .args([
            service,
            "timeout",
            &patience.as_secs().to_string(),
            "bash",
            "-c",
            &script,
        ])
        .stdin(if says.is_empty() {
            Stdio::null()
        } else {
            Stdio::piped()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let start = Instant::now();
    let mut child = command.spawn().expect("docker compose exec");
    let (out, err) = (Arc::default(), Arc::default());
    drain(child.stdout.take().unwrap(), Arc::clone(&out));
    drain(child.stderr.take().unwrap(), Arc::clone(&err));
    let mut typing = child.stdin.take();
    let mut unanswered: Vec<(&str, &str)> = says.to_vec();

    let mut walked = Walk {
        ran: Ran {
            code: -1,
            stdout: String::new(),
            stderr: String::new(),
        },
        sent_to: Vec::new(),
        codes: Vec::new(),
        callbacks: Vec::new(),
        at: Vec::new(),
    };
    let mut last_look: Vec<Url> = Vec::new();
    let code = loop {
        // Whether it had ended before what it wrote was read: then the last
        // word is whole.
        let exited = child.try_wait().expect("wait");
        let (said, wrote, opened) = (
            String::from_utf8_lossy(&out.lock().unwrap()).into_owned(),
            String::from_utf8_lossy(&err.lock().unwrap()).into_owned(),
            crate::tools_read_in(service, OPENED).unwrap_or_default(),
        );
        let heard = format!("{said}\n{wrote}\n{opened}");
        let end = if exited.is_some() { "\n" } else { "" };
        if let Some(stdin) = typing.as_mut() {
            let (answered, waiting): (Vec<_>, Vec<_>) = unanswered
                .iter()
                .partition(|(asked, _)| heard.contains(asked));
            for (_, typed) in answered {
                let _ = writeln!(stdin, "{typed}");
                let _ = stdin.flush();
            }
            unanswered = waiting;
        }
        let asked: Vec<String> = match browse {
            Browse::Sekisho { .. } => [&said, &wrote]
                .iter()
                .flat_map(|text| device_codes(&format!("{text}{end}")))
                .collect(),
            Browse::Upstream => Vec::new(),
        };
        let found: Vec<Url> = [said, wrote, opened]
            .iter()
            .flat_map(|text| sign_in_urls(&format!("{text}{end}"), path))
            .collect();
        let whole = without_pieces(&found, &walked.sent_to);
        // An address is acted on once a second look finds it too, so that
        // the piece of one that is still being drawn is not taken for it.
        let steady: Vec<Url> = whole
            .iter()
            .filter(|url| exited.is_some() || last_look.contains(url))
            .cloned()
            .collect();
        last_look = whole;
        for code in asked {
            if walked.codes.contains(&code) {
                continue;
            }
            walked.codes.push(code.clone());
            println!("walk: the tool asked for the code {code}");
            if let Browse::Sekisho {
                email, password, ..
            } = browse
            {
                approve_device(&code, email, password).await;
            }
        }
        for url in steady {
            if walked.sent_to.contains(&url) {
                continue;
            }
            walked.sent_to.push(url.clone());
            walked.at.push(start.elapsed());
            println!("walk: the tool sent the person to {url}");
            let back = match browse {
                Browse::Sekisho {
                    email,
                    password,
                    issuer,
                } => {
                    let back = in_browser(&url, email, password, is_tool_callback).await;
                    match issuer {
                        Some(issuer) => with_issuer(&back, issuer),
                        None => back,
                    }
                }
                Browse::Upstream => {
                    let answer = tools_in(
                        service,
                        &[],
                        &format!("curl -s -o /dev/null -D - --max-time 20 '{url}'"),
                    );
                    sent_to(&answer.stdout).unwrap_or_else(|| {
                        panic!(
                            "the mock's server sent the browser nowhere:\n{}",
                            answer.stdout
                        )
                    })
                }
            };
            let delivered = tools_in(
                service,
                &[],
                &format!("curl -s -o /dev/null -w '%{{http_code}}' --max-time 20 '{back}' || true"),
            );
            walked.callbacks.push((back, delivered.stdout));
        }
        match exited {
            Some(status) => break status.code().unwrap_or(-1),
            None if start.elapsed() > patience + Duration::from_secs(10) => {
                let _ = child.kill();
                break -2;
            }
            None => tokio::time::sleep(Duration::from_millis(300)).await,
        }
    };
    std::thread::sleep(Duration::from_millis(200));
    walked.ran = Ran {
        code,
        stdout: String::from_utf8_lossy(&out.lock().unwrap()).into_owned(),
        stderr: String::from_utf8_lossy(&err.lock().unwrap()).into_owned(),
    };
    walked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_finds_an_address_a_terminal_wrote_as_a_link() {
        // A tool in a terminal writes its address as an OSC 8 link: the
        // address, a bell, the text shown, and the link's end.
        let url = "http://127.0.0.1:18080/oauth/authorize?client_id=c&state=s";
        let text = format!("Open: \u{1b}]8;;{url}\u{7}{url}\u{1b}]8;;\u{7}\nWaiting");
        assert_eq!(
            sign_in_urls(&text, SEKISHO),
            [Url::parse(url).unwrap()],
            "once, whole"
        );
        // Other addresses are not sign-in addresses.
        assert!(sign_in_urls("see http://127.0.0.1:3000/mcp", SEKISHO).is_empty());
    }

    #[test]
    fn it_tells_sekishos_sign_in_from_another_servers() {
        let theirs = "http://mock-model:8000/upstream-oauth/authorize?client_id=c&state=s";
        let ours = "http://127.0.0.1:18080/oauth/authorize?client_id=c&state=s";
        let text = format!("Open {theirs}\nand {ours}\n");
        assert_eq!(sign_in_urls(&text, UPSTREAM), [Url::parse(theirs).unwrap()]);
        assert_eq!(sign_in_urls(&text, SEKISHO), [Url::parse(ours).unwrap()]);
    }

    #[test]
    fn it_reads_where_a_server_sent_the_browser() {
        let answer = "HTTP/1.1 302 Found\r\nlocation: http://127.0.0.1:4000/callback?code=c&state=s\r\n\
                      content-length: 0\r\n\r\n";
        assert_eq!(
            sent_to(answer).unwrap().as_str(),
            "http://127.0.0.1:4000/callback?code=c&state=s"
        );
        // A name in capitals, as HTTP/2 does not allow and HTTP/1 may.
        assert!(sent_to("HTTP/1.1 302 Found\r\nLocation: http://h:1/cb\r\n\r\n").is_some());
        // An answer that sends the browser nowhere.
        assert!(sent_to("HTTP/1.1 400 Bad Request\r\ncontent-length: 0\r\n\r\n").is_none());
    }

    #[test]
    fn it_gives_a_callback_another_issuer() {
        // The answer of a different authorization server: the same code and
        // state, and its own name as the issuer (RFC 9207).
        let back = Url::parse(
            "http://127.0.0.1:4000/callback?code=c&state=s&iss=http%3A%2F%2F127.0.0.1%3A18080",
        )
        .unwrap();
        let other = with_issuer(&back, "https://other.example");
        let query: Vec<(String, String)> = other.query_pairs().into_owned().collect();
        assert_eq!(
            query,
            [
                ("code".to_owned(), "c".to_owned()),
                ("state".to_owned(), "s".to_owned()),
                ("iss".to_owned(), "https://other.example".to_owned()),
            ]
        );
        assert_eq!(other.path(), "/callback");
        // A callback that carries none gets one.
        let bare = Url::parse("http://127.0.0.1:4000/callback?code=c").unwrap();
        assert!(
            with_issuer(&bare, "https://other.example")
                .query_pairs()
                .any(|(k, v)| k == "iss" && v == "https://other.example")
        );
    }

    #[test]
    fn it_finds_the_code_a_device_asks_a_person_to_enter() {
        let text =
            "Go to http://127.0.0.1:18080/oauth/device and enter the code BCDF-GHJK\nWaiting";
        assert_eq!(device_codes(text), ["BCDF-GHJK"]);
        // Still being written: not yet.
        assert!(device_codes("and enter the code BCDF-G").is_empty());
        // Said twice, as a tool that tells the person again does.
        assert_eq!(device_codes(&format!("{text}\n{text}\n")), ["BCDF-GHJK"]);
        assert!(device_codes("Go to http://h/oauth/device").is_empty());
    }

    #[test]
    fn it_drops_an_address_a_tool_cut_short_in_a_box() {
        // A terminal screen draws an address inside a box, cut to the box's
        // width: it is a piece of the address the tool opened, not another.
        let whole =
            Url::parse("http://h:1/oauth/authorize?client_id=c&redirect_uri=r&state=s").unwrap();
        let cut = Url::parse("http://h:1/oauth/authorize?client_id=c&redirect_u").unwrap();
        let other = Url::parse("http://h:1/oauth/authorize?client_id=d").unwrap();
        assert_eq!(
            without_pieces(
                &[cut.clone(), whole.clone(), other.clone(), whole.clone()],
                &[]
            ),
            [whole.clone(), other],
            "pieces and repeats go"
        );
        // One that was already sent makes a later piece of it a piece.
        assert!(
            without_pieces(&[cut], &[whole]).is_empty(),
            "after it was sent"
        );
    }

    #[test]
    fn it_waits_for_the_end_of_an_address_a_tool_is_still_writing() {
        // A pipe delivers a long address in pieces: the first piece is a
        // different address (here without the redirect), so it is not acted
        // on until something follows it.
        let whole = "http://127.0.0.1:18080/oauth/authorize?client_id=c&redirect_uri=r&state=s";
        let piece = &whole[..whole.find("redirect_uri").unwrap()];
        assert!(
            sign_in_urls(&format!("Open: {piece}"), SEKISHO).is_empty(),
            "a piece"
        );
        assert_eq!(
            sign_in_urls(&format!("Open: {whole}\n"), SEKISHO),
            [Url::parse(whole).unwrap()],
            "the whole, ended"
        );
    }
}
