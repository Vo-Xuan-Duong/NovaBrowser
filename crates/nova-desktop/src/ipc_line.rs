//! Bounded newline framing shared by the browser and its Servo sidecar.
use std::io::{self, BufRead};

pub const MAX_PAYLOAD: usize = 65_536;

#[derive(Debug, PartialEq, Eq)]
pub enum Frame {
    Data(Vec<u8>),
    Oversized,
    Truncated,
}

/// Drain an oversized line without accumulating it. The next call resumes
/// at the next frame. Incomplete EOF frames are never delivered as commands.
pub fn read_frame(reader: &mut impl BufRead, limit: usize) -> io::Result<Option<Frame>> {
    let mut data = Vec::new();
    let mut oversized = false;
    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            return Ok(if oversized { Some(Frame::Oversized) }
                else if data.is_empty() { None } else { Some(Frame::Truncated) });
        }
        let newline = chunk.iter().position(|&byte| byte == b'\n');
        let length = newline.unwrap_or(chunk.len());
        if !oversized {
            if length > limit.saturating_sub(data.len()) {
                oversized = true;
                data.clear();
            } else {
                data.extend_from_slice(&chunk[..length]);
            }
        }
        reader.consume(length + usize::from(newline.is_some()));
        if newline.is_some() {
            return Ok(Some(if oversized { Frame::Oversized } else { Frame::Data(data) }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufReader, Cursor};

    #[test]
    fn exact_limit_and_oversized_frame_recovery() {
        let mut reader = BufReader::with_capacity(3, Cursor::new(b"1234\n12345\nOK\n"));
        assert_eq!(read_frame(&mut reader, 4).unwrap(), Some(Frame::Data(b"1234".to_vec())));
        assert_eq!(read_frame(&mut reader, 4).unwrap(), Some(Frame::Oversized));
        assert_eq!(read_frame(&mut reader, 4).unwrap(), Some(Frame::Data(b"OK".to_vec())));
        assert_eq!(read_frame(&mut reader, 4).unwrap(), None);
    }

    #[test]
    fn large_frame_is_drained_and_unterminated_frame_is_rejected() {
        let mut bytes = vec![b'x'; 1024 * 1024];
        bytes.extend_from_slice(b"\nvalid\npartial");
        let mut reader = BufReader::with_capacity(7, Cursor::new(bytes));
        assert_eq!(read_frame(&mut reader, 8).unwrap(), Some(Frame::Oversized));
        assert_eq!(read_frame(&mut reader, 8).unwrap(), Some(Frame::Data(b"valid".to_vec())));
        assert_eq!(read_frame(&mut reader, 8).unwrap(), Some(Frame::Truncated));
        assert_eq!(read_frame(&mut reader, 8).unwrap(), None);
    }
}
