//! Length-delimited `postcard` framing over a blocking `Read + Write` stream.
//!
//! Wire format:
//! `[4-byte big-endian u32 length][postcard-encoded payload]`
//! with maximum payload size [`crate::MAX_FRAME_LEN`].

use std::io::{self, Read, Write};

use anyhow::{Context, Result, bail, ensure};
use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::MAX_FRAME_LEN;

/// Length-delimited frame codec reusing a single buffer for sequential reads
/// and writes.
pub struct FrameCodec<S> {
    stream: S,
    buf: Vec<u8>,
}

impl<S> FrameCodec<S> {
    pub fn stream(&self) -> &S {
        &self.stream
    }
}

impl<S: Read + Write> FrameCodec<S> {
    pub fn new(stream: S) -> Self {
        Self {
            stream,
            buf: Vec::with_capacity(512),
        }
    }

    /// Read and decode the next message.
    ///
    /// Returns `Ok(None)` on a clean EOF at a frame boundary (peer closed the
    /// connection). Returns `Err` on truncated headers/bodies, invalid lengths,
    /// trailing bytes, or malformed `postcard` payloads.
    pub fn read_frame<M: DeserializeOwned>(&mut self) -> Result<Option<M>> {
        let Some(len) = read_length_prefix(&mut self.stream)? else {
            return Ok(None);
        };
        if len == 0 {
            bail!("received empty frame (length 0)");
        }
        if len > MAX_FRAME_LEN {
            bail!("frame length {len} exceeds maximum {MAX_FRAME_LEN}");
        }

        self.buf.resize(len, 0);
        self.stream
            .read_exact(&mut self.buf)
            .with_context(|| format!("failed to read {len}-byte frame payload"))?;

        let (msg, rest) =
            postcard::take_from_bytes(&self.buf).context("failed to decode postcard frame")?;
        ensure!(
            rest.is_empty(),
            "decoded postcard frame has {} trailing byte(s)",
            rest.len()
        );
        Ok(Some(msg))
    }

    /// Encode and write one message in a single `write_all` call.
    pub fn write_frame<M: Serialize>(&mut self, msg: &M) -> Result<()> {
        self.buf.clear();
        self.buf.extend_from_slice(&[0u8; 4]);
        postcard::to_io(msg, &mut self.buf).context("failed to encode postcard frame")?;

        let len = self.buf.len() - 4;
        ensure!(
            len > 0 && len <= MAX_FRAME_LEN,
            "encoded frame length {len} out of bounds (1..={MAX_FRAME_LEN})"
        );

        self.buf[..4].copy_from_slice(&(len as u32).to_be_bytes());
        self.stream
            .write_all(&self.buf)
            .context("failed to write IPC frame")?;
        self.stream.flush().context("failed to flush IPC frame")?;
        Ok(())
    }
}

/// Read a 4-byte big-endian length prefix, returning `Ok(None)` only if EOF
/// occurs before the very first byte.
fn read_length_prefix<R: Read>(reader: &mut R) -> io::Result<Option<usize>> {
    let mut header = [0u8; 4];
    let mut read = 0usize;
    while read < header.len() {
        match reader.read(&mut header[read..]) {
            Ok(0) => {
                if read == 0 {
                    return Ok(None);
                }
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    format!("EOF after reading {read} of 4 frame header bytes"),
                ));
            }
            Ok(n) => read += n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err),
        }
    }
    Ok(Some(u32::from_be_bytes(header) as usize))
}
