//! The frames the window and its shader workshop exchange over the workshop's standard input
//! and output, one request and its response at a time: a tag byte, the payload's length as four
//! little-endian bytes, and the payload.

use std::{
    ffi::OsString,
    io::{self, Read, Write},
    os::unix::ffi::{OsStrExt as _, OsStringExt as _},
    path::PathBuf,
};

use mimux_gui::headless_gl::OffscreenPixels;
use mimux_terminal_renderer::opengl::CustomProgramBinary;

/// Bounds a frame's payload, above any program binary or picture the workshop sends.
const PAYLOAD_BYTES_MAX: u32 = 64 * 1024 * 1024;

const LINK: u8 = 1;
const PICTURE: u8 = 2;
const READY: u8 = 10;
const LINKED: u8 = 11;
const DRAWN: u8 = 12;
const REJECTED: u8 = 13;
const FAILED: u8 = 14;
const UNAVAILABLE: u8 = 15;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Request {
    /// Link this translated GLSL and send its program binary.
    Link { glsl: String },
    /// Draw a picture of the shader file at `path`, over the window's configuration as it read
    /// at `generation`, which the workshop reads again when it changes.
    Picture { path: PathBuf, generation: u64 },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum Response {
    /// The workshop's first frame: its GPU's renderer.
    Ready {
        renderer: String,
    },
    Linked(CustomProgramBinary),
    Drawn(OffscreenPixels),
    /// The driver rejected the shader, with its log.
    Rejected(String),
    Failed(String),
    /// The workshop has no GPU context, and why.
    Unavailable(String),
}

pub(super) fn write_request(output: &mut impl Write, request: &Request) -> io::Result<()> {
    match request {
        Request::Link { glsl } => write_frame(output, LINK, &[glsl.as_bytes()]),
        Request::Picture { path, generation } => write_frame(
            output,
            PICTURE,
            &[&generation.to_le_bytes(), path.as_os_str().as_bytes()],
        ),
    }
}

/// The next request; `None` once the window closed the workshop's input.
pub(super) fn read_request(input: &mut impl Read) -> io::Result<Option<Request>> {
    let Some((tag, payload)) = read_frame(input)? else {
        return Ok(None);
    };
    Ok(Some(match tag {
        LINK => Request::Link {
            glsl: utf8(payload)?,
        },
        PICTURE => {
            let (generation, path) = split_u64(payload)?;
            Request::Picture {
                path: PathBuf::from(OsString::from_vec(path)),
                generation,
            }
        }
        other => return Err(invalid(format!("unknown request {other}"))),
    }))
}

pub(super) fn write_response(output: &mut impl Write, response: &Response) -> io::Result<()> {
    match response {
        Response::Ready { renderer } => write_frame(output, READY, &[renderer.as_bytes()]),
        Response::Linked(binary) => write_frame(
            output,
            LINKED,
            &[&binary.format().to_le_bytes(), binary.bytes()],
        ),
        Response::Drawn(pixels) => write_frame(
            output,
            DRAWN,
            &[
                &pixels.width.to_le_bytes(),
                &pixels.height.to_le_bytes(),
                &pixels.bytes,
            ],
        ),
        Response::Rejected(log) => write_frame(output, REJECTED, &[log.as_bytes()]),
        Response::Failed(error) => write_frame(output, FAILED, &[error.as_bytes()]),
        Response::Unavailable(reason) => write_frame(output, UNAVAILABLE, &[reason.as_bytes()]),
    }
}

/// The next response; `None` once the workshop closed its output, as when it exits.
pub(super) fn read_response(input: &mut impl Read) -> io::Result<Option<Response>> {
    let Some((tag, payload)) = read_frame(input)? else {
        return Ok(None);
    };
    Ok(Some(match tag {
        READY => Response::Ready {
            renderer: utf8(payload)?,
        },
        LINKED => {
            let (format, bytes) = split_u32(payload)?;
            Response::Linked(CustomProgramBinary::from_parts(format, bytes))
        }
        DRAWN => {
            let (width, rest) = split_u32(payload)?;
            let (height, bytes) = split_u32(rest)?;
            let expected = u64::from(width) * u64::from(height) * 4;
            if u64::try_from(bytes.len()).ok() != Some(expected) {
                return Err(invalid("a picture's pixels do not fill it".to_owned()));
            }
            Response::Drawn(OffscreenPixels {
                width,
                height,
                bytes,
            })
        }
        REJECTED => Response::Rejected(utf8(payload)?),
        FAILED => Response::Failed(utf8(payload)?),
        UNAVAILABLE => Response::Unavailable(utf8(payload)?),
        other => return Err(invalid(format!("unknown response {other}"))),
    }))
}

fn write_frame(output: &mut impl Write, tag: u8, parts: &[&[u8]]) -> io::Result<()> {
    let length: usize = parts.iter().map(|part| part.len()).sum();
    let length = u32::try_from(length)
        .ok()
        .filter(|length| *length <= PAYLOAD_BYTES_MAX)
        .ok_or_else(|| invalid("a frame outgrows its bound".to_owned()))?;
    output.write_all(&[tag])?;
    output.write_all(&length.to_le_bytes())?;
    for part in parts {
        output.write_all(part)?;
    }
    output.flush()
}

fn read_frame(input: &mut impl Read) -> io::Result<Option<(u8, Vec<u8>)>> {
    let mut tag = [0];
    match input.read_exact(&mut tag) {
        Ok(()) => {}
        Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(error) => return Err(error),
    }
    let mut length = [0; 4];
    input.read_exact(&mut length)?;
    let length = u32::from_le_bytes(length);
    if length > PAYLOAD_BYTES_MAX {
        return Err(invalid(format!(
            "a frame of {length} bytes outgrows its bound"
        )));
    }
    let mut payload = vec![0; usize::try_from(length).map_err(|_| invalid(String::new()))?];
    input.read_exact(&mut payload)?;
    Ok(Some((tag[0], payload)))
}

fn split_u32(mut payload: Vec<u8>) -> io::Result<(u32, Vec<u8>)> {
    let Some(head) = payload.first_chunk::<4>().copied() else {
        return Err(invalid("a frame ends early".to_owned()));
    };
    payload.drain(..4);
    Ok((u32::from_le_bytes(head), payload))
}

fn split_u64(mut payload: Vec<u8>) -> io::Result<(u64, Vec<u8>)> {
    let Some(head) = payload.first_chunk::<8>().copied() else {
        return Err(invalid("a frame ends early".to_owned()));
    };
    payload.drain(..8);
    Ok((u64::from_le_bytes(head), payload))
}

fn utf8(payload: Vec<u8>) -> io::Result<String> {
    String::from_utf8(payload).map_err(|error| invalid(error.to_string()))
}

fn invalid(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_carry_each_request_and_response_and_end_at_a_closed_stream() {
        let requests = [
            Request::Link {
                glsl: "void main() {}".to_owned(),
            },
            Request::Picture {
                path: PathBuf::from("/shaders/dune sea.glsl"),
                generation: 7,
            },
        ];
        let mut stream = Vec::new();
        for request in &requests {
            write_request(&mut stream, request).unwrap();
        }
        let mut input = stream.as_slice();
        for request in requests {
            assert_eq!(read_request(&mut input).unwrap(), Some(request));
        }
        assert_eq!(read_request(&mut input).unwrap(), None);

        let responses = [
            Response::Ready {
                renderer: "NVIDIA".to_owned(),
            },
            Response::Drawn(OffscreenPixels {
                width: 2,
                height: 1,
                bytes: vec![1, 2, 3, 4, 5, 6, 7, 8],
            }),
            Response::Rejected("0(3) : error".to_owned()),
            Response::Failed("lost".to_owned()),
            Response::Unavailable("no EGL".to_owned()),
            Response::Linked(CustomProgramBinary::from_parts(0x8E21, vec![9, 9, 9])),
        ];
        let mut stream = Vec::new();
        for response in &responses {
            write_response(&mut stream, response).unwrap();
        }
        let mut input = stream.as_slice();
        for response in responses {
            assert_eq!(read_response(&mut input).unwrap(), Some(response));
        }
        assert_eq!(read_response(&mut input).unwrap(), None);
    }

    #[test]
    fn a_frame_past_its_bound_or_a_picture_short_of_its_pixels_is_refused() {
        let mut oversized = vec![LINK];
        oversized.extend_from_slice(&(PAYLOAD_BYTES_MAX + 1).to_le_bytes());
        assert_eq!(
            read_request(&mut oversized.as_slice()).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
        let mut short = Vec::new();
        write_frame(
            &mut short,
            DRAWN,
            &[&2_u32.to_le_bytes(), &2_u32.to_le_bytes(), &[0; 4]],
        )
        .unwrap();
        assert_eq!(
            read_response(&mut short.as_slice()).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }
}
