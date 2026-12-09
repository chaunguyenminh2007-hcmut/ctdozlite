//! Outbound URL and IP address SSRF validation policy for external links and Zalo CDNs.

/// Check whether `url` ends with a known non-image document, archive, video, audio, or executable extension.
pub fn is_non_image_attachment_url(url: &str) -> bool {
    let u = url.trim().to_ascii_lowercase();
    let path_part = u.split('?').next().unwrap_or(&u);
    [
        ".doc", ".docx", ".pdf", ".xls", ".xlsx", ".ppt", ".pptx", ".zip", ".rar", ".7z", ".tar",
        ".gz", ".txt", ".csv", ".mp4", ".mov", ".mkv", ".avi", ".webm", ".mp3", ".m4a", ".wav",
        ".exe", ".dmg", ".apk",
    ]
    .iter()
    .any(|ext| path_part.ends_with(ext))
}

/// Check whether `url` is safe to fetch/open for an authoritative photo message (allows `/renewmedia`
/// and extensionless signed Zalo CDN hosts while blocking non-image attachments and unsafe URLs).
pub fn is_authoritative_photo_url(url: &str) -> bool {
    let trimmed = url.trim();
    if trimmed.is_empty() || is_non_image_attachment_url(trimmed) {
        return false;
    }
    trimmed.to_ascii_lowercase().starts_with("local://") || is_safe_external_image_url(trimmed)
}

/// Parse an HTTPS URL without userinfo, backslashes, whitespace, control characters, or empty host labels.
pub fn parse_clean_https_url(url: &str) -> Option<(reqwest::Url, String)> {
    let trimmed = url.trim();
    if trimmed.is_empty()
        || trimmed.contains('\\')
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    let (_, after_scheme) = trimmed.split_once("://")?;
    let raw_authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    if raw_authority.is_empty() || raw_authority.contains('@') {
        return None;
    }
    let parsed = reqwest::Url::parse(trimmed).ok()?;
    if parsed.scheme() != "https" || !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    let host = parsed.host_str()?.to_ascii_lowercase();
    if host.is_empty() || host.split('.').any(str::is_empty) {
        return None;
    }
    Some((parsed, host))
}

/// Check whether `url` points to an HTTPS image asset (Zalo photo CDN or direct image URL, #72).
pub fn is_zalo_photo_cdn_url(url: &str) -> bool {
    let Some((parsed, host)) = parse_clean_https_url(url) else {
        return false;
    };
    let path = parsed.path().to_ascii_lowercase();
    if path.contains("/renewmedia") || is_non_image_attachment_url(&path) {
        return false;
    }
    /* Direct image file extensions on the URL path (including jxl/heic/avif used by Zalo, #118) */
    if [
        ".jpg", ".jpeg", ".png", ".webp", ".gif", ".bmp", ".ico", ".jfif", ".tif", ".tiff",
        ".tga", ".qoi", ".jxl", ".heic", ".heif", ".avif", ".svg",
    ]
    .iter()
    .any(|ext| path.ends_with(ext))
    {
        return true;
    }
    let is_zdn = host == "zdn.vn" || host.ends_with(".zdn.vn");
    let is_zadn = host == "zadn.vn" || host.ends_with(".zadn.vn");
    let is_dlfl = host == "dlfl.vn" || host.ends_with(".dlfl.vn");
    let is_zmdcdn = host == "zmdcdn.me" || host.ends_with(".zmdcdn.me");
    let is_zalo_cdn_root = is_zdn
        || is_zadn
        || is_zmdcdn
        || host == "zalo.me"
        || host.ends_with(".zalo.me")
        || host == "zaloapp.com"
        || host.ends_with(".zaloapp.com");
    is_dlfl
        || (is_zalo_cdn_root
            && (host.contains("photo-stal")
                || host.contains("photo-zmp")
                || host.contains("photo-aka")
                || host.contains("photo-link-talk")
                || host.contains("res-zalo")
                || host.contains("zpsocial")))
        || ((is_zdn || is_zadn)
            && (path.contains("/jpg/")
                || path.contains("/png/")
                || path.contains("/webp/")
                || path.contains("/gif/")
                || path.contains("/gr/")
                || path.contains("/no/")
                || path.contains("/jxl/")
                || host.contains("zpcloud")
                || host.contains("zpg-r")
                || host.contains("zfcloud")
                || host.contains("-zpc.")
                || host.contains("ava-talk")))
}

/// Return `true` only when `ip` is a globally routable public IP address.
pub fn is_public_ip(mut ip: std::net::IpAddr) -> bool {
    if let std::net::IpAddr::V6(v6) = ip {
        if let Some(v4) = v6.to_ipv4_mapped() {
            ip = std::net::IpAddr::V4(v4);
        }
    }
    match ip {
        std::net::IpAddr::V4(v4) => {
            let o = v4.octets();
            !(v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_broadcast()
                || v4.is_multicast()
                || v4.is_documentation()
                || o[0] == 0
                || (o[0] == 100 && (64..=127).contains(&o[1]))
                || (o[0] == 198 && (o[1] == 18 || o[1] == 19))
                || o[0] >= 224)
        }
        std::net::IpAddr::V6(v6) => {
            let segs = v6.segments();
            !(v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || segs[..6] == [0, 0, 0, 0, 0, 0]
                || (segs[0] & 0xfe00) == 0xfc00
                || (segs[0] & 0xffc0) == 0xfe80
                || (segs[0] == 0x2001 && segs[1] == 0x0db8))
        }
    }
}

pub(crate) fn extract_http_host_port(url: &str) -> Option<(String, u16)> {
    let trimmed = url.trim();
    if trimmed.is_empty()
        || trimmed.chars().any(char::is_control)
        || trimmed.chars().any(char::is_whitespace)
        || trimmed.contains('\\')
    {
        return None;
    }
    let (default_port, rest) = trimmed
        .get(..8)
        .filter(|s| s.eq_ignore_ascii_case("https://"))
        .map(|_| (443u16, &trimmed[8..]))
        .or_else(|| {
            trimmed
                .get(..7)
                .filter(|s| s.eq_ignore_ascii_case("http://"))
                .map(|_| (80u16, &trimmed[7..]))
        })?;

    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') || authority.contains('%') {
        return None;
    }

    let parse_port = |port_str: &str| -> Option<u16> {
        if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        port_str.parse::<u16>().ok().filter(|&p| p > 0)
    };

    let (raw_host, port) = if let Some(after_open) = authority.strip_prefix('[') {
        let close = after_open.find(']')?;
        let ipv6_str = &after_open[..close];
        let ip: std::net::Ipv6Addr = ipv6_str.parse().ok()?;
        let suffix = &after_open[close + 1..];
        let port = if suffix.is_empty() {
            default_port
        } else {
            let port_str = suffix.strip_prefix(':')?;
            parse_port(port_str)?
        };
        (ip.to_string(), port)
    } else {
        if authority.contains(['[', ']']) {
            return None;
        }
        let (host_part, port) = if let Some((h, port_str)) = authority.split_once(':') {
            if port_str.contains(':') {
                return None;
            }
            (h, parse_port(port_str)?)
        } else {
            (authority, default_port)
        };
        if host_part.is_empty() {
            return None;
        }
        (host_part.to_ascii_lowercase(), port)
    };

    let parsed = reqwest::Url::parse(trimmed).ok()?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return None;
    }
    let parsed_host = parsed
        .host_str()?
        .trim_start_matches('[')
        .trim_end_matches(']')
        .to_ascii_lowercase();
    if parsed_host.is_empty() || parsed_host.contains('%') {
        return None;
    }
    let parsed_port = parsed.port_or_known_default().filter(|&p| p > 0)?;
    if parsed_port != port {
        return None;
    }
    if raw_host == parsed_host {
        Some((raw_host, port))
    } else if let (Ok(raw_ip), Ok(parsed_ip)) = (
        raw_host.parse::<std::net::IpAddr>(),
        parsed_host.parse::<std::net::IpAddr>(),
    ) {
        if raw_ip == parsed_ip {
            Some((parsed_host, port))
        } else {
            None
        }
    } else if !raw_host.is_ascii() && parsed_host.parse::<std::net::IpAddr>().is_err() {
        Some((parsed_host, port))
    } else {
        None
    }
}

/// Check that a remote URL does not target loopback, private RFC1918, or link-local destinations.
pub fn is_safe_external_image_url(url: &str) -> bool {
    let Some((host, _port)) = extract_http_host_port(url) else {
        return false;
    };
    let check_host = host.trim_end_matches('.');
    if check_host.is_empty()
        || host.ends_with("..")
        || check_host.split('.').any(str::is_empty)
        || matches!(
            check_host,
            "localhost" | "local" | "internal" | "home.arpa"
        )
        || check_host.ends_with(".localhost")
        || check_host.ends_with(".local")
        || check_host.ends_with(".internal")
        || check_host.ends_with(".home.arpa")
    {
        return false;
    }
    if let Ok(ip) = check_host.parse::<std::net::IpAddr>() {
        return is_public_ip(ip);
    }
    let is_numeric_or_hex_ipv4 = check_host.split('.').all(|part| {
        if let Some(hex) = part.strip_prefix("0x").or_else(|| part.strip_prefix("0X")) {
            !hex.is_empty() && hex.bytes().all(|b| b.is_ascii_hexdigit())
        } else {
            !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit())
        }
    });
    !is_numeric_or_hex_ipv4
}

/// Check that a remote HTTP/HTTPS URL does not target loopback, private, or internal destinations.
pub fn is_safe_external_url(url: &str) -> bool {
    is_safe_external_image_url(url)
}

/// True when `url` is an HTTPS URL hosted directly on Zalo's `zadn.vn` CDN.
pub fn is_allowed_zinstant_url(url: &str) -> bool {
    let Some((_, host)) = parse_clean_https_url(url) else {
        return false;
    };
    host == "zadn.vn" || host.ends_with(".zadn.vn")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::IpAddr;

    #[test]
    fn is_public_ip_rejects_reserved_and_private_ranges() {
        for bad in [
            "127.0.0.1",
            "10.0.0.1",
            "172.16.0.1",
            "172.31.255.255",
            "192.168.1.1",
            "169.254.169.254",
            "0.0.0.0",
            "0.1.2.3",
            "100.64.0.1",
            "100.127.255.254",
            "198.18.0.1",
            "198.19.255.254",
            "192.0.2.1",
            "224.0.0.1",
            "240.0.0.1",
            "255.255.255.255",
            "::1",
            "::",
            "::ffff:127.0.0.1",
            "::ffff:10.0.0.1",
            "::ffff:169.254.169.254",
            "::127.0.0.1",
            "fc00::1",
            "fd12:3456::1",
            "fe80::1",
            "2001:db8::1",
            "ff02::1",
        ] {
            let ip: IpAddr = bad.parse().expect("valid test ip");
            assert!(!is_public_ip(ip), "expected non-public for {bad}");
        }

        for good in [
            "1.1.1.1",
            "8.8.8.8",
            "172.32.0.1",
            "100.128.0.1",
            "198.20.0.1",
            "::ffff:8.8.8.8",
            "2606:4700:4700::1111",
        ] {
            let ip: IpAddr = good.parse().expect("valid test ip");
            assert!(is_public_ip(ip), "expected public for {good}");
        }
    }

    #[test]
    fn external_url_validation_rejects_obfuscation_and_allows_public_urls() {
        for bad in [
            "",
            "ftp://example.com/file",
            "file:///etc/passwd",
            "https:///path",
            "https://localhost/api",
            "https://foo.localhost/api",
            "https://LOCALHOST./api",
            "https://printer.local/api",
            "https://metadata.google.internal/computeMetadata/v1/",
            "https://router.home.arpa/",
            "https://127.0.0.1/admin",
            "https://127.0.0.1./admin",
            "https://[::1]:8080/admin",
            "https://[::ffff:127.0.0.1]/admin",
            "https://[::ffff:7f00:1]/admin",
            "https://2130706433/",
            "https://0x7f000001/",
            "https://0177.0.0.1/",
            "https://0x7f.0.0.1/",
            "https://134744072/",
            "https://google.com@127.0.0.1/",
            "https://example.com\\@127.0.0.1/",
            "https://example.com:0/",
            "https://example.com:65536/",
            "https://example.com:abc/",
            "https://example.com:/",
            "https://example.com/a b",
            "https://example.com/a\nb",
            "https://%6c%6f%63%61%6c%68%6f%73%74/",
        ] {
            assert!(!is_safe_external_image_url(bad), "expected reject for {bad}");
            assert!(!is_safe_external_url(bad), "expected reject for {bad}");
        }

        for good in [
            "https://example.com/image.png",
            "http://example.com:8080/path?x=1",
            "https://[2606:4700:4700::1111]:8443/img.png",
            "https://1.1.1.1/cdn.jpg",
            "https://123.example.com/img.png",
            "https://0xdeadbeef.example.com/img.png",
        ] {
            assert!(is_safe_external_image_url(good), "expected accept for {good}");
            assert!(is_safe_external_url(good), "expected accept for {good}");
        }
    }

    #[test]
    fn is_allowed_zinstant_url_blocks_backslash_bypass_and_allows_zadn() {
        for bad in [
            "",
            "http://zinst-stc.zadn.vn/x",
            "https://evil.com\\.zadn.vn/x",
            "https://evil.com\\\\.zadn.vn/x",
            "https://evilzadn.vn/x",
            "https://evil.example/?u=zinst-stc.zadn.vn",
            "https://user@zinst-stc.zadn.vn/x",
            "https://:pass@zinst-stc.zadn.vn/x",
            "https://@zinst-stc.zadn.vn/x",
            "https://zinst-stc.zadn.vn./x",
            "https://foo..zadn.vn/x",
            "https://zinst-stc.zadn.vn/a\\b",
            "https://zinst-stc.zadn.vn/a b",
            "https://zinst-stc.zadn.vn/a\nb",
        ] {
            assert!(!is_allowed_zinstant_url(bad), "expected reject for {bad}");
        }

        for good in [
            "https://zadn.vn/test?data=html",
            "https://zinst-stc.zadn.vn/test?ref=a@b",
            "HTTPS://ZINST-STC.ZADN.VN:8443/test",
        ] {
            assert!(is_allowed_zinstant_url(good), "expected accept for {good}");
        }
    }

    #[test]
    fn is_zalo_photo_cdn_url_checks_https_and_host_only() {
        for bad in [
            "",
            "https://evil.example/?x=dlfl.vn",
            "https://evil.example/?x=photo-stal",
            "https://evil.example/dlfl.vn/asset",
            "https://evil.example/page?img=a.jpg",
            "https://evil.example/page#a.jpg",
            "https://evildlfl.vn/asset",
            "https://photo-stal.evil.example/asset",
            "https://zdn.vn/asset?x=zpcloud",
            "https://evil.com\\.zdn.vn/jpg/1",
            "https://evil.com\\.dlfl.vn/1",
            "http://f42.dlfl.vn/asset",
            "http://example.com/photo.jpg",
            "https://user:pass@f42.dlfl.vn/asset",
            "https://@f42.dlfl.vn/asset",
            "https://f48-zpc.zdn.vn/renewMedia?p=abc123",
            "https://f42.dlfl.vn/report.pdf",
            "local:///tmp/photo.png",
        ] {
            assert!(!is_zalo_photo_cdn_url(bad), "expected reject for {bad}");
        }

        for good in [
            "https://f42.dlfl.vn/abc123",
            "https://dlfl.vn/abc123",
            "https://photo-stal.zdn.vn/abc",
            "https://photo-zmp3.zmdcdn.me/abc",
            "https://photo-aka.zadn.vn/abc",
            "https://photo-link-talk.zadn.vn/abc",
            "https://res-zalo.zadn.vn/abc",
            "https://f63-zpsocial.zadn.vn/abc",
            "https://b-f10-zpcloud.zdn.vn/abc",
            "https://f42-zpg-r.zdn.vn/abc",
            "https://f10-zfcloud.zdn.vn/abc",
            "https://f48-zpc.zdn.vn/thumb_img?p=abc123",
            "https://s120-ava-talk.zadn.vn/abc",
            "https://cdn.zdn.vn/jpg/abc",
            "https://cdn.example.com/photo.webp?sig=1",
        ] {
            assert!(is_zalo_photo_cdn_url(good), "expected accept for {good}");
        }
    }
}
