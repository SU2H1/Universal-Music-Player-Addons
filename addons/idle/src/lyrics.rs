//! The song's synced lyrics (LRC text), a line at a time.

/// The lines with the second each begins at, in order.
pub fn read(lrc: &str) -> Vec<(f64, String)> {
    let mut lines = vec![];
    let mut offset = 0.0;
    for line in lrc.lines() {
        let mut rest = line.trim_start_matches('\u{feff}').trim();
        let mut starts = vec![];
        while let Some((tag, after)) = rest.strip_prefix('[').and_then(|r| r.split_once(']')) {
            match (second(tag), tag.split_once(':')) {
                (Some(s), _) => starts.push(s),
                (None, Some((name, value))) if name.trim().eq_ignore_ascii_case("offset") => offset = value.trim().parse().unwrap_or(0.0) / 1000.0,
                (None, _) if starts.is_empty() => {}
                _ => break,
            }
            rest = after.trim_start();
        }
        let words = without_word_times(rest);
        lines.extend(starts.into_iter().map(|s| (s, words.clone())));
    }
    // (a positive offset shows the lyrics sooner)
    lines.iter_mut().for_each(|l| l.0 = (l.0 - offset).max(0.0));
    lines.sort_by(|a, b| a.0.total_cmp(&b.0));
    lines
}

/// `mm:ss`, `mm:ss.xx` or `mm:ss:xx`.
fn second(tag: &str) -> Option<f64> {
    let (m, s) = tag.trim().split_once(':')?;
    let s = s.replacen(':', ".", 1);
    let whole = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit() || b == b'.');
    (whole(m) && whole(&s)).then(|| Some(m.parse::<f64>().ok()? * 60.0 + s.parse::<f64>().ok()?))?
}

/// The words without the times some files put before each of them (`<00:12.30>`).
fn without_word_times(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some((before, tail)) = rest.split_once('<') {
        out.push_str(before);
        match tail.split_once('>') {
            Some((tag, after)) if second(tag).is_some() => rest = after,
            _ => {
                out.push('<');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The line sung at `at`, the one after it and the seconds until that begins.
pub fn now(lines: &[(f64, String)], at: f64) -> (&str, &str, Option<f64>) {
    let next = lines.partition_point(|l| l.0 <= at);
    let words = |i: usize| lines.get(i).map_or("", |l| l.1.as_str());
    let current = if next == 0 { "" } else { words(next - 1) };
    (current, words(next), lines.get(next).map(|l| l.0 - at))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_line_sung_now_and_the_next() {
        let l = read("\u{feff}[ar:Someone]\n[offset:+500]\n[00:10.50][01:00.00]Both times\n[00:20:50] <00:20.50>One <00:21.00>by one\n[00:30.00]\nno time\n[00:40.00]a <3 b [live]");
        assert_eq!(l.iter().map(|l| l.0).collect::<Vec<_>>(), [10.0, 20.0, 29.5, 39.5, 59.5]);
        assert_eq!(now(&l, 0.0), ("", "Both times", Some(10.0)));
        assert_eq!(now(&l, 20.0), ("One by one", "", Some(9.5)));
        assert_eq!(now(&l, 45.0), ("a <3 b [live]", "Both times", Some(14.5)));
        assert_eq!(now(&l, 99.0), ("Both times", "", None));
        assert!(read("[au: instrumental]").is_empty());
    }
}
