//! Just enough HTTP/1.1 for a GET over a local socket: to Docker over its Unix socket, and to Jaeger on 127.0.0.1.

use std::io::{BufRead, BufReader, Error, ErrorKind, Read, Result, Write};
use std::net::TcpStream;
use std::os::unix::net::UnixStream;
use std::time::{Duration, Instant};

pub(crate) struct Response {
    pub status: u16,
    pub body: Vec<u8>,
}

/// More than any trace that is read. Stops an answer that never ends.
const MAX_BODY: u64 = 128 << 20;
const MAX_LINE: u64 = 64 << 10;

pub(crate) trait Socket: Read + Write {
    /// How long one read or write may take.
    fn limit(&self, time: Duration) -> Result<()>;
}

impl Socket for TcpStream {
    fn limit(&self, time: Duration) -> Result<()> {
        self.set_read_timeout(Some(time))?;
        self.set_write_timeout(Some(time))
    }
}

impl Socket for UnixStream {
    fn limit(&self, time: Duration) -> Result<()> {
        self.set_read_timeout(Some(time))?;
        self.set_write_timeout(Some(time))
    }
}

/// Reads until a moment, also when the answer comes in one byte at a time.
struct Until<S> {
    socket: S,
    end: Instant,
}

impl<S: Socket> Read for Until<S> {
    fn read(&mut self, buffer: &mut [u8]) -> Result<usize> {
        let left = self.end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(ErrorKind::TimedOut.into());
        }
        // macOS refuses this once the other side has closed. What it sent before can then still be read.
        let _ = self.socket.limit(left);
        self.socket.read(buffer).map_err(|error| match error.kind() {
            ErrorKind::WouldBlock => ErrorKind::TimedOut.into(),
            _ => error,
        })
    }
}

/// Jaeger records the questions it gets as traces, in the store with those of the site, and so pushes these out. This
/// header says that the question belongs to a trace that isn't recorded (the last two digits), so it isn't either.
const NOT_RECORDED: &str = "traceparent: 00-00000000000000000000000000000001-0000000000000001-00";

/// `time` is for the whole answer.
pub(crate) fn get(mut socket: impl Socket, host: &str, path: &str, time: Duration) -> Result<Response> {
    if host
        .chars()
        .chain(path.chars())
        .any(|c| c.is_whitespace() || c.is_control())
    {
        return Err(Error::new(ErrorKind::InvalidInput, "not a host and path"));
    }
    let request = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\n{NOT_RECORDED}\r\nAccept: application/json\r\nConnection: close\r\n\r\n"
    );
    let end = Instant::now() + time;
    socket.limit(time)?;
    socket.write_all(request.as_bytes())?;
    socket.flush()?;
    read_response(BufReader::new(Until { socket, end }))
}

fn read_response(mut stream: impl BufRead) -> Result<Response> {
    let status_line = read_line(&mut stream)?;
    let status = status_line
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| invalid("no HTTP status"))?;
    let (mut length, mut chunked) = (None, false);
    loop {
        let line = read_line(&mut stream)?;
        if line.is_empty() {
            break;
        }
        let Some((name, value)) = line.split_once(':') else {
            continue;
        };
        if name.eq_ignore_ascii_case("content-length") {
            length = value.trim().parse::<u64>().ok();
        } else if name.eq_ignore_ascii_case("transfer-encoding") {
            chunked = value.to_ascii_lowercase().contains("chunked");
        }
    }
    let mut body = Vec::new();
    if chunked {
        // Up to the last chunk: OrbStack doesn't always close the socket.
        loop {
            let line = read_line(&mut stream)?;
            let size = line
                .split(';')
                .next()
                .and_then(|size| u64::from_str_radix(size.trim(), 16).ok());
            let size = size.ok_or_else(|| invalid("no chunk size"))?;
            if size == 0 {
                break;
            }
            read_exactly(&mut stream, size, &mut body)?;
            read_line(&mut stream)?;
        }
    } else if let Some(length) = length {
        read_exactly(&mut stream, length, &mut body)?;
    } else {
        read_to_end(stream, &mut body)?;
    }
    Ok(Response { status, body })
}

fn read_line(stream: &mut impl BufRead) -> Result<String> {
    let mut line = Vec::new();
    stream.take(MAX_LINE).read_until(b'\n', &mut line)?;
    if line.pop() != Some(b'\n') {
        return Err(ErrorKind::UnexpectedEof.into());
    }
    Ok(String::from_utf8_lossy(&line).trim_end_matches('\r').to_owned())
}

fn read_exactly(stream: &mut impl BufRead, length: u64, body: &mut Vec<u8>) -> Result<()> {
    if body.len() as u64 + length > MAX_BODY {
        return Err(Error::new(ErrorKind::FileTooLarge, "the answer is too large"));
    }
    let read = stream.take(length).read_to_end(body)?;
    if (read as u64) < length {
        Err(ErrorKind::UnexpectedEof.into())
    } else {
        Ok(())
    }
}

fn read_to_end(stream: impl BufRead, body: &mut Vec<u8>) -> Result<()> {
    if stream.take(MAX_BODY + 1).read_to_end(body)? as u64 > MAX_BODY {
        return Err(Error::new(ErrorKind::FileTooLarge, "the answer is too large"));
    }
    Ok(())
}

fn invalid(message: &str) -> Error {
    Error::new(ErrorKind::InvalidData, message)
}

/// For a value in a query string.
pub(crate) fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.".contains(&byte) {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(answer: &str) -> Result<(u16, String)> {
        read_response(answer.as_bytes()).map(|r| (r.status, String::from_utf8(r.body).unwrap()))
    }

    #[test]
    fn reads_the_three_kinds_of_body() {
        assert_eq!(
            read("HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nhello").unwrap(),
            (200, "he".into())
        );
        assert_eq!(read("HTTP/1.1 500 Oops\r\n\r\nhello").unwrap(), (500, "hello".into()));
        let chunked = "HTTP/1.1 200 OK\r\ntransfer-encoding: chunked\r\n\r\n3\r\nabc\r\n2;x=1\r\nde\r\n0\r\n\r\n";
        assert_eq!(read(chunked).unwrap(), (200, "abcde".into()));
    }

    #[test]
    fn refuses_half_an_answer() {
        assert!(read("").is_err());
        assert!(read("nonsense\r\n\r\n").is_err());
        assert!(read("HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nhello").is_err());
        assert!(read("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n9\r\nabc").is_err());
        assert!(read("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\nzz\r\nabc").is_err());
    }

    #[test]
    fn refuses_an_answer_that_is_too_large_before_reading_it() {
        let length = MAX_BODY + 1;
        for head in [
            format!("Content-Length: {length}\r\n\r\n"),
            format!("Transfer-Encoding: chunked\r\n\r\n{length:x}\r\n"),
        ] {
            let error = read(&format!("HTTP/1.1 200 OK\r\n{head}")).unwrap_err();
            assert_eq!(error.kind(), ErrorKind::FileTooLarge, "{head}");
        }
    }

    #[test]
    fn reads_a_large_answer_of_a_socket_that_is_closed_already() {
        let (socket, mut other) = UnixStream::pair().unwrap();
        std::thread::spawn(move || {
            let body = "x".repeat(300_000);
            write!(other, "HTTP/1.1 200 OK\r\nContent-Length: 300000\r\n\r\n{body}").unwrap();
        });
        let answer = get(socket, "host", "/", Duration::from_secs(5)).unwrap();
        assert_eq!(answer.body.len(), 300_000);
    }

    #[test]
    fn asks_without_being_recorded() {
        let (socket, mut other) = UnixStream::pair().unwrap();
        write!(other, "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n").unwrap();
        get(socket, "host", "/path", Duration::from_secs(5)).unwrap();
        let mut request = String::new();
        other.read_to_string(&mut request).unwrap();
        let header = request
            .lines()
            .find_map(|line| line.strip_prefix("traceparent: "))
            .unwrap();
        let [version, trace, span, flags] = header.split('-').collect::<Vec<_>>()[..] else {
            panic!("{header}")
        };
        assert_eq!((version, trace.len(), span.len(), flags), ("00", 32, 16, "00"));
        // An ID of only zeros is invalid, and then the header is ignored.
        assert!(trace.contains('1') && span.contains('1'));
        assert!(request.ends_with("\r\n\r\n"));
    }

    #[test]
    fn an_answer_that_trickles_in_is_given_up_in_time() {
        let (socket, mut other) = UnixStream::pair().unwrap();
        std::thread::spawn(move || {
            while other.write_all(b"H").is_ok() {
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let start = Instant::now();
        assert!(get(socket, "host", "/", Duration::from_millis(200)).is_err());
        assert!(start.elapsed() < Duration::from_secs(2), "{:?}", start.elapsed());
    }

    #[test]
    fn keeps_line_breaks_out_of_a_request() {
        let (socket, _other) = UnixStream::pair().unwrap();
        let refused = get(
            socket,
            "host",
            "/a
X: y",
            Duration::from_secs(1),
        );
        assert_eq!(refused.err().unwrap().kind(), ErrorKind::InvalidInput);
        assert_eq!(encode("a b&c/é"), "a%20b%26c%2F%C3%A9");
    }
}
