/// Masks non-prose spans (fenced code blocks, inline code, HTML comments,
/// HTML skipped elements `<code>`, `<pre>`, `<script>`, `<style>`, `<blockquote>`,
/// `<q>`, `<kbd>`, `<samp>`, raw HTML tags, markdown blockquotes, and markdown
/// link targets) by replacing their bytes with ASCII spaces while preserving `\n`.
///
/// The resulting string has the exact same byte length as the input, so any byte
/// range matched on an unmasked prose span maps 1:1 to byte offsets in `input`.
pub fn mask_non_prose(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = bytes.to_vec();
    let len = bytes.len();

    // Pass 1: Line-oriented markdown constructs (fenced code blocks & blockquotes).
    let mut in_fence: Option<(u8, usize)> = None;
    let mut line_start = 0;
    while line_start < len {
        let mut line_end = line_start;
        while line_end < len && bytes[line_end] != b'\n' {
            line_end += 1;
        }
        let line = &bytes[line_start..line_end];

        if let Some((fence_char, fence_len)) = in_fence {
            blank_range(&mut out, line_start, line_end);
            if is_closing_fence(line, fence_char, fence_len) {
                in_fence = None;
            }
        } else if let Some((fence_char, fence_len)) = detect_opening_fence(line) {
            blank_range(&mut out, line_start, line_end);
            in_fence = Some((fence_char, fence_len));
        } else if is_markdown_blockquote(line) {
            blank_range(&mut out, line_start, line_end);
        }

        line_start = if line_end < len { line_end + 1 } else { len };
    }

    // Pass 2: Inline/HTML constructs on remaining unmasked bytes.
    let mut i = 0;
    while i < len {
        // Skip already-masked bytes.
        if out[i] == b' ' && bytes[i] != b' ' {
            i += 1;
            continue;
        }

        // Inline code spans: one or more backticks.
        if bytes[i] == b'`' {
            let tick_start = i;
            let mut tick_count = 0;
            while i < len && bytes[i] == b'`' {
                tick_count += 1;
                i += 1;
            }
            if let Some(close_end) = find_closing_backticks(bytes, i, tick_count) {
                blank_range(&mut out, tick_start, close_end);
                i = close_end;
                continue;
            }
            continue;
        }

        // Markdown link targets: `](...)` — mask from `(` to matching `)` so URLs
        // and link destinations are not flagged as prose parens, spelling, or raw IDs.
        if bytes[i] == b']' && i + 1 < len && bytes[i + 1] == b'(' {
            if let Some(close_paren) = find_link_target_end(bytes, i + 1) {
                blank_range(&mut out, i + 1, close_paren + 1);
                i = close_paren + 1;
                continue;
            }
        }

        // HTML comments and tags.
        if bytes[i] == b'<' {
            // HTML comment <!-- ... -->
            if i + 4 <= len && &bytes[i..i + 4] == b"<!--" {
                let end = find_bytes(bytes, i + 4, b"-->")
                    .map(|p| p + 3)
                    .unwrap_or(len);
                blank_range(&mut out, i, end);
                i = end;
                continue;
            }

            // Skipped HTML elements: <tag ...>...</tag>
            if let Some((tag_name, open_end)) = parse_skipped_open_tag(bytes, i) {
                let close_end = find_closing_html_tag(bytes, open_end, tag_name).unwrap_or(len);
                blank_range(&mut out, i, close_end);
                i = close_end;
                continue;
            }

            // General HTML tag <...> (only if it looks like a tag, e.g. <p>, </div>, <a href="...">)
            if let Some(tag_end) = parse_generic_html_tag(bytes, i) {
                blank_range(&mut out, i, tag_end);
                i = tag_end;
                continue;
            }
        }

        i += 1;
    }

    // Safety: we only ever replaced whole ASCII tokens or whole UTF-8 sequences
    // bounded by ASCII delimiters (`\n`, `` ` ``, `<`, `>`, `(`, `)`) with ASCII
    // space `0x20`, so `out` is always valid UTF-8.
    String::from_utf8(out).expect("masked prose remains valid UTF-8")
}

/// Convert a byte offset in `text` to a UTF-16 code unit offset.
pub fn byte_to_utf16(text: &str, byte_offset: usize) -> usize {
    let clamped = byte_offset.min(text.len());
    text[..clamped].encode_utf16().count()
}

fn blank_range(out: &mut [u8], start: usize, end: usize) {
    for b in &mut out[start..end] {
        if *b != b'\n' && *b != b'\r' {
            *b = b' ';
        }
    }
}

fn detect_opening_fence(line: &[u8]) -> Option<(u8, usize)> {
    let mut i = 0;
    let mut spaces = 0;
    while i < line.len() && line[i] == b' ' && spaces < 3 {
        i += 1;
        spaces += 1;
    }
    if i >= line.len() {
        return None;
    }
    let ch = line[i];
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let mut count = 0;
    while i < line.len() && line[i] == ch {
        count += 1;
        i += 1;
    }
    if count >= 3 {
        // For backtick fences, info string cannot contain backticks per CommonMark.
        if ch == b'`' && line[i..].contains(&b'`') {
            return None;
        }
        Some((ch, count))
    } else {
        None
    }
}

fn is_closing_fence(line: &[u8], fence_char: u8, min_len: usize) -> bool {
    let mut i = 0;
    let mut spaces = 0;
    while i < line.len() && line[i] == b' ' && spaces < 3 {
        i += 1;
        spaces += 1;
    }
    let mut count = 0;
    while i < line.len() && line[i] == fence_char {
        count += 1;
        i += 1;
    }
    if count < min_len {
        return false;
    }
    line[i..].iter().all(|&b| b == b' ' || b == b'\t' || b == b'\r')
}

fn is_markdown_blockquote(line: &[u8]) -> bool {
    let mut i = 0;
    let mut spaces = 0;
    while i < line.len() && line[i] == b' ' && spaces < 3 {
        i += 1;
        spaces += 1;
    }
    i < line.len() && line[i] == b'>'
}

fn find_closing_backticks(bytes: &[u8], mut i: usize, count: usize) -> Option<usize> {
    let len = bytes.len();
    while i < len {
        if bytes[i] == b'`' {
            let mut run = 0;
            while i < len && bytes[i] == b'`' {
                run += 1;
                i += 1;
            }
            if run == count {
                return Some(i);
            }
        } else {
            i += 1;
        }
    }
    None
}

fn find_link_target_end(bytes: &[u8], open_paren: usize) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = open_paren;
    while i < bytes.len() {
        match bytes[i] {
            b'\n' => return None,
            b'\\' => {
                i += 2;
                continue;
            }
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn find_bytes(haystack: &[u8], start: usize, needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || start + needle.len() > haystack.len() {
        return None;
    }
    haystack[start..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| start + p)
}

const SKIPPED_HTML_TAGS: &[&str] = &[
    "code",
    "pre",
    "script",
    "style",
    "blockquote",
    "q",
    "kbd",
    "samp",
];

fn parse_skipped_open_tag(bytes: &[u8], start: usize) -> Option<(&'static str, usize)> {
    if bytes.get(start) != Some(&b'<') {
        return None;
    }
    let name_start = start + 1;
    let mut name_end = name_start;
    while name_end < bytes.len() && bytes[name_end].is_ascii_alphabetic() {
        name_end += 1;
    }
    if name_end == name_start {
        return None;
    }
    let raw_name = std::str::from_utf8(&bytes[name_start..name_end]).ok()?;
    let matched = SKIPPED_HTML_TAGS
        .iter()
        .copied()
        .find(|tag| raw_name.eq_ignore_ascii_case(tag))?;

    // Next byte must be whitespace, '>', or '/'.
    let next = *bytes.get(name_end)?;
    if !matches!(next, b' ' | b'\t' | b'\n' | b'\r' | b'>' | b'/') {
        return None;
    }

    // Find closing '>' of the opening tag.
    let mut j = name_end;
    while j < bytes.len() && bytes[j] != b'>' {
        j += 1;
    }
    if j >= bytes.len() {
        return None;
    }
    // Self-closing tag like <code/>
    if j > name_start && bytes[j - 1] == b'/' {
        return None;
    }
    Some((matched, j + 1))
}

fn find_closing_html_tag(bytes: &[u8], start: usize, tag_name: &str) -> Option<usize> {
    let tag_bytes = tag_name.as_bytes();
    let mut i = start;
    while i + 2 + tag_bytes.len() < bytes.len() {
        if bytes[i] == b'<' && bytes[i + 1] == b'/' {
            let name_start = i + 2;
            let name_end = name_start + tag_bytes.len();
            if name_end <= bytes.len() && bytes[name_start..name_end].eq_ignore_ascii_case(tag_bytes)
            {
                let mut j = name_end;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j < bytes.len() && bytes[j] == b'>' {
                    return Some(j + 1);
                }
            }
        }
        i += 1;
    }
    None
}

fn parse_generic_html_tag(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start) != Some(&b'<') {
        return None;
    }
    let mut i = start + 1;
    if i >= bytes.len() {
        return None;
    }
    if bytes[i] == b'/' || bytes[i] == b'!' {
        i += 1;
    }
    if i >= bytes.len() || !bytes[i].is_ascii_alphabetic() {
        return None;
    }
    while i < bytes.len() && bytes[i] != b'>' {
        if bytes[i] == b'<' {
            return None;
        }
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'>' {
        Some(i + 1)
    } else {
        None
    }
}
