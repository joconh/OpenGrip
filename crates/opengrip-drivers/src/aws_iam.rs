//! Pure-Rust AWS SigV4 RDS IAM Authentication Token Generator (zero external crypto crates).

/// Pure-Rust SHA-256 implementation (FIPS 180-4).
pub fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[4 * i],
                chunk[4 * i + 1],
                chunk[4 * i + 2],
                chunk[4 * i + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[4 * i..4 * i + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}

/// Pure-Rust HMAC-SHA256 (RFC 2104).
pub fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    let mut k = [0u8; 64];
    if key.len() > 64 {
        let digest = sha256(key);
        k[..32].copy_from_slice(&digest);
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= k[i];
        opad[i] ^= k[i];
    }
    let mut inner = Vec::with_capacity(64 + msg.len());
    inner.extend_from_slice(&ipad);
    inner.extend_from_slice(msg);
    let inner_hash = sha256(&inner);

    let mut outer = Vec::with_capacity(64 + 32);
    outer.extend_from_slice(&opad);
    outer.extend_from_slice(&inner_hash);
    sha256(&outer)
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn uri_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Generate an AWS RDS IAM authentication token (SigV4 presigned URL, 15-minute expiry).
#[allow(clippy::too_many_arguments)]
pub fn generate_rds_iam_auth_token(
    host: &str,
    port: u16,
    region: &str,
    db_user: &str,
    access_key: &str,
    secret_key: &str,
    session_token: Option<&str>,
    amz_date: &str, // e.g. "20261206T180000Z"
) -> String {
    let date_stamp = &amz_date[..8.min(amz_date.len())];
    let credential_scope = format!("{date_stamp}/{region}/rds-db/aws4_request");
    let credential = format!("{access_key}/{credential_scope}");

    let mut params = vec![
        ("Action".to_string(), "connect".to_string()),
        ("DBUser".to_string(), db_user.to_string()),
        (
            "X-Amz-Algorithm".to_string(),
            "AWS4-HMAC-SHA256".to_string(),
        ),
        ("X-Amz-Credential".to_string(), credential),
        ("X-Amz-Date".to_string(), amz_date.to_string()),
        ("X-Amz-Expires".to_string(), "900".to_string()),
        ("X-Amz-SignedHeaders".to_string(), "host".to_string()),
    ];
    if let Some(tok) = session_token.filter(|t| !t.is_empty()) {
        params.push(("X-Amz-Security-Token".to_string(), tok.to_string()));
    }
    params.sort_by(|a, b| a.0.cmp(&b.0));

    let canonical_qs = params
        .iter()
        .map(|(k, v)| format!("{}={}", uri_encode(k), uri_encode(v)))
        .collect::<Vec<_>>()
        .join("&");

    let host_header = format!("{host}:{port}");
    let payload_hash = hex_lower(&sha256(b""));
    let canonical_request =
        format!("GET\n/\n{canonical_qs}\nhost:{host_header}\n\nhost\n{payload_hash}");
    let string_to_sign = format!(
        "AWS4-HMAC-SHA256\n{amz_date}\n{credential_scope}\n{}",
        hex_lower(&sha256(canonical_request.as_bytes()))
    );

    let k_date = hmac_sha256(
        format!("AWS4{secret_key}").as_bytes(),
        date_stamp.as_bytes(),
    );
    let k_region = hmac_sha256(&k_date, region.as_bytes());
    let k_service = hmac_sha256(&k_region, b"rds-db");
    let k_signing = hmac_sha256(&k_service, b"aws4_request");
    let signature = hex_lower(&hmac_sha256(&k_signing, string_to_sign.as_bytes()));

    format!("{host_header}/?{canonical_qs}&X-Amz-Signature={signature}")
}

/// Resolve AWS credentials from environment variables (`AWS_ACCESS_KEY_ID`, `AWS_SECRET_ACCESS_KEY`,
/// `AWS_SESSION_TOKEN`) or `~/.aws/credentials` (`[default]` or `$AWS_PROFILE`).
pub fn load_aws_credentials_from_env_or_file() -> Option<(String, String, Option<String>)> {
    if let (Ok(ak), Ok(sk)) = (
        std::env::var("AWS_ACCESS_KEY_ID"),
        std::env::var("AWS_SECRET_ACCESS_KEY"),
    ) {
        if !ak.trim().is_empty() && !sk.trim().is_empty() {
            let st = std::env::var("AWS_SESSION_TOKEN")
                .ok()
                .filter(|s| !s.trim().is_empty());
            return Some((ak.trim().to_string(), sk.trim().to_string(), st));
        }
    }
    let home = std::env::var("HOME").ok()?;
    let creds_path = std::path::PathBuf::from(home)
        .join(".aws")
        .join("credentials");
    let content = std::fs::read_to_string(creds_path).ok()?;
    let profile = std::env::var("AWS_PROFILE")
        .ok()
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| "default".to_string());
    let target_header = format!("[{profile}]");

    let mut in_section = false;
    let mut ak = None;
    let mut sk = None;
    let mut st = None;
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_section = line == target_header;
            continue;
        }
        if !in_section {
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim();
            let val = v.trim().to_string();
            match key {
                "aws_access_key_id" => ak = Some(val),
                "aws_secret_access_key" => sk = Some(val),
                "aws_session_token" => st = Some(val),
                _ => {}
            }
        }
    }
    Some((ak?, sk?, st))
}

/// Generate a live 15-minute AWS RDS IAM auth token using current UTC time and credentials from
/// environment variables or `~/.aws/credentials`.
pub fn generate_rds_iam_auth_token_now(
    host: &str,
    port: u16,
    region: &str,
    db_user: &str,
    explicit_access_key: Option<&str>,
    explicit_secret_key: Option<&str>,
    explicit_session_token: Option<&str>,
) -> Result<String, String> {
    let (ak, sk, st) = match (
        explicit_access_key.filter(|s| !s.trim().is_empty()),
        explicit_secret_key.filter(|s| !s.trim().is_empty()),
    ) {
        (Some(a), Some(s)) => (
            a.trim().to_string(),
            s.trim().to_string(),
            explicit_session_token
                .filter(|t| !t.trim().is_empty())
                .map(|t| t.trim().to_string()),
        ),
        _ => load_aws_credentials_from_env_or_file().ok_or_else(|| {
            "AWS credentials not found. Enter Access Key & Secret Key, set AWS_ACCESS_KEY_ID / AWS_SECRET_ACCESS_KEY, or configure ~/.aws/credentials.".to_string()
        })?,
    };
    let amz_date = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
    Ok(generate_rds_iam_auth_token(
        host,
        port,
        region,
        db_user,
        &ak,
        &sk,
        st.as_deref(),
        &amz_date,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_and_rds_iam_sigv4_token_match_rfc() {
        // FIPS 180-4 test vector for "abc"
        assert_eq!(
            hex_lower(&sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        let token = generate_rds_iam_auth_token(
            "mydb.abc123.us-east-1.rds.amazonaws.com",
            5432,
            "us-east-1",
            "iam_user",
            "AKIAEXAMPLE",
            "secret-key",
            None,
            "20261206T180000Z",
        );
        assert!(token.starts_with("mydb.abc123.us-east-1.rds.amazonaws.com:5432/?Action=connect"));
        assert!(token.contains("DBUser=iam_user"));
        assert!(token.contains("X-Amz-Algorithm=AWS4-HMAC-SHA256"));
        assert!(token.contains("X-Amz-Signature="));
    }
}
