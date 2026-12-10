use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use p256::ecdsa::{Signature, SigningKey, signature::Signer};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const USER_PRESENT: u8 = 0x01;
const USER_VERIFIED: u8 = 0x04;
const HAS_CREDENTIAL: u8 = 0x40;

/// Ways to misbehave, each of which a hub must reject.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    None,
    WrongOrigin,
    WrongRelyingParty,
    WrongChallenge,
    NotVerified,
    BadSignature,
}

/// A software passkey, standing in for a phone or security key.
pub struct Passkey {
    key: SigningKey,
    id: [u8; 16],
    user: String,
}

pub fn random<const N: usize>() -> [u8; N] {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).unwrap();
    bytes
}

fn client_data(kind: &str, options: &Value, origin: &str, fault: Fault) -> Vec<u8> {
    let challenge = match fault {
        Fault::WrongChallenge => json!(B64.encode(random::<32>())),
        _ => options["challenge"].clone(),
    };
    let origin = if fault == Fault::WrongOrigin { "https://evil.example" } else { origin };
    serde_json::to_vec(
        &json!({ "type": kind, "challenge": challenge, "origin": origin, "crossOrigin": false }),
    )
    .unwrap()
}

fn auth_data(origin: &str, flags: u8, fault: Fault) -> Vec<u8> {
    let host = origin.split("://").nth(1).unwrap().split(':').next().unwrap();
    let relying_party = if fault == Fault::WrongRelyingParty { "evil.example" } else { host };
    let flags = if fault == Fault::NotVerified { flags & !USER_VERIFIED } else { flags };
    let mut data = Sha256::digest(relying_party.as_bytes()).to_vec();
    data.push(flags);
    data.extend(0u32.to_be_bytes());
    data
}

impl Passkey {
    /// Answers `navigator.credentials.create()`.
    pub fn create(options: &Value, origin: &str, fault: Fault) -> (Self, Value) {
        let options = &options["publicKey"];
        let key = loop {
            if let Ok(key) = SigningKey::from_slice(&random::<32>()) {
                break key;
            }
        };
        let passkey = Self { key, id: random(), user: options["user"]["id"].as_str().unwrap().to_owned() };
        let point = passkey.key.verifying_key().to_encoded_point(false);
        let mut data = auth_data(origin, USER_PRESENT | USER_VERIFIED | HAS_CREDENTIAL, fault);
        data.extend([0; 16]);
        data.extend(16u16.to_be_bytes());
        data.extend(passkey.id);
        // COSE key: EC2, ES256, P-256.
        data.extend([0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21, 0x58, 0x20]);
        data.extend(point.x().unwrap());
        data.extend([0x22, 0x58, 0x20]);
        data.extend(point.y().unwrap());
        let mut attestation = b"\xa3\x63fmt\x64none\x67attStmt\xa0\x68authData\x58".to_vec();
        attestation.push(u8::try_from(data.len()).unwrap());
        attestation.extend(data);
        let credential = json!({
            "id": B64.encode(passkey.id), "rawId": B64.encode(passkey.id), "type": "public-key",
            "response": {
                "attestationObject": B64.encode(attestation),
                "clientDataJSON": B64.encode(client_data("webauthn.create", options, origin, fault)),
                "transports": ["internal"],
            },
            "clientExtensionResults": {},
        });
        (passkey, credential)
    }

    /// Answers `navigator.credentials.get()`.
    pub fn get(&self, options: &Value, origin: &str, fault: Fault) -> Value {
        let client = client_data("webauthn.get", &options["publicKey"], origin, fault);
        let data = auth_data(origin, USER_PRESENT | USER_VERIFIED, fault);
        let mut signed = data.clone();
        signed.extend(Sha256::digest(&client));
        if fault == Fault::BadSignature {
            signed.push(0);
        }
        let signature: Signature = self.key.sign(&signed);
        json!({
            "id": B64.encode(self.id), "rawId": B64.encode(self.id), "type": "public-key",
            "response": {
                "authenticatorData": B64.encode(data), "clientDataJSON": B64.encode(client),
                "signature": B64.encode(signature.to_der()), "userHandle": self.user,
            },
            "clientExtensionResults": {},
        })
    }
}
