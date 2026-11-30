//! Pure-Rust RFC 3986 percent-encoding and Base64 wire helpers.

use crate::error::{Result, StrataBoxError};
use base64::engine::general_purpose::{STANDARD as B64, URL_SAFE_NO_PAD as B64_URL_NO_PAD};
use base64::Engine as _;

const HEX_UPPER: &[u8; 16] = b"0123456789ABCDEF";

/// Percent-encode a single URI path segment (RFC 3986 unreserved characters kept verbatim).
pub(crate) fn encode_path_segment(input: &str) -> String {
    percent_encode(input, |b| {
        b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~')
    })
}

/// Percent-encode a URI query parameter key or value (RFC 3986 unreserved characters kept verbatim).
pub(crate) fn encode_query_param(input: &str) -> String {
    percent_encode(input, |b| {
        b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~')
    })
}

/// Validate and percent-encode a `layer_id` for `/v1/layers/{*id}` routes.
///
/// Preserves `/` and `:` for hierarchical layer IDs such as `ws/swe-django:v1` while
/// percent-encoding spaces, `#`, `?`, `%`, and other reserved bytes.
pub(crate) fn encode_layer_id_path(layer_id: &str) -> Result<String> {
    let clean = layer_id.trim().trim_start_matches('/');
    if clean.is_empty() {
        return Err(StrataBoxError::invalid_argument(
            "layer_id must not be empty",
        ));
    }
    Ok(percent_encode(clean, |b| {
        b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~' | b'/' | b':')
    }))
}

fn percent_encode<F>(input: &str, is_safe: F) -> String
where
    F: Fn(u8) -> bool,
{
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if is_safe(b) {
            out.push(b as char);
        } else {
            out.push('%');
            out.push(HEX_UPPER[(b >> 4) as usize] as char);
            out.push(HEX_UPPER[(b & 0x0f) as usize] as char);
        }
    }
    out
}

/// Encode raw bytes into standard Base64.
#[inline]
pub(crate) fn encode_b64(bytes: &[u8]) -> String {
    B64.encode(bytes)
}

/// Encode raw bytes into URL-safe unpadded Base64 (`env_b64` query wire format).
#[inline]
pub(crate) fn encode_url_safe_b64_no_pad(bytes: &[u8]) -> String {
    B64_URL_NO_PAD.encode(bytes)
}

/// Decode standard Base64 into raw bytes, mapping decode failures into [`StrataBoxError::Internal`].
#[inline]
pub(crate) fn decode_b64(encoded: &str) -> Result<Vec<u8>> {
    B64.decode(encoded)
        .map_err(|e| StrataBoxError::internal(format!("invalid base64 payload from server: {e}")))
}

const WS_GUID: &[u8] = b"258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// Pure-Rust RFC 3174 SHA-1 digest used exclusively for RFC 6455 `Sec-WebSocket-Accept` verification.
pub(crate) fn sha1_digest(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x6745_2301;
    let mut h1: u32 = 0xEFCD_AB89;
    let mut h2: u32 = 0x98BA_DCFE;
    let mut h3: u32 = 0x1032_5476;
    let mut h4: u32 = 0xC3D2_E1F0;

    let bit_len = (data.len() as u64) * 8;
    let mut padded = Vec::with_capacity((data.len() + 72) & !63);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut w = [0u32; 80];
    for chunk in padded.as_chunks::<64>().0 {
        for (i, word) in chunk.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }

        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDCu32),
                _ => (b ^ c ^ d, 0xCA62_C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }

        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

/// Compute RFC 6455 `Sec-WebSocket-Accept` value for `sec_key`.
pub(crate) fn ws_accept_key(sec_key: &str) -> String {
    let mut input = Vec::with_capacity(sec_key.len() + WS_GUID.len());
    input.extend_from_slice(sec_key.as_bytes());
    input.extend_from_slice(WS_GUID);
    encode_b64(&sha1_digest(&input))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_encoding_segments_and_layers() {
        assert_eq!(encode_path_segment("abc-123_4.5~"), "abc-123_4.5~");
        assert_eq!(encode_path_segment("a/b c?d#e%f"), "a%2Fb%20c%3Fd%23e%25f");

        assert_eq!(
            encode_layer_id_path("ws/swe-django:v1").unwrap(),
            "ws/swe-django:v1"
        );
        assert_eq!(
            encode_layer_id_path("/ws/my layer#1?x=2").unwrap(),
            "ws/my%20layer%231%3Fx%3D2"
        );
        assert!(matches!(
            encode_layer_id_path("   "),
            Err(StrataBoxError::InvalidArgument { .. })
        ));
        assert!(matches!(
            encode_layer_id_path("///"),
            Err(StrataBoxError::InvalidArgument { .. })
        ));
    }

    #[test]
    fn base64_roundtrip() {
        let data = b"\x00\x01\xffhello stratabox";
        let encoded = encode_b64(data);
        assert_eq!(decode_b64(&encoded).unwrap(), data);
    }

    #[test]
    fn rfc6455_websocket_accept_vector() {
        assert_eq!(
            ws_accept_key("dGhlIHNhbXBsZSBub25jZQ=="),
            "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="
        );
    }
}
