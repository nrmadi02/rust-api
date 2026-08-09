use std::io::ErrorKind;
use std::process::Stdio;
use std::time::Duration;

use async_trait::async_trait;
use thiserror::Error;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;
use tokio::time::timeout;

use crate::domain::pdf_compressor::{CompressionLevel, PdfCompressor};

type DynError = Box<dyn std::error::Error + Send + Sync>;

#[derive(Debug, Error)]
pub enum CompressError {
    #[error("PDF compression service is unavailable")]
    Unavailable,

    #[error("failed to spawn ghostscript: {0}")]
    Spawn(std::io::Error),

    #[error("failed to access ghostscript stdin")]
    MissingStdin,

    #[error("failed to write input bytes to ghostscript stdin: {0}")]
    WriteStdin(std::io::Error),

    #[error("failed to wait for ghostscript output: {0}")]
    Wait(std::io::Error),

    #[error("ghostscript timed out after {0} seconds")]
    Timeout(u64),

    #[error("ghostscript exited with status {status}: {stderr}")]
    ProcessFailed { status: String, stderr: String },

    #[error("ghostscript produced non-PDF output ({len} bytes)")]
    InvalidOutput { len: usize },
}

pub struct GhostscriptPdfCompressor {
    gs_binary: String,
    timeout_secs: u64,
}

impl GhostscriptPdfCompressor {
    pub fn new(gs_binary: String, timeout_secs: u64) -> Self {
        Self {
            gs_binary,
            timeout_secs,
        }
    }

    async fn compress_once(
        &self,
        input: &[u8],
        level: CompressionLevel,
    ) -> Result<Vec<u8>, CompressError> {
        let timeout_secs = self.timeout_secs;

        timeout(
            Duration::from_secs(timeout_secs),
            self.run_ghostscript(input, level),
        )
        .await
        .map_err(|_| CompressError::Timeout(timeout_secs))?
    }

    async fn run_ghostscript(
        &self,
        input: &[u8],
        level: CompressionLevel,
    ) -> Result<Vec<u8>, CompressError> {
        let pdf_settings = format!("-dPDFSETTINGS={}", level.gs_setting());

        let mut command = Command::new(&self.gs_binary);
        command
            .args([
                "-sDEVICE=pdfwrite",
                "-dCompatibilityLevel=1.4",
                pdf_settings.as_str(),
                "-dNOPAUSE",
                "-dQUIET",
                "-dBATCH",
                "-sOutputFile=-",
                "-",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);

        let mut child = command.spawn().map_err(|err| match err.kind() {
            ErrorKind::NotFound | ErrorKind::PermissionDenied => CompressError::Unavailable,
            _ => CompressError::Spawn(err),
        })?;

        let mut stdin = child.stdin.take().ok_or(CompressError::MissingStdin)?;
        stdin
            .write_all(input)
            .await
            .map_err(CompressError::WriteStdin)?;
        drop(stdin);

        let output = child
            .wait_with_output()
            .await
            .map_err(CompressError::Wait)?;

        if !output.status.success() {
            let status = output.status.to_string();
            let stderr = String::from_utf8_lossy(&output.stderr).to_string();
            return Err(CompressError::ProcessFailed { status, stderr });
        }

        let stdout = output.stdout;
        // Ghostscript can exit 0 while writing empty/garbage to stdout on some
        // failure modes — never serve non-PDF as a compressed result.
        if !stdout.starts_with(b"%PDF") {
            return Err(CompressError::InvalidOutput { len: stdout.len() });
        }

        Ok(stdout)
    }
}

#[async_trait]
impl PdfCompressor for GhostscriptPdfCompressor {
    async fn compress(&self, input: &[u8], level: CompressionLevel) -> Result<Vec<u8>, DynError> {
        self.compress_once(input, level)
            .await
            .map_err(|err| Box::new(err) as DynError)
    }
}
