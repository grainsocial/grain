//! The keys atproto uses, from the `atproto` crate: secp256k1 and P-256, as
//! multikeys and `did:key`s, and the JWTs they sign. What is here is
//! grain's own use of them: the P-256 key it holds for a DPoP proof, a
//! confidential client or a space credential, and the JWTs it signs, low-S
//! as atproto signs.

use anyhow::{Context, Result};
use atproto::jose;
use atproto::keys::{Curve, Keypair};
use serde::Serialize;
use serde_json::Value;

pub use atproto::keys::PublicKey;

/// A P-256 key grain signs with: a DPoP key that OAuth tokens are bound
/// to, a confidential client's key that proves who the client is, or one
/// a space credential is bound to.
pub struct P256Key(Keypair);

impl P256Key {
    pub fn generate() -> P256Key {
        P256Key(Keypair::generate(Curve::P256))
    }

    /// The 32-byte secret scalar, for a session that keeps the key with
    /// the tokens bound to it.
    pub fn to_bytes(&self) -> Vec<u8> {
        self.0.to_bytes().to_vec()
    }

    pub fn from_bytes(bytes: &[u8]) -> Result<P256Key> {
        let key = Keypair::from_bytes(Curve::P256, bytes).context("bad P-256 secret key")?;
        Ok(P256Key(key))
    }

    pub fn public(&self) -> PublicKey {
        self.0.public()
    }

    /// The crate's keypair, for what `atproto` signs with it.
    pub fn keypair(&self) -> &Keypair {
        &self.0
    }

    /// The public key as a JWK, as a DPoP proof carries it.
    pub fn jwk(&self) -> Value {
        jose::jwk(&self.public())
    }

    /// A 64-byte, low-S `r||s` signature over SHA-256 of `message`.
    pub fn sign(&self, message: &[u8]) -> Vec<u8> {
        self.0.sign(message).to_vec()
    }

    /// A compact JWT signed with this key, `alg` ES256.
    pub fn sign_jwt(&self, header: &Value, claims: &impl Serialize) -> String {
        let claims = serde_json::to_value(claims).expect("claims serialize");
        jose::sign(&self.0, header, &claims)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn signatures() {
        let key = P256Key::generate();
        let again = P256Key::from_bytes(&key.to_bytes()).unwrap();
        assert_eq!(again.public(), key.public());
        assert!(P256Key::from_bytes(&[0; 32]).is_err());
        let sig = key.sign(b"hello");
        assert_eq!(sig.len(), 64);
        assert!(key.public().verify(b"hello", &sig));
        assert!(!key.public().verify(b"other", &sig));
        assert_eq!(key.jwk()["crv"], "P-256");
        assert_eq!(key.keypair().public(), key.public());
    }

    #[test]
    fn jwts() {
        let key = P256Key::generate();
        let token = key.sign_jwt(&json!({"typ": "JWT"}), &json!({"iss": "me"}));
        let (header, claims) = jose::verify_low_s(&token, &key.public()).unwrap();
        assert_eq!(header["alg"], "ES256");
        assert_eq!(claims["iss"], "me");
        let other = P256Key::generate();
        assert!(jose::verify_low_s(&token, &other.public()).is_err());

        // The same signature with s flipped high verifies in ECDSA, and is
        // refused, as atproto signs low-S.
        let (signed, sig) = token.rsplit_once('.').unwrap();
        let sig = p256::ecdsa::Signature::from_slice(&jose::unb64(sig).unwrap()).unwrap();
        let high = p256::ecdsa::Signature::from_scalars(sig.r(), -*sig.s()).unwrap();
        let forged = format!("{signed}.{}", jose::b64(high.to_bytes()));
        assert!(jose::verify_low_s(&forged, &key.public()).is_err());
    }
}
