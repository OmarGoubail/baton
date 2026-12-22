//! Device tokens. Each phone, Mac or other client gets its own random token, so one can be
//! revoked without the others. They live in `<home>/devices.json`, readable only by the service.

use std::path::PathBuf;

use serde_json::{Value, json};

fn path() -> PathBuf {
    baton_core::home().join("devices.json")
}

/// Every device as (name, token, created).
pub fn load() -> Vec<(String, String, u64)> {
    let v: Value = std::fs::read_to_string(path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    v.as_array()
        .into_iter()
        .flatten()
        .filter_map(|d| Some((d["name"].as_str()?.to_string(), d["token"].as_str()?.to_string(), d["created"].as_u64().unwrap_or(0))))
        .collect()
}

fn save(all: &[(String, String, u64)]) -> Result<(), String> {
    let v: Vec<Value> = all.iter().map(|(n, t, c)| json!({ "name": n, "token": t, "created": c })).collect();
    let _ = std::fs::create_dir_all(baton_core::home());
    let tmp = path().with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(&v).unwrap_or_default()).map_err(|e| e.to_string())?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600)).map_err(|e| e.to_string())?;
    }
    std::fs::rename(&tmp, path()).map_err(|e| e.to_string())
}

/// 32 random bytes as hex, from the kernel.
fn random_token() -> Result<String, String> {
    use std::io::Read;
    let mut b = [0u8; 32];
    std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).map_err(|e| format!("urandom: {e}"))?;
    Ok(b.iter().map(|x| format!("{x:02x}")).collect())
}

/// Adds a device, or gives an existing one a new token. Returns the token.
pub fn add(name: &str) -> Result<String, String> {
    let token = random_token()?;
    let mut all: Vec<_> = load().into_iter().filter(|d| d.0 != name).collect();
    all.push((name.to_string(), token.clone(), baton_core::db::now()));
    save(&all)?;
    Ok(token)
}

pub fn remove(name: &str) -> Result<bool, String> {
    let all = load();
    let kept: Vec<_> = all.iter().filter(|d| d.0 != name).cloned().collect();
    save(&kept)?;
    Ok(kept.len() != all.len())
}

/// The device a bearer token belongs to. Compares every token in full, in constant time.
pub fn check(header: &str) -> Option<String> {
    let given = header.strip_prefix("Bearer ")?.trim().as_bytes();
    let mut found = None;
    for (name, token, _) in load() {
        let t = token.as_bytes();
        let mut diff = u8::from(t.len() != given.len());
        for (i, b) in t.iter().enumerate() {
            diff |= b ^ given.get(i).copied().unwrap_or(0);
        }
        if diff == 0 && !t.is_empty() {
            found = Some(name);
        }
    }
    found
}
