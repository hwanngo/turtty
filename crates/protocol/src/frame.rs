use thiserror::Error;

pub const HEADER_LEN: usize = 14;
pub const MAX_PAYLOAD: usize = 16 * 1024;
const FRAME_VERSION: u8 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum FrameKind {
    /// Terminal output, service to browser. `offset` is the position of the first payload byte.
    Output = 1,
    /// Keyboard input, browser to service. `offset` is unused and zero.
    Input = 2,
    /// Part of a file, browser to service. `offset` is the position of the first payload byte. Only
    /// for services that announce [`crate::Features`]; earlier ones drop the connection.
    Upload = 3,
}

/// `version:u8, kind:u8, channel:u32, offset:u64, payload`, integers big-endian.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Frame {
    pub kind: FrameKind,
    pub channel: u32,
    pub offset: u64,
    pub payload: Vec<u8>,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum FrameError {
    #[error("frame is shorter than its header")]
    Truncated,
    #[error("unsupported frame version {0}")]
    Version(u8),
    #[error("unknown frame kind {0}")]
    Kind(u8),
    #[error("payload of {0} bytes exceeds the limit")]
    TooLarge(usize),
}

impl Frame {
    pub fn encode(&self) -> Vec<u8> {
        debug_assert!(self.payload.len() <= MAX_PAYLOAD);
        let mut out = Vec::with_capacity(HEADER_LEN + self.payload.len());
        out.push(FRAME_VERSION);
        out.push(self.kind as u8);
        out.extend_from_slice(&self.channel.to_be_bytes());
        out.extend_from_slice(&self.offset.to_be_bytes());
        out.extend_from_slice(&self.payload);
        out
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, FrameError> {
        let (kind, channel) = Self::peek(bytes)?;
        let offset = u64::from_be_bytes(bytes[6..14].try_into().expect("length checked"));
        Ok(Self { kind, channel, offset, payload: bytes[HEADER_LEN..].to_vec() })
    }

    /// Validates a frame and reads its routing fields without copying the payload.
    pub fn peek(bytes: &[u8]) -> Result<(FrameKind, u32), FrameError> {
        if bytes.len() < HEADER_LEN {
            return Err(FrameError::Truncated);
        }
        if bytes[0] != FRAME_VERSION {
            return Err(FrameError::Version(bytes[0]));
        }
        let kind = match bytes[1] {
            1 => FrameKind::Output,
            2 => FrameKind::Input,
            3 => FrameKind::Upload,
            other => return Err(FrameError::Kind(other)),
        };
        let payload = bytes.len() - HEADER_LEN;
        if payload > MAX_PAYLOAD {
            return Err(FrameError::TooLarge(payload));
        }
        Ok((kind, u32::from_be_bytes(bytes[2..6].try_into().expect("length checked"))))
    }

    /// Rewrites the channel of an encoded frame in place, which is all a hub needs to do.
    pub fn set_channel(bytes: &mut [u8], channel: u32) {
        bytes[2..6].copy_from_slice(&channel.to_be_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn layout_is_stable() {
        let frame =
            Frame { kind: FrameKind::Output, channel: 0x0102_0304, offset: 5, payload: b"hi".to_vec() };
        assert_eq!(frame.encode(), [1, 1, 1, 2, 3, 4, 0, 0, 0, 0, 0, 0, 0, 5, b'h', b'i']);
    }

    #[test]
    fn rejects_malformed_frames() {
        assert_eq!(Frame::decode(&[1, 1]), Err(FrameError::Truncated));
        let mut bytes = Frame { kind: FrameKind::Input, channel: 0, offset: 0, payload: vec![] }.encode();
        bytes[0] = 9;
        assert_eq!(Frame::decode(&bytes), Err(FrameError::Version(9)));
        bytes[0] = 1;
        bytes[1] = 7;
        assert_eq!(Frame::decode(&bytes), Err(FrameError::Kind(7)));
        bytes[1] = 2;
        bytes.resize(HEADER_LEN + MAX_PAYLOAD + 1, 0);
        assert_eq!(Frame::decode(&bytes), Err(FrameError::TooLarge(MAX_PAYLOAD + 1)));
    }

    proptest! {
        #[test]
        fn round_trips(channel: u32, offset: u64, payload in proptest::collection::vec(any::<u8>(), 0..2048)) {
            let frame = Frame { kind: FrameKind::Output, channel, offset, payload };
            let mut bytes = frame.encode();
            prop_assert_eq!(&Frame::decode(&bytes).unwrap(), &frame);
            Frame::set_channel(&mut bytes, 7);
            prop_assert_eq!(Frame::decode(&bytes).unwrap(), Frame { channel: 7, ..frame });
        }

        #[test]
        fn never_panics_on_garbage(bytes in proptest::collection::vec(any::<u8>(), 0..64)) {
            let _ = Frame::decode(&bytes);
        }
    }
}
