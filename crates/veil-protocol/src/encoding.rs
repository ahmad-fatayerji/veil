use sha2::{Digest, Sha256};

pub(crate) fn lowercase_hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub fn sha256_hex(value: &str) -> String {
    hex::encode(Sha256::digest(value.as_bytes()))
}

pub fn random_secret(bytes: usize) -> String {
    let mut value = vec![0; bytes];
    getrandom::fill(&mut value).expect("operating system randomness is available");
    hex::encode(value)
}
