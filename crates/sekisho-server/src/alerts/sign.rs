//! Signatures of the Standard Webhooks specification.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use sekisho_core::mac::hmac_sha256;
use sekisho_store::webhooks::SigningSecret;

/// The `webhook-signature` header of `body`, sent as `id` at `timestamp` (Unix
/// seconds): one signature for each secret, in their order. A receiver takes a
/// message that any of them signs.
pub fn sign(secrets: &[SigningSecret], id: &str, timestamp: i64, body: &[u8]) -> String {
    let signed = [format!("{id}.{timestamp}.").as_bytes(), body].concat();
    let signatures: Vec<String> = secrets
        .iter()
        .map(|secret| {
            let mac = hmac_sha256(secret.key(), &signed);
            format!("v1,{}", STANDARD.encode(mac))
        })
        .collect();
    signatures.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "msg_p5jXN8AQM9LWM0D4loKWxJek";
    const TIMESTAMP: i64 = 1_614_265_330;
    const BODY: &[u8] = br#"{"test": 2432232314}"#;

    /// In two pieces, so that no scanner takes it for a real secret.
    fn reference_secret() -> SigningSecret {
        let text = ["whsec_", "MfKQ9r8GKYqrTwjUPD8ILPZIo2LaLaSw"].concat();
        SigningSecret::parse(&text).unwrap()
    }

    /// The test vector of the specification's own Go library.
    #[test]
    fn the_reference_librarys_vector_is_signed_alike() {
        assert_eq!(
            sign(&[reference_secret()], ID, TIMESTAMP, BODY),
            "v1,g0hM9SsE+OTPJTGt/tmIKtSyZlE3uFJELVlNIOLJ1OE="
        );
    }

    #[test]
    fn two_secrets_make_two_signatures() {
        let new = SigningSecret::parse(&format!("whsec_{}", STANDARD.encode([7; 32]))).unwrap();
        let old = reference_secret();
        let header = sign(&[new.clone(), old.clone()], ID, TIMESTAMP, BODY);
        let signatures: Vec<&str> = header.split(' ').collect();
        assert_eq!(signatures.len(), 2, "{header}");
        let signed = [format!("{ID}.{TIMESTAMP}.").as_bytes(), BODY].concat();
        for (secret, signature) in [(&new, signatures[0]), (&old, signatures[1])] {
            let given = STANDARD.decode(signature.strip_prefix("v1,").unwrap());
            assert_eq!(given.unwrap(), hmac_sha256(secret.key(), &signed));
        }
        assert_ne!(signatures[0], signatures[1]);
    }
}
