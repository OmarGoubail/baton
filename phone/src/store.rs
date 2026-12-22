//! Where the app keeps its pairing: the service URL in a small file, the device token in the
//! Keychain on Apple platforms (a file elsewhere, for desktop development).

use std::path::PathBuf;

const SERVICE: &str = "dev.baton.phone";
const ACCOUNT: &str = "device-token";

fn dir() -> PathBuf {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    if cfg!(any(target_os = "ios", target_os = "macos")) { home.join("Library/Application Support/Baton") } else { home.join(".config/baton-phone") }
}

pub fn url() -> Option<String> {
    std::fs::read_to_string(dir().join("url")).ok().map(|u| u.trim().to_string()).filter(|u| !u.is_empty())
}

pub fn token() -> Option<String> {
    read_token().filter(|t| !t.is_empty())
}

pub fn save(url: &str, token: &str) -> Result<(), String> {
    std::fs::create_dir_all(dir()).map_err(|e| e.to_string())?;
    std::fs::write(dir().join("url"), url).map_err(|e| e.to_string())?;
    write_token(token)
}

pub fn forget() {
    let _ = std::fs::remove_file(dir().join("url"));
    delete_token();
}

#[cfg(any(target_os = "ios", target_os = "macos"))]
fn read_token() -> Option<String> {
    security_framework::passwords::get_generic_password(SERVICE, ACCOUNT).ok().and_then(|b| String::from_utf8(b).ok())
}

#[cfg(any(target_os = "ios", target_os = "macos"))]
fn write_token(token: &str) -> Result<(), String> {
    security_framework::passwords::set_generic_password(SERVICE, ACCOUNT, token.as_bytes()).map_err(|e| format!("Keychain: {e}"))
}

#[cfg(any(target_os = "ios", target_os = "macos"))]
fn delete_token() {
    let _ = security_framework::passwords::delete_generic_password(SERVICE, ACCOUNT);
}

#[cfg(not(any(target_os = "ios", target_os = "macos")))]
fn read_token() -> Option<String> {
    let _ = (SERVICE, ACCOUNT);
    std::fs::read_to_string(dir().join("token")).ok().map(|t| t.trim().to_string())
}

#[cfg(not(any(target_os = "ios", target_os = "macos")))]
fn write_token(token: &str) -> Result<(), String> {
    std::fs::write(dir().join("token"), token).map_err(|e| e.to_string())
}

#[cfg(not(any(target_os = "ios", target_os = "macos")))]
fn delete_token() {
    let _ = std::fs::remove_file(dir().join("token"));
}

/// When this install stops opening, in seconds since 1970: the ExpirationDate of the
/// provisioning profile Xcode put in the app. None in the Simulator, which has no profile.
pub fn build_expires() -> Option<u64> {
    static EXPIRES: std::sync::OnceLock<Option<u64>> = std::sync::OnceLock::new();
    *EXPIRES.get_or_init(|| {
        let raw = std::fs::read(std::env::current_exe().ok()?.parent()?.join("embedded.mobileprovision")).ok()?;
        // The profile is a signed plist; its XML is stored as plain text inside the signature.
        let text = String::from_utf8_lossy(&raw);
        let after = &text[text.find("<key>ExpirationDate</key>")?..];
        let date = &after[after.find("<date>")? + 6..];
        parse_date(date.get(..20)?)
    })
}

/// "2026-12-29T20:51:00Z" to seconds since 1970.
fn parse_date(d: &str) -> Option<u64> {
    let n = |r: std::ops::Range<usize>| d.get(r)?.parse::<i64>().ok();
    let (y, m, day) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let secs = n(11..13)? * 3600 + n(14..16)? * 60 + n(17..19)?;
    // Days from 1970-01-01 to the date (Howard Hinnant's days_from_civil).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * ((m + 9) % 12) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    u64::try_from((era * 146097 + doe - 719468) * 86400 + secs).ok()
}

/// Reads `baton://pair?url=<encoded>&token=<hex>` into (url, token).
pub fn parse_pair(link: &str) -> Option<(String, String)> {
    let q = link.trim().strip_prefix("baton://pair?")?;
    let mut url = None;
    let mut token = None;
    for kv in q.split('&') {
        let (k, v) = kv.split_once('=')?;
        match k {
            "url" => url = Some(decode(v)),
            "token" => token = Some(decode(v)),
            _ => {}
        }
    }
    Some((url?, token?)).filter(|(u, t)| u.starts_with("http") && !t.is_empty())
}

fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && let Ok(x) = u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or(""), 16)
        {
            out.push(x);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    #[test]
    fn reads_a_pairing_link() {
        let link = "baton://pair?url=https%3A%2F%2Fhost.example.ts.net%3A8448&token=ab12";
        assert_eq!(super::parse_pair(link), Some(("https://host.example.ts.net:8448".into(), "ab12".into())));
        assert_eq!(super::parse_pair("baton://pair?url=ftp%3A%2F%2Fx&token=ab"), None);
        assert_eq!(super::parse_pair("baton://pair?url=https%3A%2F%2Fx"), None);
    }
}
