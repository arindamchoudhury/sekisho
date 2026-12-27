//! `sekisho audit export`: the audit records of a time, saved as a file.
//!
//! The answer goes to a temporary file beside the one asked for, which takes
//! its name only once the server has ended the answer: a file with that name
//! is whole, and one that was there before stays until then.

use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use sha2::{Digest, Sha256};

use super::Context;
use crate::output::CliError;
use crate::server::TIMEOUT;

/// What to export, and where to.
#[derive(Clone, Debug)]
pub struct AuditExportArgs {
    /// `events` or `calls`.
    pub records: String,
    /// RFC 3339 times, which the server reads.
    pub from: String,
    pub to: String,
    /// `ndjson` or `csv`.
    pub format: String,
    pub out: PathBuf,
}

/// `sekisho audit export events|calls --from <time> --to <time>
/// [--format ndjson|csv] -o <file>`: its path, bytes and SHA-256.
pub async fn audit_export(ctx: &Context<'_>, args: &AuditExportArgs) -> Result<String, CliError> {
    tokio::select! {
        done = audit_export_within(ctx, args, TIMEOUT) => done,
        // Dropping the download deletes its unfinished file.
        () = crate::mcp_bridge::stop_signal() => {
            Err(CliError::error("interrupted: no file was saved"))
        }
    }
}

/// [`audit_export`], given up after `idle` without a byte.
pub async fn audit_export_within(
    ctx: &Context<'_>,
    args: &AuditExportArgs,
    idle: Duration,
) -> Result<String, CliError> {
    let (server, credential) = ctx.person().await?;
    let path = ctx.folder.join(&args.out);
    let cant = |e: io::Error| CliError::error(format!("can't write {}: {e}", args.out.display()));
    if path.is_dir() {
        return Err(cant(io::ErrorKind::IsADirectory.into()));
    }
    // Only its owner reads it, as `tempfile` makes it. Dropped, it is deleted.
    let mut temp = tempfile::Builder::new()
        .prefix(".sekisho-audit-")
        .suffix(".part")
        .tempfile_in(path.parent().unwrap_or(Path::new(".")))
        .map_err(cant)?;
    let query = url::form_urlencoded::Serializer::new(String::new())
        .append_pair("from", &args.from)
        .append_pair("to", &args.to)
        .append_pair("format", &args.format)
        .finish();
    let mut out = Hashed {
        file: temp.as_file_mut(),
        hash: Sha256::new(),
        bytes: 0,
    };
    server
        .download(
            &format!("/api/v1/audit/{}?{query}", args.records),
            Some(&credential),
            idle,
            &mut out,
        )
        .await?;
    let Hashed { hash, bytes, .. } = out;
    temp.as_file().sync_all().map_err(cant)?;
    temp.persist(&path).map_err(|e| cant(e.error))?;
    let sha256: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Ok(format!(
        "file    {}\nbytes   {bytes}\nsha256  {sha256}\n",
        args.out.display()
    ))
}

/// A file, and what was written to it.
struct Hashed<'a> {
    file: &'a mut File,
    hash: Sha256,
    bytes: u64,
}

impl Write for Hashed<'_> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.file.write(buf)?;
        self.hash.update(&buf[..n]);
        self.bytes += n as u64;
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}
