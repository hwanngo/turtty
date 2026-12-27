//! Web Push messages: encryption for one browser (RFC 8291) and proof of who sends (RFC 8292).

use aes_gcm::{Aes128Gcm, KeyInit, aead::Aead};
use hkdf::Hkdf;
use p256::{
    PublicKey, SecretKey,
    ecdsa::{Signature, SigningKey, signature::Signer},
    elliptic_curve::sec1::ToSec1Point,
};
use serde_json::json;
use sha2::Sha256;
use webauthn_rs::prelude::Url;

use crate::util::{decode, encode, random};

/// A request for the hub to send. Success is any 2xx status; 404 and 410 mean that the browser no
/// longer wants messages.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PushRequest {
    /// Always HTTPS and one of the known push services. Do not follow redirects away from it.
    pub url: String,
    /// Sent with POST.
    pub headers: Vec<(&'static str, String)>,
    pub body: Vec<u8>,
}

/// Where browsers may ask us to send messages. Anything else would let people make the hub call
/// addresses of their choice, such as its own network.
pub fn is_push_service(endpoint: &str) -> bool {
    const HOSTS: &[&str] = &["fcm.googleapis.com", "updates.push.services.mozilla.com"];
    const DOMAINS: &[&str] = &[".push.services.mozilla.com", ".push.apple.com", ".notify.windows.com"];
    let Ok(url) = Url::parse(endpoint) else { return false };
    let host = url.host_str().unwrap_or_default();
    endpoint.len() <= 1024
        && url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && (HOSTS.contains(&host) || DOMAINS.iter().any(|domain| host.ends_with(domain)))
}

/// The keys a browser made for its subscription.
pub struct Recipient {
    key: PublicKey,
    auth: Vec<u8>,
}

impl Recipient {
    pub fn parse(public_key: &str, auth: &str) -> Option<Self> {
        let key = PublicKey::from_sec1_bytes(&decode(public_key)?).ok()?;
        let auth = decode(auth).filter(|auth| auth.len() == 16)?;
        Some(Self { key, auth })
    }

    pub fn encrypt(&self, message: &[u8]) -> Vec<u8> {
        self.encrypt_with(message, &random_key(), random())
    }

    fn encrypt_with(&self, message: &[u8], sender: &SecretKey, salt: [u8; 16]) -> Vec<u8> {
        const FITS: &str = "lengths are constant and allowed";
        let shared = sender.diffie_hellman(&self.key);
        let (theirs, ours) = (point(&self.key), point(&sender.public_key()));
        let info = [b"WebPush: info\0", &theirs[..], &ours].concat();
        let mut secret = [0; 32];
        let from_shared = Hkdf::<Sha256>::new(Some(&self.auth), shared.raw_secret_bytes());
        from_shared.expand(&info, &mut secret).expect(FITS);
        let from_secret = Hkdf::<Sha256>::new(Some(&salt), &secret);
        let (mut key, mut nonce) = ([0; 16], [0; 12]);
        from_secret.expand(b"Content-Encoding: aes128gcm\0", &mut key).expect(FITS);
        from_secret.expand(b"Content-Encoding: nonce\0", &mut nonce).expect(FITS);
        // 2 marks the end of the last and only record.
        let padded = [message, &[2]].concat();
        let sealed = Aes128Gcm::new(&key.into()).encrypt(&nonce.into(), &padded[..]).expect(FITS);
        let record_size = 4096u32.to_be_bytes();
        [&salt[..], &record_size, &[ours.len() as u8], &ours, &sealed].concat()
    }
}

fn point(key: &PublicKey) -> Vec<u8> {
    key.to_sec1_point(false).as_bytes().to_vec()
}

fn random_key() -> SecretKey {
    // Nearly every 32 bytes are a valid key.
    loop {
        if let Ok(key) = SecretKey::from_slice(&random::<32>()) {
            return key;
        }
    }
}

/// The hub's own key. Subscriptions are bound to it.
pub struct ServerKey(SecretKey);

impl ServerKey {
    pub fn generate() -> Self {
        Self(random_key())
    }

    pub fn parse(secret: &str) -> Option<Self> {
        SecretKey::from_slice(&decode(secret)?).ok().map(Self)
    }

    pub fn secret(&self) -> String {
        encode(&self.0.to_bytes())
    }

    pub fn public(&self) -> String {
        encode(&point(&self.0.public_key()))
    }

    /// `contact` is a URL that tells the push service whom to ask about misuse.
    pub fn authorization(&self, endpoint: &str, contact: &str, now: i64) -> Option<String> {
        const VALID_FOR: i64 = 12 * 3600;
        let audience = Url::parse(endpoint).ok()?.origin().ascii_serialization();
        let header = encode(br#"{"typ":"JWT","alg":"ES256"}"#);
        let claims = json!({ "aud": audience, "exp": now + VALID_FOR, "sub": contact }).to_string();
        let signed = format!("{header}.{}", encode(claims.as_bytes()));
        let signature: Signature = SigningKey::from(&self.0).sign(signed.as_bytes());
        Some(format!("vapid t={signed}.{}, k={}", encode(&signature.to_bytes()), self.public()))
    }
}

#[cfg(test)]
mod tests {
    use p256::ecdsa::{VerifyingKey, signature::Verifier};

    use super::*;

    /// The example in section 5 of RFC 8291.
    #[test]
    fn encrypts_as_the_standard_says() {
        let recipient = Recipient::parse(
            "BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4",
            "BTBZMqHH6r4Tts7J_aSIgg",
        )
        .unwrap();
        let sender = ServerKey::parse("yfWPiYE-n46HLnH0KqZOF1fJJU3MYrct3AELtAQ-oRw").unwrap().0;
        let salt = decode("DGv6ra1nlYgDCS1FRnbzlw").unwrap().try_into().unwrap();
        let sealed = recipient.encrypt_with(b"When I grow up, I want to be a watermelon", &sender, salt);
        assert_eq!(
            encode(&sealed),
            "DGv6ra1nlYgDCS1FRnbzlwAAEABBBP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A_yl95bQpu6cVPTpK4Mqgkf1CXztLVBSt2Ks3oZwbuwXPXLWyouBWLVWGNWQexSgSxsj_Qulcy4a-fN"
        );
    }

    #[test]
    fn signs_for_one_push_service() {
        let key = ServerKey::generate();
        let same = ServerKey::parse(&key.secret()).unwrap();
        assert_eq!(same.public(), key.public());
        let header = key.authorization("https://web.push.apple.com/abc", "https://hub.example", 100).unwrap();
        let token = header.strip_prefix("vapid t=").unwrap().split(", k=").next().unwrap();
        let (signed, signature) = token.rsplit_once('.').unwrap();
        let claims = decode(signed.split_once('.').unwrap().1).unwrap();
        let claims: serde_json::Value = serde_json::from_slice(&claims).unwrap();
        let expected =
            json!({ "aud": "https://web.push.apple.com", "exp": 43_300, "sub": "https://hub.example" });
        assert_eq!(claims, expected);
        let verifier = VerifyingKey::from_sec1_bytes(&decode(&key.public()).unwrap()).unwrap();
        let signature = Signature::from_slice(&decode(signature).unwrap()).unwrap();
        verifier.verify(signed.as_bytes(), &signature).unwrap();
    }

    #[test]
    fn only_push_services_are_called() {
        for good in [
            "https://fcm.googleapis.com/fcm/send/abc",
            "https://updates.push.services.mozilla.com/wpush/v2/abc",
            "https://web.push.apple.com/abc",
            "https://sg2p.notify.windows.com/w/?token=abc",
        ] {
            assert!(is_push_service(good), "{good}");
        }
        for bad in [
            "http://fcm.googleapis.com/a",
            "https://fcm.googleapis.com:8443/a",
            "https://fcm.googleapis.com@127.0.0.1/a",
            "https://user@fcm.googleapis.com/a",
            "https://fcm.googleapis.com.evil.example/a",
            "https://evilpush.apple.com/a",
            "https://push.apple.com.evil.example/a",
            "https://127.0.0.1/a",
            "https://localhost/a",
            "file:///etc/passwd",
            "",
        ] {
            assert!(!is_push_service(bad), "{bad}");
        }
    }
}
