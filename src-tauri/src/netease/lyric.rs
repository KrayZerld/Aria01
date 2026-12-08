use crate::netease::models::LyricLine;

/// Parse standard LRC text into sorted original-only lyric lines.
/// Supports multiple timestamps per line (e.g. `[00:12.34][01:23.45]Line text`)
/// and both 2-digit centiseconds and 3-digit milliseconds.
pub fn parse_lrc(raw: &str) -> Vec<LyricLine> {
    let mut lines = Vec::new();

    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }

        let mut rest = trimmed;
        let mut timestamps = Vec::new();

        while rest.starts_with('[') {
            if let Some(close_idx) = rest.find(']') {
                let tag = &rest[1..close_idx];
                if let Some(ms) = parse_timestamp(tag) {
                    timestamps.push(ms);
                    rest = &rest[close_idx + 1..];
                    continue;
                }
            }
            break;
        }

        if timestamps.is_empty() {
            continue;
        }

        let text = rest.trim();
        if text.is_empty() {
            continue;
        }

        for time_ms in timestamps {
            lines.push(LyricLine {
                time_ms,
                text: text.to_string(),
            });
        }
    }

    lines.sort_by_key(|l| l.time_ms);
    lines
}

fn parse_timestamp(tag: &str) -> Option<u64> {
    let (min_str, sec_part) = tag.split_once(':')?;
    let minutes: u64 = min_str.trim().parse().ok()?;

    let (sec_str, frac_str) = match sec_part
        .split_once('.')
        .or_else(|| sec_part.split_once(':'))
    {
        Some((s, f)) => (s, Some(f)),
        None => (sec_part, None),
    };

    let seconds: u64 = sec_str.trim().parse().ok()?;
    let millis: u64 = match frac_str {
        None => 0,
        Some(f) => {
            let digits: String = f.chars().take_while(|c| c.is_ascii_digit()).collect();
            match digits.len() {
                0 => 0,
                1 => digits.parse::<u64>().ok()?.checked_mul(100)?,
                2 => digits.parse::<u64>().ok()?.checked_mul(10)?,
                _ => digits.get(..3)?.parse::<u64>().ok()?,
            }
        }
    };

    minutes
        .checked_mul(60_000)?
        .checked_add(seconds.checked_mul(1_000)?)?
        .checked_add(millis)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_multi_timestamp_and_sorts() {
        let sample = r#"
[ti:Test Song]
[ar:Aria]
[00:10.50][01:02.125] Chorus line
[00:03.2] Opening line
[00:05.00]
"#;
        let parsed = parse_lrc(sample);
        assert_eq!(parsed.len(), 3);
        assert_eq!(
            parsed[0],
            LyricLine {
                time_ms: 3_200,
                text: "Opening line".into()
            }
        );
        assert_eq!(
            parsed[1],
            LyricLine {
                time_ms: 10_500,
                text: "Chorus line".into()
            }
        );
        assert_eq!(
            parsed[2],
            LyricLine {
                time_ms: 62_125,
                text: "Chorus line".into()
            }
        );
    }

    #[test]
    fn skips_overflowing_timestamps_without_panicking() {
        let sample = "[999999999999999:99.999] Overflow line\n[00:01.00] Valid line";
        let parsed = parse_lrc(sample);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].text, "Valid line");
        assert_eq!(parsed[0].time_ms, 1_000);
    }
}
