use std::sync::OnceLock;

use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, BlockEncryptMut, KeyInit, KeyIvInit};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use md5::{Digest, Md5};
use num_bigint::BigUint;
use rand::Rng;

use crate::netease::models::NeteaseError;

type Aes128CbcEnc = cbc::Encryptor<aes::Aes128>;
type Aes128EcbEnc = ecb::Encryptor<aes::Aes128>;
type Aes128EcbDec = ecb::Decryptor<aes::Aes128>;

const PRESET_KEY: &[u8; 16] = b"0CoJUm6Qyw8W8jud";
const IV: &[u8; 16] = b"0102030405060708";
const EAPI_KEY: &[u8; 16] = b"e82ckenh8dichen8";
const BASE62: &[u8] = b"abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

const RSA_MODULUS_HEX: &str = "00e0b509f6259df8642dbc35662901477df22677ec152b5ff68ace615bb7b725152b3ab17a876aea8a5aa76d2e417629ec4ee341f56135fccf695280104e0312ecbda92557c93870114af6c9d05c4f7f0c3685b7a46bee255932575cce10b424d813cfe4875d3e82047b97ddef52741d546b8e289dc6935b3ece0462db0a22b8e7";
const RSA_EXPONENT_HEX: &str = "010001";

static RSA_KEY_PARAMS: OnceLock<(BigUint, BigUint)> = OnceLock::new();

fn rsa_params() -> &'static (BigUint, BigUint) {
    RSA_KEY_PARAMS.get_or_init(|| {
        let modulus = BigUint::parse_bytes(RSA_MODULUS_HEX.as_bytes(), 16)
            .unwrap_or_else(|| BigUint::from(1u8));
        let exponent = BigUint::parse_bytes(RSA_EXPONENT_HEX.as_bytes(), 16)
            .unwrap_or_else(|| BigUint::from(65537u32));
        (modulus, exponent)
    })
}

#[derive(Debug, Clone)]
pub struct WeapiPayload {
    pub params: String,
    pub enc_sec_key: String,
}

fn aes_cbc_encrypt_base64(plaintext: &[u8], key: &[u8; 16]) -> Result<String, NeteaseError> {
    let encryptor = Aes128CbcEnc::new(key.into(), IV.into());
    let mut buf = vec![0u8; plaintext.len() + 16];
    buf[..plaintext.len()].copy_from_slice(plaintext);
    encryptor
        .encrypt_padded_mut::<Pkcs7>(&mut buf, plaintext.len())
        .map(|ciphertext| BASE64.encode(ciphertext))
        .map_err(|err| NeteaseError::Parse(format!("AES-128-CBC encryption failed: {err:?}")))
}

fn rsa_encrypt_raw(reversed_secret_key: &[u8]) -> String {
    let (modulus, exponent) = rsa_params();
    let m = BigUint::from_bytes_be(reversed_secret_key);
    let c = m.modpow(exponent, modulus);
    format!("{:0>256}", c.to_str_radix(16))
}

pub fn weapi_encrypt_with_key(
    json_body: &str,
    secret_key: &[u8; 16],
) -> Result<WeapiPayload, NeteaseError> {
    let first = aes_cbc_encrypt_base64(json_body.as_bytes(), PRESET_KEY)?;
    let params = aes_cbc_encrypt_base64(first.as_bytes(), secret_key)?;

    let mut reversed = *secret_key;
    reversed.reverse();
    let enc_sec_key = rsa_encrypt_raw(&reversed);

    Ok(WeapiPayload {
        params,
        enc_sec_key,
    })
}

pub fn weapi_encrypt(json_body: &str) -> Result<WeapiPayload, NeteaseError> {
    let mut rng = rand::thread_rng();
    let mut secret_key = [0u8; 16];
    for byte in &mut secret_key {
        let idx = rng.gen_range(0..BASE62.len());
        *byte = BASE62[idx];
    }
    weapi_encrypt_with_key(json_body, &secret_key)
}

pub fn eapi_encrypt(api_path: &str, json_body: &str) -> Result<String, NeteaseError> {
    let digest_input = format!("nobody{}use{}md5forencrypt", api_path, json_body);
    let mut hasher = Md5::new();
    hasher.update(digest_input.as_bytes());
    let digest = hex::encode(hasher.finalize());

    let message = format!(
        "{}-36cd479b6b5-{}-36cd479b6b5-{}",
        api_path, json_body, digest
    );
    let encryptor = Aes128EcbEnc::new(EAPI_KEY.into());
    let msg_bytes = message.as_bytes();
    let mut buf = vec![0u8; msg_bytes.len() + 16];
    buf[..msg_bytes.len()].copy_from_slice(msg_bytes);
    encryptor
        .encrypt_padded_mut::<Pkcs7>(&mut buf, msg_bytes.len())
        .map(hex::encode_upper)
        .map_err(|err| NeteaseError::Parse(format!("EAPI AES-128-ECB encryption failed: {err:?}")))
}

/// Decrypt an EAPI AES-128-ECB response body (supports both raw binary bytes and hex-encoded ciphertext).
pub fn eapi_decrypt(ciphertext: &[u8]) -> Option<Vec<u8>> {
    if ciphertext.is_empty() {
        return None;
    }

    let try_decrypt_raw = |bytes: &[u8]| -> Option<Vec<u8>> {
        if bytes.is_empty() || bytes.len() % 16 != 0 {
            return None;
        }
        let mut buf = bytes.to_vec();
        let decryptor = Aes128EcbDec::new(EAPI_KEY.into());
        let plain = decryptor.decrypt_padded_mut::<Pkcs7>(&mut buf).ok()?;
        Some(plain.to_vec())
    };

    if let Some(plain) = try_decrypt_raw(ciphertext) {
        return Some(plain);
    }

    let trimmed = std::str::from_utf8(ciphertext).ok()?.trim();
    let decoded = hex::decode(trimmed).ok()?;
    try_decrypt_raw(&decoded)
}

/// Generate a realistic 32-char uppercase hex deviceId for EAPI client headers.
pub fn generate_device_id() -> String {
    let mut bytes = [0u8; 16];
    rand::thread_rng().fill(&mut bytes);
    hex::encode_upper(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn weapi_produces_deterministic_output_for_fixed_key() {
        let key = b"1234567890abcdef";
        let payload = weapi_encrypt_with_key(r#"{"id":123456}"#, key).unwrap();
        assert!(!payload.params.is_empty());
        assert_eq!(payload.enc_sec_key.len(), 256);
        assert!(payload.enc_sec_key.chars().all(|c| c.is_ascii_hexdigit()));

        let payload2 = weapi_encrypt_with_key(r#"{"id":123456}"#, key).unwrap();
        assert_eq!(payload.params, payload2.params);
        assert_eq!(payload.enc_sec_key, payload2.enc_sec_key);
    }

    #[test]
    fn weapi_random_keys_vary_ciphertext() {
        let a = weapi_encrypt(r#"{"csrf_token":""}"#).unwrap();
        let b = weapi_encrypt(r#"{"csrf_token":""}"#).unwrap();
        assert_eq!(a.enc_sec_key.len(), 256);
        assert_eq!(b.enc_sec_key.len(), 256);
        assert_ne!(a.enc_sec_key, b.enc_sec_key);
    }

    #[test]
    fn eapi_produces_uppercase_hex_multiple_of_block_size() {
        let hex_params = eapi_encrypt(
            "/api/song/enhance/player/url/v1",
            r#"{"ids":"[33894312]","level":"lossless","encodeType":"flac"}"#,
        )
        .unwrap();
        assert!(!hex_params.is_empty());
        assert_eq!(hex_params.len() % 32, 0);
        assert!(hex_params
            .chars()
            .all(|c| c.is_ascii_digit() || ('A'..='F').contains(&c)));
    }

    #[test]
    fn eapi_decrypt_roundtrips_binary_and_hex_ciphertext() {
        let sample = br#"{"code":200,"ok":true}"#;
        let encryptor = Aes128EcbEnc::new(EAPI_KEY.into());
        let mut buf = vec![0u8; sample.len() + 16];
        buf[..sample.len()].copy_from_slice(sample);
        let cipher = encryptor
            .encrypt_padded_mut::<Pkcs7>(&mut buf, sample.len())
            .unwrap()
            .to_vec();

        let dec_bin = eapi_decrypt(&cipher).unwrap();
        assert_eq!(dec_bin, sample);

        let hex_cipher = hex::encode_upper(&cipher);
        let dec_hex = eapi_decrypt(hex_cipher.as_bytes()).unwrap();
        assert_eq!(dec_hex, sample);
    }

    #[test]
    fn generates_valid_hex_device_id() {
        let id = generate_device_id();
        assert_eq!(id.len(), 32);
        assert!(id.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
