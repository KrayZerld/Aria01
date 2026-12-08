/// Domain suffixes allowed for cover image proxying (prevents arbitrary SSRF).
const ALLOWED_COVER_HOST_SUFFIXES: &[&str] =
    &[".music.126.net", ".126.net", ".163.com", ".nosdn.127.net"];

/// Validates that a cover URL uses HTTP(S) and points strictly to a whitelisted Netease CDN host.
pub fn is_allowed_cover_host(host: &str) -> bool {
    let lower = host.trim_end_matches('.').to_ascii_lowercase();
    if lower.is_empty() || lower == "localhost" {
        return false;
    }
    ALLOWED_COVER_HOST_SUFFIXES
        .iter()
        .any(|suffix| lower.ends_with(suffix))
}

pub fn validate_cover_url(raw: &str) -> Result<reqwest::Url, &'static str> {
    let parsed = reqwest::Url::parse(raw).map_err(|_| "Invalid cover URL")?;
    let scheme = parsed.scheme();
    if scheme != "https" && scheme != "http" {
        return Err("Unsupported cover URL scheme");
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Credentials in cover URL are not allowed");
    }
    if !matches!(parsed.port(), None | Some(80) | Some(443)) {
        return Err("Non-standard port in cover URL is forbidden");
    }
    match parsed.host_str() {
        Some(host) => {
            // Reject raw IPv4/IPv6 addresses explicitly
            if host.parse::<std::net::IpAddr>().is_ok() || host.starts_with('[') {
                return Err("IP address cover URLs are forbidden");
            }
            if !is_allowed_cover_host(host) {
                return Err("Cover host is not in allowlist");
            }
        }
        None => return Err("Cover URL missing host"),
    }
    Ok(parsed)
}

/// Validates that an audio stream URL is safe to fetch (prevents SSRF against localhost/LAN/raw IPs
/// and non-standard ports while remaining compatible with regional/ISP music CDN redirects).
pub fn validate_audio_url(raw: &str) -> Result<reqwest::Url, &'static str> {
    let parsed = reqwest::Url::parse(raw).map_err(|_| "Invalid audio URL")?;
    let scheme = parsed.scheme();
    if scheme != "https" && scheme != "http" {
        return Err("Unsupported audio URL scheme");
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Credentials in audio URL are not allowed");
    }
    if !matches!(parsed.port(), None | Some(80) | Some(443)) {
        return Err("Non-standard port in audio URL is forbidden");
    }
    match parsed.host_str() {
        Some(host) => {
            let lower = host.trim_end_matches('.').to_ascii_lowercase();
            if lower.is_empty()
                || lower == "localhost"
                || lower.ends_with(".localhost")
                || lower.ends_with(".local")
                || lower.ends_with(".internal")
                || lower.ends_with(".arpa")
                || !lower.contains('.')
            {
                return Err("Internal or invalid audio host is forbidden");
            }
            if lower.parse::<std::net::IpAddr>().is_ok() || lower.starts_with('[') {
                return Err("IP address audio URLs are forbidden");
            }
        }
        None => return Err("Audio URL missing host"),
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_cover_url_against_ssrf_and_allows_netease_cdn() {
        assert!(validate_cover_url("https://p1.music.126.net/abc/123.jpg?param=400y400").is_ok());
        assert!(validate_cover_url("https://p2.music.126.net/xyz.png").is_ok());
        assert!(validate_cover_url("http://p2.music.126.net:80/xyz.png").is_ok());
        assert!(validate_cover_url("https://p2.music.126.net:443/xyz.png").is_ok());

        // Reject SSRF targets and non-standard ports
        assert!(validate_cover_url("http://127.0.0.1:1420/").is_err());
        assert!(validate_cover_url("http://localhost:8080/secret").is_err());
        assert!(validate_cover_url("http://169.254.169.254/latest/meta-data/").is_err());
        assert!(validate_cover_url("https://evil.example.com/music.126.net.jpg").is_err());
        assert!(validate_cover_url("https://p1.music.126.net:8443/xyz.png").is_err());
        assert!(validate_cover_url("http://p1.music.126.net:8080/xyz.png").is_err());
        assert!(validate_cover_url("file:///C:/Windows/win.ini").is_err());
    }

    #[test]
    fn validates_audio_url_against_ssrf_and_allows_cdn_hosts() {
        assert!(validate_audio_url("https://m801.music.126.net/abc/track.flac").is_ok());
        assert!(validate_audio_url("https://cdn.example-isp.com/audio/stream.mp3").is_ok());
        assert!(validate_audio_url("http://m7.music.126.net:80/track.mp3").is_ok());

        // Reject SSRF, raw IPs, local domains, credentials, and non-standard ports
        assert!(validate_audio_url("http://127.0.0.1/track.mp3").is_err());
        assert!(validate_audio_url("http://169.254.169.254/latest/meta-data/").is_err());
        assert!(validate_audio_url("http://[::1]/track.mp3").is_err());
        assert!(validate_audio_url("http://localhost/track.mp3").is_err());
        assert!(validate_audio_url("https://router.local/track.mp3").is_err());
        assert!(validate_audio_url("https://intranet/track.mp3").is_err());
        assert!(validate_audio_url("https://user:pass@m8.music.126.net/track.mp3").is_err());
        assert!(validate_audio_url("https://m8.music.126.net:8443/track.mp3").is_err());
        assert!(validate_audio_url("file:///C:/Windows/win.ini").is_err());
    }
}
