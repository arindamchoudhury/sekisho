//! An npm registry and a Python package index for tests, each version with
//! the publish time a test gives it, so a runner's cutoff (`npx
//! --before`, `uvx --exclude-newer`) can be seen choosing between two
//! versions (D200).
//!
//! `PUT /_npm/{name}` with `{"version", "published", "package", "files"}`
//! adds a version: `package` is its `package.json` (name and version are
//! filled in), `files` its other files as text. `GET /npm/{name}` answers
//! the full packument (`versions`, `time`, `dist-tags`), and each version's
//! tarball is under `/npm/-/`.
//!
//! `PUT /_pypi/{name}` with `{"version", "published", "requires",
//! "scripts", "files"}` adds a version as a wheel: `requires` are its
//! `Requires-Dist` lines, `scripts` its console scripts (`name` →
//! `module:function`), `files` its modules as text. `GET /simple/{name}/`
//! answers the JSON simple API (PEP 691) with each file's `upload-time`
//! (PEP 700), and the wheels are under `/files/`.
//!
//! The archives are written here, stored without compression: tar inside
//! gzip's stored deflate blocks, and a zip of stored entries.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, put};
use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256, Sha512};

const CRC32: crc::Crc<u32> = crc::Crc::<u32>::new(&crc::CRC_32_ISO_HDLC);

/// A file in an archive.
pub type File = (String, Vec<u8>);

/// A ustar archive of `files`, each a regular file of mode 0644.
pub fn tar(files: &[File]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, bytes) in files {
        assert!(
            name.len() < 100,
            "{name}: tar names here are under 100 bytes"
        );
        let mut h = [0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        let octal = |h: &mut [u8; 512], at: usize, width: usize, n: u64| {
            let s = format!("{n:0w$o}\0", w = width - 1);
            h[at..at + width].copy_from_slice(s.as_bytes());
        };
        octal(&mut h, 100, 8, 0o644);
        octal(&mut h, 108, 8, 0);
        octal(&mut h, 116, 8, 0);
        octal(&mut h, 124, 12, bytes.len() as u64);
        octal(&mut h, 136, 12, 0);
        h[148..156].copy_from_slice(b"        ");
        h[156] = b'0';
        h[257..263].copy_from_slice(b"ustar\0");
        h[263..265].copy_from_slice(b"00");
        let sum: u32 = h.iter().map(|&b| u32::from(b)).sum();
        h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
        out.extend_from_slice(&h);
        out.extend_from_slice(bytes);
        out.resize(out.len().div_ceil(512) * 512, 0);
    }
    out.resize(out.len() + 1024, 0);
    out
}

/// `bytes` as gzip, in stored (uncompressed) deflate blocks.
pub fn gzip(bytes: &[u8]) -> Vec<u8> {
    let mut out = vec![0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 0xff];
    let mut chunks = bytes.chunks(0xffff).peekable();
    if chunks.peek().is_none() {
        out.extend_from_slice(&[1, 0, 0, 0xff, 0xff]);
    }
    while let Some(chunk) = chunks.next() {
        out.push(u8::from(chunks.peek().is_none()));
        let len = chunk.len() as u16;
        out.extend_from_slice(&len.to_le_bytes());
        out.extend_from_slice(&(!len).to_le_bytes());
        out.extend_from_slice(chunk);
    }
    out.extend_from_slice(&CRC32.checksum(bytes).to_le_bytes());
    out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
    out
}

/// A zip archive of `files`, stored without compression.
pub fn zip(files: &[File]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, bytes) in files {
        let offset = out.len() as u32;
        let crc = CRC32.checksum(bytes);
        let size = bytes.len() as u32;
        let name_len = name.len() as u16;
        // Version 2.0, no flags, stored, 1980-01-01 00:00.
        let common = |v: &mut Vec<u8>| {
            v.extend_from_slice(&20u16.to_le_bytes());
            v.extend_from_slice(&0u16.to_le_bytes());
            v.extend_from_slice(&0u16.to_le_bytes());
            v.extend_from_slice(&0u16.to_le_bytes());
            v.extend_from_slice(&0x21u16.to_le_bytes());
            v.extend_from_slice(&crc.to_le_bytes());
            v.extend_from_slice(&size.to_le_bytes());
            v.extend_from_slice(&size.to_le_bytes());
            v.extend_from_slice(&name_len.to_le_bytes());
            v.extend_from_slice(&0u16.to_le_bytes());
        };
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        common(&mut out);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(bytes);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        common(&mut central);
        central.extend_from_slice(&0u16.to_le_bytes()); // comment
        central.extend_from_slice(&0u16.to_le_bytes()); // disk
        central.extend_from_slice(&0u16.to_le_bytes()); // internal attributes
        central.extend_from_slice(&(0o100_644u32 << 16).to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name.as_bytes());
    }
    let central_at = out.len() as u32;
    let count = files.len() as u16;
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&(central.len() as u32).to_le_bytes());
    out.extend_from_slice(&central_at.to_le_bytes());
    out.extend_from_slice(&0u16.to_le_bytes());
    out
}

/// PEP 503's normalized project name.
pub fn normalize(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if matches!(c, '-' | '_' | '.') {
            if !out.ends_with('-') {
                out.push('-');
            }
        } else {
            out.push(c.to_ascii_lowercase());
        }
    }
    out
}

/// A pure-Python wheel: `files` as modules, `requires` as `Requires-Dist`,
/// `scripts` as console scripts, with a `RECORD` of every file's hash.
/// Returns its file name and bytes.
pub fn wheel(
    name: &str,
    version: &str,
    requires: &[String],
    scripts: &BTreeMap<String, String>,
    files: &[File],
) -> (String, Vec<u8>) {
    let dist = normalize(name).replace('-', "_");
    let info = format!("{dist}-{version}.dist-info");
    let mut metadata = format!("Metadata-Version: 2.1\nName: {name}\nVersion: {version}\n");
    for r in requires {
        metadata.push_str(&format!("Requires-Dist: {r}\n"));
    }
    let mut all: Vec<File> = files.to_vec();
    all.push((format!("{info}/METADATA"), metadata.into_bytes()));
    all.push((
        format!("{info}/WHEEL"),
        b"Wheel-Version: 1.0\nGenerator: sekisho-testkit\nRoot-Is-Purelib: true\nTag: py3-none-any\n"
            .to_vec(),
    ));
    if !scripts.is_empty() {
        let mut ep = String::from("[console_scripts]\n");
        for (script, target) in scripts {
            ep.push_str(&format!("{script} = {target}\n"));
        }
        all.push((format!("{info}/entry_points.txt"), ep.into_bytes()));
    }
    let mut record = String::new();
    for (path, bytes) in &all {
        let hash = URL_SAFE_NO_PAD.encode(Sha256::digest(bytes));
        record.push_str(&format!("{path},sha256={hash},{}\n", bytes.len()));
    }
    record.push_str(&format!("{info}/RECORD,,\n"));
    all.push((format!("{info}/RECORD"), record.into_bytes()));
    (format!("{dist}-{version}-py3-none-any.whl"), zip(&all))
}

#[derive(Clone)]
struct NpmVersion {
    published: String,
    manifest: Value,
    tarball: Vec<u8>,
}

#[derive(Clone)]
struct PyFile {
    filename: String,
    published: String,
    bytes: Vec<u8>,
}

/// The packages a test has added, by name and version.
#[derive(Clone, Default)]
pub struct Packages {
    npm: Arc<Mutex<BTreeMap<String, BTreeMap<String, NpmVersion>>>>,
    /// Normalized name → its files.
    pypi: Arc<Mutex<BTreeMap<String, Vec<PyFile>>>>,
}

/// The registry's and index's routes, with their control routes.
pub fn router(packages: Packages) -> Router {
    Router::new()
        .route("/_npm/{*name}", put(add_npm))
        .route("/_pypi/{name}", put(add_pypi))
        .route("/npm/{*name}", get(npm_get))
        .route("/simple/{name}/", get(simple))
        .route("/files/{file}", get(python_file))
        .with_state(packages)
}

fn host(headers: &HeaderMap) -> String {
    headers
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("127.0.0.1")
        .to_owned()
}

fn text_files(v: &Value) -> Vec<File> {
    v.as_object()
        .map(|m| {
            m.iter()
                .map(|(k, v)| {
                    (
                        k.clone(),
                        v.as_str().unwrap_or_default().as_bytes().to_vec(),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}

/// A tarball's file name: the package name without its scope's `@` and
/// slash.
fn tarball_name(name: &str, version: &str) -> String {
    format!(
        "{}-{version}.tgz",
        name.trim_start_matches('@').replace('/', "-")
    )
}

async fn add_npm(
    State(p): State<Packages>,
    Path(name): Path<String>,
    axum::Json(body): axum::Json<Value>,
) -> StatusCode {
    let (Some(version), Some(published)) = (body["version"].as_str(), body["published"].as_str())
    else {
        return StatusCode::BAD_REQUEST;
    };
    let mut manifest = match &body["package"] {
        Value::Object(m) => m.clone(),
        _ => Map::new(),
    };
    manifest.insert("name".into(), json!(name));
    manifest.insert("version".into(), json!(version));
    let mut files = vec![(
        "package/package.json".to_owned(),
        serde_json::to_vec_pretty(&manifest).unwrap(),
    )];
    files.extend(
        text_files(&body["files"])
            .into_iter()
            .map(|(k, v)| (format!("package/{k}"), v)),
    );
    let tarball = gzip(&tar(&files));
    p.npm.lock().unwrap().entry(name).or_default().insert(
        version.to_owned(),
        NpmVersion {
            published: published.to_owned(),
            manifest: Value::Object(manifest),
            tarball,
        },
    );
    StatusCode::NO_CONTENT
}

async fn npm_get(State(p): State<Packages>, uri: Uri, headers: HeaderMap) -> Response {
    // npm asks for a scoped package as `@scope%2fname`.
    let raw = uri.path().trim_start_matches("/npm/");
    let path = raw
        .replace("%2f", "/")
        .replace("%2F", "/")
        .replace("%40", "@");
    let npm = p.npm.lock().unwrap();
    if let Some(file) = path.strip_prefix("-/") {
        for (name, versions) in npm.iter() {
            for (version, v) in versions {
                if tarball_name(name, version) == file {
                    return (
                        [(header::CONTENT_TYPE, "application/octet-stream")],
                        v.tarball.clone(),
                    )
                        .into_response();
                }
            }
        }
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(versions) = npm.get(&path) else {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(json!({"error": "Not found"})),
        )
            .into_response();
    };
    let host = host(&headers);
    let mut time = Map::new();
    let mut out = Map::new();
    let mut latest: Option<(&str, &str)> = None;
    for (version, v) in versions {
        let mut m = v.manifest.clone();
        let integrity = format!("sha512-{}", STANDARD.encode(Sha512::digest(&v.tarball)));
        m["dist"] = json!({
            "tarball": format!("http://{host}/npm/-/{}", tarball_name(&path, version)),
            "integrity": integrity,
        });
        out.insert(version.clone(), m);
        time.insert(version.clone(), json!(v.published));
        if latest.is_none_or(|(_, at)| v.published.as_str() > at) {
            latest = Some((version, &v.published));
        }
    }
    let first = versions.values().map(|v| v.published.as_str()).min();
    time.insert("created".into(), json!(first));
    time.insert("modified".into(), json!(latest.map(|l| l.1)));
    axum::Json(json!({
        "name": path,
        "dist-tags": { "latest": latest.map(|l| l.0) },
        "versions": out,
        "time": time,
    }))
    .into_response()
}

async fn add_pypi(
    State(p): State<Packages>,
    Path(name): Path<String>,
    axum::Json(body): axum::Json<Value>,
) -> StatusCode {
    let (Some(version), Some(published)) = (body["version"].as_str(), body["published"].as_str())
    else {
        return StatusCode::BAD_REQUEST;
    };
    let requires: Vec<String> = body["requires"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|r| r.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let scripts: BTreeMap<String, String> = body["scripts"]
        .as_object()
        .map(|m| {
            m.iter()
                .map(|(k, v)| (k.clone(), v.as_str().unwrap_or_default().to_owned()))
                .collect()
        })
        .unwrap_or_default();
    let (filename, bytes) = wheel(
        &name,
        version,
        &requires,
        &scripts,
        &text_files(&body["files"]),
    );
    let mut pypi = p.pypi.lock().unwrap();
    let files = pypi.entry(normalize(&name)).or_default();
    files.retain(|f| f.filename != filename);
    files.push(PyFile {
        filename,
        published: published.to_owned(),
        bytes,
    });
    StatusCode::NO_CONTENT
}

async fn simple(
    State(p): State<Packages>,
    Path(name): Path<String>,
    headers: HeaderMap,
) -> Response {
    let pypi = p.pypi.lock().unwrap();
    let Some(files) = pypi.get(&normalize(&name)) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let host = host(&headers);
    let list: Vec<Value> = files
        .iter()
        .map(|f| {
            json!({
                "filename": f.filename,
                "url": format!("http://{host}/files/{}", f.filename),
                "hashes": { "sha256": hex(&Sha256::digest(&f.bytes)) },
                "upload-time": f.published,
            })
        })
        .collect();
    (
        [(header::CONTENT_TYPE, "application/vnd.pypi.simple.v1+json")],
        axum::Json(json!({
            "meta": { "api-version": "1.1" },
            "name": normalize(&name),
            "files": list,
        })),
    )
        .into_response()
}

async fn python_file(State(p): State<Packages>, Path(file): Path<String>) -> Response {
    let pypi = p.pypi.lock().unwrap();
    match pypi.values().flatten().find(|f| f.filename == file) {
        Some(f) => (
            [(header::CONTENT_TYPE, "application/octet-stream")],
            Bytes::from(f.bytes.clone()),
        )
            .into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gzip_frames_stored_blocks() {
        let data = vec![7u8; 70_000];
        let gz = gzip(&data);
        assert_eq!(&gz[..3], &[0x1f, 0x8b, 8]);
        // Two blocks: 65535 bytes, not final; then the rest, final.
        assert_eq!(gz[10], 0);
        assert_eq!(u16::from_le_bytes([gz[11], gz[12]]), 0xffff);
        let second = 10 + 5 + 0xffff;
        assert_eq!(gz[second], 1);
        assert_eq!(
            u16::from_le_bytes([gz[second + 1], gz[second + 2]]) as usize,
            70_000 - 0xffff
        );
        let n = gz.len();
        assert_eq!(&gz[n - 4..], &70_000u32.to_le_bytes());
        assert_eq!(&gz[n - 8..n - 4], &CRC32.checksum(&data).to_le_bytes());
        // An empty input is one empty final block.
        assert_eq!(&gzip(&[])[10..15], &[1, 0, 0, 0xff, 0xff]);
    }

    #[test]
    fn tar_headers_checksum_and_pad() {
        let t = tar(&[("package/a.js".into(), b"hi".to_vec())]);
        assert_eq!(t.len(), 512 + 512 + 1024);
        assert_eq!(&t[..12], b"package/a.js");
        assert_eq!(&t[124..136], b"00000000002\0");
        assert_eq!(&t[257..263], b"ustar\0");
        let mut h = t[..512].to_vec();
        let stored = std::str::from_utf8(&h[148..154]).unwrap().to_owned();
        h[148..156].copy_from_slice(b"        ");
        let sum: u32 = h.iter().map(|&b| u32::from(b)).sum();
        assert_eq!(u32::from_str_radix(&stored, 8).unwrap(), sum);
        assert_eq!(&t[512..514], b"hi");
    }

    #[test]
    fn zip_lists_every_entry() {
        let z = zip(&[
            ("a".into(), b"one".to_vec()),
            ("b/c".into(), b"two".to_vec()),
        ]);
        let end = z.len() - 22;
        assert_eq!(&z[end..end + 4], &0x0605_4b50u32.to_le_bytes());
        assert_eq!(u16::from_le_bytes([z[end + 10], z[end + 11]]), 2);
        let central = u32::from_le_bytes(z[end + 16..end + 20].try_into().unwrap()) as usize;
        assert_eq!(&z[central..central + 4], &0x0201_4b50u32.to_le_bytes());
        assert_eq!(&z[..4], &0x0403_4b50u32.to_le_bytes());
        assert_eq!(&z[30..31], b"a");
        assert_eq!(&z[31..34], b"one");
    }

    #[test]
    fn wheels_record_their_files() {
        let scripts = BTreeMap::from([("hello".to_owned(), "hello:main".to_owned())]);
        let (name, bytes) = wheel(
            "Hello.World",
            "1.0.0",
            &["dep>=1".into()],
            &scripts,
            &[("hello.py".into(), b"def main(): pass\n".to_vec())],
        );
        assert_eq!(name, "hello_world-1.0.0-py3-none-any.whl");
        let text = String::from_utf8_lossy(&bytes);
        assert!(text.contains("Requires-Dist: dep>=1"));
        assert!(text.contains("hello = hello:main"));
        assert!(text.contains("hello_world-1.0.0.dist-info/RECORD,,"));
        assert!(text.contains("hello.py,sha256="));
        assert_eq!(normalize("A__b.C"), "a-b-c");
    }
}
