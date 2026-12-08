//! One HTTP/1.1 request over plain TCP, as a browser sends it to the wake relay, read to its end.

use std::{
    fmt::Write as _,
    io::{Read as _, Write as _},
    net::{SocketAddrV4, TcpStream},
    time::Duration,
};

use anyhow::Context as _;

pub const IO_TIMEOUT: Duration = Duration::from_secs(10);

pub struct Answer {
    pub status: u16,
    pub headers: String,
    pub body: String,
}

impl Answer {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.lines().find_map(|line| {
            let (key, value) = line.split_once(':')?;
            key.eq_ignore_ascii_case(name).then(|| value.trim())
        })
    }
}

/// Sends one request with `Host` set to `address` unless `headers` names another, and reads the
/// answer to its end.
pub fn request(
    address: SocketAddrV4,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
) -> anyhow::Result<Answer> {
    let mut stream = TcpStream::connect(address)?;
    stream.set_read_timeout(Some(IO_TIMEOUT))?;
    let mut head =
        format!("{method} {path} HTTP/1.1\r\nConnection: close\r\nContent-Length: 0\r\n");
    if !headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("host"))
    {
        write!(head, "Host: {address}\r\n")?;
    }
    for (name, value) in headers {
        write!(head, "{name}: {value}\r\n")?;
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes())?;
    let mut answer = Vec::new();
    stream.read_to_end(&mut answer)?;
    let answer = String::from_utf8_lossy(&answer);
    let (head, body) = answer
        .split_once("\r\n\r\n")
        .context("the answer has no end to its head")?;
    let (status_line, headers) = head.split_once("\r\n").unwrap_or((head, ""));
    Ok(Answer {
        status: status_line
            .split(' ')
            .nth(1)
            .context("the answer has no status")?
            .parse()?,
        headers: headers.to_owned(),
        body: body.to_owned(),
    })
}

pub fn get(address: SocketAddrV4, path: &str, headers: &[(&str, &str)]) -> anyhow::Result<Answer> {
    request(address, "GET", path, headers)
}
