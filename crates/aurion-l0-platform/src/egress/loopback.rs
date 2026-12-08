//! The `Loopback` transport of `l0.egress` (S39): a plain TCP connection to 127.0.0.1 or ::1 on the
//! one port the Owner set, written with `std::net`. This folder is the only place in the product
//! that holds socket code (INV-A02). `request` checks the air-gap, the port and the feature tag
//! before this transport is asked to open anything.
//!
//! The wire form is one request and one answer: the body is written, the write half is closed, and
//! the answer is read until the peer closes. The caller's hook runs after the first byte is
//! written and before any byte of the answer is read (D-192).

use std::io::{Read, Write};
use std::net::{IpAddr, Shutdown, SocketAddr, TcpStream};
use std::time::Duration;

use super::Transport;

/// The most bytes of an answer that is read.
const ANSWER_LIMIT: u64 = 1_048_576;

/// A transport to a process on this machine.
#[derive(Debug, Clone, Copy)]
pub struct LoopbackTransport {
    /// How long a connect, a write or a read may take.
    pub timeout: Duration,
}

impl Default for LoopbackTransport {
    fn default() -> Self {
        Self {
            timeout: Duration::from_secs(10),
        }
    }
}

impl Transport for LoopbackTransport {
    fn send(
        &mut self,
        address: &str,
        port: u16,
        body: &[u8],
        first_byte: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<Vec<u8>, String> {
        let ip: IpAddr = address.parse().map_err(|_| "not an address".to_owned())?;
        if !ip.is_loopback() {
            return Err("not a loopback address".to_owned());
        }
        let mut stream = TcpStream::connect_timeout(&SocketAddr::new(ip, port), self.timeout)
            .map_err(|error| error.to_string())?;
        stream
            .set_read_timeout(Some(self.timeout))
            .and_then(|()| stream.set_write_timeout(Some(self.timeout)))
            .map_err(|error| error.to_string())?;
        let (first, rest) = body.split_at(body.len().min(1));
        stream.write_all(first).map_err(|error| error.to_string())?;
        first_byte()?;
        stream.write_all(rest).map_err(|error| error.to_string())?;
        stream
            .shutdown(Shutdown::Write)
            .map_err(|error| error.to_string())?;
        let mut answer = Vec::new();
        stream
            .take(ANSWER_LIMIT)
            .read_to_end(&mut answer)
            .map_err(|error| error.to_string())?;
        if answer.is_empty() {
            return Err("the process closed the connection with no answer".to_owned());
        }
        Ok(answer)
    }
}

#[cfg(test)]
mod tests;
