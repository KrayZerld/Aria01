use tauri::http::StatusCode;

/// Max chunk size for both open-ended and explicit HTTP Range requests (2 MiB).
/// Keeps memory usage bounded when streaming lossless/Hi-Res FLAC.
pub const MAX_OPEN_RANGE_CHUNK: u64 = 2 * 1024 * 1024;

/// Hard upper bound for a non-Range full audio GET response from local cache (32 MiB).
pub const MAX_FULL_AUDIO_GET_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub struct ByteRange {
    pub start: u64,
    pub end: u64,
}

/// Parse an HTTP `Range: bytes=...` header against `file_size`, bounding every response slice
/// to at most `max_chunk` bytes so huge explicit ranges cannot trigger OOM.
pub fn parse_http_range(header_val: &str, file_size: u64, max_chunk: u64) -> Option<ByteRange> {
    if file_size == 0 || max_chunk == 0 {
        return None;
    }
    let spec = header_val.trim().strip_prefix("bytes=")?;
    let first_range = spec.split(',').next()?.trim();
    let (start_str, end_str) = first_range.split_once('-')?;

    if start_str.is_empty() {
        // Suffix range: bytes=-500 (bounded to max_chunk)
        let suffix: u64 = end_str.trim().parse().ok()?;
        if suffix == 0 {
            return None;
        }
        let capped_suffix = std::cmp::min(suffix, max_chunk);
        let start = file_size.saturating_sub(capped_suffix);
        return Some(ByteRange {
            start,
            end: file_size - 1,
        });
    }

    let start: u64 = start_str.trim().parse().ok()?;
    if start >= file_size {
        return None;
    }

    let max_end = std::cmp::min(
        start.saturating_add(max_chunk.saturating_sub(1)),
        file_size - 1,
    );

    let end = if end_str.trim().is_empty() {
        max_end
    } else {
        let parsed_end: u64 = end_str.trim().parse().ok()?;
        if parsed_end < start {
            return None;
        }
        std::cmp::min(parsed_end, max_end)
    };

    Some(ByteRange { start, end })
}

/// Reconciles status & Content-Range when an oversized upstream body had to be truncated to prevent OOM.
/// Returns `Some((status, content_range))` if a valid partial response can be formed, or `None` if inconsistent.
pub fn reconcile_truncated_response(
    upstream_status: StatusCode,
    upstream_content_range: Option<&str>,
    upstream_content_length: Option<u64>,
    truncated_len: usize,
) -> Option<(StatusCode, String)> {
    if truncated_len == 0 {
        return None;
    }
    let body_len = truncated_len as u64;

    if let Some(cr) = upstream_content_range {
        let spec = cr.trim().strip_prefix("bytes ")?;
        let (range_part, total_part) = spec.split_once('/')?;
        let (start_str, _) = range_part.split_once('-')?;
        let start: u64 = start_str.trim().parse().ok()?;
        let new_end = start.checked_add(body_len - 1)?;
        return Some((
            StatusCode::PARTIAL_CONTENT,
            format!("bytes {}-{}/{}", start, new_end, total_part.trim()),
        ));
    }

    if upstream_status == StatusCode::OK {
        if let Some(total) = upstream_content_length {
            if body_len < total {
                return Some((
                    StatusCode::PARTIAL_CONTENT,
                    format!("bytes 0-{}/{}", body_len - 1, total),
                ));
            }
        }
    }

    None
}

pub fn normalize_outbound_range(range_header: Option<&str>) -> Option<String> {
    let Some(raw) = range_header else {
        return Some(format!("bytes=0-{}", MAX_OPEN_RANGE_CHUNK - 1));
    };
    let spec = match raw.trim().strip_prefix("bytes=") {
        Some(s) => s,
        None => return Some(format!("bytes=0-{}", MAX_OPEN_RANGE_CHUNK - 1)),
    };
    let first = spec.split(',').next().unwrap_or("").trim();
    let (start_str, end_str) = match first.split_once('-') {
        Some(pair) => pair,
        None => return Some(format!("bytes=0-{}", MAX_OPEN_RANGE_CHUNK - 1)),
    };

    if start_str.trim().is_empty() {
        if let Ok(suffix) = end_str.trim().parse::<u64>() {
            if suffix > 0 {
                let capped = std::cmp::min(suffix, MAX_OPEN_RANGE_CHUNK);
                return Some(format!("bytes=-{}", capped));
            }
        }
        return Some(format!("bytes=0-{}", MAX_OPEN_RANGE_CHUNK - 1));
    }

    if let Ok(start) = start_str.trim().parse::<u64>() {
        let max_end = start.saturating_add(MAX_OPEN_RANGE_CHUNK - 1);
        if end_str.trim().is_empty() {
            return Some(format!("bytes={}-{}", start, max_end));
        }
        if let Ok(end) = end_str.trim().parse::<u64>() {
            let capped_end = std::cmp::min(end, max_end);
            if capped_end >= start {
                return Some(format!("bytes={}-{}", start, capped_end));
            }
        }
    }
    Some(format!("bytes=0-{}", MAX_OPEN_RANGE_CHUNK - 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_open_ended_range_with_chunk_cap() {
        let range = parse_http_range("bytes=0-", 10_000_000, 1_048_576).unwrap();
        assert_eq!(
            range,
            ByteRange {
                start: 0,
                end: 1_048_575
            }
        );
    }

    #[test]
    fn caps_huge_explicit_closed_range_to_prevent_oom() {
        let range = parse_http_range("bytes=0-99999999", 50_000_000, 1_048_576).unwrap();
        assert_eq!(
            range,
            ByteRange {
                start: 0,
                end: 1_048_575
            }
        );
    }

    #[test]
    fn parses_explicit_and_suffix_ranges() {
        let explicit = parse_http_range("bytes=500-999", 5000, 1024).unwrap();
        assert_eq!(
            explicit,
            ByteRange {
                start: 500,
                end: 999
            }
        );

        let suffix = parse_http_range("bytes=-200", 5000, 1024).unwrap();
        assert_eq!(
            suffix,
            ByteRange {
                start: 4800,
                end: 4999
            }
        );
    }

    #[test]
    fn rejects_out_of_bounds_range() {
        assert!(parse_http_range("bytes=5000-", 5000, 1024).is_none());
        assert!(parse_http_range("bytes=600-500", 5000, 1024).is_none());
    }

    #[test]
    fn normalizes_suffix_and_malformed_outbound_ranges_with_cap() {
        assert_eq!(
            normalize_outbound_range(Some("bytes=-50000000")).as_deref(),
            Some("bytes=-2097152")
        );
        assert_eq!(
            normalize_outbound_range(Some("bytes=-4096")).as_deref(),
            Some("bytes=-4096")
        );
        assert_eq!(
            normalize_outbound_range(Some("bytes=-0")).as_deref(),
            Some("bytes=0-2097151")
        );
        assert_eq!(
            normalize_outbound_range(Some("bytes=100-50")).as_deref(),
            Some("bytes=0-2097151")
        );
    }

    #[test]
    fn reconciles_truncated_upstream_headers_accurately() {
        let fixed_200 =
            reconcile_truncated_response(StatusCode::OK, None, Some(10_000_000), 4_194_304)
                .unwrap();
        assert_eq!(fixed_200.0, StatusCode::PARTIAL_CONTENT);
        assert_eq!(fixed_200.1, "bytes 0-4194303/10000000");

        let fixed_206 = reconcile_truncated_response(
            StatusCode::PARTIAL_CONTENT,
            Some("bytes 1000-9999999/10000000"),
            None,
            2048,
        )
        .unwrap();
        assert_eq!(fixed_206.0, StatusCode::PARTIAL_CONTENT);
        assert_eq!(fixed_206.1, "bytes 1000-3047/10000000");

        assert!(reconcile_truncated_response(StatusCode::OK, None, None, 1024).is_none());
    }
}
