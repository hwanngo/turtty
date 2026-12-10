use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sha2::{Digest, Sha256};

pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).expect("the platform provides randomness");
    bytes
}

/// A 256-bit secret for cookies and nonces.
pub fn token() -> String {
    encode(&random::<32>())
}

/// Secrets are stored and looked up only by hash, so a leaked database or a timing difference in
/// the index reveals nothing usable.
pub fn hash(secret: &str) -> String {
    encode(&Sha256::digest(secret.as_bytes()))
}

pub fn encode(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn decode(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text).ok()
}

/// What people compare to recognise a machine: 12 groups are overkill, 8 carry 64 bits.
pub fn fingerprint(public_key: &str) -> String {
    let digest = Sha256::digest(public_key.as_bytes());
    digest[..8].iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().join(":")
}

/// Trims a display name and rejects anything that could disguise it.
pub fn display_name(name: &str) -> Option<String> {
    let name = name.trim();
    let ok =
        (1..=64).contains(&name.chars().count()) && !name.chars().any(|c| c.is_control() || is_format(c));
    ok.then(|| name.to_owned())
}

/// Invisible and direction-changing characters.
fn is_format(c: char) -> bool {
    matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}')
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_names_cannot_hide_text() {
        assert_eq!(display_name("  Hoàn "), Some("Hoàn".into()));
        for bad in ["", "   ", "a\nb", "a\u{202e}b", "a\u{200b}", &"x".repeat(65)] {
            assert_eq!(display_name(bad), None, "{bad:?}");
        }
    }
}
